//! Giữ bộ nhớ của một chương trình luôn trong RAM (`mlockall`): compositor và thanh bar
//! ([`lock_memory`]), trình quản lý tiến trình (tự khoá, xem `taskman::app`).
//!
//! Compositor vẽ mọi thứ trên một luồng: trang nào của nó bị kernel đẩy khỏi RAM thì lần dựng cảnh
//! sau phải chờ đọc lại, cả màn hình đứng theo. Stress test trên lapHP (15-12-2026: hai bản build và
//! 4 GB bị giữ, RAM còn 0,4 GB) thấy compositor chỉ còn 24 MB trong RAM; dựng cảnh đứng 0,2–3,4 giây,
//! chờ đọc lại trang từ swap hay ổ đĩa (`folio_wait_bit_common`) và chờ hàng đợi của HDD
//! (`blk_mq_get_tag`).
//!
//! Thanh bar cũng vậy (25-12-2026, RAM và swap cùng hết): 119 trên 167 MB của nó nằm trong swap, bấm
//! Super không thấy bảng nào hiện, trong lúc compositor đã khoá chỉ đứng lâu nhất 65 ms.
//!
//! `MCL_ONFAULT`: chỉ khoá trang đã chạm tới, và (`MCL_FUTURE`) trang chạm tới về sau; không nạp sẵn
//! cả vùng đã map (thư viện, stack của luồng, vùng bộ cấp phát dành sẵn), nên phần bị khoá xấp xỉ phần
//! chương trình thật sự dùng. Ảnh wl_shm của app mà compositor đã đọc cũng bị khoá chừng nào còn map.
//!
//! Cần quyền CAP_IPC_LOCK (`setcap` trong `packaging/arch/PKGBUILD`) hoặc
//! RLIMIT_MEMLOCK không giới hạn. Thiếu thì không khoá: với `MCL_FUTURE`, vượt giới hạn làm mọi lần
//! map bộ nhớ về sau lỗi. `TRE_NO_MLOCK=1` để tắt.
//!
//! Chạy với file capability thì kernel đánh dấu tiến trình không dump được: thư mục /proc của nó thành
//! của root (tre-prefetch nhận file của màn hình đăng nhập theo chủ của /proc/PID), không có core dump.
//! [`lock_memory`] đặt lại cờ đó. Tiến trình thường vẫn không ptrace được nó (kernel đòi kẻ
//! ptrace có đủ capability của nó). glibc cũng bỏ vài biến môi trường (`LD_*`, `TMPDIR`…) khỏi môi
//! trường của nó và app nó mở; xkbcommon bỏ qua `XKB_DEFAULT_*` và `~/.config/xkb`.

/// Số hiệu CAP_IPC_LOCK trong tập quyền (linux/capability.h).
pub const CAP_IPC_LOCK: u32 = 14;

/// Khoá bộ nhớ của tiến trình này trong RAM nếu được phép; mọi kết quả chỉ ghi ra log, `who` là tên
/// chương trình trong đó.
pub fn lock_memory(who: &str) {
    // SAFETY: prctl chỉ đổi cờ dump của tiến trình này.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 1, 0, 0, 0);
    }
    if std::env::var_os("TRE_NO_MLOCK").is_some_and(|v| !v.is_empty() && v != "0") {
        eprintln!("Không giữ bộ nhớ {who} trong RAM (TRE_NO_MLOCK).");
        return;
    }
    if !can_lock_all() {
        eprintln!("Không giữ bộ nhớ {who} trong RAM: thiếu quyền CAP_IPC_LOCK (gói tre-desktop đặt bằng setcap).");
        return;
    }
    // SAFETY: mlockall chỉ đổi cờ khoá trang của tiến trình này, không đụng tới bộ nhớ Rust quản lý.
    let flags = libc::MCL_CURRENT | libc::MCL_FUTURE | libc::MCL_ONFAULT;
    if unsafe { libc::mlockall(flags) } == 0 {
        eprintln!("Bộ nhớ {who} được giữ trong RAM (mlockall, khoá từng trang khi dùng tới).");
    } else {
        eprintln!("Không giữ được bộ nhớ {who} trong RAM: {}", std::io::Error::last_os_error());
    }
}

/// Khoá được cả bộ nhớ cấp về sau (`MCL_FUTURE`) không: có CAP_IPC_LOCK, hoặc không bị giới hạn.
pub fn can_lock_all() -> bool {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    has_cap(&status, CAP_IPC_LOCK) || memlock_unlimited()
}

/// Quyền `cap` có trong tập quyền đang hiệu lực (`CapEff:` của /proc/self/status) không.
fn has_cap(status: &str, cap: u32) -> bool {
    status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))
        .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok())
        .is_some_and(|caps| caps & (1 << cap) != 0)
}

fn memlock_unlimited() -> bool {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit chỉ ghi vào `limit`.
    let ok = unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut limit) } == 0;
    ok && limit.rlim_cur == libc::RLIM_INFINITY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_effective_capabilities() {
        let with = "Name:\ttre\nCapInh:\t0000000000000000\nCapPrm:\t0000000000004000\nCapEff:\t0000000000004000\n";
        assert!(has_cap(with, CAP_IPC_LOCK));
        let permitted_only = "CapPrm:\t0000000000004000\nCapEff:\t0000000000000000\n";
        assert!(!has_cap(permitted_only, CAP_IPC_LOCK), "chỉ CapEff mới tính");
        let root = "CapEff:\t000001ffffffffff\n";
        assert!(has_cap(root, CAP_IPC_LOCK));
        assert!(!has_cap("", CAP_IPC_LOCK));
        assert!(!has_cap("CapEff:\tzz\n", CAP_IPC_LOCK));
    }
}
