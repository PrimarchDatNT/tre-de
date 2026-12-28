//! Đọc số liệu cho cửa sổ (chỉ Linux; phân tích chuỗi ở `proc`, `sys`). Mỗi giây một lần, chỉ khi cửa sổ
//! đang mở: bản chạy chờ (`--standby`) không đọc gì.
//!
//! Đọc gì, tốn bao nhiêu (đo 26-12-2026, 215 tiến trình trên HP i5-2450M / 401 trên desktop):
//! - cả máy: /proc/stat, meminfo, vmstat, diskstats, loadavg, pressure/*, và sysfs của GPU (i915: thời
//!   gian ngủ RC6 và tần số; xe: thời gian nghỉ; amdgpu: `gpu_busy_percent`, VRAM). Ai cũng đọc được.
//! - mỗi tiến trình: stat (như trước), status (chủ, VmSwap, pid namespace) ~3 / 2,4 ms;
//!   io (đọc / ghi ổ, chỉ tiến trình của mình) thêm ~2 / 0,4 ms.
//! - GPU của từng tiến trình: fdinfo DRM của tiến trình của mình. Tìm fd nào là /dev/dri phải đọc hết
//!   các fd (~11 ms trên HP cho mọi tiến trình), nên mỗi tiến trình chỉ dò lại 5 giây một lần, tối đa
//!   [`DRM_SCANS`] tiến trình mỗi giây; giữa hai lần dò chỉ đọc fdinfo của fd đã biết.
//!   i915 của HD 3000 (HP) chỉ báo bộ nhớ, không báo thời gian bận (`drm-engine-*` có từ Gen8 trở lên).
//!   i915 PMU (bận từng engine của cả máy) cần CAP_PERFMON hay perf_event_paranoid ≤ 0 (cả hai máy
//!   đang là 2): không dùng.
//!
//! Dòng lệnh và cgroup (tên đầy đủ, script, Waydroid / container) đọc trên luồng riêng một lần cho mỗi
//! tiến trình: cmdline chờ khoá bộ nhớ của tiến trình đó, cgroup chờ `cgroup_mutex`.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use crate::proc::{self, Gpu, Proc, Row, Tag, owned_by};
use crate::sys::{self, CpuTimes, DiskCounters, DiskRate, DrmFd, GpuStat, Psi, Stats, VmStat};

/// (pid, lúc bắt đầu): nhận ra đúng một tiến trình.
pub type Key = (i32, u64);

/// Số tiến trình chờ luồng đọc dòng lệnh (lần mở đầu có cả trăm). Luồng đó kẹt thì hàng chờ đầy,
/// tiến trình mới hiện comm, bộ nhớ không phình.
const INFO_QUEUE: usize = 1024;

/// Dò lại fd /dev/dri của một tiến trình sau chừng này.
const DRM_RESCAN: Duration = Duration::from_secs(5);
/// Số tiến trình dò fd mỗi lần đọc.
const DRM_SCANS: usize = 48;

/// Đọc và phân tích /proc/<pid>/stat (đọc thô rồi đổi lossy: comm bị kernel cắt giữa một ký tự
/// UTF-8 vẫn đọc được).
pub fn read_stat(path: &Path, page_kb: u64) -> Option<proc::Stat> {
    let raw = std::fs::read(path).ok()?;
    proc::parse_stat(&String::from_utf8_lossy(&raw), page_kb)
}

/// `pid` vẫn là tiến trình bắt đầu lúc `start` (chưa chết rồi pid được cấp cho tiến trình khác).
pub fn same_process(pid: i32, start: u64) -> bool {
    read_stat(Path::new(&format!("/proc/{pid}/stat")), 4).is_some_and(|s| s.start == start)
}

/// Mọi tiến trình lúc này (trừ luồng của kernel: không phải chương trình, không kết thúc được).
/// Chỉ đọc /proc/<pid>/stat: kernel trả ngay, không chờ khoá bộ nhớ của tiến trình nào.
pub fn read_all(page_kb: u64) -> Vec<proc::Stat> {
    let Ok(rd) = std::fs::read_dir("/proc") else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| read_stat(&e.path().join("stat"), page_kb))
        .filter(|st| !st.is_kernel_thread())
        .collect()
}

