//! Cửa sổ toplevel cỡ cố định (popup như JetBrains Toolbox: nổi trên mọi desktop, không theo
//! rule xếp ô, có thanh tiêu đề do compositor vẽ), bàn phím + chuột, tự vẽ bằng CPU. Không dùng
//! GPU: mở nhẹ và không phụ thuộc driver đồ hoạ — máy quá tải tới đâu cửa sổ này vẫn lên được.
//!
//! Ba cơ chế sinh tồn (cần capability đặt lúc đóng gói, xem PKGBUILD):
//! - `nice -10`: luôn có CPU trước các app khác (compositor cũng là -10).
//! - `mlockall`: kernel không bao giờ swap cửa sổ này ra đĩa. Khoá sau khi khung hình đầu đã vẽ
//!   và gửi đi, lúc kết nối Wayland, bộ đệm SHM, font và ảnh đều đã có; có CAP_IPC_LOCK thì khoá
//!   cả bộ nhớ cấp sau này (MCL_FUTURE).
//! - `oom_score_adj = -1000`: OOM killer không bao giờ chọn nó.
//!
//! Không có quyền nào trong ba cái thì vẫn chạy bình thường, chỉ mất phần bảo hiểm đó.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopHandle};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};

use platform::input::BTN_LEFT;
use ui_kit::wl;

use crate::draw::{Sort, Tone};
use crate::kill::{self, Decision, Step, pidfd::PidFd};
use crate::list::{List, Wheel};
use crate::{draw, proc};

/// Bit của CAP_IPC_LOCK trong tập capability (linux/capability.h).
const CAP_IPC_LOCK: u32 = 14;

/// Hai lần đọc /proc cách nhau ít nhất chừng này (F5 ngay sau lần đọc mỗi giây thì bỏ qua): %CPU
/// tính trên khoảng quá ngắn chỉ có vài tick, nhảy lung tung.
const MIN_SCAN_GAP: Duration = Duration::from_millis(500);

/// Kết quả giành quyền chạy một cửa sổ.
enum Instance {
    /// Giữ khoá: giữ file tới khi thoát (bị giết thì kernel tự nhả khoá).
    First(std::fs::File),
    /// Đã có cửa sổ khác đang chạy.
    Running,
    /// Không tạo được file khoá: vẫn mở cửa sổ, chỉ mất phần chống mở trùng.
    Unknown,
}

/// Giữ độc quyền chạy một cửa sổ: khoá file `tre-taskman.lock` trong thư mục chạy của phiên
/// (XDG_RUNTIME_DIR, không có thì ~/.cache).
fn single_instance() -> Instance {
    use std::os::fd::AsRawFd;
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
    else {
        return Instance::Unknown;
    };
    let Ok(file) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("tre-taskman.lock")) else {
        return Instance::Unknown;
    };
    // An toàn: flock trên file vừa mở, không đụng bộ nhớ nào.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Instance::First(file);
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK) { Instance::Running } else { Instance::Unknown }
}

/// Đặt oom_score_adj = -1000. Chương trình có file capability (setcap trong PKGBUILD) bị kernel
/// đánh dấu không dump được, khi đó file trong /proc/self thuộc root và mở để ghi bị từ chối
/// (EACCES) dù có CAP_SYS_RESOURCE: bật dumpable trong lúc ghi rồi tắt lại.
fn set_oom_score_adj() -> std::io::Result<()> {
    const PATH: &str = "/proc/self/oom_score_adj";
    let err = match std::fs::write(PATH, "-1000") {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => e,
        other => return other,
    };
    // An toàn: prctl chỉ đọc/đổi cờ dumpable của chính tiến trình này.
    if unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) } == 1 {
        // Vẫn dump được: bị từ chối vì thiếu CAP_SYS_RESOURCE, thử lại cũng vậy.
        return Err(err);
    }
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) };
    let result = std::fs::write(PATH, "-1000");
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) };
    result
}

/// Khoá bộ nhớ của mình trong RAM. MCL_FUTURE (khoá cả bộ nhớ cấp sau này) chỉ khi có
/// CAP_IPC_LOCK: không có thì lần cấp thêm vượt RLIMIT_MEMLOCK sẽ thất bại (chương trình dừng).
fn lock_memory() {
    let capeff = std::fs::read_to_string("/proc/self/status").ok();
    let full = capeff.as_deref().and_then(proc::capeff).is_some_and(|c| proc::has_cap(c, CAP_IPC_LOCK));
    let flags = if full { libc::MCL_CURRENT | libc::MCL_FUTURE } else { libc::MCL_CURRENT };
    // An toàn: mlockall chỉ đổi cách kernel giữ trang của tiến trình này.
    if unsafe { libc::mlockall(flags) } != 0 {
        eprintln!("tre-taskman: mlockall không chạy được (thiếu capability), vẫn tiếp tục");
    }
}

