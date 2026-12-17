//! Vì sao một lần vẽ kéo dài: luồng canh (`backend::udev::watchdog`) đọc vài ms một lần luồng chính
//! đang làm gì (trạng thái và `wchan`, hàm kernel nó đang ngủ trong đó) cùng áp lực RAM của máy
//! (PSI), phần này gom các mẫu thành một lý do đọc được cho dòng "Giật hình" và `tre --stats`.
//!
//! Dựng cảnh bị kẹt trong kernel thì cả màn hình đứng, con trỏ cũng đứng: ví dụ chờ khoá buffer GPU
//! mà app khác đang giữ (`i915_gem_ww_ctx_backoff`, khi app đó phải nạp lại buffer từ swap), hay chờ
//! đọc lại bộ nhớ của chính compositor từ swap. Không cần `trace-cmd` hay quyền root để biết loại nào.
//!
//! Mỗi mẫu còn ghi luồng chính vào kernel bằng đường nào (`/proc/…/syscall`): lỗi trang, kèm thư viện
//! chứa lệnh gây lỗi, hay ioctl nào (driver GPU cấp trang cho buffer, gửi lệnh vẽ). Lần tự dọn bộ nhớ
//! (`Wait::Reclaim`) nhờ vậy chỉ ra được ai xin trang: code hay heap của compositor, Mesa, hay driver.

use std::fmt::Write as _;

/// Luồng chính đang chờ gì.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wait {
    /// Đang chạy hay sẵn sàng chạy, bộ đếm không tách được phần nào (lần kẹt quá ngắn so với bộ đếm
    /// thời gian 10 ms của kernel).
    Running,
    /// Chạy code của chính compositor.
    Code,
    /// Sẵn sàng chạy mà chờ tới lượt CPU (máy đang bận).
    Queue,
    /// Chạy trong kernel mà không nạp trang nào: dọn hay gom bộ nhớ, driver GPU nạp lại buffer từ zram.
    Kernel,
    /// Khoá buffer GPU mà tiến trình khác đang giữ (ww-mutex, dma-resv của driver).
    GpuLock,
    /// Chờ GPU vẽ xong (fence).
    Gpu,
    /// Xin trang mới lúc RAM cạn nên kernel bắt chính luồng này dọn bộ nhớ (direct reclaim: đẩy trang
    /// của app khác ra swap, chờ ghi) hay gom bộ nhớ (compaction). Không phải đọc lại bộ nhớ của mình.
    Reclaim,
    /// Đọc lại bộ nhớ từ swap hay file từ ổ đĩa (cả khi đang chạy: zram giải nén ngay trong luồng chính).
    Memory,
    /// Chờ màn hình nhận khung (commit DRM, vblank).
    Display,
    /// Chỗ khác trong kernel: xem `wchan`.
    Other,
}

impl Wait {
    fn describe(self) -> &'static str {
        match self {
            Wait::Running => "đang chạy trên CPU (hoặc chờ tới lượt CPU)",
            Wait::Code => "chạy code của compositor",
            Wait::Queue => "chờ tới lượt CPU (máy đang bận)",
            Wait::Kernel => "chạy trong kernel (dọn hay gom bộ nhớ, nạp lại buffer GPU từ swap)",
            Wait::GpuLock => "chờ khoá buffer GPU mà app khác đang giữ",
            Wait::Gpu => "chờ GPU vẽ xong",
            Wait::Reclaim => "tự dọn bộ nhớ khi xin trang mới lúc RAM cạn",
            Wait::Memory => "chờ đọc bộ nhớ từ swap hay ổ đĩa",
            Wait::Display => "chờ màn hình nhận khung",
            Wait::Other => "chờ trong kernel",
        }
    }
}

