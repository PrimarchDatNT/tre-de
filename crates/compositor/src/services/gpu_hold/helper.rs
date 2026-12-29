//! Tiến trình phụ `tre-gpu-hold` (`tre --gpu-hold`): map và `mlock` các dma-buf compositor gửi qua socket ở
//! stdin, mỗi tin một gói (SOCK_SEQPACKET), fd đi kèm bằng SCM_RIGHTS, và buffer của chính compositor
//! ([`super::own`]). Compositor thoát thì socket đóng, nó thoát theo.
//!
//! Tách tiến trình vì trang đang map tính vào RssShmem của tiến trình map (tới 1,5 GB): nằm trong `tre` thì hết
//! RAM kernel dễ chọn tắt compositor, mất cả phiên. Nằm ở đây thì tắt nó vô hại, compositor mở lại.

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use super::own::{Card, Own};

/// Nhịp tìm buffer mới của compositor: i915 chỉ đẩy buffer đã rảnh vài giây.
const SCAN: Duration = Duration::from_secs(2);
/// Khoá hỏng (hết bộ nhớ lúc đó) thì thử lại sau chừng này.
const RETRY: Duration = Duration::from_secs(5);
/// Số plane nhiều nhất của một dma-buf.
const MAX_FDS: usize = 4;
/// Một tin: 1 byte việc, 8 byte id.
const MSG_LEN: usize = 9;

#[derive(Debug)]
pub(super) enum Msg {
    Hold { id: u64, fds: Vec<OwnedFd> },
    Release { id: u64 },
    Card(OwnedFd),
}

const RELEASE: u8 = 0;
const HOLD: u8 = 1;
const CARD: u8 = 2;

/// Chỗ cho fd đi kèm một tin, canh đúng cho `cmsghdr`.
type Control = [u64; 8];

/// Gửi một tin: giữ `fds` (không rỗng), hay trả `id` (`fds` rỗng). Fd chỉ được mượn: kernel tự nhân bản.
pub(super) fn send(sock: BorrowedFd, id: u64, fds: &[BorrowedFd]) -> io::Result<()> {
    send_msg(sock, if fds.is_empty() { RELEASE } else { HOLD }, id, fds)
}

/// Gửi fd card của compositor, một lần cho mỗi tiến trình phụ.
pub(super) fn send_card(sock: BorrowedFd, card: BorrowedFd) -> io::Result<()> {
    send_msg(sock, CARD, 0, &[card])
}

fn send_msg(sock: BorrowedFd, what: u8, id: u64, fds: &[BorrowedFd]) -> io::Result<()> {
    let mut data = [0u8; MSG_LEN];
    data[0] = what;
    data[1..].copy_from_slice(&id.to_ne_bytes());
    let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
    let mut control: Control = [0; 8];
    // SAFETY: msghdr toàn số 0 là hợp lệ; `control` đủ chỗ cho MAX_FDS fd và canh theo u64.
    let sent = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        let fds = &fds[..fds.len().min(MAX_FDS)];
        if !fds.is_empty() {
            let bytes = std::mem::size_of_val(fds) as u32;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = libc::CMSG_SPACE(bytes) as _;
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(bytes) as _;
            let to = libc::CMSG_DATA(cmsg).cast::<i32>();
            for (i, fd) in fds.iter().enumerate() {
                to.add(i).write_unaligned(fd.as_raw_fd());
            }
        }
        libc::sendmsg(sock.as_raw_fd(), &msg, libc::MSG_NOSIGNAL)
    };
    if sent < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Nhận một tin; `None`: đầu kia đã đóng.
pub(super) fn recv(sock: BorrowedFd) -> io::Result<Option<Msg>> {
    let mut data = [0u8; MSG_LEN];
    let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
    let mut control: Control = [0; 8];
    let mut fds = Vec::new();
    // SAFETY: như `send`; fd trong SCM_RIGHTS là fd kernel vừa mở cho tiến trình này, mỗi cái nhận một lần.
    let got = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = std::mem::size_of::<Control>() as _;
        let got = libc::recvmsg(sock.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC);
        if got >= 0 {
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            if !cmsg.is_null() && (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let n = ((*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / 4;
                let from = libc::CMSG_DATA(cmsg).cast::<i32>();
                fds.extend((0..n).map(|i| OwnedFd::from_raw_fd(from.add(i).read_unaligned())));
            }
        }
        got
    };
    if got < 0 {
        return Err(io::Error::last_os_error());
    }
    if (got as usize) < MSG_LEN {
        return Ok(None);
    }
    let id = u64::from_ne_bytes(data[1..].try_into().unwrap_or_default());
    Ok(Some(match data[0] {
        CARD if !fds.is_empty() => Msg::Card(fds.remove(0)),
        HOLD => Msg::Hold { id, fds },
        _ => Msg::Release { id },
    }))
}

pub(super) struct Plane<'a> {
    fd: BorrowedFd<'a>,
    pub(super) ino: u64,
    pub(super) len: usize,
}

