//! Cửa sổ toplevel cỡ cố định (popup như JetBrains Toolbox: nổi trên mọi desktop, không theo
//! rule xếp ô, có thanh tiêu đề do compositor vẽ), bàn phím + chuột, tự vẽ bằng CPU. Không dùng
//! GPU: mở nhẹ và không phụ thuộc driver đồ hoạ — máy quá tải tới đâu cửa sổ này vẫn lên được.
//!
//! Ba cơ chế sinh tồn (cần capability đặt lúc đóng gói, xem PKGBUILD):
//! - `nice -10`: luôn có CPU trước các app khác (compositor cũng là -10).
//! - `mlockall(MCL_CURRENT)`: kernel không bao giờ swap cửa sổ này ra đĩa.
//! - `oom_score_adj = -1000`: OOM killer không bao giờ chọn nó.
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

use crate::{draw, proc};

/// Sau SIGTERM chừng này mà tiến trình vẫn sống thì gửi SIGKILL (như Windows: End task nhắc
/// lần hai thì giết hẳn).
const FORCE_AFTER: Duration = Duration::from_secs(2);

/// Giữ độc quyền chạy một cửa sổ: khoá file `tre-taskman.lock` trong thư mục chạy của phiên
/// (XDG_RUNTIME_DIR, không có thì ~/.cache). Trả về file đang giữ khoá để giữ tới khi thoát;
/// `None` khi đã có cửa sổ khác đang chạy.
#[cfg(target_os = "linux")]
fn single_instance() -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))?;
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("tre-taskman.lock")).ok()?;
    // An toàn: flock trên file vừa mở, không đụng bộ nhớ nào.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    (rc == 0).then_some(file)
}

