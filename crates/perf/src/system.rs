//! Số liệu cả máy cho các dòng CPU / Memory / Disk / GPU của `tre-perf`: đọc bộ đếm của kernel
//! (/proc, /sys) rồi tính tốc độ giữa hai lần đọc liên tiếp. Phần này thuần (phân tích chuỗi, tính
//! phần trăm, gộp theo cột), có test, chạy mọi hệ điều hành; đọc tệp thật là việc của `sample`
//! (chỉ Linux). Mỗi điểm phủ khoảng thời gian giữa hai lần đọc (giờ của compositor, như khung hình).

// Ngoài Linux không có luồng đọc (`poll`, `sample`): chỉ `--preview` dùng các điểm dựng sẵn.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::VecDeque;

use serde::Serialize;

/// Hai lần đọc cách nhau hơn chừng này (đang tạm dừng, compositor không trả lời) thì không tính điểm:
/// một điểm phủ cả quãng đó sẽ vẽ số trung bình lên chỗ không có số liệu.
const MAX_GAP: f64 = 2.0;

/// Thời gian CPU (tick) của cả máy hay một lõi, từ một dòng /proc/stat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpuTimes {
    /// user + nice + system + irq + softirq + steal.
    pub busy: u64,
    pub iowait: u64,
    /// Tổng tám trường đầu (cả idle, iowait).
    pub total: u64,
}

/// Bộ nhớ (KB), từ /proc/meminfo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemInfo {
    pub total_kb: u64,
    pub avail_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
}

/// Bộ đếm của một ổ đĩa thật, từ /proc/diskstats.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskCounters {
    pub name: String,
    /// Sector 512 byte (diskstats luôn tính theo 512 byte).
    pub read_sectors: u64,
    pub write_sectors: u64,
    /// Thời gian ổ có việc đang làm (ms).
    pub io_ms: u64,
}

/// Bộ đếm GPU, tuỳ driver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GpuCounters {
    /// Intel i915: thời gian GPU ngủ sâu (RC6, ms) và tần số lúc đọc (MHz, 0 khi đang ngủ).
    Rc6 { rc6_ms: u64, mhz: Option<u32> },
    /// AMD amdgpu: phần trăm bận do driver tính sẵn (`gpu_busy_percent`).
    Busy { percent: u32 },
}

/// Một lần đọc mọi bộ đếm. `None` / rỗng: máy không có hay không đọc được.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counters {
    /// Giây theo đồng hồ đơn điệu của chính `tre-perf`, để tính tốc độ.
    pub mono: f64,
    pub cpu: Option<CpuTimes>,
    pub cores: Vec<CpuTimes>,
    pub mem: Option<MemInfo>,
    /// Số trang đã đọc vào / ghi ra swap (pswpin, pswpout) và cỡ trang (KB).
    pub swap_pages: Option<(u64, u64)>,
    pub page_kb: u64,
    /// Tổng thời gian có tác vụ phải chờ RAM (PSI "some", µs).
    pub mem_stall_us: Option<u64>,
    pub disks: Vec<DiskCounters>,
    pub gpu: Option<GpuCounters>,
}

