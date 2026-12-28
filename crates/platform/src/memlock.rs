//! Giữ bộ nhớ của một chương trình luôn trong RAM (`mlockall`): compositor và thanh bar
//! ([`lock_memory`]), trình quản lý tiến trình và màn khoá chạy chờ ([`lock_all`]).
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
//! Giá của `MCL_ONFAULT`: code chạy lần đầu (mở bảng nào đó lần đầu, lệnh IPC lần đầu) vẫn phải đọc
//! từ ổ. Đo trên HP (26-12-2026, ghi đĩa + thiếu RAM, compositor vừa mở): luồng chính đứng tới 393 ms
//! ở `folio_wait_bit_common` vì những trang như vậy. [`preload`] nạp sẵn và khoá nguyên file chương
//! trình cùng các thư viện nhỏ ([`SMALL_LIB_MAX`]) bằng một luồng nền, sau khi driver đồ hoạ đã nạp.
//! Thư viện to (libLLVM ~150 MB, libgallium ~55 MB, phần lớn là code của GPU khác) vẫn khoá theo trang.
//!
//! Cần quyền CAP_IPC_LOCK (`setcap` trong `packaging/arch/PKGBUILD`) hoặc
//! RLIMIT_MEMLOCK không giới hạn. Thiếu thì không khoá: với `MCL_FUTURE`, vượt giới hạn làm mọi lần
//! map bộ nhớ về sau lỗi. `TRE_NO_MLOCK=1` để tắt; `TRE_NO_PRELOAD=1` chỉ tắt phần nạp sẵn.
//!
//! Chạy với file capability thì kernel đánh dấu tiến trình không dump được: thư mục /proc của nó thành
//! của root (tre-prefetch nhận file của màn hình đăng nhập theo chủ của /proc/PID), không có core dump.
//! [`lock_memory`] đặt lại cờ đó. Tiến trình thường vẫn không ptrace được nó (kernel đòi kẻ
//! ptrace có đủ capability của nó). glibc cũng bỏ vài biến môi trường (`LD_*`, `TMPDIR`…) khỏi môi
//! trường của nó và app nó mở; xkbcommon bỏ qua `XKB_DEFAULT_*` và `~/.config/xkb`.

use std::sync::atomic::{AtomicBool, Ordering};

/// Số hiệu CAP_IPC_LOCK trong tập quyền (linux/capability.h).
pub const CAP_IPC_LOCK: u32 = 14;

/// Thư viện có tổng vùng map không quá chừng này thì [`preload`] nạp và khoá cả file. Đủ cho libc,
/// libstdc++, libinput, libxkbcommon, libwayland, libEGL, libdrm, pixman… (Arch và Debian), không lấy
/// driver đồ hoạ và LLVM.
pub const SMALL_LIB_MAX: usize = 4 << 20;

/// [`lock_memory`] đã khoá được (`mlockall` thành công): chỉ khi đó [`preload`] mới chạy, vì không có
/// CAP_IPC_LOCK thì `mlock` lỗi khi vượt RLIMIT_MEMLOCK (8 MB).
static LOCKED: AtomicBool = AtomicBool::new(false);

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
        LOCKED.store(true, Ordering::Relaxed);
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

/// Nạp sẵn vào RAM và khoá nguyên file chương trình đang chạy cùng các thư viện nhỏ nó dùng, để code
/// chạy lần đầu không phải chờ đọc từ ổ đang nghẽn. Chạy trên luồng nền `preload` (CPU nice 10, đọc ổ
/// mức thấp nhất của lớp thường), không giữ luồng gọi. Gọi sau khi mọi thư viện đã nạp (driver đồ hoạ
/// được dlopen lúc dựng EGL) và sau mọi lần đặt biến môi trường. Không làm gì nếu [`lock_memory`] chưa
/// khoá được hay có `TRE_NO_PRELOAD`.
pub fn preload(who: &'static str) {
    if !LOCKED.load(Ordering::Relaxed) {
        return;
    }
    if std::env::var_os("TRE_NO_PRELOAD").is_some_and(|v| !v.is_empty() && v != "0") {
        eprintln!("Không nạp sẵn {who} vào RAM (TRE_NO_PRELOAD).");
        return;
    }
    // stack_size đặt sẵn: không đọc biến môi trường RUST_MIN_STACK trong lúc tạo luồng.
    let spawned = std::thread::Builder::new().name("preload".into()).stack_size(256 << 10).spawn(move || run_preload(who));
    if let Err(err) = spawned {
        eprintln!("Không mở được luồng nạp sẵn {who}: {err}");
    }
}