#[cfg(not(target_os = "linux"))]
fn single_instance() -> Option<std::fs::File> {
    None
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

    fonts: draw::Fonts,

    mem: proc::Mem,
    procs: Vec<proc::Proc>,
    cpu: Vec<f32>,
    prev_ticks: HashMap<i32, u64>,
    prev_total: u64,
    sel: usize,
    scroll: usize,
    sort: draw::Sort,
    /// SIGTERM đã gửi: (pid, tới lúc này còn sống thì SIGKILL).
    pending: Vec<(i32, Instant)>,
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Một cửa sổ mỗi lúc: spam Ctrl+Shift+Esc không mở thêm cửa sổ nữa. Khoá file trong thư
    // mục chạy của phiên, giữ tới khi cửa sổ thoát (bị giết thì kernel tự nhả khoá).
    let _lock = single_instance();
    if _lock.is_none() {
        return Ok(());
    }
    // Bảo hiểm sinh tồn: mỗi cái lỗi thì bỏ qua, không chặn cửa sổ mở.
    unsafe {
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, -10);
    }
    if std::fs::write("/proc/self/oom_score_adj", "-1000").is_err() {
        eprintln!("tre-taskman: không đặt được oom_score_adj (thiếu capability)");
    }
    let Some(fonts) = draw::Fonts::load() else {
        return Err("không tìm thấy font để vẽ".into());
    };
    // Khoá chính mình trong RAM sau khi font đã nạp: không gì swap được cửa sổ này.
    unsafe {
        if libc::mlockall(libc::MCL_CURRENT) != 0 {
            eprintln!("tre-taskman: mlockall không chạy được (thiếu capability), vẫn tiếp tục");
        }
    }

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
        fonts,
        mem: proc::Mem::default(),
        procs: Vec::new(),
        cpu: Vec::new(),
        prev_ticks: HashMap::new(),
        prev_total: 0,
        sel: 0,
        scroll: 0,
        sort: draw::Sort::Ram,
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
        ((self.height as f32 - 160.0) / draw::ROW_H).floor().max(1.0) as usize
    }

    /// Đọc lại /proc (toàn bộ trong RAM của kernel, không đụng đĩa) rồi vẽ.
    fn rescan(&mut self) {
        if let Some(m) = std::fs::read_to_string("/proc/meminfo").ok().as_deref().and_then(proc::parse_meminfo) {
            self.mem = m;
        }
        let total = std::fs::read_to_string("/proc/stat").ok().and_then(|t| t.lines().next().and_then(proc::parse_cpu_total)).unwrap_or(0);
        let dt = total.saturating_sub(self.prev_total);
        self.prev_total = total;

        let mut list: Vec<proc::Proc> = Vec::new();
        let mut ticks_now: HashMap<i32, u64> = HashMap::new();
        if let Ok(rd) = std::fs::read_dir("/proc") {
            for e in rd.flatten() {
                let Some(_) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
                let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
                if let Some((pid, comm, state, rss_kb, ticks)) = proc::parse_stat(&stat, 4) {
                    ticks_now.insert(pid, ticks);
                    list.push(proc::Proc { pid, comm, state, rss_kb, ticks });
                }
            }
        }
        let cpu: Vec<f32> = list
            .iter()
            .map(|p| proc::cpu_percent(p.ticks.saturating_sub(self.prev_ticks.get(&p.pid).copied().unwrap_or(p.ticks)), dt))
            .collect();
        self.prev_ticks = ticks_now;

        let mut paired: Vec<(proc::Proc, f32)> = list.into_iter().zip(cpu).collect();
        match self.sort {
            draw::Sort::Ram => paired.sort_by(|a, b| b.0.rss_kb.cmp(&a.0.rss_kb).then(b.0.pid.cmp(&a.0.pid))),
            draw::Sort::Cpu => paired.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(b.0.pid.cmp(&a.0.pid))),
        }
        let (procs, cpu): (Vec<_>, Vec<_>) = paired.into_iter().unzip();
        self.procs = procs;
        self.cpu = cpu;

        // Giữ dòng đang chọn và cuộn theo nó.
        self.sel = self.sel.min(self.procs.len().saturating_sub(1));
        let rows = self.rows();
        if self.sel < self.scroll {
            self.scroll = self.sel;
        } else if self.sel >= self.scroll + rows {
            self.scroll = self.sel + 1 - rows;
        }
    }

    /// Tiến trình vừa bị SIGTERM mà vẫn sống tới giờ: SIGKILL (chắc chắn chết, trừ khi nó là
    /// zombie hay đang kẹt syscall của kernel).
    fn force_pending(&mut self) {
        let now = Instant::now();
        self.pending.retain(|(pid, at)| {
            if now >= *at && unsafe { libc::kill(*pid, 0) } == 0 {
                unsafe { libc::kill(*pid, libc::SIGKILL) };
                eprintln!("tre-taskman: SIGKILL tiến trình {pid} (đã hỏi SIGTERM trước đó)");
                false
            } else {
                true
            }
        });
    }

    /// Bấm nút End task / phím Del: SIGTERM trước, nếu vẫn sống thì hai giây sau SIGKILL.
    fn end_task(&mut self) {
        let Some(p) = self.procs.get(self.sel) else { return };
        if p.pid as u32 == std::process::id() {
            eprintln!("tre-taskman: không tự kết liễu chính mình");
            return;
        }
        eprintln!("tre-taskman: SIGTERM tiến trình {} ({})", p.comm, p.pid);
        unsafe { libc::kill(p.pid, libc::SIGTERM) };
        self.pending.push((p.pid, Instant::now() + FORCE_AFTER));
    }

    fn key(&mut self, event: &KeyEvent) {
        let key = event.keysym;
        match key {
            Keysym::Escape | Keysym::q => self.exit = true,
            Keysym::Up => self.sel = self.sel.saturating_sub(1),
            Keysym::Down => {
                if self.sel + 1 < self.procs.len() {
                    self.sel += 1;
                }
            }
            Keysym::Home => self.sel = 0,
            Keysym::End => self.sel = self.procs.len().saturating_sub(1),
            Keysym::Page_Up => {
                let rows = self.rows();
                self.sel = self.sel.saturating_sub(rows);
            }
            Keysym::Page_Down => {
                let rows = self.rows();
                self.sel = (self.sel + rows).min(self.procs.len().saturating_sub(1));
            }
            Keysym::Delete | Keysym::k => self.end_task(),
            Keysym::F5 | Keysym::r => {}
            _ => return,
        }
        if self.exit {
            return;
        }
        if key == Keysym::F5 || key == Keysym::r {
            self.rescan();
        } else {
            // Cuộn theo dòng đang chọn.
            let rows = self.rows();
            if self.sel < self.scroll {
                self.scroll = self.sel;
            } else if self.sel >= self.scroll + rows {
                self.scroll = self.sel + 1 - rows;
            }
        }
        self.redraw();
    }

    fn click(&mut self, x: f32, y: f32) {
        let rows = self.rows();
        let l = draw::layout(rows);
        match draw::hit(&l, x, y) {
            Some(draw::Hit::SortCpu) => self.sort = draw::Sort::Cpu,
            Some(draw::Hit::SortRam) => self.sort = draw::Sort::Ram,
            Some(draw::Hit::Row(i)) => self.sel = (self.scroll + i).min(self.procs.len().saturating_sub(1)),
            Some(draw::Hit::Kill) => self.end_task(),
            None => return,
        }
        if self.sort == draw::Sort::Cpu || self.sort == draw::Sort::Ram {
            self.rescan();
        }
        self.redraw();
    }

    fn redraw(&mut self) {
        let Some(window) = &self.window else { return };
        if !self.configured {
            return;
        }
        let v = draw::View {
            mem: &self.mem,
            procs: &self.procs,
            cpu: &self.cpu,
            sel: self.sel,
            scroll: self.scroll,
            sort: self.sort,
        };
        let canvas = draw::draw(&mut self.fonts, &v, self.width, self.height, self.scale);
        // Cửa sổ có thanh tiêu đề do compositor vẽ: góc vuông, không bo (khung của compositor
        // bao quanh nội dung).
        let argb = to_bgra(&canvas, 0.0);
        let (w, h) = (canvas.width as i32, canvas.height as i32);
        let Some(buffer) = wl::argb_buffer(&mut self.pool, &argb, w, h) else { return };
        let surface = window.wl_surface();
        wl::set_scale(surface, None, (self.width as i32, self.height as i32), self.scale);
        surface.damage_buffer(0, 0, w, h);
        if buffer.attach_to(surface).is_ok() {
            window.commit();
        }
    }
}

