//! Đọc tiến trình và bộ nhớ từ /proc. Phần thuần — phân tích chuỗi, tính %CPU, sắp xếp — có test
//! bằng dữ liệu giả, chạy được trên mọi hệ điều hành; phần đọc thư mục /proc nằm trong `app`
//! (chỉ Linux). Dữ liệu của /proc do kernel sinh, đọc không đụng đĩa: cửa sổ này vẫn mở nhanh
//! được ngay cả khi máy đang tràn swap.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// Bộ nhớ toàn máy, từ /proc/meminfo (KB).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mem {
    pub total_kb: u64,
    pub avail_kb: u64,
    pub swap_total_kb: u64,
    pub swap_used_kb: u64,
}

/// Một tiến trình trong danh sách.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: i32,
    /// Tên chương trình: comm của kernel (tối đa 15 byte), dài hơn thì lấy từ dòng lệnh (xem
    /// [`full_name`]).
    pub comm: String,
    /// Ký tự trạng thái: R chạy, S ngủ, D chờ đĩa, Z thây ma…
    pub state: char,
    /// Bộ nhớ thật đang chiếm (KB).
    pub rss_kb: u64,
    /// Thời gian CPU đã dùng (tick, utime + stime) để tính %CPU giữa hai lần đọc.
    pub ticks: u64,
    /// Lúc tiến trình bắt đầu (tick kể từ khi máy khởi động). Cùng `pid` thì nhận ra đúng tiến
    /// trình: pid bị dùng lại cho tiến trình mới thì `start` khác.
    pub start: u64,
}

/// Một dòng /proc/<pid>/stat đã đọc.
#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    pub pid: i32,
    pub comm: String,
    pub state: char,
    pub ppid: i32,
    /// Cờ của tiến trình trong kernel (PF_*).
    pub flags: u64,
    pub rss_kb: u64,
    /// utime + stime (tick).
    pub ticks: u64,
    /// starttime (tick kể từ khi máy khởi động).
    pub start: u64,
}

/// Cờ PF_KTHREAD của kernel: luồng của kernel (kworker/…, ksoftirqd/…), không phải chương trình.
pub const PF_KTHREAD: u64 = 0x0020_0000;

impl Stat {
    /// Luồng của kernel: không chiếm RAM của người dùng, không kết thúc được, ẩn khỏi danh sách.
    pub fn is_kernel_thread(&self) -> bool {
        self.flags & PF_KTHREAD != 0
    }
}

/// %CPU của một tiến trình giữa hai lần đọc: phần CPU của nó chia phần CPU của cả máy (dòng
/// "cpu" của /proc/stat cộng mọi lõi). 100% là cả máy chạy hết công suất, như Task Manager của
/// Windows (không phải như `top`, nơi 100% là một lõi): một tiến trình dùng trọn một lõi trên máy
/// 4 lõi hiện 25%. Kẹp trong 0..=100 cho sai số làm tròn tick.
pub fn cpu_percent(delta_proc_ticks: u64, delta_total_ticks: u64) -> f32 {
    if delta_total_ticks == 0 {
        return 0.0;
    }
    (delta_proc_ticks as f32 * 100.0 / delta_total_ticks as f32).clamp(0.0, 100.0)
}

/// Đọc /proc/meminfo.
pub fn parse_meminfo(text: &str) -> Option<Mem> {
    let (mut total, mut avail, mut swap_total, mut swap_free) = (None, None, None, None);
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let slot = match k {
            "MemTotal" => &mut total,
            "MemAvailable" => &mut avail,
            "SwapTotal" => &mut swap_total,
            "SwapFree" => &mut swap_free,
            _ => continue,
        };
        *slot = v.split_whitespace().next().and_then(|n| n.parse::<u64>().ok());
    }
    let swap_total_kb = swap_total?;
    Some(Mem { total_kb: total?, avail_kb: avail?, swap_total_kb, swap_used_kb: swap_total_kb.saturating_sub(swap_free?) })
}