/// Đọc và phân tích /proc/<pid>/stat (đọc thô rồi đổi lossy: comm bị kernel cắt giữa một ký tự
/// UTF-8 vẫn đọc được).
fn read_stat(path: &std::path::Path, page_kb: u64) -> Option<proc::Stat> {
    let raw = std::fs::read(path).ok()?;
    proc::parse_stat(&String::from_utf8_lossy(&raw), page_kb)
}

/// `pid` vẫn là tiến trình bắt đầu lúc `start` (chưa chết rồi pid được cấp cho tiến trình khác).
fn same_process(pid: i32, start: u64) -> bool {
    read_stat(std::path::Path::new(&format!("/proc/{pid}/stat")), 4).is_some_and(|s| s.start == start)
}

/// Tiến trình đã nhận SIGTERM qua pidfd, chờ thoát.
struct Pending {
    fd: PidFd,
    pid: i32,
    name: String,
    /// Tới lúc này còn sống thì SIGKILL.
    force_at: Instant,
}

struct App {
    registry_state: RegistryState,
    compositor: CompositorState,
    xdg: XdgShell,
    shm: Shm,
    pool: SlotPool,
    seat_state: SeatState,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    output_state: OutputState,
    scale: f32,
    loop_handle: LoopHandle<'static, App>,

    window: Option<Window>,
    configured: bool,
    width: u32,
    height: u32,
    exit: bool,
    /// Đã khoá bộ nhớ (sau khung hình đầu).
    locked: bool,

    fonts: draw::Fonts,

    mem: proc::Mem,
    list: List,
    wheel: Wheel,
    /// Tick CPU của từng tiến trình ở lần đọc trước, theo (pid, lúc bắt đầu).
    prev_ticks: HashMap<(i32, u64), u64>,
    prev_total: u64,
    last_scan: Option<Instant>,
    /// Cỡ trang bộ nhớ (KB) để đổi rss từ số trang.
    page_kb: u64,
    /// Tên đầy đủ đã đọc từ dòng lệnh, theo (pid, lúc bắt đầu): (comm lúc đọc, tên). Mỗi tiến
    /// trình chỉ đọc /proc/<pid>/cmdline một lần (đọc nó phải chờ khoá bộ nhớ của tiến trình đó,
    /// có thể lâu khi máy đang tràn swap).
    names: HashMap<(i32, u64), (String, String)>,

    me: kill::Me,
    confirm: kill::Confirm,
    status: kill::Status,
    /// SIGTERM đã gửi, chờ thoát; quá hạn thì SIGKILL.
    pending: Vec<Pending>,
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Một cửa sổ mỗi lúc: spam Ctrl+Shift+Esc không mở thêm cửa sổ nữa.
    let _lock = match single_instance() {
        Instance::First(file) => Some(file),
        Instance::Running => return Ok(()),
        Instance::Unknown => {
            eprintln!("tre-taskman: không tạo được file khoá, vẫn mở cửa sổ (có thể mở trùng)");
            None
        }
    };
    // Bảo hiểm sinh tồn: mỗi cái lỗi thì bỏ qua, không chặn cửa sổ mở.
    unsafe {
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, -10);
    }
    if let Err(e) = set_oom_score_adj() {
        eprintln!("tre-taskman: không đặt được oom_score_adj ({e}), vẫn tiếp tục");
    }
    let Some(fonts) = draw::Fonts::load() else {
        return Err("không tìm thấy font để vẽ".into());
    };

    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let xdg = XdgShell::bind(&globals, &qh)?;
    let seat_state = SeatState::new(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new()?;
    let pool = SlotPool::new(2 * draw::WIDTH as usize * draw::HEIGHT as usize * 4 * 4, &shm)?;

    // An toàn: sysconf và getppid không nhận con trỏ nào.
    let page_kb = (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) / 1024) as u64;
    let ppid = unsafe { libc::getppid() };
    let parent_comm = std::fs::read_to_string(format!("/proc/{ppid}/comm")).unwrap_or_default();

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        compositor,
        xdg,
        shm,
        pool,
        seat_state,
        keyboard: None,
        pointer: None,
        output_state,
        scale: 1.0,
        loop_handle: event_loop.handle(),
        window: None,
        configured: false,
        width: draw::WIDTH as u32,
        height: draw::HEIGHT as u32,
        exit: false,
        locked: false,
        fonts,
        mem: proc::Mem::default(),
        list: List::new(Sort::Ram),
        wheel: Wheel::default(),
        prev_ticks: HashMap::new(),
        prev_total: 0,
        last_scan: None,
        page_kb,
        names: HashMap::new(),
        me: kill::Me { pid: std::process::id() as i32, parent: kill::parent_compositor(ppid, &parent_comm) },
        confirm: kill::Confirm::default(),
        status: kill::Status::default(),
        pending: Vec::new(),
    };

    let surface = app.compositor.create_surface(&qh);
    // Cửa sổ toplevel cỡ cố định (min = max): compositor cho nổi trên mọi desktop như hộp công
    // cụ JetBrains Toolbox, không theo rule xếp ô, và vẽ thanh tiêu đề cho nó (server-side).
    let window = app.xdg.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title("Task Manager");
    window.set_app_id("tre-taskman");
    window.set_min_size(Some((app.width, app.height)));
    window.set_max_size(Some((app.width, app.height)));
    window.commit();
    app.window = Some(window);
    app.rescan();

    app.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, app| {
        app.rescan();
        app.force_pending();
        app.redraw();
        TimeoutAction::ToDuration(Duration::from_secs(1))
    })?;

    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;
    while !app.exit {
        event_loop.dispatch(None, &mut app)?;
    }
    Ok(())
}

