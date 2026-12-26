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
    /// MemFree: chưa dùng vào việc gì, kể cả làm bộ nhớ đệm.
    pub free_kb: u64,
    /// Buffers + Cached + SReclaimable: bộ nhớ đệm file (cột buff/cache của `free`).
    pub cache_kb: u64,
    pub swap_total_kb: u64,
    pub swap_used_kb: u64,
}

/// Tiến trình thuộc phần nào đáng chú ý: chữ phụ sau tên, và cách kết thúc nó (xem `kill::plan`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Tag {
    #[default]
    None,
    /// Một phần của Waydroid (Android trong container LXC).
    Waydroid(Waydroid),
    /// Trong một container khác: "Flatpak", "Docker", "Podman", "LXC tên".
    Container(String),
}

/// Vai của một tiến trình trong Waydroid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waydroid {
    /// Tiến trình Android trong container (cgroup `lxc.payload.waydroid`). Chạy bằng uid của Android:
    /// app là 10xxx (người dùng khác), nhưng `system` (system_server, surfaceflinger, HAL đồ hoạ) là
    /// uid 1000, trùng người dùng đầu tiên của máy: kernel cho kết thúc, mà kết thúc là Android tự khởi
    /// động lại nửa chừng.
    Android,
    /// Phần chạy trên máy cho container (root): dịch vụ `waydroid container`, lxc-start, dnsmasq của waydroid0.
    Host,
    /// `waydroid session start` (hay `first-launch`, `show-full-ui`) của người dùng: nhận SIGTERM thì nó
    /// dừng container (`session_manager.py`), tức là dừng cả Waydroid.
    Session,
    /// Lệnh waydroid khác (`waydroid app launch`…): kết thúc như thường.
    Tool,
}

/// Một tiến trình trong danh sách.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: i32,
    /// Tên hiện: comm của kernel (tối đa 15 byte), dài hơn thì lấy từ dòng lệnh (xem
    /// [`full_name`]), trình thông dịch thì tên script (xem [`script_name`]).
    pub comm: String,
    /// Ký tự trạng thái: R chạy, S ngủ, D chờ đĩa, Z thây ma…
    pub state: char,
    /// Bộ nhớ thật đang chiếm (KB).
    pub rss_kb: u64,
    /// Phần bộ nhớ của nó đang nằm trong swap (VmSwap, KB).
    pub swap_kb: u64,
    /// Thời gian CPU đã dùng (tick, utime + stime) để tính %CPU giữa hai lần đọc.
    pub ticks: u64,
    /// Lúc tiến trình bắt đầu (tick kể từ khi máy khởi động). Cùng `pid` thì nhận ra đúng tiến
    /// trình: pid bị dùng lại cho tiến trình mới thì `start` khác.
    pub start: u64,
    /// Chủ: uid thật và uid lưu (saved) của nó. `None`: chưa đọc được.
    pub uids: Option<(u32, u32)>,
    /// Chữ phụ sau tên: trình thông dịch, container, chủ khác mình ("python3 · Waydroid · root").
    pub note: String,
    pub tag: Tag,
}

impl Proc {
    /// Tiến trình của chính mình, chưa biết gì thêm (bản xem trước, test).
    pub fn new(pid: i32, comm: &str, state: char, rss_kb: u64) -> Self {
        Proc { pid, comm: comm.into(), state, rss_kb, swap_kb: 0, ticks: 0, start: 0, uids: None, note: String::new(), tag: Tag::None }
    }
}

/// Mình (`me`: uid thật = uid hiệu lực) gửi tín hiệu được cho tiến trình có uid thật / uid lưu `uids`
/// không: như kiểm tra của kill(2) (`kill_ok_by_cred`), tiến trình chạy bằng setuid mà mình mở vẫn là của mình.
pub fn owned_by(uids: (u32, u32), me: u32) -> bool {
    uids.0 == me || uids.1 == me
}

/// GPU một tiến trình đang dùng (từ fdinfo DRM).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gpu {
    /// Phần trăm bận (engine bận nhất); `None`: driver không báo (i915 đời cũ như HD 3000).
    pub busy: Option<f32>,
    /// Bộ nhớ GPU nó giữ (KB).
    pub mem_kb: u64,
}

/// Một dòng của danh sách: tiến trình và tốc độ tính giữa hai lần đọc.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub proc: Proc,
    /// %CPU (xem [`cpu_percent`]).
    pub cpu: f32,
    /// Đọc / ghi ổ (byte/giây, /proc/<pid>/io); `None`: không đọc được (tiến trình của người khác,
    /// hay lần đọc đầu).
    pub io: Option<(f64, f64)>,
    /// GPU; `None`: không mở GPU, hay không đọc được.
    pub gpu: Option<Gpu>,
}