/// Đọc một dòng /proc/<pid>/stat. Tên chương trình nằm trong ngoặc đơn và có thể chứa dấu
/// cách lẫn ngoặc đơn. `page_kb`: cỡ trang tính bằng KB (4 trên x86, 16 hay 64 trên một số máy
/// ARM) để đổi rss từ số trang.
pub fn parse_stat(line: &str, page_kb: u64) -> Option<Stat> {
    let (pid, rest) = line.split_once(' ')?;
    let pid: i32 = pid.parse().ok()?;
    let open = rest.find('(')?;
    let close = rest.rfind(')')?;
    let comm = rest.get(open + 1..close)?.to_string();
    let mut f = rest.get(close + 1..)?.split_whitespace();
    let state = f.next()?.chars().next()?;
    // Trường thứ 3 (state) đã lấy; sau nó trường n nằm ở vị trí n − 4: ppid (4) ở 0, flags (9)
    // ở 5, utime (14) ở 10, stime (15) ở 11, starttime (22) ở 18, rss (24) ở 20. Chỉ đọc các
    // trường cần (một số trường khác có thể âm).
    let (mut ppid, mut flags, mut utime, mut stime, mut start, mut pages) = (0, 0, 0u64, 0u64, 0, 0u64);
    for i in 0..21 {
        let v = f.next()?;
        match i {
            0 => ppid = v.parse().ok()?,
            5 => flags = v.parse().ok()?,
            10 => utime = v.parse().ok()?,
            11 => stime = v.parse().ok()?,
            18 => start = v.parse().ok()?,
            20 => pages = v.parse().ok()?,
            _ => {}
        }
    }
    Some(Stat { pid, comm, state, ppid, flags, rss_kb: pages * page_kb, ticks: utime + stime, start })
}

/// Tổng tick CPU của mọi lõi, từ dòng đầu của /proc/stat (`cpu  user nice system idle iowait irq
/// softirq steal guest guest_nice`). Chỉ cộng tám trường đầu: guest và guest_nice đã nằm sẵn trong
/// user và nice (proc(5)), cộng nữa là đếm hai lần.
pub fn parse_cpu_total(line: &str) -> Option<u64> {
    let mut nums = line.strip_prefix("cpu ")?.split_whitespace().take(8).map(|n| n.parse::<u64>().ok());
    nums.try_fold(0u64, |sum, n| n.map(|n| sum + n))
}

/// Tên đầy đủ của chương trình khi kernel đã cắt comm còn 15 byte (ví dụ `telegram-deskto`): tên
/// file của argv[0] trong /proc/<pid>/cmdline (các tham số cách nhau bằng byte 0), nếu nó bắt đầu
/// bằng comm. Chương trình tự viết lại dòng lệnh (setproctitle, như Chromium) có thể để cả tham số
/// trong argv[0], cách nhau bằng dấu cách: chỉ lấy tới dấu cách đầu tiên sau phần comm. `None`:
/// giữ comm.
pub fn full_name(comm: &str, cmdline: &[u8]) -> Option<String> {
    if comm.len() < 15 {
        return None;
    }
    let argv0 = String::from_utf8_lossy(cmdline.split(|&b| b == 0).next()?).into_owned();
    // Thử cả argv[0] nguyên vẹn (đường dẫn có dấu cách) lẫn phần trước dấu cách đầu tiên (tham số
    // dính vào argv[0], trong đó có thể có dấu "/").
    let first_word = argv0.split(' ').next().unwrap_or_default();
    [argv0.as_str(), first_word].into_iter().find_map(|cand| {
        let base = cand.rsplit('/').next()?;
        let tail = base.strip_prefix(comm)?.split(' ').next()?;
        (!tail.is_empty()).then(|| format!("{comm}{tail}"))
    })
}

/// Dòng `CapEff:` (capability đang có hiệu lực, số hex) trong /proc/self/status.
pub fn capeff(status: &str) -> Option<&str> {
    status.lines().find_map(|l| l.strip_prefix("CapEff:")).map(str::trim)
}