/// Mỗi dma-buf một lần kèm cỡ: các plane thường cùng một dma-buf (cùng inode).
pub(super) fn planes<'a>(fds: &[BorrowedFd<'a>]) -> Vec<Plane<'a>> {
    let mut seen = HashSet::new();
    let mut planes = Vec::new();
    for &fd in fds {
        // SAFETY: fstat chỉ ghi vào `stat`, lseek chỉ hỏi cỡ; `fd` còn mở trong lúc được mượn.
        let (stat_ok, ino, len) = unsafe {
            let mut stat: libc::stat = std::mem::zeroed();
            let ok = libc::fstat(fd.as_raw_fd(), &mut stat) == 0;
            (ok, stat.st_ino, libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_END))
        };
        if stat_ok && len > 0 && seen.insert(ino) {
            planes.push(Plane { fd, ino, len: len as usize });
        }
    }
    planes
}

/// Một vùng map của dma-buf đã khoá trong RAM; bỏ thì gỡ.
pub(super) struct Map {
    at: *mut libc::c_void,
    len: usize,
}

impl Map {
    fn locked(fd: BorrowedFd, len: usize) -> io::Result<Map> {
        // SAFETY: vùng map mới, chỉ đọc; không ai đọc qua con trỏ này, chỉ `Map` cầm nó để khoá và gỡ.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
        if at == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let map = Map { at, len };
        // SAFETY: đúng vùng vừa map; mlock chỉ nạp và khoá trang.
        if unsafe { libc::mlock(at, len) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(map)
    }

    /// Khoá mọi dma-buf trong `fds`; một cái hỏng thì gỡ hết.
    pub(super) fn all(fds: &[OwnedFd]) -> io::Result<Vec<Map>> {
        let fds: Vec<BorrowedFd> = fds.iter().map(AsFd::as_fd).collect();
        planes(&fds).into_iter().map(|p| Map::locked(p.fd, p.len)).collect()
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: vùng map của riêng `Map` này, không có tham chiếu Rust nào tới nó.
        unsafe { libc::munmap(self.at, self.len) };
    }
}

/// Những gì tiến trình phụ đang giữ. `lock`: cách giữ ([`Map::all`]; test thay bằng bản hỏng).
pub(super) struct Holder<T, F: FnMut(&[OwnedFd]) -> io::Result<T>> {
    lock: F,
    pub(super) held: HashMap<u64, T>,
    /// Khoá chưa được: giữ fd lại, thử tiếp.
    pub(super) waiting: HashMap<u64, Vec<OwnedFd>>,
    pub(super) retry: Duration,
    next_retry: Instant,
    /// Card của compositor (chưa nhận được thì không quét) và buffer của chính nó đang giữ.
    card: Option<Card>,
    own: Own<T>,
    next_scan: Instant,
    /// Đã ghi log lỗi (một lần cho cả phiên).
    reported: bool,
}

impl<T, F: FnMut(&[OwnedFd]) -> io::Result<T>> Holder<T, F> {
    /// `own_limit`: trần số byte buffer của chính compositor.
    pub(super) fn new(lock: F, own_limit: u64) -> Self {
        let now = Instant::now();
        Holder { lock, held: HashMap::new(), waiting: HashMap::new(), retry: RETRY, next_retry: now, card: None, own: Own::new(own_limit), next_scan: now, reported: false }
    }

    fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Hold { id, fds } => {
                self.held.remove(&id);
                self.waiting.remove(&id);
                self.hold(id, fds);
            }
            Msg::Release { id } => {
                self.held.remove(&id);
                self.waiting.remove(&id);
            }
            Msg::Card(fd) => {
                self.card = Some(Card(fd));
                self.next_scan = Instant::now();
            }
        }
    }

    fn report(&mut self, e: &io::Error) {
        if !std::mem::replace(&mut self.reported, true) {
            eprintln!("tre-gpu-hold: chưa khoá được một buffer GPU ({e}), vài giây nữa thử lại (chỉ báo một lần).");
        }
    }

    fn hold(&mut self, id: u64, fds: Vec<OwnedFd>) {
        match (self.lock)(&fds) {
            // Vùng map giữ file, đóng fd được.
            Ok(maps) => {
                self.held.insert(id, maps);
            }
            Err(e) => {
                self.report(&e);
                if self.waiting.is_empty() {
                    self.next_retry = Instant::now() + self.retry;
                }
                self.waiting.insert(id, fds);
            }
        }
    }

    /// Chờ một tin, lúc thử lại hay lúc quét (không có gì để chờ thì ngủ tới khi có tin). `false`: compositor đã đóng.
    pub(super) fn step(&mut self, sock: BorrowedFd) -> bool {
        let retry = (!self.waiting.is_empty()).then_some(self.next_retry);
        let next = retry.into_iter().chain(self.card.is_some().then_some(self.next_scan)).min();
        // Thêm 1 ms: phần lẻ bị cắt, không thì thức sớm hơn hạn.
        let timeout = next.map_or(-1, |at| at.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
        let mut poll = libc::pollfd { fd: sock.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: một pollfd, fd còn mở trong lúc được mượn.
        if unsafe { libc::poll(&mut poll, 1, timeout) } > 0 {
            match recv(sock) {
                Ok(Some(msg)) => self.apply(msg),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Ok(None) | Err(_) => return false,
            }
        }
        if !self.waiting.is_empty() && Instant::now() >= self.next_retry {
            self.next_retry = Instant::now() + self.retry;
            for (id, fds) in std::mem::take(&mut self.waiting) {
                self.hold(id, fds);
            }
        }
        if let Some(card) = self.card.as_ref().filter(|_| Instant::now() >= self.next_scan) {
            let scanned = self.own.scan(|handle| card.export(handle), &mut self.lock);
            self.next_scan = Instant::now() + SCAN;
            if let Err(e) = scanned {
                self.report(&e);
            }
        }
        true
    }
}

/// Thân của `tre --gpu-hold`.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Trước mọi thứ: script và công cụ tìm phiên bằng `pgrep -x tre`, không được khớp hai tiến trình.
    // SAFETY: PR_SET_NAME chỉ đọc chuỗi kết thúc bằng 0.
    unsafe { libc::prctl(libc::PR_SET_NAME, c"tre-gpu-hold".as_ptr()) };
    if !platform::memlock::can_lock_all() {
        return Err("thiếu quyền CAP_IPC_LOCK, không giữ được buffer nào".into());
    }
    // Binary của tre còn có cap_sys_nice, ở đây không cần.
    let _ = platform::caps::keep(&[platform::memlock::CAP_IPC_LOCK]);
    let stdin = std::io::stdin();
    let mut holder = Holder::new(Map::all, super::limit() / 2);
    while holder.step(stdin.as_fd()) {}
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use std::cell::Cell;

    use super::*;

    /// Cặp socket như giữa compositor và tiến trình phụ (đầu của compositor không chặn).
    pub(in super::super) fn pair() -> (OwnedFd, OwnedFd) {
        super::super::socket_pair().unwrap()
    }

    /// File trong RAM tên `name` (thấy trong /proc/self/maps khi còn map).
    pub(in super::super) fn memfd(name: &std::ffi::CStr, len: usize) -> OwnedFd {
        // SAFETY: memfd mới, chỉ test này cầm.
        unsafe {
            let fd = libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC);
            assert!(fd >= 0 && libc::ftruncate(fd, len as libc::off_t) == 0);
            OwnedFd::from_raw_fd(fd)
        }
    }

    pub(in super::super) fn mapped(name: &str) -> usize {
        std::fs::read_to_string("/proc/self/maps").unwrap().lines().filter(|l| l.contains(name)).count()
    }

    #[test]
    fn holds_and_releases_what_arrives_on_the_socket_and_ends_when_it_closes() {
        let (tre, child) = pair();
        let buffer = memfd(c"gpu-hold-socket", 8192);
        let mut holder = Holder::new(Map::all, 0);
        // Hai plane cùng một buffer: map một lần.
        send(tre.as_fd(), 7, &[buffer.as_fd(), buffer.as_fd()]).unwrap();
        drop(buffer);
        assert!(holder.step(child.as_fd()));
        assert_eq!((holder.held[&7].len(), mapped("gpu-hold-socket")), (1, 1));
        send(tre.as_fd(), 7, &[]).unwrap();
        assert!(holder.step(child.as_fd()));
        assert_eq!((holder.held.len(), mapped("gpu-hold-socket")), (0, 0));
        drop(tre);
        assert!(!holder.step(child.as_fd()), "compositor đóng thì thôi");
    }

    #[test]
    fn a_failed_lock_is_retried_until_it_works_or_is_released() {
        let (tre, child) = pair();
        let broken = Cell::new(true);
        let mut holder = Holder::new(|_: &[OwnedFd]| if broken.get() { Err(io::Error::from_raw_os_error(libc::EAGAIN)) } else { Ok(()) }, 0);
        holder.retry = Duration::from_millis(10);
        let buffer = memfd(c"gpu-hold-retry", 4096);
        for id in [1, 2] {
            send(tre.as_fd(), id, &[buffer.as_fd()]).unwrap();
            assert!(holder.step(child.as_fd()));
        }
        send(tre.as_fd(), 2, &[]).unwrap();
        assert!(holder.step(child.as_fd()));
        assert_eq!((holder.held.len(), holder.waiting.len()), (0, 1));
        broken.set(false);
        std::thread::sleep(holder.retry);
        // Không có tin nào: step tự thức để thử lại.
        assert!(holder.step(child.as_fd()));
        assert_eq!((holder.held.keys().collect::<Vec<_>>(), holder.waiting.len()), (vec![&1], 0));
    }
}
