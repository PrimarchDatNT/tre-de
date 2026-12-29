//! Giữ buffer GPU (dmabuf) app đang dùng để vẽ trong RAM. Buffer nào, bao nhiêu: `domain::gpu_hold`; GPU
//! nào giữ được: `backend::udev::gpu_hold`. Map và `mlock` làm ở tiến trình phụ `tre-gpu-hold` ([`helper`]),
//! compositor chỉ tra bảng và gửi fd cho nó; buffer của chính compositor thì nó tự tìm ([`own`]).
//! `TRE_NO_GPU_HOLD=1` để tắt.
//!
//! Tiến trình phụ chết (hết RAM, người dùng tắt) thì socket báo, 30 giây sau mở lại và giữ lại từ đầu.

pub mod helper;
mod own;

use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use smithay::backend::allocator::dmabuf::{Dmabuf, WeakDmabuf};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};

use crate::domain::gpu_hold::{DYING_CHECK, RIPE, Table, budget};
use crate::ports::{ProcessLauncher, opening};
use crate::state::LoopData;

/// Tiến trình phụ chết thì chờ chừng này mới mở lại, để một lỗi lặp lại không mở dồn dập.
const RESPAWN: Duration = Duration::from_secs(30);

/// Trần số byte buffer app được giữ trên máy này; buffer của chính compositor thêm tối đa một nửa số đó.
fn limit() -> u64 {
    // SAFETY: sysconf chỉ đọc thông số của máy.
    let (pages, page) = unsafe { (libc::sysconf(libc::_SC_PHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
    budget(pages.max(0) as u64 * page.max(0) as u64)
}

/// Cặp socket SEQPACKET: (đầu của compositor, không chặn; đầu làm stdin của tiến trình phụ).
fn socket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: socketpair ghi hai fd mới vào `fds`; fcntl chỉ đổi cờ của fd vừa mở.
    unsafe {
        if libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let pair = (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]));
        if libc::fcntl(pair.0.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pair)
    }
}

/// Giá trị của dòng `field` trong fdinfo của dma-buf `fd`.
fn fdinfo(fd: BorrowedFd, field: &str) -> Option<String> {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd())).ok()?;
    info.lines().find_map(|l| Some(l.strip_prefix(field)?.strip_prefix(':')?.trim().to_owned()))
}

/// Số byte của một buffer, `None` nếu không phải toàn bộ do i915 cấp (chỉ khi đó map vào mới chắc là chính
/// các trang của nó).
fn i915_bytes(fds: &[BorrowedFd]) -> Option<u64> {
    fds.iter().all(|&fd| fdinfo(fd, "exp_name").as_deref() == Some("i915")).then(|| helper::planes(fds).iter().map(|p| p.len as u64).sum())
}

/// Bảng buffer cùng đường tới tiến trình phụ, chưa dính vòng sự kiện (test được).
struct Core {
    table: Table<WeakDmabuf>,
    /// Đầu socket của compositor; `None`: chưa mở hay tiến trình phụ đã chết.
    link: Option<OwnedFd>,
    /// Lệnh trả chưa gửi được.
    releases: Vec<u64>,
    /// [`i915_bytes`]; test thay để dùng được buffer không phải của i915.
    size_of: fn(&[BorrowedFd]) -> Option<u64>,
}

impl Core {
    fn new(limit: u64) -> Self {
        Core { table: Table::new(limit), link: None, releases: Vec::new(), size_of: i915_bytes }
    }

    /// `true`: cần hẹn lần quét.
    fn committed(&mut self, dmabuf: &Dmabuf, now: Instant) -> bool {
        let size_of = self.size_of;
        self.table.seen(dmabuf.weak(), || size_of(&dmabuf.handles().collect::<Vec<_>>()), now)
    }

    fn destroyed(&mut self, dmabuf: &Dmabuf) -> bool {
        self.table.destroyed(&dmabuf.weak())
    }