/// Capability số `bit` (CAP_IPC_LOCK = 14…) có trong tập capability `capeff_hex` không.
pub fn has_cap(capeff_hex: &str, bit: u32) -> bool {
    bit < 64 && u64::from_str_radix(capeff_hex.trim(), 16).is_ok_and(|caps| caps & (1 << bit) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_reads_the_four_numbers() {
        let t = "MemTotal:       7866000 kB\nMemFree:        1600000 kB\nMemAvailable:   4500000 kB\nBuffers:          100 kB\nSwapTotal:      8000000 kB\nSwapFree:       7000000 kB\n";
        assert_eq!(parse_meminfo(t), Some(Mem { total_kb: 7_866_000, avail_kb: 4_500_000, swap_total_kb: 8_000_000, swap_used_kb: 1_000_000 }));
        assert_eq!(parse_meminfo("rác"), None);
        assert_eq!(parse_meminfo("MemTotal: 1 kB"), None, "thiếu trường thì không nhận");
        let odd = "SwapFree: 0 kB\nWeird line\nMemTotal: 10 kB\nMemAvailable: 4 kB\nSwapTotal: 0 kB\n";
        assert_eq!(parse_meminfo(odd).map(|m| (m.total_kb, m.swap_used_kb)), Some((10, 0)), "thứ tự dòng hay dòng lạ không làm hỏng");
    }

    #[test]
    fn stat_reads_a_comm_with_spaces_and_parentheses() {
        let line = "1234 (wine (pro) x64) S 1 1234 1234 0 -1 4194560 100 0 0 0 500 600 0 0 20 0 7 0 10 0 2048 0 0";
        let s = parse_stat(line, 4).unwrap();
        assert_eq!((s.pid, s.comm.as_str(), s.state, s.ppid), (1234, "wine (pro) x64", 'S', 1));
        assert_eq!((s.flags, s.rss_kb, s.ticks, s.start), (4194560, 8192, 1100, 10));
        assert!(!s.is_kernel_thread());
        assert_eq!(parse_stat("rác", 4), None);
        assert_eq!(parse_stat("1 (x)", 4), None, "dòng cụt ngay sau tên: không panic");
        assert_eq!(parse_stat(line, 16).unwrap().rss_kb, 2048 * 16, "trang 16 KB");
    }

    #[test]
    fn kernel_threads_are_recognised_by_their_flags() {
        // Dòng thật của một kworker: flags 69238880 = 0x4208060, có bit PF_KTHREAD.
        let line = "57 (kworker/3:1-events) I 2 0 0 0 -1 69238880 0 0 0 0 0 12 0 0 20 0 1 0 210 0 0 18446744073709551615 0 0 0 0 0 0 0 2147483647 0 0 0 0 17 3 0 0 0 0 0";
        let s = parse_stat(line, 4).unwrap();
        assert_eq!((s.comm.as_str(), s.ppid, s.rss_kb), ("kworker/3:1-events", 2, 0));
        assert!(s.is_kernel_thread());
    }

    #[test]
    fn cpu_total_sums_the_first_eight_fields() {
        assert_eq!(parse_cpu_total("cpu  1 2 3 4 5 6 7 8 9 10"), Some(36), "guest, guest_nice đã nằm trong user, nice");
        assert_eq!(parse_cpu_total("cpu  1 2 3 4"), Some(10), "kernel cũ ít trường hơn");
        assert_eq!(parse_cpu_total("cpu0 1 2 3"), None, "chỉ dòng tổng mới nhận");
    }

    #[test]
    fn cpu_percent_is_the_share_of_the_whole_machine() {
        assert_eq!(cpu_percent(50, 1000), 5.0);
        assert_eq!(cpu_percent(0, 0), 0.0, "hai lần đọc trùng: chưa có gì để tính");
        assert_eq!(cpu_percent(250, 1000), 25.0, "trọn một lõi trên máy bốn lõi");
        assert_eq!(cpu_percent(2000, 1000), 100.0, "không quá 100%: 100% là cả máy");
    }

    #[test]
    fn full_name_replaces_a_cut_comm() {
        let tg = b"/usr/bin/telegram-desktop\0--\0%u\0";
        assert_eq!(full_name("telegram-deskto", tg).as_deref(), Some("telegram-desktop"));
        assert_eq!(full_name("brave", tg), None, "comm ngắn hơn 15 byte là tên đủ rồi");
        assert_eq!(full_name("xwayland-satell", b"/usr/lib/tre/xwayland-satellite\0:0\0").as_deref(), Some("xwayland-satellite"));
        // setproctitle: cả dòng lệnh trong argv[0], có dấu "/" trong tham số.
        let rewritten = b"/opt/app/chromium-browser-x --type=renderer --dir=/tmp/a\0";
        assert_eq!(full_name("chromium-browse", rewritten).as_deref(), Some("chromium-browser-x"));
        assert_eq!(full_name("telegram-deskto", b"/usr/bin/python3\0tg.py\0"), None, "argv[0] là chương trình khác");
        assert_eq!(full_name("telegram-deskto", b""), None, "tiến trình không có dòng lệnh");
        assert_eq!(full_name("telegram-deskto", b"telegram-deskto\0"), None, "argv[0] trùng comm: không có gì thêm");
    }

    #[test]
    fn capabilities_come_from_capeff() {
        let status = "Name:\ttaskman\nCapInh:\t0000000000000000\nCapPrm:\t0000000001804000\nCapEff:\t0000000001804000\n";
        let eff = capeff(status).unwrap();
        assert!(has_cap(eff, 14), "CAP_IPC_LOCK");
        assert!(has_cap(eff, 24), "CAP_SYS_RESOURCE");
        assert!(!has_cap(eff, 12));
        assert!(!has_cap("0000000000000000", 14));
        assert!(!has_cap("rác", 14));
        assert!(!has_cap("ffffffffffffffff", 64), "bit ngoài 64 không có");
        assert_eq!(capeff("Name:\tx\n"), None);
    }
}