fn run_preload(who: &str) {
    lower_priority();
    let started = std::time::Instant::now();
    let maps = match std::fs::read_to_string("/proc/self/maps") {
        Ok(maps) => maps,
        Err(err) => {
            eprintln!("Không nạp sẵn {who} vào RAM: không đọc được /proc/self/maps ({err}).");
            return;
        }
    };
    let pick = select_spans(&maps, run_preload as *const () as usize, SMALL_LIB_MAX);
    // Báo trước cả loạt (kernel đọc trước từng khối lớn, ổ HDD đọc liền mạch), rồi mới khoá từng vùng:
    // mlock chờ tới khi mọi trang của vùng đã ở trong RAM.
    for span in &pick.spans {
        // SAFETY: madvise chỉ là gợi ý đọc trước cho vùng đang map; vùng vừa bị gỡ thì nó trả lỗi.
        unsafe { libc::madvise(span.start as *mut libc::c_void, span.len, libc::MADV_WILLNEED) };
    }
    let (mut locked, mut failed) = (0usize, 0usize);
    for span in &pick.spans {
        // SAFETY: mlock chỉ nạp và khoá trang của vùng đang map, không đổi nội dung bộ nhớ.
        if unsafe { libc::mlock(span.start as *const libc::c_void, span.len) } == 0 {
            locked += span.len;
        } else {
            failed += 1;
        }
    }
    let failed = if failed > 0 { format!(", {failed} vùng không khoá được") } else { String::new() };
    eprintln!(
        "Nạp sẵn {:.1} MB của {who} (chương trình và {} thư viện nhỏ) vào RAM trong {} ms{failed}.",
        locked as f64 / (1 << 20) as f64,
        pick.libraries,
        started.elapsed().as_millis()
    );
}

/// Luồng nạp sẵn chạy sau mọi việc khác: thôi SCHED_RR nếu thừa hưởng, nice 10, đọc ổ mức best-effort 7.
fn lower_priority() {
    const IOPRIO_WHO_PROCESS: libc::c_long = 1;
    const IOPRIO_BEST_EFFORT_LOWEST: libc::c_long = (2 << 13) | 7;
    let param = libc::sched_param { sched_priority: 0 };
    // SAFETY: ba lời gọi chỉ đổi lịch chạy và mức ưu tiên đọc ổ của luồng đang gọi (0 = luồng này).
    unsafe {
        libc::sched_setscheduler(0, libc::SCHED_OTHER, &param);
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0 as libc::c_long, IOPRIO_BEST_EFFORT_LOWEST);
    }
}

/// Khoá cả bộ nhớ của một chương trình chạy chờ (`tre-taskman`, `tre-lock --standby`), kể cả code chưa chạy
/// tới: không dùng MCL_ONFAULT, khác [`lock_memory`], và không đụng tới cờ dump. MCL_FUTURE (khoá cả bộ nhớ
/// cấp sau này) chỉ khi được phép ([`can_lock_all`]): không thì lần cấp thêm vượt RLIMIT_MEMLOCK sẽ thất bại.
pub fn lock_all(who: &str) {
    let flags = if can_lock_all() { libc::MCL_CURRENT | libc::MCL_FUTURE } else { libc::MCL_CURRENT };
    // SAFETY: mlockall chỉ đổi cách kernel giữ trang của tiến trình này.
    if unsafe { libc::mlockall(flags) } != 0 {
        eprintln!("{who}: mlockall không chạy được (thiếu capability), vẫn tiếp tục");
    }
}

/// Bộ nhớ đã xin thì giữ luôn, không trả kernel: mỗi khung hình dùng một ảnh vài MB, trả rồi xin lại
/// thì lúc máy hết RAM lần vẽ nào cũng phải chờ.
pub fn keep_heap() {
    // SAFETY: mallopt chỉ đổi cách glibc giữ bộ nhớ của tiến trình này.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_MMAP_MAX, 0);
        libc::mallopt(libc::M_TRIM_THRESHOLD, -1);
    }
}