/// Đọc cả tệp vào bộ đệm dùng lại.
fn text(buf: &mut String, path: impl AsRef<Path>) -> Option<&str> {
    buf.clear();
    std::fs::File::open(path).ok()?.read_to_string(buf).ok()?;
    Some(buf)
}

fn number(buf: &mut String, path: &Path) -> Option<u64> {
    text(buf, path)?.trim().parse().ok()
}

/// Những gì luồng đọc dòng lệnh tìm ra cho một tiến trình.
#[derive(Clone, Debug, Default, PartialEq)]
struct Info {
    /// Tên hiện (tên đầy đủ, tên script, hay chính comm).
    name: String,
    /// Tên là tên script: chữ phụ ghi trình thông dịch.
    script: bool,
    tag: Tag,
}

/// Yêu cầu: tiến trình, comm lúc hỏi.
type Ask = (Key, String);
/// Kết quả: tiến trình, comm lúc hỏi, thông tin.
type Got = (Key, String, Info);

/// Tiến trình cần đọc dòng lệnh / cgroup: comm bị cắt 15 byte, trình thông dịch (tên script),
/// lxc-start / dnsmasq (của Waydroid?), hay nằm trong pid namespace khác (container, sandbox).
fn needs_info(comm: &str, ns_depth: usize) -> bool {
    comm.len() >= 15 || proc::interpreter(comm) || matches!(comm, "lxc-start" | "dnsmasq") || ns_depth > 1
}

/// Luồng đọc dòng lệnh và cgroup. Tạo trước khi khoá bộ nhớ (mlockall): ngăn xếp nhỏ để phần bị khoá
/// theo nó nhỏ. Không tạo được luồng thì không có tên đầy đủ, không nhận ra Waydroid (hiện comm).
fn spawn_info_reader() -> (SyncSender<Ask>, Receiver<Got>) {
    let (ask, asked) = mpsc::sync_channel::<Ask>(INFO_QUEUE);
    let (tell, got) = mpsc::channel::<Got>();
    let reader = move || {
        for ((pid, start), comm) in asked {
            let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default();
            // Đọc xong mà pid vẫn là tiến trình đó thì dòng lệnh là của nó (pid chỉ được cấp lại sau
            // khi tiến trình cũ chết).
            let info = if same_process(pid, start) {
                let script = proc::script_name(&comm, &cmdline);
                let name = script.clone().or_else(|| proc::full_name(&comm, &cmdline)).unwrap_or_else(|| comm.clone());
                Info { name, script: script.is_some(), tag: proc::classify(&comm, &cmdline, &cgroup) }
            } else {
                Info { name: comm.clone(), ..Info::default() }
            };
            if tell.send(((pid, start), comm, info)).is_err() {
                return;
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("cmdline".into()).stack_size(256 * 1024).spawn(reader) {
        eprintln!("tre-taskman: không tạo được luồng đọc tên ({e}), chỉ hiện comm");
    }
    (ask, got)
}

/// Tệp sysfs của GPU, tìm một lần lúc mở.
enum GpuFiles {
    /// Thời gian GPU nghỉ (ms): i915 RC6, xe gtidle. Phần còn lại là lúc GPU thức (đang hay vừa làm việc).
    Idle { idle: PathBuf, act: Option<PathBuf>, max: Option<u32> },
    /// amdgpu: phần trăm bận do driver tính, và VRAM (byte).
    Busy { busy: PathBuf, vram_used: Option<PathBuf>, vram_total: Option<u64> },
}

/// Card đồ hoạ đầu tiên có bộ đếm đọc được (card0, card1… theo thứ tự), và tên driver của nó; không có
/// card nào có bộ đếm thì driver của card đầu.
fn find_gpu() -> (Option<String>, Option<GpuFiles>) {
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else { return (None, None) };
    let mut cards: Vec<PathBuf> = dir
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("card") && !n.contains('-')))
        .map(|e| e.path())
        .collect();
    cards.sort();
    let mut buf = String::new();
    let mut first_driver = None;
    for card in cards {
        let Some(driver) = std::fs::read_link(card.join("device/driver")).ok().and_then(|d| d.file_name()?.to_str().map(String::from)) else {
            continue;
        };
        first_driver.get_or_insert_with(|| driver.clone());
        let first = |paths: &[&str]| paths.iter().map(|p| card.join(p)).find(|p| p.exists());
        let files = match driver.as_str() {
            "i915" => first(&["gt/gt0/rc6_residency_ms", "power/rc6_residency_ms"]).map(|idle| GpuFiles::Idle {
                idle,
                act: first(&["gt/gt0/rps_act_freq_mhz", "gt_act_freq_mhz"]),
                max: first(&["gt/gt0/rps_RP0_freq_mhz", "gt_RP0_freq_mhz"]).and_then(|p| number(&mut buf, &p)).map(|v| v as u32),
            }),
            "xe" => first(&["device/tile0/gt0/gtidle/idle_residency_ms"]).map(|idle| GpuFiles::Idle {
                idle,
                act: first(&["device/tile0/gt0/freq0/act_freq"]),
                max: first(&["device/tile0/gt0/freq0/rp0_freq"]).and_then(|p| number(&mut buf, &p)).map(|v| v as u32),
            }),
            "amdgpu" => first(&["device/gpu_busy_percent"]).map(|busy| GpuFiles::Busy {
                busy,
                vram_used: first(&["device/mem_info_vram_used"]),
                vram_total: first(&["device/mem_info_vram_total"]).and_then(|p| number(&mut buf, &p)),
            }),
            _ => None,
        };
        if files.is_some() {
            return (Some(driver), files);
        }
    }
    (first_driver, None)
}

/// Ổ đĩa thật: mục trong /sys/block có thiết bị (`device`); loop, zram, dm, md không có. Kèm cờ ổ quay.
fn find_disks() -> Vec<(String, bool)> {
    let Ok(dir) = std::fs::read_dir("/sys/block") else { return Vec::new() };
    let mut buf = String::new();
    let mut disks: Vec<(String, bool)> = dir
        .flatten()
        .filter(|e| e.path().join("device").exists())
        .filter_map(|e| {
            let rotational = number(&mut buf, &e.path().join("queue/rotational")) == Some(1);
            Some((e.file_name().into_string().ok()?, rotational))
        })
        .collect();
    disks.sort();
    disks
}

/// uid → tên người dùng, từ /etc/passwd (đọc một lần lúc mở, trước khi khoá bộ nhớ).
fn read_users() -> HashMap<u32, String> {
    let text = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            let uid = f.nth(1)?.parse().ok()?;
            Some((uid, name.to_string()))
        })
        .collect()
}