    /// Quét và gửi việc cho tiến trình phụ; trả về bao lâu nữa quét lại.
    fn sweep(&mut self, now: Instant) -> Option<Duration> {
        let link = self.link.as_ref()?.as_fd();
        let sweep = self.table.sweep(now, WeakDmabuf::is_gone);
        // Trả trước rồi mới giữ; một tin không gửi được (socket đầy…) thì thôi các tin sau nó, giữ thứ tự.
        self.releases.extend(sweep.release);
        let mut sent = 0;
        while sent < self.releases.len() && helper::send(link, self.releases[sent], &[]).is_ok() {
            sent += 1;
        }
        self.releases.drain(..sent);
        let mut failed = !self.releases.is_empty();
        for (id, weak) in sweep.hold {
            // Vừa mất thì thôi, lần quét sau bỏ nó khỏi bảng.
            let Some(dmabuf) = weak.upgrade() else { continue };
            failed = failed || helper::send(link, id, &dmabuf.handles().collect::<Vec<_>>()).is_err();
            if failed {
                self.table.unsent(id);
            }
        }
        if failed { Some(sweep.again.map_or(DYING_CHECK, |a| a.min(DYING_CHECK))) } else { sweep.again }
    }

    /// Tiến trình phụ đã chết: nó không còn giữ gì.
    fn lost(&mut self) {
        self.link = None;
        self.releases.clear();
        self.table.forget_held();
    }
}

/// Phần trên luồng chính của compositor.
pub struct GpuHold {
    core: Core,
    loop_handle: LoopHandle<'static, LoopData>,
    /// Fd card của compositor, gửi cho mỗi tiến trình phụ mới.
    card: OwnedFd,
    /// Lần quét đã hẹn và lúc nó chạy.
    timer: Option<(RegistrationToken, Instant)>,
}

impl GpuHold {
    /// `card`: fd của GPU dựng cảnh, hay vì sao GPU đó không giữ được. Không bật được thì ghi log và trả `None`.
    pub fn start(card: Result<OwnedFd, String>, loop_handle: LoopHandle<'static, LoopData>, launcher: &mut dyn ProcessLauncher) -> Option<Self> {
        let off = std::env::var_os("TRE_NO_GPU_HOLD").is_some_and(|v| !v.is_empty() && v != "0");
        let card = if off { Err("TRE_NO_GPU_HOLD".into()) } else { card };
        // Tiến trình phụ cùng file chạy nên cùng quyền: thiếu thì nó mở ra chỉ để thoát, 30 giây một lần.
        let card = card.and_then(|card| if platform::memlock::can_lock_all() { Ok(card) } else { Err("thiếu quyền CAP_IPC_LOCK".into()) });
        let card = card.map_err(|why| eprintln!("Không giữ buffer GPU trong RAM: {why}.")).ok()?;
        let limit = limit();
        eprintln!("Giữ buffer GPU trong RAM: của app tối đa {} MB, của TRE {} MB (tiến trình tre-gpu-hold).", limit >> 20, limit >> 21);
        let mut hold = GpuHold { core: Core::new(limit), loop_handle, card, timer: None };
        if !hold.spawn(launcher) {
            hold.respawn_later();
        }
        Some(hold)
    }

    /// Compositor sắp nhập `dmabuf` của app.
    pub fn importing(&self, dmabuf: &Dmabuf) {
        dmabuf.handles().for_each(own::mark_app);
    }

    /// App gửi một khung nằm trong `dmabuf`.
    pub fn committed(&mut self, dmabuf: &Dmabuf) {
        let now = Instant::now();
        if !self.core.committed(dmabuf, now) {
            return;
        }
        // Đang hẹn xa (chờ buffer đã huỷ) thì kéo về gần.
        if let Some((token, _)) = self.timer.take_if(|t| t.1 > now + RIPE) {
            self.loop_handle.remove(token);
        }
        self.schedule();
    }

    pub fn destroyed(&mut self, dmabuf: &Dmabuf) {
        if self.core.destroyed(dmabuf) {
            self.schedule();
        }
    }

    /// Mở tiến trình phụ. `false`: không tạo được socket hay không theo dõi được nó.
    fn spawn(&mut self, launcher: &mut dyn ProcessLauncher) -> bool {
        let watched = socket_pair().and_then(|(ours, theirs)| {
            let source = Generic::new(ours.try_clone()?, Interest::READ, Mode::Level);
            self.loop_handle
                .insert_source(source, |_, fd, data| {
                    // Tiến trình phụ không gửi gì: đọc được 0 byte hay lỗi là nó đã đóng.
                    match helper::recv(fd.as_fd()) {
                        Ok(Some(_)) => Ok(PostAction::Continue),
                        Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => Ok(PostAction::Continue),
                        Ok(None) | Err(_) => {
                            if let Some(hold) = &mut data.state.gpu_hold {
                                hold.lost();
                            }
                            Ok(PostAction::Remove)
                        }
                    }
                })
                .map_err(|e| io::Error::other(e.to_string()))?;
            // Qua /proc/self/exe: gói vừa nâng cấp thì vẫn chạy đúng bản đang chạy.
            let mut cmd = Command::new("/proc/self/exe");
            cmd.arg0("tre-gpu-hold").arg("--gpu-hold").stdin(Stdio::from(theirs));
            // Mở không được thì `theirs` bị bỏ cùng lệnh: socket báo đóng, đi như khi nó chết.
            launcher.run_standby(opening(cmd, "Không mở được tre-gpu-hold"));
            Ok(ours)
        });
        match watched {
            Ok(link) => {
                if let Err(e) = helper::send_card(link.as_fd(), self.card.as_fd()) {
                    eprintln!("Không gửi được card cho tre-gpu-hold ({e}): chỉ giữ buffer của app.");
                }
                self.core.link = Some(link);
                true
            }
            Err(e) => {
                eprintln!("Không mở được tre-gpu-hold: {e}");
                false
            }
        }
    }

