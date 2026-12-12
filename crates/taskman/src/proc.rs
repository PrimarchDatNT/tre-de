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

/// Một tiến trình, từ một dòng /proc/<pid>/stat.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: i32,
    /// Tên chương trình (comm, tối đa 15 ký tự của kernel).
    pub comm: String,
    /// Ký tự trạng thái: R chạy, S ngủ, D chờ đĩa, Z thây ma…
    pub state: char,
    /// Bộ nhớ thật đang chiếm (KB).
    pub rss_kb: u64,
    /// Thời gian CPU đã dùng (tick, utime + stime) để tính %CPU giữa hai lần đọc.
    pub ticks: u64,
}

/// %CPU của một tiến trình giữa hai lần đọc: phần CPU của nó chia phần CPU toàn máy. Có thể
/// quá 100 khi tiến trình dùng nhiều lõi (như top).
pub fn cpu_percent(delta_proc_ticks: u64, delta_total_ticks: u64) -> f32 {
    if delta_total_ticks == 0 {
        return 0.0;
    }
    (delta_proc_ticks as f32 * 100.0 / delta_total_ticks as f32).clamp(0.0, 1000.0)
}

/// Đọc /proc/meminfo.
pub fn parse_meminfo(text: &str) -> Option<Mem> {
    let mut m = Mem::default();
    let mut found = 0u8;
    for line in text.lines() {
        let (k, v) = line.split_once(':')?;
        let v = v.trim().split_whitespace().next()?.parse().ok()?;
        match k {
            "MemTotal" => m.total_kb = v,
            "MemAvailable" => m.avail_kb = v,
            "SwapTotal" => m.swap_total_kb = v,
            "SwapFree" => m.swap_used_kb = m.swap_total_kb.saturating_sub(v),
            _ => continue,
        }
        found += 1;
        if found == 4 {
            break;
        }
    }
    (found == 4).then_some(m)
}

/// Đọc một dòng /proc/<pid>/stat. Tên chương trình nằm trong ngoặc đơn và có thể chứa dấu
/// cách lẫn ngoặc đơn; trả về (pid, comm, state, rss_kb, ticks). `page_kb`: cỡ trang tính bằng KB
/// (4 trên x86/ARM64) để đổi rss từ số trang.
pub fn parse_stat(line: &str, page_kb: u64) -> Option<(i32, String, char, u64, u64)> {
    let (pid, rest) = line.split_once(' ')?;
    let pid: i32 = pid.parse().ok()?;
    let open = rest.find('(')?;
    let close = rest.rfind(')')?;
    let comm = rest[open + 1..close].to_string();
    let mut f = rest[close + 2..].split_whitespace();
    let state = f.next()?.chars().next()?;
    // Trường thứ 3 (state) đã lấy; sau nó, ppid là trường 4 ở vị trí 0: utime (14) ở 10,
    // stime (15) ở 11, rss (24) ở 20. Chỉ đọc ba trường cần (một số trường khác có thể âm).
    let mut utime = 0;
    let mut stime = 0;
    let mut pages = 0;
    for i in 0..21 {
        let v = f.next()?;
        match i {
            10 => utime = v.parse().ok()?,
            11 => stime = v.parse().ok()?,
            20 => pages = v.parse().ok()?,
            _ => {}
        }
    }
    Some((pid, comm, state, pages * page_kb, utime + stime))
}

/// Tổng tick CPU của mọi lõi, từ dòng đầu của /proc/stat (`cpu  user nice …`).
pub fn parse_cpu_total(line: &str) -> Option<u64> {
    let mut nums = line.strip_prefix("cpu ")?.split_whitespace().map(|n| n.parse::<u64>().ok());
    nums.try_fold(0u64, |sum, n| n.map(|n| sum + n))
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
    }

    #[test]
    fn stat_reads_a_comm_with_spaces_and_parentheses() {
        let line = "1234 (wine (pro) x64) S 1 1234 1234 0 -1 4194560 100 0 0 0 500 600 0 0 20 0 7 0 10 0 2048 0 0";
        let (pid, comm, state, rss_kb, ticks) = parse_stat(line, 4).unwrap();
        assert_eq!((pid, comm.as_str(), state, rss_kb, ticks), (1234, "wine (pro) x64", 'S', 8192, 1100));
        assert_eq!(parse_stat("rác", 4), None);
    }

    #[test]
    fn cpu_total_sums_all_fields() {
        assert_eq!(parse_cpu_total("cpu  1 2 3 4 5 6 7 8 9 10"), Some(55));
        assert_eq!(parse_cpu_total("cpu0 1 2 3"), None, "chỉ dòng tổng mới nhận");
    }

    #[test]
    fn cpu_percent_is_the_share_of_the_whole_machine() {
        assert_eq!(cpu_percent(50, 1000), 5.0);
        assert_eq!(cpu_percent(0, 0), 0.0, "hai lần đọc trùng: chưa có gì để tính");
        assert!(cpu_percent(2000, 1000) > 100.0, "nhiều lõi có thể quá 100%");
    }
}
