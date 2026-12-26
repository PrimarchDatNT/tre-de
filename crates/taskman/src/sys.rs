//! Số liệu cả máy cho các thẻ CPU / Memory / Swap / Disk / GPU và hàng áp lực (PSI): phân tích các tệp
//! của kernel, tính tốc độ giữa hai lần đọc, lịch sử 60 giây cho biểu đồ, và câu kết luận trên cùng
//! ("ổ đĩa đang là nút cổ chai"). Phần thuần, có test, chạy mọi hệ điều hành; đọc tệp thật là việc của
//! `sample` (chỉ Linux). Cách đọc giống `tre-perf` (`crates/perf/src/system.rs`).

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::VecDeque;

use crate::draw::Tone;
use crate::proc::Mem;

/// Số mẫu của biểu đồ (mỗi giây một mẫu).
pub const HISTORY: usize = 60;

/// Thời gian CPU (tick) của cả máy hay một lõi, từ một dòng /proc/stat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpuTimes {
    /// user + nice + system + irq + softirq + steal.
    pub busy: u64,
    pub iowait: u64,
    /// Tổng tám trường đầu (cả idle, iowait).
    pub total: u64,
}

impl CpuTimes {
    pub fn since(self, before: CpuTimes) -> CpuTimes {
        CpuTimes {
            busy: self.busy.saturating_sub(before.busy),
            iowait: self.iowait.saturating_sub(before.iowait),
            total: self.total.saturating_sub(before.total),
        }
    }
}

/// Một dòng `cpu`/`cpuN` của /proc/stat (`user nice system idle iowait irq softirq steal …`). guest,
/// guest_nice đã nằm trong user, nice (proc(5)) nên chỉ lấy tám trường đầu.
pub fn parse_cpu_line(line: &str) -> Option<CpuTimes> {
    let mut v = [0u64; 8];
    let mut got = 0;
    for (slot, n) in v.iter_mut().zip(line.split_whitespace().skip(1)) {
        *slot = n.parse().ok()?;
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

/// Phần trăm `part` / `whole`, kẹp trong 0..=100.
pub fn pct(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        return 0.0;
    }
    (part as f64 * 100.0 / whole as f64).clamp(0.0, 100.0) as f32
}

/// Một dòng của /proc/pressure/*: phần trăm thời gian (trung bình 10 giây) có ít nhất một tác vụ bị
/// chặn (`some`) và mọi tác vụ đang chạy cùng bị chặn (`full`: máy đứng hẳn vì thứ đó).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressure {
    pub some: f32,
    pub full: f32,
}

/// /proc/pressure/{cpu,memory,io}. Thiếu dòng `full` (cpu trên kernel cũ) thì `full` = 0.
pub fn parse_pressure(text: &str) -> Option<Pressure> {
    let avg10 = |kind: &str| {
        let line = text.lines().find(|l| l.starts_with(kind))?;
        line.split_whitespace().find_map(|w| w.strip_prefix("avg10=")?.parse::<f32>().ok())
    };
    Some(Pressure { some: avg10("some ")?, full: avg10("full ").unwrap_or(0.0) })
}

/// Áp lực của cả ba thứ.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Psi {
    pub cpu: Pressure,
    pub memory: Pressure,
    pub io: Pressure,
}

/// Bộ đếm của /proc/vmstat (trang).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VmStat {
    pub pswpin: u64,
    pub pswpout: u64,
    /// Lần chạm trang phải đọc lại từ ổ hay swap.
    pub pgmajfault: u64,
}

pub fn parse_vmstat(text: &str) -> Option<VmStat> {
    let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(' ')?.trim().parse().ok());
    Some(VmStat { pswpin: get("pswpin")?, pswpout: get("pswpout")?, pgmajfault: get("pgmajfault").unwrap_or(0) })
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

/// Tải trung bình 1 phút (/proc/loadavg).
pub fn parse_loadavg(text: &str) -> Option<f32> {
    text.split_whitespace().next()?.parse().ok()
}

