//! Luồng canh lần vẽ: lần vẽ nào kéo dài quá `STALL_AFTER` thì cứ `EVERY` đọc một lần luồng chính
//! đang làm gì (`/proc/self/task/<tid>/stat`, `wchan`, `schedstat`, `syscall`) và áp lực RAM
//! (`/proc/pressure/memory`), để dòng "Giật hình" ghi được lý do (`domain::stall`). Mẫu nằm trong lỗi
//! trang thì tra thư viện chứa lệnh gây lỗi trong bảng đọc từ `/proc/self/maps`, cũng trên luồng này;
//! bảng chỉ đọc lại lúc không có lần vẽ nào chạy (xem `Code`). Lần vẽ đã bị lấy mẫu thì lúc xong luồng
//! chính đọc số lỗi trang của nó (`getrusage`), để đếm lỗi trang từ mẫu đầu tới lúc xong: lần "chạy
//! trong kernel" không đọc được `syscall` nhưng vẫn biết có phải đang xử lý lỗi trang không.
//!
//! Trong một giây sau lần vẽ gần nhất, luồng này thức mỗi `TICK` để xem lần vẽ đang chạy đã quá hạn
//! chưa (bất kể tần số màn hình); rảnh hơn thế thì ngủ hẳn, lần vẽ sau đánh thức. Mỗi lần vẽ luồng
//! chính chỉ ghi vài biến nguyên tử, không gọi hệ thống; chỉ lần vẽ đã bị lấy mẫu mới phải khoá để lấy
//! mẫu ra. Đo trên desktop: thêm ~0,5 µs mỗi lần vẽ, luồng canh thức 100 lần/giây khi đang vẽ, 0 khi rảnh
//! (lần vẽ đầu sau khi rảnh tốn thêm ~3,5 µs để đánh thức nó).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use crate::domain::stall::{self, Call, Sample, Stall};

/// Lần vẽ dài hơn chừng này thì bắt đầu lấy mẫu (hơn một chu kỳ 100 Hz).
const STALL_AFTER: Duration = Duration::from_millis(10);
/// Khi đang vẽ, xem lần vẽ đang chạy mỗi chừng này; thấy lần vẽ chưa quá hạn thì ngủ tới đúng hạn
/// của nó, nên mẫu đầu luôn ở `STALL_AFTER` (không được dài hơn `STALL_AFTER`).
const TICK: Duration = Duration::from_millis(10);
/// Không vẽ gì chừng này thì ngủ hẳn.
const IDLE_AFTER: Duration = Duration::from_secs(1);
/// Khoảng cách giữa hai mẫu.
const EVERY: Duration = Duration::from_millis(4);
/// Giữ tối đa chừng này mẫu cho một lần vẽ (~1 giây).
const MAX_SAMPLES: usize = 256;

struct Shared {
    epoch: Instant,
    /// Lần vẽ đang chạy: lúc bắt đầu (ns từ `epoch`, cộng 1, tăng dần nên cũng là số hiệu của lần vẽ);
    /// 0 là không vẽ.
    current: AtomicU64,
    /// Lần vẽ bắt đầu gần nhất (cùng số hiệu), kể cả khi đã xong.
    last: AtomicU64,
    /// Lần vẽ gần nhất đã có mẫu (cùng số hiệu như `current`).
    sampled: AtomicU64,
    /// Luồng canh đang ngủ không hẹn giờ: lần vẽ mới phải đánh thức nó.
    idle: AtomicBool,
    samples: Mutex<Samples>,
    /// Luồng chính (luồng vẽ).
    tid: libc::pid_t,
}

#[derive(Default)]
struct Samples {
    of: u64,
    list: Vec<Sample>,
    memory_pressure: Option<f32>,
}

pub struct Watchdog {
    shared: Arc<Shared>,
    thread: Thread,
}

/// Một lần vẽ đang được canh. Bỏ đi (kể cả khi lần vẽ thoát sớm) là báo lần vẽ đã xong.
pub struct Watch {
    shared: Arc<Shared>,
    id: u64,
}