    fn lost(&mut self) {
        eprintln!("Tiến trình giữ buffer GPU (tre-gpu-hold) đã thoát: {} giây nữa mở lại.", RESPAWN.as_secs());
        self.core.lost();
        if let Some((token, _)) = self.timer.take() {
            self.loop_handle.remove(token);
        }
        self.respawn_later();
    }

    fn respawn_later(&mut self) {
        let res = self.loop_handle.insert_source(Timer::from_duration(RESPAWN), |_, _, data| {
            let state = &mut data.state;
            let Some(hold) = &mut state.gpu_hold else { return TimeoutAction::Drop };
            if !hold.spawn(&mut *state.launcher) {
                return TimeoutAction::ToDuration(RESPAWN);
            }
            hold.schedule();
            TimeoutAction::Drop
        });
        if let Err(e) = res {
            eprintln!("Không hẹn được lúc mở lại tre-gpu-hold: {e}");
        }
    }

    /// Hẹn quét sau [`RIPE`] nếu chưa có hẹn.
    fn schedule(&mut self) {
        if self.timer.is_some() {
            return;
        }
        let timer = Timer::from_duration(RIPE);
        let res = self.loop_handle.insert_source(timer, |_, _, data| data.state.gpu_hold.as_mut().map_or(TimeoutAction::Drop, GpuHold::tick));
        match res {
            Ok(token) => self.timer = Some((token, Instant::now() + RIPE)),
            Err(e) => eprintln!("Không hẹn được lần quét buffer GPU: {e}"),
        }
    }