/// Phân loại một mẫu: trạng thái tiến trình (`R`, `S`, `D`… trong `/proc/…/stat`) và `wchan`. Mẫu
/// đang chạy được tách tiếp theo bộ đếm (`split`) khi đã gom cả lần kẹt.
pub fn classify(state: char, wchan: &str) -> Wait {
    if state == 'R' {
        return Wait::Running;
    }
    let has = |keys: &[&str]| keys.iter().any(|k| wchan.contains(k));
    if has(&["ww_", "dma_resv"]) {
        Wait::GpuLock
    } else if has(&["fence", "i915_request_wait", "syncobj", "gem_wait", "object_wait"]) {
        Wait::Gpu
    } else if has(&["drm_atomic", "commit_wait", "flip_done", "vblank"]) {
        Wait::Display
    } else if has(&["try_to_free", "reclaim", "shrink_", "compact"]) {
        // Trước "page": `try_to_free_pages` là dọn bộ nhớ, không phải nạp trang (đợt 5, 15-12-2026).
        Wait::Reclaim
    } else if has(&["swap", "folio", "page", "bit_wait_io", "io_schedule", "extent", "filemap", "shmem"]) {
        Wait::Memory
    } else {
        Wait::Other
    }
}

/// Số của ioctl trong bảng lời gọi hệ thống: x86_64 dùng bảng riêng, aarch64 và các kiến trúc mới dùng
/// bảng chung.
const SYS_IOCTL: i64 = if cfg!(target_arch = "x86_64") { 16 } else { 29 };

/// Luồng chính vào kernel bằng đường nào lúc lấy mẫu (`/proc/self/task/<tid>/syscall`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Call {
    /// Đang chạy, hay không đọc được.
    #[default]
    Unknown,
    /// Lỗi trang: chạm tới bộ nhớ chưa có trang (cấp trang mới, hay nạp lại từ swap hoặc file).
    Fault,
    /// ioctl với mã yêu cầu này (driver GPU: tạo buffer, gửi lệnh vẽ, commit màn hình).
    Ioctl(u32),
    /// Lời gọi hệ thống khác (số theo bảng của kiến trúc đang chạy).
    Syscall(u32),
}

impl Call {
    /// Từ nội dung `/proc/…/syscall`: "running", "-1 SP PC" khi không ở trong lời gọi hệ thống (luồng
    /// ngủ thì đó là lỗi trang), hay "NR A1 … A6 SP PC". Trả kèm PC (lệnh người dùng, 0 nếu không có).
    pub fn parse(text: &str) -> (Self, u64) {
        let f: Vec<&str> = text.split_whitespace().collect();
        let hex = |v: &str| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok();
        let Some(nr) = f.first().and_then(|v| v.parse::<i64>().ok()) else { return (Call::Unknown, 0) };
        let pc = f.last().and_then(|v| hex(v)).unwrap_or(0);
        let call = if nr < 0 {
            Call::Fault
        } else if nr == SYS_IOCTL {
            f.get(2).and_then(|v| hex(v)).map_or(Call::Syscall(nr as u32), |r| Call::Ioctl(r as u32))
        } else {
            Call::Syscall(nr as u32)
        };
        (call, pc)
    }

    /// Ví dụ "page fault ở libgallium-25.3.2.so", "ioctl DRM 0x69" (i915: 0x40 + `DRM_I915_*` trong
    /// `i915_drm.h`, 0x69 là `GEM_EXECBUFFER2`), "syscall 7".
    fn describe(self, lib: &str) -> Option<String> {
        Some(match self {
            Call::Unknown => return None,
            Call::Fault if lib.is_empty() => "page fault".to_string(),
            Call::Fault => format!("page fault ở {lib}"),
            Call::Ioctl(r) if (r >> 8) & 0xff == u32::from(b'd') => format!("ioctl DRM {:#04x}", r & 0xff),
            Call::Ioctl(r) => format!("ioctl {r:#x}"),
            Call::Syscall(n) => format!("syscall {n}"),
        })
    }
}

/// Bộ đếm của luồng chính lúc lấy mẫu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    /// Lỗi trang không phải nạp gì (trang mới cấp, trang đã nằm trong RAM).
    pub minor_faults: u64,
    /// Lỗi trang phải nạp trang (từ swap hay file).
    pub major_faults: u64,
    /// Thời gian chạy code của chính tiến trình và chạy trong kernel (tick, thường 10 ms).
    pub user: u64,
    pub kernel: u64,
    /// Thời gian trên CPU và thời gian sẵn sàng mà chờ tới lượt (ns, `schedstat`; 0 nếu kernel không có).
    pub run_ns: u64,
    pub queue_ns: u64,
}