/// GPU của một tiến trình: fd /dev/dri đã biết, lúc dò, và lần đọc fdinfo trước (tính %bận).
#[derive(Default)]
struct Drm {
    fds: Vec<u32>,
    scanned: Option<Instant>,
    prev: Vec<DrmFd>,
}

/// Lượt dò fd: mỗi lần đọc dò tối đa [`DRM_SCANS`] tiến trình theo thứ tự pid (thứ tự của /proc), lần sau
/// dò tiếp từ chỗ dừng. Lần nào cũng dò từ pid nhỏ nhất thì đủ khoảng DRM_SCANS × 5 tiến trình tới hạn
/// dò lại là pid lớn hơn không bao giờ tới lượt.
#[derive(Default)]
struct ScanTurn {
    /// pid dò gần nhất trong vòng này.
    after: i32,
    left: usize,
}

impl ScanTurn {
    /// Vào một lần đọc. Lần trước còn dư lượt là đã đi hết danh sách: vòng mới từ đầu.
    fn begin(&mut self) {
        if self.left > 0 {
            self.after = 0;
        }
        self.left = DRM_SCANS;
    }

    /// `pid` (đã tới hạn dò) có được dò trong lần đọc này không.
    fn take(&mut self, pid: i32) -> bool {
        if self.left == 0 || pid <= self.after {
            return false;
        }
        (self.after, self.left) = (pid, self.left - 1);
        true
    }
}

/// Các fd của `pid` trỏ vào /dev/dri (client DRM).
fn drm_fds(pid: i32) -> Vec<u32> {
    let Ok(dir) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { return Vec::new() };
    dir.flatten()
        .filter(|e| std::fs::read_link(e.path()).is_ok_and(|t| t.starts_with("/dev/dri/")))
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect()
}