/// RGB của textrender → BGRA cho wl_shm, bo góc `radius` (ngoài góc thì trong suốt).
fn to_bgra(c: &textrender::Canvas, radius: f32) -> Vec<u8> {
    let (w, h) = (c.width as f32, c.height as f32);
    let (wi, hi) = (w as i32, h as i32);
    let mut out = Vec::with_capacity(c.pixels.len() / 3 * 4);
    for y in 0..hi {
        for x in 0..wi {
            let (xf, yf) = (x as f32, y as f32);
            let corner = (xf < radius && yf < radius && (radius - xf).powi(2) + (radius - yf).powi(2) > radius.powi(2))
                || (xf >= w - radius && yf < radius && (xf - (w - radius)).powi(2) + (radius - yf).powi(2) > radius.powi(2))
                || (xf < radius && yf >= h - radius && (radius - xf).powi(2) + (yf - (h - radius)).powi(2) > radius.powi(2))
                || (xf >= w - radius && yf >= h - radius && (xf - (w - radius)).powi(2) + (yf - (h - radius)).powi(2) > radius.powi(2));
            let i = ((y * wi + x) * 3) as usize;
            out.extend_from_slice(&[c.pixels[i + 2], c.pixels[i + 1], c.pixels[i], if corner { 0 } else { 0xFF }]);
        }
    }
    out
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
        self.key(&event);
    }

    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(&event);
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
            if matches!(event.kind, PointerEventKind::Press { button, .. } if button == BTN_LEFT) {
                self.click(event.position.0 as f32, event.position.1 as f32);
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