/// Một mẫu của luồng chính.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub state: char,
    pub wchan: String,
    pub times: Times,
    pub call: Call,
    /// Lệnh người dùng đang chạy khi vào kernel (0 nếu không biết).
    pub pc: u64,
    /// Thư viện chứa `pc` khi `call` là lỗi trang (luồng canh tra trong `/proc/self/maps`), không thì rỗng.
    pub lib: String,
}

impl Sample {
    /// Từ nội dung `/proc/self/task/<tid>/stat`, `wchan`, `schedstat` và `syscall` (rỗng nếu không đọc
    /// được).
    pub fn parse(stat: &str, wchan: &str, schedstat: &str, syscall: &str) -> Option<Self> {
        // Tên luồng nằm trong ngoặc và có thể chứa dấu cách hay ")": các trường nằm sau ") " cuối cùng,
        // bắt đầu từ trạng thái (trường 3 của proc(5)); minflt là trường 10, majflt 12, utime 14, stime 15.
        let f: Vec<&str> = stat.rsplit_once(") ")?.1.split_whitespace().collect();
        let n = |i: usize| f.get(i).and_then(|v| v.parse().ok());
        let mut q = schedstat.split_whitespace().map(|v| v.parse().unwrap_or(0));
        let times = Times { minor_faults: n(7)?, major_faults: n(9)?, user: n(11)?, kernel: n(12)?, run_ns: q.next().unwrap_or(0), queue_ns: q.next().unwrap_or(0) };
        let (call, pc) = Call::parse(syscall);
        Some(Self { state: f.first()?.chars().next()?, wchan: wchan.trim().to_string(), times, call, pc, lib: String::new() })
    }

    #[cfg(test)]
    pub fn sleeping(wchan: &str) -> Self {
        Self { state: 'S', wchan: wchan.to_string(), times: Times::default(), call: Call::Unknown, pc: 0, lib: String::new() }
    }
}

/// Lần kẹt phần lớn là "đang chạy": bộ đếm từ mẫu đầu tới mẫu cuối cho biết thời gian đi đâu.
fn split(a: Times, b: Times) -> Wait {
    let d = |x: u64, y: u64| y.saturating_sub(x);
    let (user, kernel) = (d(a.user, b.user), d(a.kernel, b.kernel));
    if d(a.queue_ns, b.queue_ns) > d(a.run_ns, b.run_ns) {
        Wait::Queue
    } else if kernel > user {
        // zram giải nén ngay trong luồng phải nạp trang nên luồng vẫn "đang chạy" (không có wchan).
        if d(a.major_faults, b.major_faults) > 0 { Wait::Memory } else { Wait::Kernel }
    } else if user > 0 {
        Wait::Code
    } else {
        Wait::Running
    }
}

/// Độ dài tối đa của `wchan` giữ lại (tên hàm kernel; dài hơn thì cắt).
const NAME: usize = 40;
/// Độ dài tối đa của tên thư viện giữ lại.
const LIB: usize = 32;

/// Chép `text` vào mảng cố định, cắt ở ranh giới ký tự.
fn fixed<const N: usize>(text: &str) -> ([u8; N], u8) {
    let mut out = [0u8; N];
    let mut len = text.len().min(N);
    while !text.is_char_boundary(len) {
        len -= 1;
    }
    out[..len].copy_from_slice(&text.as_bytes()[..len]);
    (out, len as u8)
}

/// Số lỗi trang của luồng chính từ mẫu đầu (mốc `STALL_AFTER` của luồng canh) tới lúc lần vẽ xong.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faults {
    pub minor: u32,
    /// Phải nạp trang từ swap (kể cả zram) hay từ ổ.
    pub major: u32,
}