pub struct Sampler {
    page_kb: u64,
    pub my_uid: u32,
    users: HashMap<u32, String>,
    buf: String,
    last: Option<Instant>,
    cpu: Option<CpuTimes>,
    /// Tick của cả máy giữa hai lần đọc gần nhất (mẫu số của %CPU từng tiến trình).
    cpu_total_delta: u64,
    cores: Vec<CpuTimes>,
    vm: Option<VmStat>,
    disks: Vec<(String, bool)>,
    disk_prev: Vec<DiskCounters>,
    gpu_driver: Option<String>,
    gpu_files: Option<GpuFiles>,
    gpu_idle: Option<u64>,
    ticks: HashMap<Key, u64>,
    io: HashMap<Key, (u64, u64)>,
    drm: HashMap<Key, Drm>,
    scans: ScanTurn,
    /// Thông tin của luồng đọc dòng lệnh, theo tiến trình: (comm lúc hỏi, kết quả khi xong). Mỗi tiến
    /// trình chỉ hỏi một lần.
    infos: HashMap<Key, (String, Option<Info>)>,
    ask: SyncSender<Ask>,
    got: Receiver<Got>,
}

impl Sampler {
    /// Tìm GPU, đọc danh sách người dùng và tạo luồng đọc dòng lệnh. Gọi trước khi khoá bộ nhớ.
    pub fn new(page_kb: u64) -> Self {
        let (ask, got) = spawn_info_reader();
        let (gpu_driver, gpu_files) = find_gpu();
        Sampler {
            page_kb,
            // An toàn: getuid không nhận con trỏ nào, luôn thành công.
            my_uid: unsafe { libc::getuid() },
            users: read_users(),
            buf: String::with_capacity(16 * 1024),
            last: None,
            cpu: None,
            cpu_total_delta: 0,
            cores: Vec::new(),
            vm: None,
            disks: Vec::new(),
            disk_prev: Vec::new(),
            gpu_driver,
            gpu_files,
            gpu_idle: None,
            ticks: HashMap::new(),
            io: HashMap::new(),
            drm: HashMap::new(),
            scans: ScanTurn::default(),
            infos: HashMap::new(),
            ask,
            got,
        }
    }

    /// Quên các lần đọc trước (cửa sổ đóng): lần mở sau tính tốc độ từ đầu. Tên đã đọc thì giữ.
    pub fn reset(&mut self) {
        self.last = None;
        self.cpu = None;
        self.cores.clear();
        self.vm = None;
        self.disk_prev.clear();
        self.gpu_idle = None;
        self.ticks.clear();
        self.io.clear();
        self.drm.clear();
        self.scans = ScanTurn::default();
    }

    /// Tên người dùng của `uid` ("root", "datnt"; không có trong /etc/passwd thì "uid 10057").
    pub fn user(&self, uid: u32) -> String {
        self.users.get(&uid).cloned().unwrap_or_else(|| format!("uid {uid}"))
    }

    /// Đọc một lần: số liệu cả máy và mọi tiến trình. Tốc độ tính từ lần đọc trước.
    pub fn sample(&mut self) -> (Stats, Vec<Row>) {
        let now = Instant::now();
        let dt = self.last.map(|t| now.duration_since(t).as_secs_f64()).filter(|d| *d > 0.0);
        self.last = Some(now);
        let mut stats = self.machine(dt);
        let total_ticks = stats.cpu.map(|_| self.cpu_total_delta).unwrap_or(0);
        let rows = self.processes(dt, total_ticks, now, &mut stats);
        (stats, rows)
    }
}