/// Đọc stdin của một chương trình chạy chờ: `Some(true)` là được gọi (mỗi byte là một lần gọi), `Some(false)`
/// là người gọi (compositor) đã thoát.
pub fn read_wake(mut stdin: impl std::io::Read) -> Option<bool> {
    match stdin.read(&mut [0u8; 64]) {
        Ok(n) => Some(n > 0),
        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => None,
        Err(_) => Some(false),
    }
}

/// Một đoạn của file cần giữ trong RAM ([`hold`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileSpan {
    pub path: String,
    pub offset: u64,
    pub len: usize,
}

/// Cả file `path`; không có file hay file rỗng thì `None`.
pub fn whole_file(path: &str) -> Option<FileSpan> {
    let len = std::fs::metadata(path).ok().filter(|m| m.is_file())?.len() as usize;
    (len > 0).then(|| FileSpan { path: path.to_string(), offset: 0, len })
}

/// Phần code (vùng `r-x`) của chương trình `pid` và các thư viện nhỏ ([`SMALL_LIB_MAX`]) nó đang dùng.
/// Không đọc được /proc/PID/maps (tiến trình đã thoát, của người khác) thì rỗng.
pub fn code_of(pid: u32) -> Vec<FileSpan> {
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
    std::fs::read_to_string(format!("/proc/{pid}/maps")).map(|maps| code_spans(&maps, &exe.to_string_lossy())).unwrap_or_default()
}

fn code_spans(maps: &str, exe: &str) -> Vec<FileSpan> {
    let mut spans = Vec::new();
    for line in maps.lines() {
        let mut head = line.split_ascii_whitespace();
        let (Some(range), Some(perms), Some(offset)) = (head.next(), head.next(), head.next()) else { continue };
        let Some(map) = parse_map_line(line) else { continue };
        let len = map.end.saturating_sub(map.start);
        let wanted = map.path == exe || (is_library(map.path) && len <= SMALL_LIB_MAX);
        // File đã bị thay (gói vừa nâng cấp): đường dẫn có đuôi " (deleted)", mở ra là file khác.
        if !range.is_empty() && perms.as_bytes().get(2) == Some(&b'x') && wanted && !map.path.ends_with(" (deleted)")
            && let Ok(offset) = u64::from_str_radix(offset, 16)
        {
            spans.push(FileSpan { path: map.path.to_string(), offset, len });
        }
    }
    spans
}

/// Giữ các đoạn file `spans` trong RAM tới khi tiến trình này thoát: trang của một file là chung cho mọi
/// tiến trình, nên khoá ở đây là chương trình khác chạy file đó cũng không phải chờ đọc lại từ ổ. Đoạn đã
/// giữ thì thôi. Trả về số byte vừa giữ thêm. Chờ tới khi đọc xong: gọi trên luồng nền. Không khoá được cả
/// bộ nhớ ([`can_lock_all`]) thì không làm gì.
pub fn hold(spans: impl IntoIterator<Item = FileSpan>) -> usize {
    static HELD: std::sync::Mutex<Option<std::collections::HashSet<FileSpan>>> = std::sync::Mutex::new(None);
    if !can_lock_all() {
        return 0;
    }
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let held = held.get_or_insert_default();
    let mut bytes = 0;
    for span in spans {
        if !held.contains(&span) && map_locked(&span).is_ok() {
            bytes += span.len;
            held.insert(span);
        }
    }
    bytes
}

fn map_locked(span: &FileSpan) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(&span.path)?;
    // SAFETY: vùng map mới, chỉ đọc, không ai cầm con trỏ tới nó; cố ý không gỡ (giữ tới lúc thoát), trừ
    // khi không khoá được.
    unsafe {
        let at = libc::mmap(std::ptr::null_mut(), span.len, libc::PROT_READ, libc::MAP_SHARED, file.as_raw_fd(), span.offset as libc::off_t);
        if at == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        if libc::mlock(at, span.len) != 0 {
            let err = std::io::Error::last_os_error();
            libc::munmap(at, span.len);
            return Err(err);
        }
    }
    Ok(())
}

/// Một vùng nhớ cần nạp sẵn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    start: usize,
    len: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Pick {
    spans: Vec<Span>,
    /// Số thư viện (file) được chọn, không tính chính chương trình.
    libraries: usize,
}

/// Một dòng của /proc/self/maps: `start-end perms offset dev inode path`.
struct MapLine<'a> {
    start: usize,
    end: usize,
    /// Có quyền đọc, ghi hay chạy: khe `---p` giữa các đoạn của thư viện thì không.
    usable: bool,
    file: (&'a str, u64),
    path: &'a str,
}