/// Lý do một lần vẽ kéo dài, gom từ các mẫu của luồng canh. Kiểu `Copy` để nằm trong bộ đệm vòng của
/// `domain::stats` mà không cấp phát.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stall {
    pub wait: Wait,
    wchan: [u8; NAME],
    wchan_len: u8,
    /// Số mẫu rơi vào chỗ chờ trên, trên tổng số mẫu.
    pub hits: u16,
    pub samples: u16,
    /// Áp lực RAM (PSI "some" avg10, %: phần thời gian có tiến trình phải chờ bộ nhớ).
    pub memory_pressure: Option<f32>,
    /// Đường vào kernel gặp nhiều nhất trong các mẫu của chỗ chờ trên.
    pub call: Call,
    lib: [u8; LIB],
    lib_len: u8,
    /// Lỗi trang trong lúc kẹt; `None` khi không có bộ đếm lúc lần vẽ xong.
    pub faults: Option<Faults>,
}

impl Stall {
    /// `from_render` không có số lỗi trang lúc xong (cho test).
    #[cfg(test)]
    pub fn from_samples(samples: &[Sample], memory_pressure: Option<f32>) -> Option<Self> {
        Self::from_render(samples, memory_pressure, None)
    }

    /// Chỗ chờ gặp nhiều nhất trong các mẫu (không có mẫu thì `None`). `end` là số lỗi trang (nhẹ,
    /// nặng) của luồng chính lúc lần vẽ xong, để đếm lỗi trang từ mẫu đầu tới lúc đó. Bộ đếm tăng khi lỗi trang xong, nên lần lỗi trang đã bắt đầu trước
    /// mẫu đầu (vd. một lần tự dọn bộ nhớ dài) vẫn được đếm.
    pub fn from_render(samples: &[Sample], memory_pressure: Option<f32>, end: Option<(u64, u64)>) -> Option<Self> {
        // Đang chạy thì wchan là "0": gộp mọi mẫu chạy làm một.
        fn key(Sample { state, wchan, .. }: &Sample) -> (Wait, &str) {
            let wait = classify(*state, wchan);
            (wait, if wait == Wait::Running { "" } else { wchan.as_str() })
        }
        let top = most_common(samples.iter().map(key))?;
        // Đường vào kernel của chính các mẫu đó.
        let (call, lib) = most_common(samples.iter().filter(|s| key(s) == top.0).map(|s| (s.call, s.lib.as_str())))?.0;
        let ((mut wait, wchan), hits) = top;
        if wait == Wait::Running {
            wait = split(samples[0].times, samples[samples.len() - 1].times);
        }
        let (wchan, wchan_len) = fixed::<NAME>(wchan);
        let (lib, lib_len) = fixed::<LIB>(lib);
        let first = samples[0].times;
        let count = |now: u64, then: u64| now.saturating_sub(then).min(u32::MAX as u64) as u32;
        let faults = end.map(|(minor, major)| Faults { minor: count(minor, first.minor_faults), major: count(major, first.major_faults) });
        Some(Self { wait, wchan, wchan_len, hits, samples: samples.len().min(u16::MAX as usize) as u16, memory_pressure, call, lib, lib_len, faults })
    }

    /// Hàm kernel luồng chính ngủ trong đó (rỗng khi đang chạy).
    pub fn wchan(&self) -> &str {
        std::str::from_utf8(&self.wchan[..self.wchan_len as usize]).unwrap_or("")
    }

    /// Thư viện chứa lệnh gây lỗi trang (rỗng nếu không phải lỗi trang hay không tra được).
    pub fn lib(&self) -> &str {
        std::str::from_utf8(&self.lib[..self.lib_len as usize]).unwrap_or("")
    }

    /// Ví dụ "chờ khoá buffer GPU mà app khác đang giữ (i915_gem_ww_ctx_backoff, 9/10 mẫu, trong ioctl
    /// DRM 0x69), 12 page fault (2 nạp từ swap hay ổ), áp lực RAM 35%".
    pub fn describe(&self) -> String {
        let mut s = self.wait.describe().to_string();
        let wchan = self.wchan();
        if wchan.is_empty() || wchan == "0" {
            let _ = write!(s, " ({}/{} mẫu", self.hits, self.samples);
        } else {
            let _ = write!(s, " ({wchan}, {}/{} mẫu", self.hits, self.samples);
        }
        if let Some(call) = self.call.describe(self.lib()) {
            let _ = write!(s, ", trong {call}");
        }
        s.push(')');
        match self.faults {
            Some(Faults { minor: 0, major: 0 }) => s.push_str(", không page fault nào"),
            Some(Faults { minor, major: 0 }) => {
                let _ = write!(s, ", {minor} page fault");
            }
            Some(Faults { minor, major }) => {
                let _ = write!(s, ", {} page fault ({major} nạp từ swap hay ổ)", minor as u64 + major as u64);
            }
            None => {}
        }
        if let Some(p) = self.memory_pressure {
            let _ = write!(s, ", áp lực RAM {p:.0}%");
        }
        s
    }
}