/// Phần đọc cả máy.
impl Sampler {
    fn machine(&mut self, dt: Option<f64>) -> Stats {
        let mut s = Stats::default();
        let (cpu, cores) = text(&mut self.buf, "/proc/stat").map(sys::parse_stat).unwrap_or_default();
        s.threads = cores.len();
        self.cpu_total_delta = 0;
        if let (Some(a), Some(b)) = (self.cpu, cpu) {
            let d = b.since(a);
            self.cpu_total_delta = d.total;
            s.cpu = Some((sys::pct(d.busy, d.total), sys::pct(d.iowait, d.total)));
        }
        if self.cores.len() == cores.len() {
            s.cores = self.cores.iter().zip(&cores).map(|(a, b)| b.since(*a)).map(|d| sys::pct(d.busy, d.total)).collect();
        }
        (self.cpu, self.cores) = (cpu, cores);

        if let Some(m) = text(&mut self.buf, "/proc/meminfo").and_then(proc::parse_meminfo) {
            s.mem = m;
        }
        s.load = text(&mut self.buf, "/proc/loadavg").and_then(sys::parse_loadavg);
        let vm = text(&mut self.buf, "/proc/vmstat").and_then(sys::parse_vmstat);
        if let (Some(a), Some(b), Some(dt)) = (self.vm, vm, dt) {
            let page = (self.page_kb * 1024) as f64;
            let per_s = |x: u64, y: u64| y.saturating_sub(x) as f64 / dt;
            s.swap_io = Some((per_s(a.pswpin, b.pswpin) * page, per_s(a.pswpout, b.pswpout) * page));
            s.majflt = Some(per_s(a.pgmajfault, b.pgmajfault));
        }
        self.vm = vm;

        // Tìm lại mỗi lần (~0,03 ms, chỉ đọc sysfs): bản chạy chờ sống cả phiên, ổ USB cắm lúc nào cũng phải thấy.
        self.disks = find_disks();
        let names: Vec<String> = self.disks.iter().map(|d| d.0.clone()).collect();
        let disks = text(&mut self.buf, "/proc/diskstats").map(|t| sys::parse_diskstats(t, &names)).unwrap_or_default();
        if let Some(dt) = dt {
            for now in &disks {
                let Some(before) = self.disk_prev.iter().find(|d| d.name == now.name) else { continue };
                let bytes = |a: u64, b: u64| b.saturating_sub(a) as f64 * 512.0 / dt;
                s.disks.push(DiskRate {
                    name: now.name.clone(),
                    rotational: self.disks.iter().any(|(n, rot)| *n == now.name && *rot),
                    busy: ((now.io_ms.saturating_sub(before.io_ms)) as f64 / (dt * 1000.0) * 100.0).clamp(0.0, 100.0) as f32,
                    read: bytes(before.read_sectors, now.read_sectors),
                    write: bytes(before.write_sectors, now.write_sectors),
                });
            }
        }
        self.disk_prev = disks;

        let psi = |buf: &mut String, f: &str| text(buf, format!("/proc/pressure/{f}")).and_then(sys::parse_pressure);
        if let (Some(cpu), Some(memory), Some(io)) = (psi(&mut self.buf, "cpu"), psi(&mut self.buf, "memory"), psi(&mut self.buf, "io")) {
            s.psi = Some(Psi { cpu, memory, io });
        }
        s.gpu = self.gpu(dt);
        s
    }

    fn gpu(&mut self, dt: Option<f64>) -> GpuStat {
        let mut g = GpuStat { driver: self.gpu_driver.clone(), ..GpuStat::default() };
        match &self.gpu_files {
            Some(GpuFiles::Idle { idle, act, max }) => {
                let now = number(&mut self.buf, idle);
                if let (Some(a), Some(b), Some(dt)) = (self.gpu_idle, now, dt) {
                    let asleep = b.saturating_sub(a) as f64 / (dt * 1000.0) * 100.0;
                    g.active = Some((100.0 - asleep).clamp(0.0, 100.0) as f32);
                }
                self.gpu_idle = now;
                let act = act.as_ref().and_then(|p| number(&mut self.buf, p));
                g.mhz = act.zip(*max).map(|(a, m)| (a as u32, m));
            }
            Some(GpuFiles::Busy { busy, vram_used, vram_total }) => {
                g.active = number(&mut self.buf, busy).map(|v| v.min(100) as f32);
                let used = vram_used.as_ref().and_then(|p| number(&mut self.buf, p));
                g.vram = used.zip(*vram_total).map(|(u, t)| (u / 1024, t / 1024));
            }
            None => {}
        }
        g
    }
}