impl Row {
    #[cfg(test)]
    pub fn new(proc: Proc, cpu: f32) -> Self {
        Row { proc, cpu, io: None, gpu: None }
    }

    /// Đọc + ghi (byte/giây), không đọc được là -1 (xếp cuối khi sắp theo ổ đĩa).
    pub fn disk(&self) -> f64 {
        self.io.map_or(-1.0, |(r, w)| r + w)
    }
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
    let (mut free, mut cache) = (0, 0);
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let n = v.split_whitespace().next().and_then(|n| n.parse::<u64>().ok());
        match k {
            "MemTotal" => total = n,
            "MemAvailable" => avail = n,
            "SwapTotal" => swap_total = n,
            "SwapFree" => swap_free = n,
            "MemFree" => free = n.unwrap_or(0),
            "Buffers" | "Cached" | "SReclaimable" => cache += n.unwrap_or(0),
            _ => {}
        }
    }
    let swap_total_kb = swap_total?;
    Some(Mem { total_kb: total?, avail_kb: avail?, free_kb: free, cache_kb: cache, swap_total_kb, swap_used_kb: swap_total_kb.saturating_sub(swap_free?) })
}

/// Phần cần của /proc/<pid>/status.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    /// uid thật và uid lưu (saved).
    pub uids: (u32, u32),
    /// VmSwap (KB); luồng kernel, thây ma không có dòng này.
    pub swap_kb: u64,
    /// Số pid namespace lồng nhau (số cột của NSpid): 1 là cùng namespace với máy; hơn 1 là trong
    /// container hay sandbox (Waydroid, Docker, Flatpak, renderer của Brave).
    pub ns_depth: usize,
}

/// Đọc /proc/<pid>/status (ai cũng đọc được; không chờ khoá bộ nhớ của tiến trình đó).
pub fn parse_status(text: &str) -> Option<Status> {
    let (mut uids, mut swap_kb, mut ns_depth) = (None, 0, 1);
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Uid:") {
            let f: Vec<u32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if f.len() >= 3 {
                uids = Some((f[0], f[2]));
            }
        } else if let Some(v) = line.strip_prefix("VmSwap:") {
            swap_kb = v.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("NSpid:") {
            ns_depth = v.split_whitespace().count().max(1);
        }
    }
    Some(Status { uids: uids?, swap_kb, ns_depth })
}

/// read_bytes, write_bytes của /proc/<pid>/io: byte tiến trình đã làm ổ đọc / ghi thật (không tính
/// phần lấy từ bộ nhớ đệm). Chỉ đọc được tiến trình của mình.
pub fn parse_io(text: &str) -> Option<(u64, u64)> {
    let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(": ")?.trim().parse().ok());
    Some((get("read_bytes")?, get("write_bytes")?))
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

/// comm là trình thông dịch chạy script (`python3`, `python3.13`, `perl`, `node`, `bash`…): tên người
/// dùng biết là tên script.
pub fn interpreter(comm: &str) -> bool {
    let base = comm.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    matches!(base, "python" | "perl" | "ruby" | "node" | "bash" | "sh" | "dash" | "lua" | "php")
}

/// Các tham số trong /proc/<pid>/cmdline (cách nhau bằng byte 0), bỏ tham số rỗng.
fn args(cmdline: &[u8]) -> impl Iterator<Item = std::borrow::Cow<'_, str>> {
    cmdline.split(|&b| b == 0).filter(|a| !a.is_empty()).map(String::from_utf8_lossy)
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Tên script mà trình thông dịch `comm` đang chạy: `python3 /usr/bin/waydroid session start` →
/// `waydroid`, `python3 -m http.server` → `http.server`. `None`: không phải trình thông dịch, hay chạy
/// mã viết thẳng trên dòng lệnh (`-c`, `-e`), hay chỉ là shell tương tác.
pub fn script_name(comm: &str, cmdline: &[u8]) -> Option<String> {
    if !interpreter(comm) {
        return None;
    }
    let mut it = args(cmdline).skip(1);
    while let Some(a) = it.next() {
        match a.as_ref() {
            "-m" => return it.next().map(|m| m.into_owned()),
            "-c" | "-e" => return None,
            s if s.starts_with('-') => continue,
            s => {
                let base = basename(s);
                return (!base.is_empty()).then(|| base.to_string());
            }
        }
    }
    None
}