/// Một fd mở GPU (DRM), từ /proc/<pid>/fdinfo/<fd> (drm-usage-stats.rst của kernel).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrmFd {
    /// (drm-pdev, drm-client-id): hai fd cùng client (dup, gửi qua socket) chỉ tính một lần.
    pub client: (String, u64),
    /// `drm-engine-<tên>: <ns> ns`: thời gian GPU chạy việc của client trên từng engine (i915, amdgpu).
    pub engines: Vec<(String, u64)>,
    /// `drm-cycles-<tên>` và `drm-total-cycles-<tên>` (xe): chu kỳ của client và của cả engine.
    pub cycles: Vec<(String, u64, u64)>,
    /// Bộ nhớ GPU client đang giữ trong RAM / VRAM (KB): tổng `drm-resident-*`, không có thì
    /// `drm-memory-*` (amdgpu cũ), không có nữa thì `drm-total-*`.
    pub mem_kb: u64,
}

/// Số kèm đơn vị của fdinfo ("181260 KiB", "24 MiB", "0") ra KB.
fn fdinfo_kb(v: &str) -> Option<u64> {
    let mut it = v.split_whitespace();
    let n: u64 = it.next()?.parse().ok()?;
    Some(match it.next() {
        Some("KiB") => n,
        Some("MiB") => n * 1024,
        Some("GiB") => n * 1024 * 1024,
        _ => n / 1024,
    })
}

/// fdinfo của một fd; `None` nếu fd không phải client DRM.
pub fn parse_fdinfo(text: &str) -> Option<DrmFd> {
    let (mut pdev, mut id) = (None, None);
    let mut fd = DrmFd::default();
    let (mut resident, mut memory, mut total) = (None::<u64>, None::<u64>, None::<u64>);
    let mut totals: Vec<(String, u64)> = Vec::new();
    let add = |slot: &mut Option<u64>, v: &str| {
        if let Some(kb) = fdinfo_kb(v) {
            *slot = Some(slot.unwrap_or(0) + kb);
        }
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        if key == "drm-pdev" {
            pdev = Some(value.to_string());
        } else if key == "drm-client-id" {
            id = value.parse::<u64>().ok();
        } else if let Some(engine) = key.strip_prefix("drm-engine-") {
            // `drm-engine-capacity-<tên>` là số engine cùng loại, không phải thời gian.
            if !engine.starts_with("capacity-")
                && let Some(ns) = value.split_whitespace().next().and_then(|n| n.parse().ok())
            {
                fd.engines.push((engine.to_string(), ns));
            }
        } else if let Some(engine) = key.strip_prefix("drm-total-cycles-") {
            if let Ok(n) = value.parse() {
                totals.push((engine.to_string(), n));
            }
        } else if let Some(engine) = key.strip_prefix("drm-cycles-") {
            if let Ok(n) = value.parse() {
                fd.cycles.push((engine.to_string(), n, 0));
            }
        } else if key.starts_with("drm-resident-") {
            add(&mut resident, value);
        } else if key.starts_with("drm-memory-") {
            add(&mut memory, value);
        } else if key.starts_with("drm-total-") {
            add(&mut total, value);
        }
    }
    for (name, _, t) in &mut fd.cycles {
        *t = totals.iter().find(|(n, _)| n == name).map_or(0, |(_, v)| *v);
    }
    fd.client = (pdev.unwrap_or_default(), id?);
    fd.mem_kb = resident.or(memory).or(total).unwrap_or(0);
    Some(fd)
}