/// Giá trị gặp nhiều nhất và số lần gặp; bằng nhau thì lấy giá trị gặp trước (lúc bắt đầu kẹt).
fn most_common<T: PartialEq>(items: impl Iterator<Item = T>) -> Option<(T, u16)> {
    let mut counts: Vec<(T, u16)> = Vec::new();
    for item in items {
        match counts.iter_mut().find(|(k, _)| *k == item) {
            Some((_, n)) => *n += 1,
            None => counts.push((item, 1)),
        }
    }
    counts.into_iter().rev().max_by_key(|(_, n)| *n)
}

/// Đọc "some avg10" trong `/proc/pressure/memory`:
/// `some avg10=12.34 avg60=… total=…` (dòng `full` bỏ qua).
pub fn memory_pressure(psi: &str) -> Option<f32> {
    let line = psi.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace().find_map(|f| f.strip_prefix("avg10="))?.parse().ok()
}

/// Áp lực RAM (`memory_pressure`, %) từ mức này thì coi là thiếu RAM. Ép tải trên desktop
/// (tools/stress-desktop-2026-12-15.md): các lần đứng hình vì nạp lại buffer GPU từ swap đi cùng áp
/// lực 17–38%; máy rảnh 0–7%, kể cả lúc zram còn giữ 22 GB sau đợt ép.
pub const LOW_MEMORY_ON: f32 = 10.0;
/// Đang thiếu RAM thì áp lực xuống dưới mức này mới thôi, không bật tắt liên tục quanh một mức.
pub const LOW_MEMORY_OFF: f32 = 5.0;