/// Phần đọc từng tiến trình.
impl Sampler {
    fn processes(&mut self, dt: Option<f64>, total_ticks: u64, now: Instant, stats: &mut Stats) -> Vec<Row> {
        // Thông tin luồng đọc dòng lệnh đã đọc xong từ lần trước (không chờ).
        while let Ok((key, comm, info)) = self.got.try_recv() {
            if let Some(entry) = self.infos.get_mut(&key).filter(|e| e.0 == comm) {
                entry.1 = Some(info);
            }
        }
        let all = read_all(self.page_kb);
        let mut rows = Vec::with_capacity(all.len());
        let mut ticks = HashMap::with_capacity(all.len());
        let mut io = HashMap::new();
        let mut drm = HashMap::new();
        let mut infos = HashMap::new();
        self.scans.begin();
        let mut clients: HashSet<(String, u64)> = HashSet::new();
        let mut apps_kb = None::<u64>;
        let dt_ns = dt.map(|d| (d * 1e9) as u64);
        for st in all {
            let key = (st.pid, st.start);
            let status = text(&mut self.buf, format!("/proc/{}/status", st.pid)).and_then(proc::parse_status);
            let uids = status.map(|s| s.uids);
            let mine = uids.is_some_and(|u| owned_by(u, self.my_uid));

            // Tên đầy đủ, script, Waydroid / container: hỏi luồng đọc dòng lệnh một lần cho mỗi tiến
            // trình; chưa có thì hiện comm. Hàng chờ đầy (luồng đó đang kẹt) thì lần đọc sau hỏi lại.
            let info = if needs_info(&st.comm, status.map_or(1, |s| s.ns_depth)) {
                let entry = match self.infos.remove(&key) {
                    Some(e) if e.0 == st.comm => Some(e),
                    _ => self.ask.try_send((key, st.comm.clone())).ok().map(|()| (st.comm.clone(), None)),
                };
                let info = entry.as_ref().and_then(|e| e.1.clone());
                if let Some(e) = entry {
                    infos.insert(key, e);
                }
                info
            } else {
                None
            };

            let cpu = proc::cpu_percent(st.ticks.saturating_sub(self.ticks.get(&key).copied().unwrap_or(st.ticks)), total_ticks);
            ticks.insert(key, st.ticks);

            let mut row_io = None;
            if mine && let Some(now_io) = text(&mut self.buf, format!("/proc/{}/io", st.pid)).and_then(proc::parse_io) {
                if let (Some(prev), Some(dt)) = (self.io.get(&key), dt) {
                    row_io = Some((now_io.0.saturating_sub(prev.0) as f64 / dt, now_io.1.saturating_sub(prev.1) as f64 / dt));
                }
                io.insert(key, now_io);
            }

            let mut gpu = None;
            if mine {
                let mut d = self.drm.remove(&key).unwrap_or_default();
                if d.scanned.is_none_or(|t| now.duration_since(t) >= DRM_RESCAN) && self.scans.take(st.pid) {
                    d.fds = drm_fds(st.pid);
                    d.scanned = Some(now);
                }
                gpu = self.drm_use(st.pid, &mut d, dt_ns, &mut clients, &mut apps_kb);
                if d.scanned.is_some() {
                    drm.insert(key, d);
                }
            }

            let (name, script, tag) = match info {
                Some(i) => (i.name, i.script, i.tag),
                None => (st.comm.clone(), false, Tag::None),
            };
            let owner = uids.filter(|_| !mine).map(|u| self.user(u.0));
            let note = proc::note(script.then_some(st.comm.as_str()), &tag, owner.as_deref());
            let swap_kb = status.map_or(0, |s| s.swap_kb);
            let p = Proc { pid: st.pid, comm: name, state: st.state, rss_kb: st.rss_kb, swap_kb, ticks: st.ticks, start: st.start, uids, note, tag };
            rows.push(Row { proc: p, cpu, io: row_io, gpu });
        }
        self.ticks = ticks;
        self.io = io;
        self.drm = drm;
        self.infos = infos;
        stats.gpu.apps_kb = apps_kb;
        stats.top_swap = rows.iter().filter(|r| r.proc.swap_kb > 0).max_by_key(|r| r.proc.swap_kb).map(|r| (r.proc.comm.clone(), r.proc.swap_kb));
        rows
    }

