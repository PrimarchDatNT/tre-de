//! Buffer GPU của chính compositor: khung màn hình, texture, vùng nhớ riêng của Mesa. Compositor rảnh vài giây lúc
//! máy thiếu RAM thì i915 đẩy cả chúng ra swap, lần vẽ sau luồng vẽ phải nạp lại (đo 29-12-2026: một lệnh vẽ 32 ms).
//!
//! Mesa không cho biết nó đang có buffer nào, nhưng tiến trình phụ cầm bản sao fd card của compositor nên hỏi
//! được kernel từng số handle. Buffer app gửi cũng có handle ở đó: compositor ghi tên lên chúng trước khi nhập
//! ([`mark_app`]) để ở đây bỏ qua, chúng có trần và luật riêng (`domain::gpu_hold`).

use std::collections::{HashMap, HashSet};
use std::io;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};

use smithay::reexports::drm;
use smithay::reexports::drm::control::Device as _;

use super::fdinfo;
use super::helper::planes;

/// Tên ghi lên dma-buf của app; ai mở dma-buf đó cũng đọc được trong fdinfo.
const APP: &std::ffi::CStr = c"tre-app";

/// Ghi dấu dma-buf này của app.
pub(super) fn mark_app(fd: BorrowedFd) {
    // DMA_BUF_SET_NAME_B. Hỏng thì chỉ là buffer đó tính vào phần của compositor.
    // SAFETY: ioctl chỉ đọc chuỗi kết thúc bằng 0.
    unsafe { libc::ioctl(fd.as_raw_fd(), 0x4008_6201, APP.as_ptr()) };
}

fn is_app(fd: BorrowedFd) -> bool {
    fdinfo(fd, "name").is_some_and(|name| name.as_bytes() == APP.to_bytes())
}

/// Từng này số handle trống liền nhau thì thôi tìm: kernel luôn cấp số trống nhỏ nhất, nên chúng nằm sát nhau.
const GAP: u32 = 1024;

/// Bản sao fd card của compositor (cùng một file với kernel, nên cùng bảng handle).
pub(super) struct Card(pub(super) OwnedFd);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl drm::Device for Card {}
impl drm::control::Device for Card {}

impl Card {
    /// Dma-buf của buffer mang số `handle`; `None`: không có.
    pub(super) fn export(&self, handle: u32) -> Option<OwnedFd> {
        self.buffer_to_prime_fd(NonZeroU32::new(handle)?.into(), libc::O_CLOEXEC as u32).ok()
    }
}

/// Các buffer đang giữ.
pub(super) struct Own<T> {
    limit: u64,
    /// Inode của dma-buf → (số byte, vùng khoá). Handle còn mở thì kernel luôn trả cùng một dma-buf cho nó.
    held: HashMap<u64, (u64, T)>,
}

impl<T> Own<T> {
    pub(super) fn new(limit: u64) -> Self {
        Own { limit, held: HashMap::new() }
    }

    /// Trả buffer compositor đã bỏ, giữ buffer mới. `export`: [`Card::export`]. Trả về lỗi khoá, lần quét sau tự
    /// thử lại.
    pub(super) fn scan(&mut self, export: impl Fn(u32) -> Option<OwnedFd>, mut lock: impl FnMut(&[OwnedFd]) -> io::Result<T>) -> io::Result<()> {
        let (mut live, mut new) = (HashSet::new(), Vec::new());
        let (mut handle, mut gap) = (0, 0);
        while gap < GAP {
            handle += 1;
            let Some(fd) = export(handle) else {
                gap += 1;
                continue;
            };
            gap = 0;
            let Some((ino, len)) = planes(&[fd.as_fd()]).first().map(|p| (p.ino, p.len as u64)) else { continue };
            if live.insert(ino) && !self.held.contains_key(&ino) && !is_app(fd.as_fd()) {
                new.push((len, handle, ino, fd));
            }
        }
        self.held.retain(|ino, _| live.contains(ino));
        // Không đủ chỗ thì texture nhỏ trước, cùng cỡ thì handle nhỏ (khung màn hình, tạo từ lúc vào phiên) trước.
        new.sort_by_key(|n| (n.0, n.1));
        let mut used: u64 = self.held.values().map(|h| h.0).sum();
        let mut result = Ok(());
        for (len, _, ino, fd) in new {
            if used + len > self.limit {
                break;
            }
            match lock(std::slice::from_ref(&fd)) {
                Ok(lock) => {
                    used += len;
                    self.held.insert(ino, (len, lock));
                }
                Err(e) => result = Err(e),
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::super::helper::Map;
    use super::super::helper::tests::{mapped, memfd};
    use super::*;

    /// Card giả: handle → buffer (memfd). Cũng như kernel, mỗi lần hỏi trả một fd mới của cùng một file.
    type Fake = RefCell<HashMap<u32, OwnedFd>>;

    fn scan(own: &mut Own<Vec<Map>>, card: &Fake) {
        own.scan(|h| card.borrow().get(&h).map(|fd| fd.try_clone().unwrap()), Map::all).unwrap();
    }

    #[test]
    fn holds_what_the_compositor_has_and_lets_go_when_it_closes_it() {
        let card = Fake::default();
        let mut own = Own::new(1 << 20);
        for h in [1, 2, 900] {
            card.borrow_mut().insert(h, memfd(c"gpu-hold-own", 4096));
        }
        scan(&mut own, &card);
        assert_eq!((own.held.len(), mapped("gpu-hold-own")), (3, 3), "cả handle nằm xa");
        // Handle 2 bị đóng rồi được cấp cho buffer khác.
        card.borrow_mut().insert(2, memfd(c"gpu-hold-new", 4096));
        scan(&mut own, &card);
        assert_eq!((mapped("gpu-hold-own"), mapped("gpu-hold-new")), (2, 1));
        card.borrow_mut().clear();
        scan(&mut own, &card);
        assert_eq!((own.held.len(), mapped("gpu-hold-own")), (0, 0));
    }

    #[test]
    fn small_buffers_come_first_under_the_limit_and_a_failed_lock_is_tried_again() {
        let card = Fake::default();
        card.borrow_mut().insert(1, memfd(c"gpu-hold-big", 16384));
        card.borrow_mut().insert(2, memfd(c"gpu-hold-small", 4096));
        let mut own = Own::new(16384);
        let export = |h| card.borrow().get(&h).map(|fd| fd.try_clone().unwrap());
        assert!(own.scan(export, |_| Err(io::Error::from_raw_os_error(libc::EAGAIN))).is_err());
        assert!(own.held.is_empty());
        scan(&mut own, &card);
        assert_eq!((mapped("gpu-hold-big"), mapped("gpu-hold-small")), (0, 1));
        card.borrow_mut().remove(&2);
        scan(&mut own, &card);
        assert_eq!((mapped("gpu-hold-big"), mapped("gpu-hold-small")), (1, 0), "có chỗ thì giữ");
    }
}
