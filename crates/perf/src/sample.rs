//! Đọc bộ đếm của kernel cho các dòng CPU / Memory / Disk / GPU (phân tích chuỗi ở `system`). Chạy
//! trên luồng hỏi compositor, ngay sau mỗi lần trả lời (4 lần mỗi giây): không thêm luồng, không thêm
//! lần vẽ. Chỉ đọc /proc và /sys (kernel sinh ra, không đụng ổ đĩa); mỗi lần ~0,1 ms. GPU tìm một
//! lần lúc mở: i915 (thời gian ngủ RC6), amdgpu (`gpu_busy_percent`); driver khác thì không có dòng GPU.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::system::{self, Counters, GpuCounters};

enum GpuFiles {
    Rc6 { rc6: PathBuf, mhz: Option<PathBuf> },
    Busy(PathBuf),
}

pub struct Sampler {
    start: Instant,
    page_kb: u64,
    gpu: Option<GpuFiles>,
    buf: String,
}

impl Sampler {
    pub fn new() -> Self {
        // SAFETY: sysconf chỉ đọc một hằng số của hệ thống.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        Self { start: Instant::now(), page_kb: if page > 0 { page as u64 / 1024 } else { 4 }, gpu: find_gpu(), buf: String::new() }
    }

    pub fn read(&mut self) -> Counters {
        let mono = self.start.elapsed().as_secs_f64();
        let buf = &mut self.buf;
        let (cpu, cores) = text(buf, "/proc/stat").map(system::parse_stat).unwrap_or_default();
        let mem = text(buf, "/proc/meminfo").and_then(system::parse_meminfo);
        let swap_pages = text(buf, "/proc/vmstat").and_then(system::parse_vmstat_swap);
        let mem_stall_us = text(buf, "/proc/pressure/memory").and_then(system::parse_psi_some);
        let names = disk_names();
        let disks = text(buf, "/proc/diskstats").map(|t| system::parse_diskstats(t, &names)).unwrap_or_default();
        let gpu = match &self.gpu {
            Some(GpuFiles::Rc6 { rc6, mhz }) => {
                let mhz = mhz.as_ref().and_then(|p| number(buf, p)).map(|v| v as u32);
                number(buf, rc6).map(|rc6_ms| GpuCounters::Rc6 { rc6_ms, mhz })
            }
            Some(GpuFiles::Busy(p)) => number(buf, p).map(|v| GpuCounters::Busy { percent: v as u32 }),
            None => None,
        };
        Counters { mono, cpu, cores, mem, swap_pages, page_kb: self.page_kb, mem_stall_us, disks, gpu }
    }
}

/// Đọc cả tệp vào bộ đệm dùng lại (không cấp phát mỗi lần).
fn text(buf: &mut String, path: impl AsRef<Path>) -> Option<&str> {
    buf.clear();
    std::fs::File::open(path).ok()?.read_to_string(buf).ok()?;
    Some(buf)
}

fn number(buf: &mut String, path: &Path) -> Option<u64> {
    text(buf, path)?.trim().parse().ok()
}

/// Ổ đĩa thật: mục trong /sys/block có thiết bị (`device`); loop, zram, dm, md không có.
fn disk_names() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/sys/block") else { return Vec::new() };
    dir.flatten().filter(|e| e.path().join("device").exists()).filter_map(|e| e.file_name().into_string().ok()).collect()
}

/// Card đồ hoạ đầu tiên có driver đọc được (card0, card1… theo thứ tự).
fn find_gpu() -> Option<GpuFiles> {
    let mut cards: Vec<PathBuf> = std::fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("card") && !n.contains('-')))
        .map(|e| e.path())
        .collect();
    cards.sort();
    cards.into_iter().find_map(|card| {
        let driver = std::fs::read_link(card.join("device/driver")).ok()?;
        let first = |paths: &[&str]| paths.iter().map(|p| card.join(p)).find(|p| p.exists());
        match driver.file_name()?.to_str()? {
            "i915" => Some(GpuFiles::Rc6 {
                rc6: first(&["gt/gt0/rc6_residency_ms", "power/rc6_residency_ms"])?,
                mhz: first(&["gt/gt0/rps_act_freq_mhz", "gt_act_freq_mhz"]),
            }),
            "amdgpu" => first(&["device/gpu_busy_percent"]).map(GpuFiles::Busy),
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_machine() {
        let mut s = Sampler::new();
        let c = s.read();
        assert!(c.cpu.is_some() && !c.cores.is_empty(), "/proc/stat");
        assert!(c.mem.is_some_and(|m| m.total_kb > 0), "/proc/meminfo");
        assert!(c.page_kb >= 4);
        assert!(s.read().mono > c.mono, "đồng hồ tiến");
    }
}