/// Phần trăm bận của một client GPU giữa hai lần đọc cách nhau `dt_ns`: engine bận nhất.
pub fn gpu_busy(before: &DrmFd, now: &DrmFd, dt_ns: u64) -> Option<f32> {
    let mut best: Option<f32> = None;
    let mut take = |v: f32| best = Some(best.map_or(v, |b| b.max(v)));
    for (name, ns) in &now.engines {
        if let Some((_, b)) = before.engines.iter().find(|(n, _)| n == name)
            && dt_ns > 0
        {
            take((ns.saturating_sub(*b) as f64 * 100.0 / dt_ns as f64).clamp(0.0, 100.0) as f32);
        }
    }
    for (name, c, t) in &now.cycles {
        if let Some((_, bc, bt)) = before.cycles.iter().find(|(n, ..)| n == name) {
            let dt = t.saturating_sub(*bt);
            if dt > 0 {
                take(pct(c.saturating_sub(*bc), dt));
            }
        }
    }
    best
}

/// Một ổ đĩa giữa hai lần đọc.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskRate {
    pub name: String,
    /// Ổ quay (HDD): chậm, bận 100% sớm.
    pub rotational: bool,
    /// Phần trăm thời gian ổ có việc đang làm.
    pub busy: f32,
    /// Byte/giây.
    pub read: f64,
    pub write: f64,
}

/// GPU của cả máy.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuStat {
    /// Driver của card đã tìm thấy (`i915`, `amdgpu`…); `None`: không có card nào.
    pub driver: Option<String>,
    /// Phần trăm thời gian GPU thức (i915: ngoài RC6) hay bận (amdgpu); `None`: driver không cho đọc.
    pub active: Option<f32>,
    /// Tần số lúc này và tối đa (MHz).
    pub mhz: Option<(u32, u32)>,
    /// Bộ nhớ GPU của các app đọc được (app của mình), KB; `None`: chưa đọc được client nào.
    pub apps_kb: Option<u64>,
    /// VRAM đang dùng / tổng (KB), card có bộ nhớ riêng (amdgpu).
    pub vram: Option<(u64, u64)>,
}

/// Mọi số liệu cả máy của một lần đọc. Tốc độ (`cpu`, `swap_io`, ổ đĩa…) cần hai lần đọc: lần đầu là
/// `None` / rỗng.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// %CPU cả máy và %iowait.
    pub cpu: Option<(f32, f32)>,
    /// %CPU từng lõi.
    pub cores: Vec<f32>,
    /// Số lõi (luồng) của máy, cả khi chưa có hai lần đọc.
    pub threads: usize,
    pub load: Option<f32>,
    pub mem: Mem,
    /// Swap vào / ra (byte/giây).
    pub swap_io: Option<(f64, f64)>,
    /// Lần đọc lại trang từ ổ hay swap mỗi giây.
    pub majflt: Option<f64>,
    pub disks: Vec<DiskRate>,
    pub gpu: GpuStat,
    pub psi: Option<Psi>,
    /// Tiến trình chiếm swap nhiều nhất (tên, KB).
    pub top_swap: Option<(String, u64)>,
}

impl Stats {
    /// Ổ bận nhất.
    pub fn busiest(&self) -> Option<&DiskRate> {
        self.disks.iter().fold(None, |best: Option<&DiskRate>, d| match best {
            Some(b) if b.busy >= d.busy => Some(b),
            _ => Some(d),
        })
    }

    /// Đọc / ghi của mọi ổ (byte/giây).
    pub fn disk_total(&self) -> (f64, f64) {
        self.disks.iter().fold((0.0, 0.0), |(r, w), d| (r + d.read, w + d.write))
    }
}

/// Một chuỗi số cho biểu đồ, giữ [`HISTORY`] mẫu gần nhất.
pub type Series = VecDeque<f32>;

fn push(s: &mut Series, v: f32) {
    if s.len() == HISTORY {
        s.pop_front();
    }
    s.push_back(v);
}

/// Lịch sử 60 giây của các số trên thẻ (mỗi lần đọc một mẫu). Chỉ có khi cửa sổ đang mở: đóng rồi mở
/// lại thì bắt đầu lại.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub cpu: Series,
    pub mem: Series,
    /// Swap vào + ra (byte/giây).
    pub swap_io: Series,
    /// Phần trăm bận của ổ bận nhất.
    pub disk: Series,
    pub gpu: Series,
    pub cpu_some: Series,
    pub mem_some: Series,
    pub mem_full: Series,
    pub io_some: Series,
    pub io_full: Series,
}