/// Một lần đọc kèm thời điểm trên trục thời gian (giờ của compositor).
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub t: f64,
    pub counters: Counters,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Cpu {
    /// Phần trăm cả máy bận (100 là mọi lõi chạy hết), không kể chờ đĩa.
    pub busy: f32,
    /// Phần trăm CPU rảnh vì chờ đĩa.
    pub iowait: f32,
    /// Lõi bận nhất (%): một luồng chạy hết một lõi thì cả máy vẫn có thể chỉ vài phần trăm.
    pub core_max: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Memory {
    pub used_mb: f32,
    pub total_mb: f32,
    pub swap_used_mb: f32,
    /// Đọc vào / ghi ra swap (MB/s); `None` nếu không đọc được /proc/vmstat.
    pub swap_in_mbs: Option<f32>,
    pub swap_out_mbs: Option<f32>,
    /// Phần trăm thời gian có tác vụ phải chờ RAM (PSI); `None` nếu kernel không có PSI.
    pub stall: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Disk {
    /// Phần trăm thời gian ổ bận nhất có việc, và tên ổ đó.
    pub busy: f32,
    pub busiest: String,
    /// Tổng mọi ổ (MB/s).
    pub read_mbs: f32,
    pub write_mbs: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Gpu {
    /// Phần trăm thời gian GPU thức (i915: không ở RC6) hay bận (amdgpu).
    pub busy: f32,
    pub mhz: Option<u32>,
}

/// Số liệu trong khoảng (`t − dt`, `t`].
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Point {
    pub t: f64,
    pub dt: f64,
    pub cpu: Option<Cpu>,
    pub mem: Option<Memory>,
    pub disk: Option<Disk>,
    pub gpu: Option<Gpu>,
}

fn pct(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        return 0.0;
    }
    (part as f64 * 100.0 / whole as f64).clamp(0.0, 100.0) as f32
}

fn delta(a: CpuTimes, b: CpuTimes) -> CpuTimes {
    CpuTimes { busy: b.busy.saturating_sub(a.busy), iowait: b.iowait.saturating_sub(a.iowait), total: b.total.saturating_sub(a.total) }
}

impl Point {
    /// Tốc độ giữa hai lần đọc. `None` nếu đồng hồ không tiến (đọc trùng).
    pub fn between(a: &Counters, b: &Sample) -> Option<Point> {
        let c = &b.counters;
        let dt = c.mono - a.mono;
        if dt <= 0.0 {
            return None;
        }
        let cpu = a.cpu.zip(c.cpu).map(|(x, y)| {
            let d = delta(x, y);
            let core_max = a.cores.iter().zip(&c.cores).map(|(&x, &y)| delta(x, y)).map(|d| pct(d.busy, d.total)).fold(0.0, f32::max);
            Cpu { busy: pct(d.busy, d.total), iowait: pct(d.iowait, d.total), core_max }
        });
        let mb = |kb: u64| kb as f32 / 1024.0;
        let rate = |pages: u64| (pages * c.page_kb) as f64 / 1024.0 / dt;
        let swap = a.swap_pages.zip(c.swap_pages).map(|((i0, o0), (i1, o1))| (rate(i1.saturating_sub(i0)) as f32, rate(o1.saturating_sub(o0)) as f32));
        let mem = c.mem.map(|m| Memory {
            used_mb: mb(m.total_kb.saturating_sub(m.avail_kb)),
            total_mb: mb(m.total_kb),
            swap_used_mb: mb(m.swap_total_kb.saturating_sub(m.swap_free_kb)),
            swap_in_mbs: swap.map(|s| s.0),
            swap_out_mbs: swap.map(|s| s.1),
            stall: a.mem_stall_us.zip(c.mem_stall_us).map(|(x, y)| (y.saturating_sub(x) as f64 / (dt * 1e6) * 100.0).clamp(0.0, 100.0) as f32),
        });
        let disk = (!c.disks.is_empty()).then(|| {
            let mut d = Disk::default();
            for now in &c.disks {
                let Some(before) = a.disks.iter().find(|x| x.name == now.name) else { continue };
                let mbs = |s: u64| (s as f64 * 512.0 / (1024.0 * 1024.0) / dt) as f32;
                d.read_mbs += mbs(now.read_sectors.saturating_sub(before.read_sectors));
                d.write_mbs += mbs(now.write_sectors.saturating_sub(before.write_sectors));
                let busy = (now.io_ms.saturating_sub(before.io_ms) as f64 / (dt * 1000.0) * 100.0).clamp(0.0, 100.0) as f32;
                if busy > d.busy || d.busiest.is_empty() {
                    d.busy = busy;
                    d.busiest.clone_from(&now.name);
                }
            }
            d
        });
        let gpu = match (a.gpu, c.gpu) {
            (Some(GpuCounters::Rc6 { rc6_ms: x, .. }), Some(GpuCounters::Rc6 { rc6_ms: y, mhz })) => {
                let asleep = y.saturating_sub(x) as f64 / (dt * 1000.0) * 100.0;
                Some(Gpu { busy: (100.0 - asleep).clamp(0.0, 100.0) as f32, mhz })
            }
            (_, Some(GpuCounters::Busy { percent })) => Some(Gpu { busy: percent.min(100) as f32, mhz: None }),
            _ => None,
        };
        Some(Point { t: b.t, dt, cpu, mem, disk, gpu })
    }
}

/// Các điểm đã tính, giữ cùng khoảng thời gian với khung hình.
#[derive(Clone, Debug, Default)]
pub struct Series {
    pub points: VecDeque<Point>,
    last: Option<Counters>,
}

impl Series {
    /// Thêm một lần đọc: lần đầu (hay sau quãng nghỉ quá [`MAX_GAP`]) chỉ ghi nhớ.
    pub fn push(&mut self, s: Sample) {
        if let Some(p) = self.last.as_ref().and_then(|a| Point::between(a, &s)).filter(|p| p.dt <= MAX_GAP) {
            self.points.push_back(p);
        }
        self.last = Some(s.counters);
    }

    /// Thêm một điểm đã tính sẵn (dữ liệu giả của `--preview`).
    pub fn push_point(&mut self, p: Point) {
        self.points.push_back(p);
    }

    pub fn trim(&mut self, from: f64) {
        while self.points.front().is_some_and(|p| p.t < from) {
            self.points.pop_front();
        }
    }

    pub fn latest(&self) -> Option<&Point> {
        self.points.back()
    }

    /// Điểm phủ thời điểm `t` (khoảng (`t − dt`, `t`]).
    pub fn at(&self, t: f64) -> Option<&Point> {
        let i = self.points.partition_point(|p| p.t < t);
        self.points.get(i).filter(|p| p.t - p.dt <= t)
    }

    /// Điểm phủ giữa mỗi cột trong `n` cột chia đều [`from`, `to`) (cột chưa có số liệu: `None`).
    pub fn columns(&self, from: f64, to: f64, n: usize) -> Vec<Option<&Point>> {
        let mut out = Vec::with_capacity(n);
        let mut i = self.points.partition_point(|p| p.t < from);
        for c in 0..n {
            let t = from + (c as f64 + 0.5) / n as f64 * (to - from);
            while self.points.get(i).is_some_and(|p| p.t < t) {
                i += 1;
            }
            out.push(self.points.get(i).filter(|p| p.t - p.dt <= t));
        }
        out
    }
}

// ----- đọc tệp của kernel -----

/// Một dòng `cpu`/`cpuN` của /proc/stat (`user nice system idle iowait irq softirq steal …`).
/// guest, guest_nice đã nằm trong user, nice (proc(5)) nên chỉ lấy tám trường đầu.
pub fn parse_cpu_line(line: &str) -> Option<CpuTimes> {
    let mut f = line.split_whitespace().skip(1).take(8).map(|n| n.parse::<u64>().ok());
    let mut v = [0u64; 8];
    let mut got = 0;
    for slot in &mut v {
        match f.next() {
            Some(n) => *slot = n?,
            None => break,
        }
        got += 1;
    }
    if got < 4 {
        return None;
    }
    let [user, nice, system, idle, iowait, irq, softirq, steal] = v;
    Some(CpuTimes { busy: user + nice + system + irq + softirq + steal, iowait, total: user + nice + system + idle + iowait + irq + softirq + steal })
}

/// /proc/stat: dòng tổng `cpu` và từng lõi `cpuN`.
pub fn parse_stat(text: &str) -> (Option<CpuTimes>, Vec<CpuTimes>) {
    let mut total = None;
    let mut cores = Vec::new();
    for line in text.lines() {
        if line.starts_with("cpu ") {
            total = parse_cpu_line(line);
        } else if line.starts_with("cpu") {
            cores.extend(parse_cpu_line(line));
        } else if total.is_some() {
            break;
        }
    }
    (total, cores)
}

/// Giá trị số đầu tiên sau `key:` trong các tệp dạng `Key:   123 kB` (/proc/meminfo).
fn field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_whitespace().next()?.parse().ok())
}