    /// GPU của tiến trình `pid` qua các fd đã biết `d.fds`: %bận (so với lần đọc trước), bộ nhớ. Client
    /// chung của nhiều fd / tiến trình chỉ cộng một lần vào `apps_kb`. fd đã đóng thì dò lại lần sau.
    fn drm_use(&mut self, pid: i32, d: &mut Drm, dt_ns: Option<u64>, clients: &mut HashSet<(String, u64)>, apps_kb: &mut Option<u64>) -> Option<Gpu> {
        if d.fds.is_empty() {
            return None;
        }
        let mut now: Vec<DrmFd> = Vec::new();
        for fd in &d.fds {
            let Some(info) = text(&mut self.buf, format!("/proc/{pid}/fdinfo/{fd}")).and_then(sys::parse_fdinfo) else { continue };
            if !now.iter().any(|c| c.client == info.client) {
                now.push(info);
            }
        }
        if now.is_empty() {
            d.scanned = None;
            d.prev.clear();
            return None;
        }
        let mut busy: Option<f32> = None;
        for c in &now {
            if let (Some(prev), Some(dt)) = (d.prev.iter().find(|p| p.client == c.client), dt_ns)
                && let Some(b) = sys::gpu_busy(prev, c, dt)
            {
                busy = Some(busy.map_or(b, |x| x.max(b)));
            }
            if clients.insert(c.client.clone()) {
                *apps_kb = Some(apps_kb.unwrap_or(0) + c.mem_kb);
            }
        }
        let mem_kb = now.iter().map(|c| c.mem_kb).sum();
        d.prev = now;
        Some(Gpu { busy, mem_kb })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 400 tiến trình, đọc mỗi giây: ai cũng tới lượt dò, không giây nào dò quá số cho phép.
    #[test]
    fn every_process_gets_its_gpu_scan() {
        let mut turn = ScanTurn::default();
        let mut scanned: HashMap<i32, u64> = HashMap::new();
        for second in 0..30 {
            turn.begin();
            let due: Vec<i32> = (1..=400).filter(|p| scanned.get(p).is_none_or(|at| second - at >= DRM_RESCAN.as_secs())).collect();
            let done: Vec<i32> = due.into_iter().filter(|&p| turn.take(p)).collect();
            assert!(done.len() <= DRM_SCANS);
            scanned.extend(done.into_iter().map(|p| (p, second)));
        }
        assert_eq!(scanned.len(), 400);
        assert!(scanned.values().all(|&at| at >= 18), "có tiến trình hơn 11 giây chưa dò lại");
    }

    /// Mở lại cửa sổ (bản chạy chờ đọc thử trước đó đã dùng hết lượt): dò lại từ pid nhỏ nhất.
    #[test]
    fn reset_starts_the_gpu_scan_over() {
        let mut s = Sampler::new(4);
        s.scans = ScanTurn { after: 500, left: 0 };
        s.reset();
        s.scans.begin();
        assert!(s.scans.take(1));
    }

    /// Đọc máy đang chạy test: phải ra số cả máy, thấy chính tiến trình test với chủ là mình.
    #[test]
    fn reads_this_machine() {
        let mut s = Sampler::new(4);
        let (first, rows) = s.sample();
        assert!(first.mem.total_kb > 0, "/proc/meminfo");
        assert!(first.threads > 0, "/proc/stat");
        assert!(first.cpu.is_none(), "lần đầu chưa có tốc độ");
        let me = std::process::id() as i32;
        let mine = rows.iter().find(|r| r.proc.pid == me).expect("thấy chính mình");
        assert_eq!(mine.proc.uids.map(|u| u.0), Some(s.my_uid));
        assert!(mine.proc.note.is_empty(), "của mình, không phải script: không có chữ phụ");
        std::thread::sleep(Duration::from_millis(50));
        s.disks.clear(); // ổ cắm sau khi chương trình mở: danh sách cũ chưa có nó
        let (second, rows) = s.sample();
        assert!(second.cpu.is_some() && second.swap_io.is_some());
        assert_eq!(second.disks.len(), find_disks().len());
        assert!(rows.iter().find(|r| r.proc.pid == me).is_some_and(|r| r.io.is_some()), "/proc/self/io của mình đọc được");
    }

    #[test]
    fn only_some_processes_need_their_command_line() {
        assert!(needs_info("telegram-deskto", 1));
        assert!(needs_info("python3", 1));
        assert!(needs_info("lxc-start", 1));
        assert!(needs_info("surfaceflinger", 2), "Android trong Waydroid");
        assert!(!needs_info("brave", 1));
    }
}