    fn tick(&mut self) -> TimeoutAction {
        let now = Instant::now();
        match (self.core.sweep(now), &mut self.timer) {
            (Some(after), Some(timer)) => {
                timer.1 = now + after;
                TimeoutAction::ToDuration(after)
            }
            _ => {
                self.timer = None;
                TimeoutAction::Drop
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use smithay::backend::allocator::dmabuf::DmabufFlags;
    use smithay::backend::allocator::{Fourcc, Modifier};

    use super::helper::tests::{memfd, pair};
    use super::helper::{Holder, Map, Msg};
    use super::*;

    const LATER: Duration = Duration::from_secs(2);

    fn dmabuf(fd: OwnedFd) -> Dmabuf {
        let mut builder = Dmabuf::builder((64, 64), Fourcc::Argb8888, Modifier::Linear, DmabufFlags::empty());
        builder.add_plane(fd, 0, 0, 256);
        builder.build().unwrap()
    }

    /// Mọi tin đang chờ ở đầu của tiến trình phụ: (id, có phải lệnh giữ).
    fn drain(child: &OwnedFd) -> Vec<(u64, bool)> {
        let mut msgs = Vec::new();
        loop {
            let mut poll = libc::pollfd { fd: child.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: một pollfd của fd đang mở.
            if unsafe { libc::poll(&mut poll, 1, 0) } <= 0 {
                break;
            }
            match helper::recv(child.as_fd()).unwrap() {
                Some(Msg::Hold { id, fds }) => {
                    assert!(!fds.is_empty());
                    msgs.push((id, true));
                }
                Some(Msg::Release { id }) => msgs.push((id, false)),
                Some(Msg::Card(_)) | None => break,
            }
        }
        msgs.sort();
        msgs
    }

    /// Core nhận mọi buffer (memfd không phải của i915), đã nối với một đầu socket.
    fn core_with(buffers: &[Dmabuf]) -> (Core, OwnedFd, Instant) {
        let mut core = Core::new(1 << 20);
        core.size_of = |fds| Some(helper::planes(fds).iter().map(|p| p.len as u64).sum());
        let (ours, child) = pair();
        core.link = Some(ours);
        let now = Instant::now();
        buffers.iter().for_each(|b| assert!(core.committed(b, now)));
        (core, child, now)
    }

    #[test]
    fn after_the_helper_dies_everything_is_held_again_by_the_next_one() {
        let buffers = [dmabuf(memfd(c"a", 4096)), dmabuf(memfd(c"b", 4096))];
        let (mut core, child, now) = core_with(&buffers);
        core.sweep(now + LATER);
        assert_eq!(drain(&child), [(1, true), (2, true)]);
        drop(child);
        core.lost();
        assert_eq!(core.sweep(now + LATER), None, "chưa mở lại thì không quét");
        let (ours, child) = pair();
        core.link = Some(ours);
        core.sweep(now + LATER);
        assert_eq!(drain(&child), [(1, true), (2, true)]);
    }

    #[test]
    fn a_full_socket_is_tried_again_and_releases_go_first() {
        let buffers = [dmabuf(memfd(c"a", 4096)), dmabuf(memfd(c"b", 4096))];
        let (mut core, child, now) = core_with(&buffers[..1]);
        core.sweep(now + LATER);
        assert_eq!(drain(&child), [(1, true)]);
        let link = core.link.as_ref().unwrap().as_fd();
        let mut filler = 0;
        while helper::send(link, 99, &[]).is_ok() {
            filler += 1;
        }
        assert!(filler > 0);
        core.committed(&buffers[1], now);
        let [first, second] = buffers;
        core.destroyed(&first);
        drop(first);
        assert_eq!(core.sweep(now + LATER), Some(DYING_CHECK));
        drain(&child);
        core.sweep(now + LATER);
        assert_eq!(drain(&child), [(1, false), (2, true)]);
        drop(second);
    }

    #[test]
    fn a_buffer_not_from_i915_is_never_sent() {
        let buffer = dmabuf(memfd(c"a", 4096));
        let mut core = Core::new(1 << 20);
        let (ours, child) = pair();
        core.link = Some(ours);
        let now = Instant::now();
        assert!(!core.committed(&buffer, now));
        core.sweep(now + LATER);
        assert!(drain(&child).is_empty());
    }

    fn ioctl<T>(fd: &impl AsRawFd, request: libc::c_ulong, arg: &mut T) {
        // SAFETY: `arg` đúng cấu trúc của `request` (hai lời gọi dưới đây).
        let res = unsafe { libc::ioctl(fd.as_raw_fd(), request, arg as *mut T) };
        assert_eq!(res, 0, "ioctl {request:#x}: {}", io::Error::last_os_error());
    }

    /// Một buffer i915 `len` byte xuất thành dma-buf (kèm số handle), mọi trang đã ghi qua mmap của dma-buf (không
    /// qua mmap_offset của driver: trang driver đang ghim thì không đẩy ra được).
    fn i915_dmabuf(gpu: &std::fs::File, len: usize) -> (OwnedFd, u32) {
        // struct drm_i915_gem_create { u64 size; u32 handle; u32 pad; }
        let mut create = [len as u64, 0];
        ioctl(gpu, 0xC010_645B, &mut create);
        // struct drm_prime_handle { u32 handle; u32 flags; i32 fd; }
        let mut prime = [create[1] as u32, (libc::O_CLOEXEC | libc::O_RDWR) as u32, 0];
        ioctl(gpu, 0xC00C_642D, &mut prime);
        // SAFETY: fd kernel vừa mở cho tiến trình này; vùng map dài `len`, gỡ ngay sau khi ghi.
        unsafe {
            let fd = OwnedFd::from_raw_fd(prime[2] as i32);
            let at = libc::mmap(std::ptr::null_mut(), len, libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0);
            assert_ne!(at, libc::MAP_FAILED, "{}", io::Error::last_os_error());
            let words = std::slice::from_raw_parts_mut(at as *mut u64, len / 8);
            let mut x = 88_172_645_463_325_252u64;
            for w in words {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *w = x;
            }
            libc::munmap(at, len);
            (fd, create[1] as u32)
        }
    }

    /// Số trang của dma-buf còn trong RAM, và tổng số trang.
    fn resident(fd: &OwnedFd, len: usize) -> (usize, usize) {
        let mut pages = vec![0u8; len / 4096];
        // SAFETY: vùng map dài `len`, `pages` đủ một byte mỗi trang, gỡ ngay sau đó; mincore không chạm trang.
        unsafe {
            let at = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, fd.as_raw_fd(), 0);
            assert_ne!(at, libc::MAP_FAILED);
            assert_eq!(libc::mincore(at, len, pages.as_mut_ptr()), 0);
            libc::munmap(at, len);
        }
        (pages.iter().filter(|&&p| p & 1 != 0).count(), pages.len())
    }

    fn locked_kb() -> u64 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        status.lines().find_map(|l| l.strip_prefix("VmLck:")).and_then(|v| v.trim().trim_end_matches(" kB").parse().ok()).unwrap()
    }

    /// Chạy trên GPU thật (iGPU Intel, i915), trong cgroup riêng để chỉ đòi bộ nhớ của chính test. Đi đúng
    /// đường thật: bảng → socket → phần giữ của tiến trình phụ.
    ///
    /// ```sh
    /// CARGO_TARGET_DIR=packaging/arch/src/target cargo test --release --locked -p compositor --no-run
    /// systemd-run --user --scope -q --collect <file cargo vừa in ở dòng "Executable"> \
    ///     --ignored --nocapture held_i915_buffer
    /// ```
    #[test]
    #[ignore = "cần GPU i915 và cgroup riêng (systemd-run --scope), xem chú thích"]
    fn held_i915_buffer_stays_in_ram_under_reclaim() {
        const LEN: usize = 4 << 20;
        let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap();
        let cgroup = cgroup.trim().strip_prefix("0::").expect("cần cgroup v2");
        assert!(cgroup.rsplit('/').next().is_some_and(|n| n.starts_with("run-") && n.ends_with(".scope")), "chạy bằng systemd-run --scope, không phải trong {cgroup}");
        let open = || std::fs::File::options().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let (app, tre) = (open(), open());
        let ((fd, _), (loose, _), (own, own_handle)) = (i915_dmabuf(&app, LEN), i915_dmabuf(&app, LEN), i915_dmabuf(&tre, LEN));
        let held = fd.try_clone().unwrap();
        let buffer = dmabuf(fd);

        let mut core = Core::new(1 << 30);
        let (ours, child) = pair();
        // Compositor nhập buffer của app: tiến trình phụ thấy nó trên card, phải bỏ qua.
        buffer.handles().for_each(own::mark_app);
        // struct drm_prime_handle, PRIME_FD_TO_HANDLE.
        ioctl(&tre, 0xC00C_642E, &mut [0, 0, held.as_raw_fd()]);
        // Buffer của chính compositor: chỉ gửi card, tiến trình phụ tự tìm.
        helper::send_card(ours.as_fd(), tre.as_fd()).unwrap();
        core.link = Some(ours);
        let mut holder = Holder::new(Map::all, 1 << 30);
        assert!(holder.step(child.as_fd()));
        assert_eq!(locked_kb(), LEN as u64 >> 10, "chỉ giữ buffer của compositor");
        let now = Instant::now();
        assert!(core.committed(&buffer, now), "buffer i915 phải được nhận");
        core.sweep(now + LATER);
        assert!(holder.step(child.as_fd()));
        assert_eq!((holder.held.len(), locked_kb()), (1, (2 * LEN as u64) >> 10), "giữ được");

        // EAGAIN (không đòi đủ số đã xin) là bình thường.
        let reclaim = std::fs::write(format!("/sys/fs/cgroup{cgroup}/memory.reclaim"), "20M swappiness=200");
        let (kept, own_kept, lost) = (resident(&held, LEN), resident(&own, LEN), resident(&loose, LEN));
        println!("reclaim: {reclaim:?}; còn trong RAM: của app {kept:?}, của compositor {own_kept:?}, không giữ {lost:?} (trang, tổng)");
        assert_eq!((kept.0, own_kept.0), (kept.1, own_kept.1), "buffer được giữ phải còn đủ trang");
        assert!(lost.0 < lost.1, "buffer không giữ phải mất trang, không thì lần thử không chứng minh gì");

        drop(buffer);
        core.sweep(now + LATER);
        assert!(holder.step(child.as_fd()));
        assert_eq!((holder.held.len(), locked_kb()), (0, LEN as u64 >> 10), "app trả thì vùng map phải gỡ");
        // struct drm_gem_close { u32 handle; u32 pad; }
        ioctl(&tre, 0x4008_6409, &mut [own_handle, 0]);
        assert!(holder.step(child.as_fd()), "tự thức để quét");
        assert_eq!(locked_kb(), 0, "compositor đóng buffer thì lần quét sau phải gỡ");
    }
}