pub fn parse_meminfo(text: &str) -> Option<MemInfo> {
    Some(MemInfo {
        total_kb: field(text, "MemTotal")?,
        avail_kb: field(text, "MemAvailable")?,
        swap_total_kb: field(text, "SwapTotal")?,
        swap_free_kb: field(text, "SwapFree")?,
    })
}

/// pswpin, pswpout của /proc/vmstat (dòng `tên số`).
pub fn parse_vmstat_swap(text: &str) -> Option<(u64, u64)> {
    let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(' ')?.trim().parse().ok());
    Some((get("pswpin")?, get("pswpout")?))
}

/// `total=` của dòng `some` trong /proc/pressure/memory (µs).
pub fn parse_psi_some(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace().find_map(|w| w.strip_prefix("total=")?.parse().ok())
}

/// Các ổ `disks` (tên trong /sys/block có thiết bị thật) trong /proc/diskstats.
pub fn parse_diskstats(text: &str, disks: &[String]) -> Vec<DiskCounters> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let name = *f.get(2)?;
            if !disks.iter().any(|d| d == name) {
                return None;
            }
            let n = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok());
            Some(DiskCounters { name: name.to_string(), read_sectors: n(5)?, write_sectors: n(9)?, io_ms: n(12)? })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counters(mono: f64, busy: u64, iowait: u64, total: u64) -> Counters {
        let cpu = CpuTimes { busy, iowait, total };
        Counters { mono, cpu: Some(cpu), cores: vec![cpu], page_kb: 4, ..Default::default() }
    }

    #[test]
    fn stat_lines() {
        let text = "cpu  100 20 30 800 40 5 5 0 0 0\ncpu0 60 10 10 400 20 0 0 0 0 0\ncpu1 40 10 20 400 20 5 5 0 0 0\nintr 1 2 3\n";
        let (total, cores) = parse_stat(text);
        assert_eq!(total, Some(CpuTimes { busy: 160, iowait: 40, total: 1000 }), "guest không cộng thêm");
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[1], CpuTimes { busy: 80, iowait: 20, total: 500 });
        assert_eq!(parse_cpu_line("cpu 1 2 3 4"), Some(CpuTimes { busy: 6, iowait: 0, total: 10 }), "kernel cũ ít trường");
        assert_eq!(parse_cpu_line("cpu 1 x 3 4"), None);
        assert_eq!(parse_cpu_line("cpu 1 2"), None);
    }

    #[test]
    fn meminfo_vmstat_psi_diskstats() {
        let mem = "MemTotal:       32000000 kB\nMemFree: 1 kB\nMemAvailable:   18000000 kB\nSwapTotal:      8000000 kB\nSwapFree:       7000000 kB\n";
        assert_eq!(parse_meminfo(mem), Some(MemInfo { total_kb: 32_000_000, avail_kb: 18_000_000, swap_total_kb: 8_000_000, swap_free_kb: 7_000_000 }));
        assert_eq!(parse_meminfo("MemTotal: 1 kB"), None);
        assert_eq!(parse_vmstat_swap("pgpgin 5\npswpin 219\npswpout 533\n"), Some((219, 533)));
        assert_eq!(parse_vmstat_swap("pswpin_x 1\n"), None, "không nhận tên dài hơn");
        let psi = "some avg10=0.00 avg60=0.00 avg300=0.00 total=83891\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=73475\n";
        assert_eq!(parse_psi_some(psi), Some(83891));
        assert_eq!(parse_psi_some(""), None);
        let ds = "   8       0 sda 721 6 50890 24 6 0 24 64 0 3367 88 0 0 0 0\n   8       1 sda1 650 6 39074 24 6 0 24 64 0 3184 88\n 254       0 zram0 290 0 4880 1 534 0 4272 2 0 20 3\n";
        let disks = parse_diskstats(ds, &["sda".to_string()]);
        assert_eq!(disks, [DiskCounters { name: "sda".into(), read_sectors: 50890, write_sectors: 24, io_ms: 3367 }], "phân vùng, zram không tính");
    }

    #[test]
    fn rates_between_two_reads() {
        let mut a = counters(1.0, 100, 10, 1000);
        a.cores = vec![CpuTimes { busy: 0, iowait: 0, total: 500 }, CpuTimes { busy: 100, iowait: 10, total: 500 }];
        a.mem_stall_us = Some(0);
        a.swap_pages = Some((0, 0));
        a.disks = vec![DiskCounters { name: "sda".into(), read_sectors: 0, write_sectors: 0, io_ms: 0 }, DiskCounters { name: "sdb".into(), ..Default::default() }];
        a.gpu = Some(GpuCounters::Rc6 { rc6_ms: 1000, mhz: None });
        let mut b = counters(1.5, 300, 60, 2000);
        b.cores = vec![CpuTimes { busy: 50, iowait: 0, total: 1000 }, CpuTimes { busy: 590, iowait: 10, total: 1000 }];
        b.mem = Some(MemInfo { total_kb: 4 * 1024 * 1024, avail_kb: 1024 * 1024, swap_total_kb: 2048, swap_free_kb: 1024 });
        b.mem_stall_us = Some(50_000);
        b.swap_pages = Some((256, 0));
        b.disks = vec![
            DiskCounters { name: "sda".into(), read_sectors: 2048, write_sectors: 1024, io_ms: 100 },
            DiskCounters { name: "sdb".into(), read_sectors: 0, write_sectors: 2048, io_ms: 400 },
            DiskCounters { name: "sdc".into(), read_sectors: 9999, write_sectors: 9999, io_ms: 9999 },
        ];
        b.gpu = Some(GpuCounters::Rc6 { rc6_ms: 1300, mhz: Some(1450) });
        let p = Point::between(&a, &Sample { t: 40.0, counters: b }).unwrap();
        assert_eq!((p.t, p.dt), (40.0, 0.5));
        assert_eq!(p.cpu, Some(Cpu { busy: 20.0, iowait: 5.0, core_max: 98.0 }), "lõi 2: 490/500");
        let m = p.mem.unwrap();
        assert_eq!((m.used_mb, m.total_mb, m.swap_used_mb), (3072.0, 4096.0, 1.0));
        assert_eq!((m.swap_in_mbs, m.swap_out_mbs), (Some(2.0), Some(0.0)), "256 trang × 4 KB trong 0,5 s");
        assert_eq!(m.stall, Some(10.0), "50 ms chờ trong 500 ms");
        let d = p.disk.unwrap();
        assert_eq!((d.busiest.as_str(), d.busy), ("sdb", 80.0));
        assert_eq!((d.read_mbs, d.write_mbs), (2.0, 3.0), "ổ mới cắm (sdc) chưa có lần đọc trước: bỏ qua");
        assert_eq!(p.gpu, Some(Gpu { busy: 40.0, mhz: Some(1450) }), "ngủ 300 ms trong 500 ms");
        assert_eq!(Point::between(&a, &Sample { t: 40.0, counters: counters(1.0, 0, 0, 0) }), None, "đồng hồ không tiến");
    }

    #[test]
    fn counters_going_backwards_do_not_panic() {
        let a = counters(1.0, 500, 50, 5000);
        let b = counters(2.0, 100, 10, 1000);
        let p = Point::between(&a, &Sample { t: 1.0, counters: b }).unwrap();
        assert_eq!(p.cpu, Some(Cpu { busy: 0.0, iowait: 0.0, core_max: 0.0 }));
        let mut c = counters(3.0, 0, 0, 0);
        c.gpu = Some(GpuCounters::Busy { percent: 250 });
        assert_eq!(Point::between(&a, &Sample { t: 2.0, counters: c }).unwrap().gpu.map(|g| g.busy), Some(100.0));
    }

    #[test]
    fn series_lookup_by_time_and_column() {
        let mut s = Series::default();
        for i in 0..=4 {
            s.push(Sample { t: 10.0 + i as f64 * 0.25, counters: counters(i as f64 * 0.25, i * 10, 0, i * 100) });
        }
        assert_eq!(s.points.len(), 4, "lần đọc đầu chỉ ghi nhớ");
        assert_eq!(s.latest().map(|p| p.t), Some(11.0));
        assert_eq!(s.at(10.1).map(|p| p.t), Some(10.25));
        assert_eq!(s.at(10.25).map(|p| p.t), Some(10.25), "mép phải thuộc điểm đó");
        assert!(s.at(9.9).is_none() && s.at(11.1).is_none());
        let cols = s.columns(9.5, 11.5, 8);
        let ts: Vec<Option<f64>> = cols.iter().map(|p| p.map(|p| p.t)).collect();
        assert_eq!(ts, [None, None, Some(10.25), Some(10.5), Some(10.75), Some(11.0), None, None]);
        s.trim(10.6);
        assert_eq!(s.points.front().map(|p| p.t), Some(10.75));
        // Tạm dừng 30 giây rồi chạy tiếp: không có điểm phủ quãng dừng, lần sau tính bình thường.
        s.push(Sample { t: 41.0, counters: counters(31.0, 500, 0, 5000) });
        assert_eq!(s.latest().map(|p| p.t), Some(11.0));
        s.push(Sample { t: 41.25, counters: counters(31.25, 510, 0, 5100) });
        assert_eq!(s.latest().map(|p| (p.t, p.dt)), Some((41.25, 0.25)));
    }
}