impl Watchdog {
    /// Gọi trên luồng sẽ vẽ (luồng chính). `None` nếu không tạo được luồng.
    pub fn spawn() -> Option<Self> {
        // SAFETY: gettid không có điều kiện gì.
        let tid = unsafe { libc::gettid() };
        let shared = Arc::new(Shared {
            epoch: Instant::now(),
            current: AtomicU64::new(0),
            last: AtomicU64::new(0),
            sampled: AtomicU64::new(0),
            idle: AtomicBool::new(false),
            samples: Mutex::new(Samples::default()),
            tid,
        });
        let s = shared.clone();
        let handle = thread::Builder::new().name("tre:watch".into()).spawn(move || run(&s)).ok()?;
        Some(Self { shared, thread: handle.thread().clone() })
    }

    /// Bắt đầu một lần vẽ.
    pub fn begin(&self) -> Watch {
        let s = &self.shared;
        let now = s.epoch.elapsed().as_nanos() as u64 + 1;
        // Hai lần vẽ trong cùng một ns vẫn phải khác số hiệu.
        let id = now.max(s.last.load(Ordering::Relaxed) + 1);
        s.last.store(id, Ordering::Relaxed);
        // SeqCst ở đây và ở chỗ luồng canh báo đi ngủ (`run`): mỗi bên ghi một biến rồi đọc biến kia, với
        // Release/Acquire cả hai có thể cùng đọc giá trị cũ (x86 cũng vậy) và luồng canh ngủ quên.
        s.current.store(id, Ordering::SeqCst);
        if s.idle.load(Ordering::SeqCst) && s.idle.swap(false, Ordering::SeqCst) {
            self.thread.unpark();
        }
        Watch { shared: s.clone(), id }
    }
}

impl Watch {
    /// Lần vẽ xong: lý do nếu nó kéo dài tới mức luồng canh đã lấy mẫu.
    pub fn finish(self) -> Option<Stall> {
        let s = &self.shared;
        s.current.store(0, Ordering::Release);
        if s.sampled.load(Ordering::Acquire) != self.id {
            return None;
        }
        // Luồng canh chỉ giữ khoá trong lúc thêm một mẫu; vẫn đang giữ thì bỏ lý do lần này, đừng bắt
        // luồng vẽ chờ.
        let taken = std::mem::take(&mut *s.samples.try_lock().ok()?);
        if taken.of != self.id {
            return None;
        }
        Stall::from_render(&taken.list, taken.memory_pressure, page_faults())
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Lần vẽ thoát sớm (không gọi `finish`): đừng để luồng canh lấy mẫu lúc luồng chính đã rảnh.
        let _ = self.shared.current.compare_exchange(self.id, 0, Ordering::AcqRel, Ordering::Relaxed);
    }
}

fn run(s: &Shared) {
    // Lần vẽ đang lấy mẫu.
    let mut collecting = 0;
    let mut code = Code::default();
    loop {
        let id = s.current.load(Ordering::Acquire);
        let now = s.epoch.elapsed();
        if id == 0 {
            code.refresh();
            if now.saturating_sub(Duration::from_nanos(s.last.load(Ordering::Relaxed).saturating_sub(1))) < IDLE_AFTER {
                thread::park_timeout(TICK);
                continue;
            }
            s.idle.store(true, Ordering::SeqCst);
            // Lần vẽ bắt đầu ngay trước khi kịp báo đang ngủ: xem lại, đừng ngủ quên.
            if s.current.load(Ordering::SeqCst) == 0 {
                thread::park();
            }
            s.idle.store(false, Ordering::Release);
            continue;
        }
        let due = Duration::from_nanos(id - 1) + STALL_AFTER;
        if now < due {
            // Ngủ tới đúng hạn, không phải thêm một TICK: TICK không theo lúc lần vẽ bắt đầu, lần vẽ
            // 10–20 ms sẽ chỉ được lấy mẫu khi may.
            thread::park_timeout(due - now);
            continue;
        }
        let Some(mut sample) = read(s.tid) else {
            thread::sleep(EVERY);
            continue;
        };
        // Lần vẽ đã xong trong lúc đọc: mẫu này là của lúc rảnh, bỏ.
        if s.current.load(Ordering::Acquire) != id {
            continue;
        }
        if sample.call == Call::Fault {
            sample.lib = code.lib_of(sample.pc).to_string();
        }
        if collecting != id {
            // Lần vẽ mới bị kẹt: đọc áp lực RAM và cấp chỗ chứa ngoài khoá (lúc thiếu RAM hai việc này có
            // thể chậm, `finish` không được chờ chúng); chỗ cũ bỏ đi sau khi nhả khoá.
            collecting = id;
            let memory_pressure = std::fs::read_to_string("/proc/pressure/memory").ok().and_then(|t| stall::memory_pressure(&t));
            let fresh = Samples { of: id, list: Vec::with_capacity(MAX_SAMPLES), memory_pressure };
            let old = s.samples.lock().ok().map(|mut g| std::mem::replace(&mut *g, fresh));
            drop(old);
        }
        if let Ok(mut g) = s.samples.lock() {
            // Chỉ thêm vào chỗ đã cấp sẵn (không cấp phát trong khoá); `finish` đã lấy đi thì thôi.
            if g.of == id && g.list.len() < MAX_SAMPLES {
                g.list.push(sample);
            }
        }
        s.sampled.store(id, Ordering::Release);
        thread::sleep(EVERY);
    }
}