/// Tiến trình thuộc phần nào (xem [`Tag`]), từ comm, /proc/<pid>/cmdline và /proc/<pid>/cgroup (đường
/// cgroup do LXC, Docker, Podman, Flatpak đặt).
pub fn classify(comm: &str, cmdline: &[u8], cgroup: &str) -> Tag {
    if cgroup.contains("lxc.payload.waydroid") {
        return Tag::Waydroid(Waydroid::Android);
    }
    if cgroup.contains("lxc.monitor.waydroid") {
        return Tag::Waydroid(Waydroid::Host);
    }
    let argv: Vec<_> = args(cmdline).collect();
    // `waydroid` là script Python: argv là [python3, /usr/bin/waydroid, (-w), lệnh, …].
    if let Some(at) = argv.iter().take(2).position(|a| basename(a) == "waydroid") {
        let mut words = argv[at + 1..].iter().map(|a| a.as_ref()).filter(|a| !a.starts_with('-'));
        let role = match (words.next(), words.next()) {
            (Some("container"), _) => Waydroid::Host,
            (Some("session"), Some("start")) | (Some("first-launch" | "show-full-ui"), _) => Waydroid::Session,
            _ => Waydroid::Tool,
        };
        return Tag::Waydroid(role);
    }
    if matches!(comm, "lxc-start" | "dnsmasq") && argv.iter().any(|a| a.contains("waydroid")) {
        return Tag::Waydroid(Waydroid::Host);
    }
    if let Some(at) = cgroup.find("lxc.payload.") {
        let name = cgroup[at + "lxc.payload.".len()..].split(['/', '\n']).next().unwrap_or_default();
        return Tag::Container(format!("LXC {name}"));
    }
    let kind = if cgroup.contains("/docker/") || cgroup.contains("docker-") {
        "Docker"
    } else if cgroup.contains("libpod-") {
        "Podman"
    } else if cgroup.contains("app-flatpak-") {
        "Flatpak"
    } else {
        return Tag::None;
    };
    Tag::Container(kind.into())
}