impl History {
    pub fn push(&mut self, s: &Stats) {
        if let Some((busy, _)) = s.cpu {
            push(&mut self.cpu, busy);
        }
        let m = &s.mem;
        push(&mut self.mem, pct(m.total_kb.saturating_sub(m.avail_kb), m.total_kb));
        if let Some((i, o)) = s.swap_io {
            push(&mut self.swap_io, (i + o) as f32);
        }
        if let Some(d) = s.busiest() {
            push(&mut self.disk, d.busy);
        }
        if let Some(a) = s.gpu.active {
            push(&mut self.gpu, a);
        }
        if let Some(p) = s.psi {
            push(&mut self.cpu_some, p.cpu.some);
            push(&mut self.mem_some, p.memory.some);
            push(&mut self.mem_full, p.memory.full);
            push(&mut self.io_some, p.io.some);
            push(&mut self.io_full, p.io.full);
        }
    }
}

const KB_PER_GB: f64 = 1024.0 * 1024.0;

/// Cỡ bộ nhớ: "512 MB", "4.0 GB".
pub fn size(kb: u64) -> String {
    if kb >= 1024 * 1024 {
        format!("{:.1} GB", kb as f64 / KB_PER_GB)
    } else {
        format!("{} MB", kb / 1024)
    }
}

/// Tốc độ: "0 KB/s", "850 KB/s", "4.2 MB/s", "48 MB/s".
pub fn rate(bytes_per_s: f64) -> String {
    let kb = bytes_per_s / 1024.0;
    if kb < 1000.0 {
        format!("{kb:.0} KB/s")
    } else if kb < 10.0 * 1024.0 {
        format!("{:.1} MB/s", kb / 1024.0)
    } else {
        format!("{:.0} MB/s", kb / 1024.0)
    }
}

/// Mức của một số: bình thường, đáng chú ý (từ `warn`), xấu (từ `bad`).
pub fn level(v: f32, warn: f32, bad: f32) -> Tone {
    if v >= bad {
        Tone::Error
    } else if v >= warn {
        Tone::Warn
    } else {
        Tone::Info
    }
}

/// Câu "đang có swap … (đang swap …)" nối vào kết luận, khi swap đáng kể.
fn swap_note(s: &Stats) -> String {
    let used = s.mem.swap_used_kb;
    let io = s.swap_io.map_or(0.0, |(i, o)| i + o);
    let mut out = String::new();
    if used >= 512 * 1024 {
        out = format!(" · {} in swap", size(used));
    }
    if io >= 1024.0 * 1024.0 {
        out += &format!(" (swapping {})", rate(io));
    }
    out
}

/// Câu kết luận trên cùng cửa sổ: phần đầu đậm nói thứ đang làm máy chậm, phần sau là số đo.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub tone: Tone,
    pub head: String,
    pub detail: String,
}

fn say(tone: Tone, head: impl Into<String>, detail: impl Into<String>) -> Verdict {
    Verdict { tone, head: head.into(), detail: detail.into() }
}