/// Số lỗi trang (nhẹ, nặng) của luồng gọi; cùng bộ đếm với trường minflt, majflt của
/// `/proc/self/task/<tid>/stat`.
fn page_faults() -> Option<(u64, u64)> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: con trỏ trỏ tới chỗ đủ cho một `rusage`; trả về 0 nghĩa là kernel đã ghi đầy nó.
    if unsafe { libc::getrusage(libc::RUSAGE_THREAD, usage.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: getrusage thành công ở trên.
    let usage = unsafe { usage.assume_init() };
    Some((usage.ru_minflt as u64, usage.ru_majflt as u64))
}

/// Một mẫu của luồng `tid` trong tiến trình này.
fn read(tid: libc::pid_t) -> Option<Sample> {
    let file = |name: &str| std::fs::read_to_string(format!("/proc/self/task/{tid}/{name}"));
    let or_empty = |name: &str| file(name).unwrap_or_default();
    Sample::parse(&file("stat").ok()?, &or_empty("wchan"), &or_empty("schedstat"), &or_empty("syscall"))
}

/// Các vùng code đã nạp của tiến trình (`/proc/self/maps`, chỉ vùng chạy được): địa chỉ đầu, cuối và tên
/// file. Lúc lần vẽ kẹt trong lỗi trang chỉ tra bảng đã có: đọc `maps` khi đó có thể phải chờ khoá bộ
/// nhớ của tiến trình (`mmap_lock`, sau một luồng khác đang chờ munmap) tới khi lỗi trang xong, và lần
/// kẹt mất hết mẫu. Bảng đọc lại ở `refresh`, lúc không có lần vẽ nào chạy.
#[derive(Default)]
struct Code {
    ranges: Vec<(u64, u64, String)>,
    /// Bảng đã đọc và mọi địa chỉ tra từ đó tới giờ đều thấy.
    current: bool,
}

impl Code {
    /// Tên file chứa địa chỉ `pc` trong bảng đã có; không thấy (thư viện nạp sau lần đọc trước) thì rỗng,
    /// và lần rảnh sau đọc lại bảng.
    fn lib_of(&mut self, pc: u64) -> &str {
        if let Some((_, _, name)) = self.ranges.iter().find(|(a, b, _)| (*a..*b).contains(&pc)) {
            return name;
        }
        if pc != 0 {
            self.current = false;
        }
        ""
    }

    /// Đọc lại bảng nếu chưa đọc hay có địa chỉ không tra được. Chỉ gọi khi không có lần vẽ nào chạy.
    fn refresh(&mut self) {
        if !self.current {
            self.ranges = std::fs::read_to_string("/proc/self/maps").map_or_else(|_| Vec::new(), |t| code_ranges(&t));
            self.current = true;
        }
    }
}

/// Vùng chạy được trong nội dung `/proc/…/maps`: "ĐẦU-CUỐI QUYỀN OFFSET THIẾT_BỊ INODE ĐƯỜNG_DẪN".
fn code_ranges(maps: &str) -> Vec<(u64, u64, String)> {
    maps.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (range, perms, path) = (f.first()?, f.get(1)?, f.get(5)?);
            if !perms.contains('x') {
                return None;
            }
            let (a, b) = range.split_once('-')?;
            let name = path.rsplit('/').next().unwrap_or(path);
            Some((u64::from_str_radix(a, 16).ok()?, u64::from_str_radix(b, 16).ok()?, name.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::stall::Wait;

    // Các test chạy song song, có khi trên máy đang bận: luồng canh khởi động chậm hay chờ tới lượt CPU hàng
    // chục ms là chuyện thường. Nên lần vẽ của test kéo dài tới khi có đủ mẫu, không phải đủ số ms.

    /// Lần vẽ làm `work` lặp lại tới khi luồng canh lấy được `count` mẫu của nó.
    fn until_sampled(watch: &Watch, count: usize, work: impl Fn()) {
        let s = &watch.shared;
        let t0 = Instant::now();
        let enough = || {
            let g = s.samples.lock().unwrap();
            s.sampled.load(Ordering::Acquire) == watch.id && g.of == watch.id && g.list.len() >= count
        };
        while !enough() {
            assert!(t0.elapsed() < Duration::from_secs(20), "luồng canh không lấy đủ {count} mẫu");
            work();
        }
    }

    /// Lý do của lần vẽ `render` (phải đủ dài để có mẫu). `finish` cố ý bỏ lý do khi luồng canh đang giữ
    /// khoá đúng lúc đó (đo được 2 trong 12.600 lần): vẽ lại.
    fn stall_of(dog: &Watchdog, render: impl Fn(&Watch)) -> Stall {
        let once = |_| {
            let watch = dog.begin();
            render(&watch);
            watch.finish()
        };
        (0..5).find_map(once).expect("phải có mẫu")
    }

    /// Luồng này đã chờ tới lượt CPU bao lâu (`schedstat`).
    fn queued() -> Duration {
        let text = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
        Duration::from_nanos(text.split_whitespace().nth(1).unwrap().parse().unwrap())
    }

    #[test]
    fn a_short_render_has_no_stall() {
        let dog = Watchdog::spawn().unwrap();
        for _ in 0..50 {
            assert!(dog.begin().finish().is_none());
        }
    }

    #[test]
    fn a_long_render_is_sampled_with_its_wait_site() {
        let dog = Watchdog::spawn().unwrap();
        // Luồng "vẽ" ngủ trong kernel 80 ms (như khi chờ khoá của driver).
        let stall = stall_of(&dog, |w| until_sampled(w, 5, || thread::sleep(Duration::from_millis(80))));
        assert!(stall.samples >= 5, "{stall:?}");
        assert_eq!(stall.wait, Wait::Other, "{}", stall.describe());
        assert!(stall.wchan().contains("sleep"), "{}", stall.describe());
        // Lần sau ngắn: không mang mẫu của lần trước.
        assert!(dog.begin().finish().is_none());
    }

    #[test]
    fn a_render_asleep_in_a_syscall_says_so() {
        let dog = Watchdog::spawn().unwrap();
        let stall = stall_of(&dog, |w| until_sampled(w, 3, || thread::sleep(Duration::from_millis(40))));
        assert!(matches!(stall.call, Call::Syscall(_)), "{}", stall.describe());
        assert!(stall.describe().contains(", trong syscall "), "{}", stall.describe());
    }

    #[test]
    fn a_render_that_touches_new_memory_counts_its_page_faults() {
        let dog = Watchdog::spawn().unwrap();
        let stall = stall_of(&dog, |w| {
            // Có mẫu đầu rồi mới chạm vào 8 MB mới cấp: mỗi trang (hay mỗi trang 2 MB) một lỗi trang.
            until_sampled(w, 1, || thread::sleep(Duration::from_millis(5)));
            let mut fresh = vec![0u8; 8 << 20];
            for i in (0..fresh.len()).step_by(4096) {
                fresh[i] = 1;
            }
            std::hint::black_box(&fresh);
        });
        let faults = stall.faults.expect("có bộ đếm lúc xong");
        assert!(faults.minor >= 1, "{}", stall.describe());
        assert!(stall.describe().contains(" page fault"), "{}", stall.describe());
    }

    #[test]
    fn code_addresses_resolve_to_their_library() {
        let mut code = Code::default();
        code.refresh();
        // Một hàm của libc (glibc trên máy dựng) và một hàm của chính file chạy test.
        let in_libc = libc::getpid as *const () as usize as u64;
        assert!(code.lib_of(in_libc).starts_with("libc"), "{}", code.lib_of(in_libc));
        let own = code_addresses_resolve_to_their_library as *const () as usize as u64;
        assert!(!code.lib_of(own).is_empty());
        assert_eq!(code.lib_of(0), "");
        let maps = "55f97d000000-55f97d9f0000 r-xp 00080000 08:02 1311 /usr/bin/tre\n\
                    7f12a4000000-7f12a4200000 rw-p 00000000 00:00 0 \n\
                    7f12a4c00000-7f12a4d80000 r-xp 00028000 08:02 2222 /usr/lib/libgallium-25.3.2.so\n";
        let ranges = code_ranges(maps);
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[1], (0x7f12_a4c0_0000, 0x7f12_a4d8_0000, "libgallium-25.3.2.so".to_string()));
    }

    #[test]
    fn a_stalled_lookup_never_reads_maps_the_next_idle_moment_does() {
        // Bảng chỉ có code của tre: địa chỉ trong libc là thư viện "mới nạp".
        let mut code = Code { ranges: vec![(0x1000, 0x2000, "tre".to_string())], current: true };
        let in_libc = libc::getpid as *const () as usize as u64;
        assert_eq!(code.lib_of(0x1800), "tre");
        // Lúc kẹt: không đọc `maps` (bảng giữ nguyên), chỉ ghi lại là phải đọc.
        assert_eq!(code.lib_of(in_libc), "");
        assert_eq!(code.ranges.len(), 1);
        // Lúc rảnh: đọc lại một lần rồi tra được.
        code.refresh();
        assert!(code.lib_of(in_libc).starts_with("libc"), "{}", code.lib_of(in_libc));
        // Bảng đủ thì lần rảnh sau không đọc nữa.
        code.ranges.push((0x1000, 0x2000, "giả".to_string()));
        code.refresh();
        assert_eq!(code.ranges.last().map(|r| r.2.as_str()), Some("giả"));
    }

    #[test]
    fn a_busy_render_is_its_own_code() {
        let dog = Watchdog::spawn().unwrap();
        let spin = || {
            let mut x = 0u64;
            for _ in 0..100_000 {
                x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
            }
        };
        for _ in 0..10 {
            let before = queued();
            let stall = stall_of(&dog, |w| until_sampled(w, 12, spin));
            // Máy quá tải thì "chờ tới lượt CPU" là câu trả lời đúng, nếu luồng này có chờ thật: vẽ lại.
            if stall.wait == Wait::Queue && queued() - before > Duration::from_millis(5) {
                continue;
            }
            assert_eq!(stall.wait, Wait::Code, "{}", stall.describe());
            return;
        }
    }

    #[test]
    fn every_render_over_the_limit_is_sampled() {
        // Lần vẽ 16 ms (lỡ một nhịp ở 120 Hz) phải được lấy mẫu dù luồng canh đang thức theo nhịp nào.
        let dog = Watchdog::spawn().unwrap();
        for gap in [1, 3, 5, 7, 9, 2, 4, 6] {
            let sampled = |_| {
                thread::sleep(Duration::from_millis(gap));
                let watch = dog.begin();
                thread::sleep(Duration::from_millis(16));
                dog.shared.sampled.load(Ordering::Acquire) == watch.id
            };
            // Luồng canh thức sai nhịp thì lần nào nghỉ chừng này cũng lỡ; máy bận thì chỉ lỡ một hai lần.
            assert!((0..5).any(sampled), "nghỉ {gap} ms trước lần vẽ");
        }
    }

    #[test]
    fn finishing_never_waits_for_the_watchdog_lock() {
        let dog = Watchdog::spawn().unwrap();
        let watch = dog.begin();
        until_sampled(&watch, 1, || thread::sleep(Duration::from_millis(5)));
        // Luồng canh đang giữ khoá (ở đây: chính luồng vẽ giữ, khoá thường thì sẽ treo mãi).
        let held = dog.shared.samples.lock().unwrap();
        let t0 = Instant::now();
        assert!(watch.finish().is_none());
        assert!(t0.elapsed() < Duration::from_millis(5));
        drop(held);
    }

    #[test]
    fn an_abandoned_render_is_not_sampled_while_idle() {
        let dog = Watchdog::spawn().unwrap();
        drop(dog.begin());
        thread::sleep(Duration::from_millis(40));
        assert_eq!(dog.shared.sampled.load(Ordering::Acquire), 0);
    }
}