impl App {
    fn rows(&self) -> usize {
        draw::rows_for(self.height as f32)
    }

    /// Đọc lại /proc (toàn bộ trong RAM của kernel, không đụng đĩa). Lần đọc trước chưa quá
    /// MIN_SCAN_GAP thì bỏ qua. Không vẽ.
    fn rescan(&mut self) {
        let now = Instant::now();
        if self.last_scan.is_some_and(|t| now.duration_since(t) < MIN_SCAN_GAP) {
            return;
        }
        self.last_scan = Some(now);
        if let Some(m) = std::fs::read_to_string("/proc/meminfo").ok().as_deref().and_then(proc::parse_meminfo) {
            self.mem = m;
        }
        let total = std::fs::read_to_string("/proc/stat").ok().and_then(|t| t.lines().next().and_then(proc::parse_cpu_total)).unwrap_or(0);
        let dt = total.saturating_sub(self.prev_total);
        self.prev_total = total;

        let mut rows: Vec<(proc::Proc, f32)> = Vec::new();
        let mut ticks_now: HashMap<(i32, u64), u64> = HashMap::new();
        let mut names: HashMap<(i32, u64), (String, String)> = HashMap::new();
        if let Ok(rd) = std::fs::read_dir("/proc") {
            for e in rd.flatten() {
                if !e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())) {
                    continue;
                }
                let Some(st) = read_stat(&e.path().join("stat"), self.page_kb) else { continue };
                // Luồng của kernel (kworker/…): không phải chương trình, không kết thúc được.
                if st.is_kernel_thread() {
                    continue;
                }
                let key = (st.pid, st.start);
                let name = if st.comm.len() >= 15 {
                    // comm bị kernel cắt còn 15 byte: tên đầy đủ từ dòng lệnh, đọc một lần.
                    let full = match self.names.remove(&key) {
                        Some((comm, full)) if comm == st.comm => full,
                        _ => {
                            let cmdline = std::fs::read(e.path().join("cmdline")).unwrap_or_default();
                            proc::full_name(&st.comm, &cmdline).unwrap_or_else(|| st.comm.clone())
                        }
                    };
                    names.insert(key, (st.comm.clone(), full.clone()));
                    full
                } else {
                    st.comm.clone()
                };
                let cpu = proc::cpu_percent(st.ticks.saturating_sub(self.prev_ticks.get(&key).copied().unwrap_or(st.ticks)), dt);
                ticks_now.insert(key, st.ticks);
                rows.push((proc::Proc { pid: st.pid, comm: name, state: st.state, rss_kb: st.rss_kb, ticks: st.ticks, start: st.start }, cpu));
            }
        }
        self.prev_ticks = ticks_now;
        self.names = names;
        let visible = self.rows();
        if self.list.replace(rows, visible) {
            self.selection_changed();
        }
    }

    /// Vệt chọn sang tiến trình khác: huỷ lần hỏi lại đang chờ (cùng câu cảnh báo của nó).
    fn selection_changed(&mut self) {
        if self.confirm.cancel() {
            self.status.clear();
        }
    }

    /// Tiến trình đã nhận SIGTERM: đã thoát thì bỏ (đóng pidfd); quá FORCE_AFTER mà vẫn sống thì
    /// SIGKILL qua đúng pidfd đó, không thể trúng tiến trình khác dù pid đã được cấp lại.
    fn force_pending(&mut self) {
        let now = Instant::now();
        let mut forced = None;
        self.pending.retain(|p| match kill::step(p.fd.exited(), now, p.force_at) {
            Step::Gone => false,
            Step::Wait => true,
            Step::Force => {
                match p.fd.signal(libc::SIGKILL) {
                    Ok(()) => {
                        eprintln!("tre-taskman: SIGKILL tiến trình {} ({}) vì không thoát sau SIGTERM", p.name, p.pid);
                        forced = Some(kill::forced(&p.name, p.pid));
                    }
                    Err(e) => eprintln!("tre-taskman: không SIGKILL được {} ({}): {e}", p.name, p.pid),
                }
                false
            }
        });
        if let Some(msg) = forced {
            self.status.set(msg, Tone::Info, now);
        }
    }

    /// Bấm nút End task / phím Del: tiến trình mà kết thúc là mất cả phiên thì hỏi lại trước;
    /// rồi SIGTERM, FORCE_AFTER sau vẫn sống thì SIGKILL (xem `force_pending`).
    fn end_task(&mut self) {
        let now = Instant::now();
        let Some(p) = self.list.selected() else { return };
        let (pid, start, name) = (p.pid, p.start, p.comm.clone());
        match self.confirm.request(pid, &name, self.me, now) {
            Decision::Refuse(msg) => self.status.set(msg, Tone::Error, now),
            Decision::Ask(msg) => self.status.set(msg, Tone::Warn, now),
            Decision::End => self.terminate(pid, start, &name, now),
        }
    }

    /// Gửi SIGTERM qua pidfd và hẹn SIGKILL; kết quả lên dòng trạng thái.
    fn terminate(&mut self, pid: i32, start: u64, name: &str, now: Instant) {
        // Đã gửi SIGTERM cho đúng tiến trình này mà nó chưa thoát: không gửi lại, không hẹn
        // SIGKILL lần hai. Nó đã thoát (pid được cấp lại) thì bỏ mục cũ.
        if let Some(i) = self.pending.iter().position(|p| p.pid == pid) {
            if !self.pending[i].fd.exited() {
                self.status.set(kill::already_ending(name, pid), Tone::Info, now);
                return;
            }
            self.pending.swap_remove(i);
        }
        match PidFd::open(pid) {
            Ok(fd) => {
                // pidfd mở sau lần đọc /proc: pid phải vẫn là tiến trình đang hiện.
                if !same_process(pid, start) {
                    self.status.set(kill::failure(name, pid, libc::ESRCH), Tone::Error, now);
                    return;
                }
                match fd.signal(libc::SIGTERM) {
                    Ok(()) => {
                        eprintln!("tre-taskman: SIGTERM tiến trình {name} ({pid})");
                        self.status.set(kill::ending(name, pid), Tone::Info, now);
                        self.pending.push(Pending { fd, pid, name: name.to_string(), force_at: now + kill::FORCE_AFTER });
                    }
                    Err(e) => self.status.set(kill::failure(name, pid, e.raw_os_error().unwrap_or(0)), Tone::Error, now),
                }
            }
            Err(e) if e.raw_os_error() == Some(libc::ESRCH) => {
                self.status.set(kill::failure(name, pid, libc::ESRCH), Tone::Error, now);
            }
            Err(e) => {
                // Kernel cũ không có pidfd (ENOSYS): SIGTERM bằng pid, không hẹn SIGKILL vì lúc tới
                // hạn pid có thể đã thuộc tiến trình khác.
                eprintln!("tre-taskman: không mở được pidfd ({e}), gửi SIGTERM thường cho {name} ({pid})");
                // An toàn: kill chỉ gửi tín hiệu.
                if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
                    self.status.set(kill::ending(name, pid), Tone::Info, now);
                } else {
                    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    self.status.set(kill::failure(name, pid, errno), Tone::Error, now);
                }
            }
        }
    }

    /// Một phím. `repeat`: phím đang giữ tự lặp — Del và F5 bỏ qua (giữ Del không được kết thúc
    /// hàng loạt tiến trình), phím di chuyển thì lặp được. Không có phím tắt chữ cái: gõ nhầm một
    /// chữ không được giết tiến trình nào.
    fn key(&mut self, event: &KeyEvent, repeat: bool) {
        let visible = self.rows();
        let moved = match event.keysym {
            Keysym::Escape => {
                self.exit = true;
                return;
            }
            Keysym::Delete | Keysym::KP_Delete if !repeat => {
                self.end_task();
                false
            }
            Keysym::F5 if !repeat => {
                self.rescan();
                false
            }
            Keysym::Up => self.list.move_by(-1, visible),
            Keysym::Down => self.list.move_by(1, visible),
            Keysym::Home => self.list.select(0, visible),
            Keysym::End => self.list.select(usize::MAX, visible),
            Keysym::Page_Up => self.list.move_by(-(visible as isize), visible),
            Keysym::Page_Down => self.list.move_by(visible as isize, visible),
            _ => return,
        };
        if moved {
            self.selection_changed();
        }
        self.redraw();
    }

    /// Bấm chuột trái. Không đọc lại /proc (chỉ đồng hồ mỗi giây và F5 đọc): đổi cột sắp xếp chỉ
    /// sắp lại danh sách đang có.
    fn click(&mut self, x: f32, y: f32) {
        let visible = self.rows();
        let l = draw::layout(visible);
        match draw::hit(&l, x, y) {
            Some(draw::Hit::SortCpu) => self.list.set_sort(Sort::Cpu, visible),
            Some(draw::Hit::SortRam) => self.list.set_sort(Sort::Ram, visible),
            Some(draw::Hit::Row(i)) => {
                if self.list.select_row(i, visible) {
                    self.selection_changed();
                }
            }
            Some(draw::Hit::Kill) => self.end_task(),
            None => return,
        }
        self.redraw();
    }

    fn redraw(&mut self) {
        let Some(window) = &self.window else { return };
        if !self.configured {
            return;
        }
        let now = Instant::now();
        let v = draw::View {
            mem: &self.mem,
            procs: &self.list.procs,
            cpu: &self.list.cpu,
            sel: self.list.sel,
            scroll: self.list.scroll,
            sort: self.list.sort,
            status: self.status.visible(now),
            button: self.confirm.button(self.list.selected().map(|p| p.pid), self.me, now),
        };
        let canvas = draw::draw(&mut self.fonts, &v, self.width, self.height, self.scale);
        // Cửa sổ có thanh tiêu đề do compositor vẽ: góc vuông, đục; chép thẳng RGB sang XRGB.
        let Some(buffer) = wl::opaque_buffer(&mut self.pool, &canvas) else { return };
        let (w, h) = (canvas.width as i32, canvas.height as i32);
        let surface = window.wl_surface();
        wl::set_scale(surface, None, (self.width as i32, self.height as i32), self.scale);
        surface.damage_buffer(0, 0, w, h);
        if buffer.attach_to(surface).is_ok() {
            window.commit();
            // Khung hình đầu đã gửi: kết nối Wayland, bộ đệm SHM, font đều đã có, khoá hết.
            if !self.locked {
                self.locked = true;
                lock_memory();
            }
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        let factor = factor.max(1) as f32;
        if factor != self.scale {
            self.scale = factor;
            self.redraw();
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl WindowHandler for App {
    /// Nút đóng trên thanh tiêu đề (do compositor vẽ) hay phím tắt của desktop: thoát.
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    /// Compositor báo cỡ/trạng thái: vẽ lại. Cỡ do mình chọn (cửa sổ cỡ cố định) nên không
    /// cần theo `configure.new_size`.
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, _: WindowConfigure, _: u32) {
        self.configured = true;
        self.redraw();
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if capability == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(&event, false);
    }

    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(&event, true);
    }

    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            match &event.kind {
                PointerEventKind::Press { button, .. } if *button == BTN_LEFT => {
                    self.click(event.position.0 as f32, event.position.1 as f32);
                }
                // Bánh xe / bàn di chuột: cuộn danh sách (3 dòng một nấc), không dời vệt chọn.
                PointerEventKind::Axis { vertical, .. } => {
                    let rows = self.wheel.add(vertical.value120, vertical.discrete, vertical.absolute, f64::from(draw::ROW_H));
                    if rows != 0 && self.list.scroll_by(rows, self.rows()) {
                        self.redraw();
                    }
                }
                _ => {}
            }
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

smithay_client_toolkit::delegate_registry!(App);
smithay_client_toolkit::delegate_dispatch2!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    smithay_client_toolkit::registry_handlers![OutputState, SeatState];
}