fn parse_map_line(line: &str) -> Option<MapLine<'_>> {
    let mut rest = line;
    let mut fields = [""; 5];
    for field in &mut fields {
        rest = rest.trim_start();
        let end = rest.find(' ').unwrap_or(rest.len());
        *field = &rest[..end];
        rest = &rest[end..];
    }
    let (start, end) = fields[0].split_once('-')?;
    Some(MapLine {
        start: usize::from_str_radix(start, 16).ok()?,
        end: usize::from_str_radix(end, 16).ok()?,
        usable: fields[1].bytes().take(3).any(|c| c != b'-'),
        file: (fields[3], fields[4].parse().ok()?),
        path: rest.trim(),
    })
}

/// File thư viện dùng chung (`libfoo.so`, `libfoo.so.1.2`, `ld-linux-x86-64.so.2`), không phải memfd.
fn is_library(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("/memfd:") && path.rsplit('/').next().is_some_and(|name| name.contains(".so"))
}

/// Chọn vùng cần nạp sẵn từ nội dung /proc/self/maps: mọi vùng của file chứa địa chỉ `exe_addr`
/// (chính chương trình, kể cả khi gói vừa nâng cấp và file đã "(deleted)"), và mọi vùng của thư viện có
/// tổng vùng map không quá `lib_max`. File nhận theo thiết bị + inode, không theo tên.
fn select_spans(maps: &str, exe_addr: usize, lib_max: usize) -> Pick {
    use std::collections::{HashMap, HashSet};
    let lines: Vec<MapLine> = maps.lines().filter_map(parse_map_line).filter(|l| l.file.1 != 0).collect();
    let exe = lines.iter().find(|l| (l.start..l.end).contains(&exe_addr)).map(|l| l.file);
    let mut total: HashMap<(&str, u64), usize> = HashMap::new();
    for l in &lines {
        *total.entry(l.file).or_default() += l.end - l.start;
    }
    let wanted = |l: &MapLine| Some(l.file) == exe || (is_library(l.path) && total[&l.file] <= lib_max);
    let mut pick = Pick::default();
    let mut libraries = HashSet::new();
    for l in lines.iter().filter(|l| l.usable && wanted(l)) {
        pick.spans.push(Span { start: l.start, len: l.end - l.start });
        if Some(l.file) != exe {
            libraries.insert(l.file);
        }
    }
    pick.libraries = libraries.len();
    pick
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
    fn only_code_of_the_program_and_small_libraries_is_held() {
        let maps = "\
555500000000-555500001000 r--p 00000000 00:1f 10 /usr/bin/fcitx5
555500001000-555500009000 r-xp 00001000 00:1f 10 /usr/bin/fcitx5
7f0000000000-7f0000100000 r-xp 00020000 00:1f 11 /usr/lib/libime.so.1
7f0001000000-7f0009000000 r-xp 00000000 00:1f 12 /usr/lib/libLLVM.so.23.1
7f0010000000-7f0010001000 r-xp 00000000 00:1f 13 /usr/lib/libold.so.1 (deleted)
7f0011000000-7f0011001000 r-xp 00000000 00:00 0 [vdso]
7f0012000000-7f0012001000 rw-p 00003000 00:1f 11 /usr/lib/libime.so.1
";
        let span = |path: &str, offset, len| FileSpan { path: path.into(), offset, len };
        assert_eq!(code_spans(maps, "/usr/bin/fcitx5"), [
            span("/usr/bin/fcitx5", 0x1000, 0x8000),
            span("/usr/lib/libime.so.1", 0x20000, 0x100000),
        ]);
    }

    #[test]
    fn the_running_program_is_found_and_a_missing_file_is_not() {
        assert!(!code_of(std::process::id()).is_empty());
        assert_eq!(code_of(u32::MAX), []);
        assert_eq!(whole_file("/khong/co"), None);
        assert_eq!(whole_file("/proc/self/exe").map(|s| s.offset), Some(0));
        assert!(map_locked(&FileSpan { path: "/khong/co".into(), offset: 0, len: 4096 }).is_err());
    }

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

    /// Trích /proc/PID/maps của tre trên HP (26-12-2026, gói vừa nâng cấp nên binary đã "(deleted)").
    const MAPS: &str = "\
55d0a0000000-55d0a0300000 r--p 00000000 08:02 1311001                    /usr/bin/tre (deleted)
55d0a0300000-55d0a0d00000 r-xp 00300000 08:02 1311001                    /usr/bin/tre (deleted)
55d0a0d00000-55d0a0e00000 rw-p 00d00000 08:02 1311001                    /usr/bin/tre (deleted)
55d0a1000000-55d0a2000000 rw-p 00000000 00:00 0                          [heap]
7f1000000000-7f1003000000 r-xp 00000000 08:02 2200001                    /usr/lib/libgallium-26.3.2-arch3.3.so
7f1003000000-7f1003100000 r--p 03000000 08:02 2200001                    /usr/lib/libgallium-26.3.2-arch3.3.so
7f1100000000-7f1100028000 r--p 00000000 08:02 2200002                    /usr/lib/libc.so.6
7f1100028000-7f1100190000 r-xp 00028000 08:02 2200002                    /usr/lib/libc.so.6
7f1100190000-7f11001e0000 ---p 00190000 08:02 2200002                    /usr/lib/libc.so.6
7f11001e0000-7f11001e4000 rw-p 001e0000 08:02 2200002                    /usr/lib/libc.so.6
7f1200000000-7f1202000000 r--p 00000000 08:02 2200003                    /usr/lib/locale/locale-archive
7f1300000000-7f1300080000 rw-s 00000000 00:01 4096                       /memfd:wayland-shm (deleted)
7f1400000000-7f1400200000 rw-s 00000000 08:02 3300001                    /home/u/.cache/mesa_shader_cache/index
7f1500000000-7f1500010000 rw-s 00000000 00:06 512                        /dev/dri/renderD128
7f1600000000-7f1600002000 r--p 00000000 08:02 2200004                    /usr/lib/x86_64-linux-gnu/libxkbcommon.so.0.13.3
7fff00000000-7fff00021000 rw-p 00000000 00:00 0                          [stack]
";

    #[test]
    fn preload_takes_the_program_and_small_libraries_only() {
        let exe = 0x55d0a0400000;
        let pick = select_spans(MAPS, exe, 4 << 20);
        let starts: Vec<usize> = pick.spans.iter().map(|s| s.start).collect();
        assert_eq!(
            starts,
            [
                0x55d0a0000000, // tre r--p
                0x55d0a0300000, // tre r-xp
                0x55d0a0d00000, // tre rw-p
                0x7f1100000000, // libc r--p
                0x7f1100028000, // libc r-xp
                0x7f11001e0000, // libc rw-p (khe ---p bị bỏ)
                0x7f1600000000, // libxkbcommon theo đường dẫn Debian
            ],
            "không lấy libgallium (49 MB), heap, locale-archive, memfd, shader cache, /dev"
        );
        assert_eq!(pick.spans[1].len, 0xa00000);
        assert_eq!(pick.libraries, 2);
    }

    #[test]
    fn preload_threshold_counts_the_whole_library() {
        // libgallium: hai vùng 48 + 1 MB; ngưỡng 48 MB thì vùng nào cũng không lọt, 49 MB thì cả hai.
        let pick = |max| select_spans(MAPS, 0x55d0a0400000, max).spans.iter().filter(|s| s.start >> 32 == 0x7f10).count();
        assert_eq!(pick(48 << 20), 0);
        assert_eq!(pick(49 << 20), 2);
    }

    #[test]
    fn preload_without_known_program_still_takes_libraries() {
        let pick = select_spans(MAPS, 1, 4 << 20);
        assert!(pick.spans.iter().all(|s| s.start >> 32 == 0x7f11 || s.start >> 32 == 0x7f16));
        assert_eq!(pick.libraries, 2);
        assert!(select_spans("", 1, 4 << 20).spans.is_empty());
        assert!(select_spans("rác\n55d0-zz r-xp 0 0 0 /x.so\n", 1, 4 << 20).spans.is_empty());
    }

    #[test]
    fn preload_locks_this_test_binary() {
        // Chạy thật trên chính tiến trình test: chọn được vùng của binary test và libc.
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let pick = select_spans(&maps, run_preload as *const () as usize, SMALL_LIB_MAX);
        let addr = run_preload as *const () as usize;
        assert!(pick.spans.iter().any(|s| (s.start..s.start + s.len).contains(&addr)), "{maps}");
        assert!(pick.libraries >= 1, "{maps}");
    }
}