/// Máy đang chậm vì đâu, đọc được trong một cái liếc. Thứ tự là thứ tự nặng nhẹ: máy đứng hẳn vì ổ đĩa
/// (vụ 26-12-2026: CPU rảnh mà "full" của I/O 56%, swap 12 GB), rồi vì thiếu RAM, rồi các thứ chỉ làm
/// chậm một phần.
pub fn verdict(s: &Stats) -> Verdict {
    let cpu = s.cpu.map(|c| c.0);
    let m = &s.mem;
    let swap = swap_note(s);
    if let Some(p) = s.psi {
        if p.io.full >= 20.0 {
            let idle = cpu.filter(|c| *c < 50.0).map(|c| format!(", CPU only {c:.0}% busy")).unwrap_or_default();
            return say(Tone::Error, "The disk is the bottleneck", format!("every app stalled on I/O {:.0}% of the last 10 s{idle}{swap}", p.io.full));
        }
        if p.memory.full >= 10.0 {
            return say(
                Tone::Error,
                "Out of memory",
                format!("every app stalled reclaiming memory {:.0}% of the last 10 s · {} available{swap}", p.memory.full, size(m.avail_kb)),
            );
        }
        if p.io.some >= 20.0 || p.memory.some >= 20.0 {
            let (what, v) = if p.io.some >= p.memory.some { ("the disk", p.io.some) } else { ("memory", p.memory.some) };
            return say(Tone::Warn, format!("Some apps are waiting on {what}"), format!("{v:.0}% of the last 10 s{swap}"));
        }
    }
    if m.total_kb > 0 && m.avail_kb < m.total_kb / 8 {
        return say(Tone::Warn, "Memory is almost full", format!("{} available{swap}", size(m.avail_kb)));
    }
    if let Some((i, o)) = s.swap_io
        && i + o >= 1024.0 * 1024.0
    {
        return say(Tone::Warn, format!("Swapping {}", rate(i + o)), "apps pause while their memory is read back from swap");
    }
    let cpu_wait = s.psi.map(|p| p.cpu.some);
    if cpu_wait.is_some_and(|w| w >= 50.0) || (cpu_wait.is_none() && cpu.is_some_and(|c| c >= 90.0)) {
        let detail = cpu_wait.map(|w| format!("tasks waited for a core {w:.0}% of the last 10 s")).unwrap_or_default();
        return say(Tone::Warn, "The CPU is saturated", detail);
    }
    let Some(cpu) = cpu else { return say(Tone::Info, "Measuring...", "") };
    let mut detail = format!("CPU {cpu:.0}%, memory {:.0}% used", pct(m.total_kb.saturating_sub(m.avail_kb), m.total_kb));
    if let Some(d) = s.busiest() {
        detail += &format!(", disk {:.0}% busy", d.busy);
    }
    say(Tone::Info, "No bottleneck", detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_lines() {
        let text = "cpu  10 0 5 80 5 0 0 0 0 0\ncpu0 5 0 2 40 3 0 0 0\ncpu1 5 0 3 40 2 0 0 0\nintr 1 2 3\n";
        let (total, cores) = parse_stat(text);
        assert_eq!(total, Some(CpuTimes { busy: 15, iowait: 5, total: 100 }));
        assert_eq!(cores.len(), 2);
        assert_eq!(parse_cpu_line("cpu  1 2 3"), None, "thiếu trường");
        assert_eq!(parse_cpu_line("cpu  1 2 3 4").unwrap().total, 10, "kernel cũ ít trường hơn");
        let d = CpuTimes { busy: 20, iowait: 9, total: 150 }.since(total.unwrap());
        assert_eq!((d.busy, d.iowait, d.total), (5, 4, 50));
        assert_eq!(CpuTimes::default().since(total.unwrap()).total, 0, "bộ đếm lùi: không tràn");
    }

    #[test]
    fn pressure_lines() {
        let io = "some avg10=70.12 avg60=40.00 avg300=10.00 total=123456\nfull avg10=56.30 avg60=30.00 avg300=8.00 total=99999\n";
        assert_eq!(parse_pressure(io), Some(Pressure { some: 70.12, full: 56.3 }));
        let old_cpu = "some avg10=3.50 avg60=2.00 avg300=1.00 total=1\n";
        assert_eq!(parse_pressure(old_cpu), Some(Pressure { some: 3.5, full: 0.0 }));
        assert_eq!(parse_pressure("rác"), None);
    }

    #[test]
    fn vmstat_diskstats_loadavg() {
        let vm = "nr_free_pages 1\npswpin 100\npswpout 200\npgmajfault 7\n";
        assert_eq!(parse_vmstat(vm), Some(VmStat { pswpin: 100, pswpout: 200, pgmajfault: 7 }));
        assert_eq!(parse_vmstat("pswpin 1\n"), None);
        let ds = "   8       0 sda 100 0 4000 0 50 0 2000 0 0 900 0\n   8       1 sda1 1 0 8 0 0 0 0 0 0 1 0\n 254 0 zram0 5 0 40 0 0 0 0 0 0 0 0\n";
        let disks = parse_diskstats(ds, &["sda".to_string()]);
        assert_eq!(disks, [DiskCounters { name: "sda".into(), read_sectors: 4000, write_sectors: 2000, io_ms: 900 }]);
        assert_eq!(parse_loadavg("14.76 9.12 4.00 3/900 1234\n"), Some(14.76));
    }

    #[test]
    fn fdinfo_of_i915_on_sandy_bridge_has_memory_only() {
        // HP ProBook (HD 3000, kernel 7.3): không có drm-engine-*, chỉ có bộ nhớ.
        let text = "pos:\t0\nflags:\t0100002\ndrm-driver:\ti915\ndrm-client-id:\t10\ndrm-pdev:\t0000:00:02.0\n\
                    drm-total-system0:\t181260 KiB\ndrm-shared-system0:\t96000 KiB\ndrm-active-system0:\t24 MiB\n\
                    drm-resident-system0:\t181260 KiB\ndrm-purgeable-system0:\t10652 KiB\ndrm-total-stolen-system0:\t0\n\
                    drm-resident-stolen-system0:\t0\n";
        let fd = parse_fdinfo(text).unwrap();
        assert_eq!(fd.client, ("0000:00:02.0".into(), 10));
        assert_eq!(fd.mem_kb, 181_260, "drm-resident-*, không cộng drm-total-*");
        assert!(fd.engines.is_empty());
        assert_eq!(parse_fdinfo("pos:\t0\nflags:\t02\nmnt_id:\t3\n"), None, "fd thường, không phải DRM");
    }

    #[test]
    fn gpu_busy_from_engine_time_and_cycles() {
        let a = parse_fdinfo("drm-client-id:\t1\ndrm-engine-render:\t1000000000 ns\ndrm-engine-copy:\t0 ns\ndrm-engine-capacity-video:\t2\n").unwrap();
        let b = parse_fdinfo("drm-client-id:\t1\ndrm-engine-render:\t1250000000 ns\ndrm-engine-copy:\t100000000 ns\n").unwrap();
        assert_eq!(a.engines.len(), 2, "capacity không phải thời gian");
        assert_eq!(gpu_busy(&a, &b, 1_000_000_000), Some(25.0), "engine bận nhất");
        // xe: chu kỳ của client trên chu kỳ của cả engine.
        let x0 = parse_fdinfo("drm-client-id:\t2\ndrm-cycles-rcs:\t100\ndrm-total-cycles-rcs:\t1000\n").unwrap();
        let x1 = parse_fdinfo("drm-client-id:\t2\ndrm-cycles-rcs:\t400\ndrm-total-cycles-rcs:\t2000\n").unwrap();
        assert_eq!(gpu_busy(&x0, &x1, 1), Some(30.0));
        assert_eq!(gpu_busy(&x0, &x0, 1), None, "đồng hồ không tiến");
        let mem = parse_fdinfo("drm-client-id:\t3\ndrm-memory-vram:\t2 MiB\ndrm-memory-gtt:\t1024 KiB\n").unwrap();
        assert_eq!(mem.mem_kb, 3 * 1024, "amdgpu cũ: drm-memory-*");
    }

    #[test]
    fn sizes_and_rates_read_naturally() {
        assert_eq!(size(1024 * 1024 * 4), "4.0 GB");
        assert_eq!(size(512 * 1024), "512 MB");
        assert_eq!(rate(0.0), "0 KB/s");
        assert_eq!(rate(850.0 * 1024.0), "850 KB/s");
        assert_eq!(rate(4.2 * 1024.0 * 1024.0), "4.2 MB/s");
        assert_eq!(rate(48.0 * 1024.0 * 1024.0), "48 MB/s");
    }

    #[test]
    fn history_keeps_sixty_seconds() {
        let mut h = History::default();
        let mut s = Stats { cpu: Some((10.0, 0.0)), ..Default::default() };
        for i in 0..70 {
            s.cpu = Some((i as f32, 0.0));
            h.push(&s);
        }
        assert_eq!(h.cpu.len(), HISTORY);
        assert_eq!((h.cpu.front(), h.cpu.back()), (Some(&10.0), Some(&69.0)));
        assert!(h.gpu.is_empty(), "không có số GPU thì không có mẫu");
    }

    fn mb(n: u64) -> u64 {
        n * 1024
    }

    /// Máy chạy được: không có gì đáng nói.
    fn calm() -> Stats {
        Stats {
            cpu: Some((12.0, 1.0)),
            mem: Mem { total_kb: mb(8000), avail_kb: mb(4000), free_kb: mb(2000), cache_kb: mb(2000), swap_total_kb: mb(8000), swap_used_kb: 0 },
            swap_io: Some((0.0, 0.0)),
            psi: Some(Psi::default()),
            disks: vec![DiskRate { name: "sda".into(), rotational: true, busy: 3.0, read: 0.0, write: 0.0 }],
            ..Default::default()
        }
    }

    #[test]
    fn the_verdict_names_the_disk_when_io_stalls_everything() {
        // Vụ 26-12-2026 trên desktop: CPU rảnh, I/O full 56%, swap 12 GB.
        let mut s = calm();
        s.psi = Some(Psi { io: Pressure { some: 70.0, full: 56.0 }, memory: Pressure { some: 20.0, full: 14.0 }, ..Default::default() });
        s.mem.swap_used_kb = mb(12 * 1024);
        s.swap_io = Some((30.0 * 1024.0 * 1024.0, 0.0));
        let v = verdict(&s);
        assert_eq!((v.tone, v.head.as_str()), (Tone::Error, "The disk is the bottleneck"));
        assert_eq!(v.detail, "every app stalled on I/O 56% of the last 10 s, CPU only 12% busy · 12.0 GB in swap (swapping 30 MB/s)");
    }

    #[test]
    fn the_verdict_goes_from_worst_to_mildest() {
        let head = |s: &Stats| {
            let v = verdict(s);
            (v.tone, v.head)
        };
        let mut s = calm();
        assert_eq!(verdict(&s), say(Tone::Info, "No bottleneck", "CPU 12%, memory 50% used, disk 3% busy"));
        s.psi = Some(Psi { memory: Pressure { some: 30.0, full: 12.0 }, ..Default::default() });
        assert_eq!(head(&s), (Tone::Error, "Out of memory".into()));
        s.psi = Some(Psi { io: Pressure { some: 25.0, full: 2.0 }, ..Default::default() });
        assert_eq!(verdict(&s), say(Tone::Warn, "Some apps are waiting on the disk", "25% of the last 10 s"));
        s.psi = Some(Psi::default());
        s.mem.avail_kb = mb(500);
        assert_eq!(verdict(&s), say(Tone::Warn, "Memory is almost full", "500 MB available"));
        s.mem.avail_kb = mb(4000);
        s.swap_io = Some((2.0 * 1024.0 * 1024.0, 0.0));
        assert_eq!(head(&s), (Tone::Warn, "Swapping 2.0 MB/s".into()));
        s.swap_io = None;
        s.psi = Some(Psi { cpu: Pressure { some: 60.0, full: 0.0 }, ..Default::default() });
        assert_eq!(verdict(&s), say(Tone::Warn, "The CPU is saturated", "tasks waited for a core 60% of the last 10 s"));
        // Kernel không có PSI: dựa vào %CPU.
        s.psi = None;
        s.cpu = Some((95.0, 0.0));
        assert_eq!(verdict(&s), say(Tone::Warn, "The CPU is saturated", ""));
        assert_eq!(head(&Stats::default()), (Tone::Info, "Measuring...".into()), "lần đọc đầu, chưa có tốc độ");
    }
}