/// Chữ phụ sau tên: trình thông dịch (tên hiện là tên script), Waydroid / container, chủ khi không
/// phải mình. Ví dụ "python3 · Waydroid · root".
pub fn note(interpreter: Option<&str>, tag: &Tag, owner: Option<&str>) -> String {
    let tag = match tag {
        Tag::None => None,
        Tag::Waydroid(_) => Some("Waydroid"),
        Tag::Container(kind) => Some(kind.as_str()),
    };
    [interpreter, tag, owner].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_reads_what_the_cards_show() {
        let t = "MemTotal:       7866000 kB\nMemFree:        1600000 kB\nMemAvailable:   4500000 kB\nBuffers:          100 kB\nSwapTotal:      8000000 kB\nSwapFree:       7000000 kB\n";
        let m = Mem { total_kb: 7_866_000, avail_kb: 4_500_000, free_kb: 1_600_000, cache_kb: 100, swap_total_kb: 8_000_000, swap_used_kb: 1_000_000 };
        assert_eq!(parse_meminfo(t), Some(m));
        let cached = format!("{t}Cached: 900 kB\nSReclaimable: 50 kB\n");
        assert_eq!(parse_meminfo(&cached).unwrap().cache_kb, 1_050, "buff/cache như `free`");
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
    fn status_gives_owner_swap_and_namespace() {
        let t = "Name:\tsurfaceflinger\nUmask:\t0077\nState:\tS (sleeping)\nNSpid:\t5980\t123\nUid:\t1000\t1000\t1000\t1000\nGid:\t1003\t1003\t1003\t1003\nVmRSS:\t  40000 kB\nVmSwap:\t   2048 kB\n";
        assert_eq!(parse_status(t), Some(Status { uids: (1000, 1000), swap_kb: 2048, ns_depth: 2 }));
        let setuid = "Uid:\t1000\t0\t0\t0\nNSpid:\t77\n";
        assert_eq!(parse_status(setuid), Some(Status { uids: (1000, 0), swap_kb: 0, ns_depth: 1 }), "luồng kernel, thây ma: không có VmSwap");
        assert_eq!(parse_status("Name:\tx\n"), None);
        assert!(owned_by((1000, 0), 1000), "sudo mình mở: uid thật là mình");
        assert!(owned_by((0, 1000), 1000), "đã đổi uid thật nhưng uid lưu vẫn là mình");
        assert!(!owned_by((0, 0), 1000));
    }

    #[test]
    fn io_counts_real_disk_bytes() {
        let t = "rchar: 9000\nwchar: 100\nsyscr: 5\nsyscw: 1\nread_bytes: 4096\nwrite_bytes: 8192\ncancelled_write_bytes: 0\n";
        assert_eq!(parse_io(t), Some((4096, 8192)));
        assert_eq!(parse_io("rchar: 1\n"), None);
    }

    #[test]
    fn cpu_percent_is_the_share_of_the_whole_machine() {
        assert_eq!(cpu_percent(50, 1000), 5.0);
        assert_eq!(cpu_percent(0, 0), 0.0, "hai lần đọc trùng: chưa có gì để tính");
        assert_eq!(cpu_percent(250, 1000), 25.0, "trọn một lõi trên máy bốn lõi");
        assert_eq!(cpu_percent(2000, 1000), 100.0, "không quá 100%: 100% là cả máy");
    }

    #[test]
    fn scripts_are_named_after_the_script() {
        assert_eq!(script_name("python3", b"python3\0/usr/bin/waydroid\0session\0start\0").as_deref(), Some("waydroid"));
        assert_eq!(script_name("python3.13", b"/usr/bin/python3.13\0-u\0/opt/x/run.py\0").as_deref(), Some("run.py"));
        assert_eq!(script_name("python3", b"python3\0-m\0http.server\08000\0").as_deref(), Some("http.server"));
        assert_eq!(script_name("python3", b"python3\0-c\0print(1)\0"), None);
        assert_eq!(script_name("bash", b"-bash\0"), None, "shell tương tác");
        assert_eq!(script_name("bash", b"/bin/bash\0/usr/bin/makepkg\0-f\0").as_deref(), Some("makepkg"));
        assert_eq!(script_name("brave", b"/opt/brave/brave\0--type=gpu-process\0"), None, "không phải trình thông dịch");
    }

    #[test]
    fn waydroid_parts_are_recognised() {
        let w = Tag::Waydroid;
        // Android: cgroup của LXC (cmdline là của Android).
        assert_eq!(classify("surfaceflinger", b"/system/bin/surfaceflinger\0", "0::/lxc.payload.waydroid/system\n"), w(Waydroid::Android));
        assert_eq!(classify("lxc-start", b"lxc-start\0-n\0waydroid\0", "0::/lxc.monitor.waydroid\n"), w(Waydroid::Host));
        assert_eq!(classify("lxc-start", b"lxc-start\0-P\0/var/lib/waydroid/lxc\0-F\0-n\0waydroid\0", "0::/system.slice/waydroid-container.service\n"), w(Waydroid::Host));
        let container = b"/usr/bin/python3\0/usr/bin/waydroid\0-w\0container\0start\0";
        assert_eq!(classify("python3", container, "0::/system.slice/waydroid-container.service\n"), w(Waydroid::Host));
        let session = b"python3\0/usr/bin/waydroid\0session\0start\0";
        assert_eq!(classify("python3", session, "0::/user.slice/user-1000.slice/session-4.scope\n"), w(Waydroid::Session));
        assert_eq!(classify("python3", b"python3\0/usr/bin/waydroid\0show-full-ui\0", ""), w(Waydroid::Session));
        assert_eq!(classify("python3", b"python3\0/usr/bin/waydroid\0session\0stop\0", ""), w(Waydroid::Tool));
        assert_eq!(classify("python3", b"python3\0/usr/bin/waydroid\0app\0launch\0org.x\0", ""), w(Waydroid::Tool));
        assert_eq!(classify("dnsmasq", b"dnsmasq\0--interface=waydroid0\0", ""), w(Waydroid::Host));
        assert_eq!(classify("dnsmasq", b"dnsmasq\0--interface=virbr0\0", ""), Tag::None);
    }

    #[test]
    fn notes_say_interpreter_place_and_owner() {
        assert_eq!(note(Some("python3"), &Tag::Waydroid(Waydroid::Host), Some("root")), "python3 · Waydroid · root");
        assert_eq!(note(None, &Tag::Container("Flatpak".into()), None), "Flatpak");
        assert_eq!(note(None, &Tag::None, None), "");
    }

    #[test]
    fn other_containers_are_named() {
        assert_eq!(classify("nginx", b"nginx\0", "0::/system.slice/docker-0a1b.scope\n"), Tag::Container("Docker".into()));
        assert_eq!(classify("node", b"node\0", "0::/user.slice/user-1000.slice/user@1000.service/user.slice/libpod-9f.scope/container\n"), Tag::Container("Podman".into()));
        assert_eq!(classify("telegram", b"telegram\0", "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.telegram.desktop-123.scope\n"), Tag::Container("Flatpak".into()));
        assert_eq!(classify("init", b"/sbin/init\0", "0::/lxc.payload.devbox/init.scope\n"), Tag::Container("LXC devbox".into()));
        assert_eq!(classify("brave", b"/opt/brave-bin/brave\0--type=renderer\0", "0::/user.slice/user-1000.slice/session-2.scope\n"), Tag::None, "sandbox của Brave không phải container");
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
}