/// Còn thiếu RAM không, theo áp lực `avg10` vừa đọc và lần trước `was`.
pub fn memory_low(was: bool, avg10: f32) -> bool {
    avg10 >= if was { LOW_MEMORY_OFF } else { LOW_MEMORY_ON }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_memory_turns_on_and_off_at_different_levels() {
        assert!(!memory_low(false, 9.9));
        assert!(memory_low(false, 10.0));
        // Đang thiếu: 6% vẫn còn thiếu, dưới 5% mới thôi.
        assert!(memory_low(true, 6.0));
        assert!(!memory_low(true, 4.9));
    }

    fn s(state: char, wchan: &str) -> Sample {
        Sample { state, wchan: wchan.to_string(), ..Sample::sleeping("") }
    }

    fn running(times: Times) -> Sample {
        Sample { state: 'R', wchan: "0".to_string(), times, ..Sample::sleeping("") }
    }

    fn calling(wchan: &str, call: Call, lib: &str) -> Sample {
        Sample { state: 'D', call, lib: lib.to_string(), ..Sample::sleeping(wchan) }
    }

    #[test]
    fn kernel_wait_sites_are_classified() {
        // Các chỗ đã gặp trên máy thật (trace 14-12-2026).
        assert_eq!(classify('S', "i915_gem_ww_ctx_backoff"), Wait::GpuLock);
        assert_eq!(classify('D', "dma_resv_lock_slow"), Wait::GpuLock);
        assert_eq!(classify('S', "dma_fence_default_wait"), Wait::Gpu);
        assert_eq!(classify('S', "i915_request_wait"), Wait::Gpu);
        assert_eq!(classify('D', "folio_wait_bit_common"), Wait::Memory);
        assert_eq!(classify('D', "bit_wait_io"), Wait::Memory);
        assert_eq!(classify('D', "read_extent_buffer_pages"), Wait::Memory);
        assert_eq!(classify('D', "try_to_free_pages"), Wait::Reclaim);
        assert_eq!(classify('D', "reclaim_throttle"), Wait::Reclaim);
        assert_eq!(classify('D', "drm_atomic_helper_wait_for_flip_done"), Wait::Display);
        assert_eq!(classify('R', "0"), Wait::Running);
        assert_eq!(classify('S', "futex_wait_queue"), Wait::Other);
    }

    #[test]
    fn the_most_common_wait_wins() {
        let samples = [s('R', "0"), s('S', "i915_gem_ww_ctx_backoff"), s('S', "i915_gem_ww_ctx_backoff"), s('R', "0"), s('S', "i915_gem_ww_ctx_backoff")];
        let st = Stall::from_samples(&samples, Some(35.4)).unwrap();
        assert_eq!(st.wait, Wait::GpuLock);
        assert_eq!((st.hits, st.samples), (3, 5));
        assert_eq!(st.wchan(), "i915_gem_ww_ctx_backoff");
        assert_eq!(st.describe(), "chờ khoá buffer GPU mà app khác đang giữ (i915_gem_ww_ctx_backoff, 3/5 mẫu), áp lực RAM 35%");
    }

    #[test]
    fn running_samples_merge_and_ties_keep_the_first() {
        let st = Stall::from_samples(&[s('R', "0"), s('R', "0"), s('D', "bit_wait_io"), s('D', "bit_wait_io")], None).unwrap();
        assert_eq!(st.wait, Wait::Running);
        assert_eq!(st.describe(), "đang chạy trên CPU (hoặc chờ tới lượt CPU) (2/4 mẫu)");
        assert!(Stall::from_samples(&[], None).is_none());
    }

    #[test]
    fn running_time_is_split_by_the_counters() {
        let t0 = Times { minor_faults: 0, major_faults: 10, user: 100, kernel: 50, run_ns: 1_000_000, queue_ns: 1_000_000 };
        let wait = |b: Times| Stall::from_samples(&[running(t0), running(b)], None).unwrap().wait;
        // zram giải nén trong luồng: chạy trong kernel và có nạp trang.
        assert_eq!(wait(Times { major_faults: 13, kernel: 55, user: 101, run_ns: 51_000_000, ..t0 }), Wait::Memory);
        assert_eq!(wait(Times { kernel: 55, user: 101, run_ns: 51_000_000, ..t0 }), Wait::Kernel);
        assert_eq!(wait(Times { user: 105, run_ns: 51_000_000, ..t0 }), Wait::Code);
        // Chờ tới lượt lâu hơn thời gian được chạy.
        assert_eq!(wait(Times { user: 102, run_ns: 11_000_000, queue_ns: 41_000_000, ..t0 }), Wait::Queue);
        // Bộ đếm chưa nhích (kẹt ngắn, hay chỉ một mẫu).
        assert_eq!(wait(t0), Wait::Running);
        assert_eq!(Stall::from_samples(&[running(t0)], None).unwrap().wait, Wait::Running);
    }

    #[test]
    fn stat_fields_are_read_after_the_thread_name() {
        let stat = "1931 (tre:a) b) R 1 1931 1931 0 -1 4194560 123456 0 42 0 5000 1200 0 0 20 0 12 0\n";
        let s = Sample::parse(stat, "0\n", "5321000000 1200000 900\n", "running\n").unwrap();
        assert_eq!((s.state, s.wchan.as_str()), ('R', "0"));
        assert_eq!(s.times, Times { minor_faults: 123456, major_faults: 42, user: 5000, kernel: 1200, run_ns: 5_321_000_000, queue_ns: 1_200_000 });
        // Kernel không có schedstat: vẫn đọc được phần còn lại.
        assert_eq!(Sample::parse(stat, "", "", "").unwrap().times.run_ns, 0);
        assert!(Sample::parse("1931 (tre) R 1", "", "", "").is_none());
    }

    #[test]
    fn the_way_into_the_kernel_is_read() {
        assert_eq!(Call::parse("running\n"), (Call::Unknown, 0));
        assert_eq!(Call::parse(""), (Call::Unknown, 0));
        // Không ở trong lời gọi hệ thống: lỗi trang, kèm SP và PC.
        assert_eq!(Call::parse("-1 0x7ffe0fd6acd0 0x7f12a4c0b3e1\n"), (Call::Fault, 0x7f12_a4c0_b3e1));
        let ioctl = format!("{SYS_IOCTL} 0xe 0xc0406469 0x7ffe0fd6ad40 0x0 0x0 0x0 0x7ffe0fd6ad10 0x7f12a4d1f2bd\n");
        assert_eq!(Call::parse(&ioctl), (Call::Ioctl(0xc040_6469), 0x7f12_a4d1_f2bd));
        assert_eq!(Call::parse("230 0x0 0x0 0x7ffe 0x0 0x0 0x0 0x7ffe0fd6acd0 0x55f97d8ec289\n").0, Call::Syscall(230));
    }

    #[test]
    fn the_way_into_the_kernel_of_the_top_wait_is_described() {
        let execbuf = Call::Ioctl(0xc040_6469);
        let samples = [
            calling("i915_request_wait", Call::Ioctl(0xc010_646c), ""),
            calling("try_to_free_pages", execbuf, ""),
            calling("try_to_free_pages", Call::Fault, "libgallium-25.3.2.so"),
            calling("try_to_free_pages", execbuf, ""),
        ];
        let st = Stall::from_samples(&samples, Some(40.0)).unwrap();
        assert_eq!((st.wait, st.call, st.lib()), (Wait::Reclaim, execbuf, ""));
        assert_eq!(st.describe(), "tự dọn bộ nhớ khi xin trang mới lúc RAM cạn (try_to_free_pages, 3/4 mẫu, trong ioctl DRM 0x69), áp lực RAM 40%");
        let fault = Stall::from_samples(&[calling("try_to_free_pages", Call::Fault, "libgallium-25.3.2.so")], None).unwrap();
        assert_eq!(fault.describe(), "tự dọn bộ nhớ khi xin trang mới lúc RAM cạn (try_to_free_pages, 1/1 mẫu, trong page fault ở libgallium-25.3.2.so)");
        assert_eq!(Call::Ioctl(0x5401).describe(""), Some("ioctl 0x5401".to_string()));
        assert_eq!(Call::Syscall(7).describe(""), Some("syscall 7".to_string()));
    }

    #[test]
    fn page_faults_are_counted_from_the_first_sample_to_the_end() {
        let at = |minor_faults, major_faults| running(Times { minor_faults, major_faults, ..Times::default() });
        let samples = [at(1000, 7), at(1030, 7), at(1100, 8)];
        // Bộ đếm lúc xong lớn hơn mẫu cuối: lỗi trang xong sau mẫu cuối vẫn được đếm.
        let st = Stall::from_render(&samples, Some(12.0), Some((1250, 9))).unwrap();
        assert_eq!(st.faults, Some(Faults { minor: 250, major: 2 }));
        assert_eq!(st.describe(), "đang chạy trên CPU (hoặc chờ tới lượt CPU) (3/3 mẫu), 252 page fault (2 nạp từ swap hay ổ), áp lực RAM 12%");
        let only_minor = Stall::from_render(&samples, None, Some((1040, 7))).unwrap();
        assert!(only_minor.describe().ends_with("(3/3 mẫu), 40 page fault"), "{}", only_minor.describe());
        let none = Stall::from_render(&samples, None, Some((1000, 7))).unwrap();
        assert!(none.describe().ends_with(", không page fault nào"), "{}", none.describe());
        // Không có bộ đếm lúc xong: không ghi gì về page fault.
        assert_eq!(Stall::from_samples(&samples, None).unwrap().faults, None);
    }

    #[test]
    fn long_wchan_is_cut_on_a_char_boundary() {
        let long = "a".repeat(39) + "ế";
        let st = Stall::from_samples(&[s('S', &long)], None).unwrap();
        assert_eq!(st.wchan(), "a".repeat(39));
    }

    #[test]
    fn psi_some_avg10_is_read() {
        let psi = "some avg10=12.34 avg60=5.00 avg300=1.00 total=123\nfull avg10=3.00 avg60=1.00 avg300=0.50 total=45\n";
        assert_eq!(memory_pressure(psi), Some(12.34));
        assert_eq!(memory_pressure("full avg10=3.00\n"), None);
        assert_eq!(memory_pressure(""), None);
    }
}
