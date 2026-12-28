#![cfg(target_os = "linux")]
//! Client ext-session-lock: xin khoá, dựng một bề mặt khoá trên mỗi màn hình, nhận phím, kiểm tra
//! mật khẩu ở một luồng riêng (PAM cố ý chờ vài giây khi sai), đúng thì mở khoá rồi thoát.
//!
//! Chạy chờ (`--standby`, compositor mở lúc vào phiên, giao thức như `tre-taskman`): nối Wayland, nạp font,
//! hỏi tên người dùng, mở PAM, vẽ thử một khung rồi khoá hết trong RAM; mỗi byte ở stdin là một lần khoá, mở
//! khoá xong thì về chờ, stdin đóng thì thoát. Máy hết RAM và swap thì khoá, gõ mật khẩu, mở khoá không phải
//! chờ đọc gì từ ổ (trừ những file PAM tự mở lại).
//!
//! Mỗi bề mặt khoá là một ảnh một màu 1×1 phóng ra cả màn (viewporter), khối giữa và dòng gợi ý là hai
//! subsurface nhỏ: bộ nhớ phải giữ chỉ vài MB thay vì hai ảnh cả màn hình. Compositor thiếu viewporter hay
//! subcompositor thì vẽ cả màn.
//!
//! Chương trình này có chết giữa chừng thì màn hình vẫn bị khoá (compositor lo); bấm phím bất kỳ
//! là compositor của distro mở lại nó.

mod wayland;

use std::io::Write;
use std::os::fd::AsFd;
use std::sync::mpsc;
use std::time::Duration;

use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::reexports::calloop::channel;
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{wl_keyboard, wl_output, wl_subsurface::WlSubsurface, wl_surface::WlSurface};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::WpFractionalScaleV1,
};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym};
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockState, SessionLockSurface,
};
use smithay_client_toolkit::subcompositor::SubcompositorState;
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::Shm;

use platform::secret::Secret;
use textrender::Canvas;
use ui_kit::palette::PAGE;
use ui_kit::wl::{self, NoEvents, OnScale};

use crate::draw::{self, Fonts, Part, Status};
use crate::pam;

/// Một subsurface của bề mặt khoá, có viewport để đặt cỡ logic.
struct Child {
    surface: WlSurface,
    sub: WlSubsurface,
    viewport: WpViewport,
}

impl Child {
    fn destroy(&self) {
        self.viewport.destroy();
        self.sub.destroy();
        self.surface.destroy();
    }
}

/// Bề mặt khoá trên một màn hình.
struct View {
    output: wl_output::WlOutput,
    surface: SessionLockSurface,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    /// Khối giữa và dòng gợi ý; không có khi compositor thiếu viewporter hay subcompositor.
    children: Option<[Child; 2]>,
    /// (rộng, cao, tỉ lệ) mà ảnh nền một màu và dòng gợi ý đang gắn đã vẽ cho.
    backdrop: Option<(u32, u32, u32)>,
    /// Cỡ logic compositor yêu cầu; (0, 0) khi chưa nhận configure.
    size: (u32, u32),
    scale: f32,
}

impl Drop for View {
    fn drop(&mut self) {
        // Proxy không tự huỷ, mà bản chạy chờ dựng lại bề mặt ở mỗi lần khoá.
        self.children.iter().flatten().for_each(Child::destroy);
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
        if let Some(fractional) = &self.fractional {
            fractional.destroy();
        }
    }
}

/// Việc của luồng `auth`: kiểm mật khẩu của lần khoá `epoch`. Luồng chính không chờ PAM.
struct Check {
    epoch: u64,
    password: String,
}

enum Reply {
    /// PAM đã mở xong (hay mở hỏng): bản chạy chờ vẽ thử rồi khoá bộ nhớ.
    Ready,
    Checked(u64, Result<(), String>),
    Accent,
}

/// Luồng `auth`: mở PAM sẵn (báo [`Reply::Ready`] khi xong), giữ phiên cho mọi lần kiểm.
fn auth_thread(login: &str, standby: bool, jobs: mpsc::Receiver<Check>, reply: channel::Sender<Reply>) {
    let start = || pam::Session::start(login);
    // Hỏng lúc này thì thử lại ở lần kiểm mật khẩu. Không pam_authenticate lúc chuẩn bị: pam_faillock đếm.
    let mut session = start().inspect_err(|e| eprintln!("tre-lock: {e}")).ok();
    if standby && platform::memlock::can_lock_all() {
        platform::memlock::hold(pam::helper_files());
    }
    let _ = reply.send(Reply::Ready);
    for Check { epoch, mut password } in jobs {
        if session.is_none() {
            session = start().ok();
        }
        let result = match session.as_mut() {
            Some(s) => s.check(&password),
            None => Err("Could not start PAM".to_string()),
        };
        // Xoá trắng mật khẩu ngay sau khi kiểm tra.
        platform::secret::wipe_string(&mut password);
        let spent = session.as_ref().is_some_and(|s| !s.reusable());
        if spent {
            // Đóng trước khi trả lời: đúng mật khẩu thì luồng chính có thể thoát ngay.
            session = None;
        }
        let _ = reply.send(Reply::Checked(epoch, result));
        // Mở sẵn cho lần khoá sau. Không chạy chờ thì luồng chính có thể đang thoát: đừng nạp module
        // lúc đó (lần kiểm sau, nếu có, tự mở).
        if spent && standby {
            session = start().ok();
        }
    }
}

/// Luồng `accent` của bản chạy chờ: mỗi lần khoá đọc lại màu nhấn người dùng chọn (`accent = …` trong
/// ~/.config/tre/config). Luồng riêng, mở sẵn: ổ đang nghẽn thì việc kiểm mật khẩu không phải chờ nó.
fn accent_thread(locks: mpsc::Receiver<()>, reply: channel::Sender<Reply>) {
    for () in locks {
        ui_kit::palette::load_accent();
        let _ = reply.send(Reply::Accent);
    }
}

/// Phần của một lần khoá, bỏ hết khi mở khoá xong.
#[derive(Default)]
struct Entry {
    password: Secret,
    status: Status,
    attempts: u32,
    caps_lock: bool,
    ctrl: bool,
    locked: bool,
    /// Mật khẩu đã đúng nhưng compositor chưa báo "đã khoá": mở khoá ngay khi nó báo.
    unlock_pending: bool,
    /// Số của lần khoá này: kết quả PAM của lần khoá trước không được mở khoá lần này.
    epoch: u64,
}

/// Việc phải làm sau một kết quả kiểm mật khẩu.
#[derive(Debug, PartialEq)]
enum Next {
    Unlock,
    Redraw,
    Nothing,
}

impl Entry {
    fn reset(&mut self) {
        // Mật khẩu cũ được xoá trắng khi `Secret` bị bỏ.
        *self = Entry { epoch: self.epoch + 1, ..Entry::default() };
    }

    fn checked(&mut self, epoch: u64, result: Result<(), String>) -> Next {
        if epoch != self.epoch {
            return Next::Nothing;
        }
        match result {
            Ok(()) if self.locked => Next::Unlock,
            Ok(()) => {
                self.unlock_pending = true;
                Next::Nothing
            }
            Err(message) => {
                self.attempts += 1;
                self.status = Status::Wrong { attempts: self.attempts, message };
                Next::Redraw
            }
        }
    }
}

struct Locker {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    subcompositor: Option<SubcompositorState>,
    shm: Shm,
    pool: SlotPool,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    loop_handle: LoopHandle<'static, Locker>,
    qh: QueueHandle<Locker>,

    lock_state: SessionLockState,
    /// Không có khi đang chạy chờ.
    lock: Option<SessionLock>,
    standby: bool,
    /// Đã vẽ thử lần đầu: từ đó màn hình đổi là vẽ thử lại.
    warmed: bool,
    /// stdin đã đóng (compositor thoát): mở khoá xong thì thoát.
    orphan: bool,
    /// Đồng hồ mỗi giây, chỉ chạy khi đang khoá.
    clock_timer: Option<RegistrationToken>,
    views: Vec<View>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    auth: mpsc::Sender<Check>,
    /// Báo luồng `accent` đọc lại màu nhấn (chỉ bản chạy chờ).
    accent: Option<mpsc::Sender<()>>,

    fonts: Fonts,
    display_name: String,
    entry: Entry,
    clock: String,
    date: String,
    exit: Option<i32>,
}

pub fn run(standby: bool, now: bool) -> Result<(), Box<dyn std::error::Error>> {
    // Chương trình giữ mật khẩu: không cho dump bộ nhớ (chạy với file capability thì kernel đã đặt vậy).
    // An toàn: prctl chỉ đổi cờ dump của tiến trình này.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0 as libc::c_ulong);
    }
    if standby {
        // Log vào session.log qua luồng riêng: ổ đang ghi dồn thì luồng ghi phải chờ.
        platform::logpipe::detach("tre-lock");
        platform::memlock::keep_heap();
    }
    // Màu nhấn người dùng chọn (`accent = …` trong ~/.config/tre/config).
    ui_kit::palette::load_accent();
    let conn = Connection::connect_to_env()?;
    let (globals, mut event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<'static, Locker> = EventLoop::try_new()?;

    let compositor = CompositorState::bind(&globals, &qh)?;
    let subcompositor = SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh).ok();
    let shm = Shm::bind(&globals, &qh)?;
    let lock_state = SessionLockState::new(&globals, &qh);
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, NoEvents).ok();
    let fractional = globals.bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, NoEvents).ok();

    let fonts = Fonts::load().ok_or("không tìm thấy font nào để vẽ")?;
    let (login, display_name) = crate::user::current_user();
    let (reply, replies) = channel::channel();
    let (auth, jobs) = mpsc::channel();
    // Ngăn xếp nhỏ: `mlockall` giữ cả ngăn xếp của mỗi luồng trong RAM.
    let accent = if standby {
        let (tx, locks) = mpsc::channel();
        let reply = reply.clone();
        std::thread::Builder::new().name("accent".into()).stack_size(256 << 10).spawn(move || accent_thread(locks, reply))?;
        Some(tx)
    } else {
        None
    };
    std::thread::Builder::new().name("auth".into()).stack_size(1 << 20).spawn(move || auth_thread(&login, standby, jobs, reply))?;
    event_loop
        .handle()
        .insert_source(replies, |event, _, locker| {
            if let channel::Event::Msg(reply) = event {
                locker.auth_reply(reply);
            }
        })
        .map_err(|e| e.error)?;

    let mut locker = Locker {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        subcompositor,
        // Nhỏ: nới ra theo ảnh thật (lần vẽ thử của bản chạy chờ), `mlockall` giữ cả vùng này.
        pool: SlotPool::new(64 << 10, &shm)?,
        shm,
        viewporter,
        fractional,
        loop_handle: event_loop.handle(),
        qh: qh.clone(),
        lock_state,
        lock: None,
        standby,
        warmed: false,
        orphan: false,
        clock_timer: None,
        views: Vec::new(),
        keyboard: None,
        auth,
        accent,
        fonts,
        display_name,
        entry: Entry::default(),
        clock: platform::time::clock(),
        date: platform::time::today(),
        exit: None,
    };

    if standby {
        let stdin = std::fs::File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
        event_loop
            .handle()
            .insert_source(Generic::new(stdin, Interest::READ, Mode::Level), |_, stdin, locker| {
                Ok(match platform::memlock::read_wake(&**stdin) {
                    Some(true) => {
                        locker.engage();
                        PostAction::Continue
                    }
                    Some(false) => {
                        locker.stdin_closed();
                        PostAction::Remove
                    }
                    None => PostAction::Continue,
                })
            })
            .map_err(|e| e.error)?;
        // Hai vòng: vòng đầu có các màn hình, vòng sau có cỡ logic của chúng.
        event_queue.roundtrip(&mut locker)?;
        event_queue.roundtrip(&mut locker)?;
        // Phần còn lại (vẽ thử, khoá bộ nhớ) làm khi PAM mở xong (`Reply::Ready`), không chờ nó ở đây: khoá
        // ngay thì màn khoá phải hiện dù PAM còn đang đọc ổ.
        if now {
            locker.engage();
        }
    } else {
        locker.engage();
        if locker.lock.is_none() {
            return Err("compositor không hỗ trợ khoá màn hình (giao thức ext-session-lock)".into());
        }
    }

    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;
    let code = loop {
        if let Some(code) = locker.exit {
            break code;
        }
        event_loop.dispatch(None, &mut locker)?;
    };
    // Gửi nốt yêu cầu mở khoá trước khi thoát.
    drop(locker);
    let _ = conn.roundtrip();
    let _ = std::io::stderr().flush();
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

impl Locker {
    /// Khoá màn hình. Đang khoá (hay đang chờ compositor trả lời) thì thôi.
    fn engage(&mut self) {
        if self.lock.is_some() {
            return;
        }
        match self.lock_state.lock(&self.qh) {
            Ok(lock) => self.lock = Some(lock),
            Err(e) => {
                eprintln!("Compositor không hỗ trợ khoá màn hình: {e}");
                self.exit = Some(1);
                return;
            }
        }
        self.clock = platform::time::clock();
        self.date = platform::time::today();
        let qh = self.qh.clone();
        for output in self.output_state.outputs().collect::<Vec<_>>() {
            self.add_view(&qh, output);
        }
        let tick = Timer::from_duration(Duration::from_secs(1));
        self.clock_timer = self
            .loop_handle
            .insert_source(tick, |_, _, locker| {
                let now = platform::time::clock();
                if now != locker.clock {
                    locker.clock = now;
                    locker.date = platform::time::today();
                    locker.draw_all();
                }
                TimeoutAction::ToDuration(Duration::from_secs(1))
            })
            .inspect_err(|e| eprintln!("tre-lock: không hẹn được giờ cho đồng hồ ({})", e.error))
            .ok();
        if let Some(accent) = &self.accent {
            let _ = accent.send(());
        }
    }

    /// Đã mở khoá (hay compositor bỏ lần khoá này): dọn sạch, bản chạy chờ thì về chờ, không thì thoát.
    fn release(&mut self, code: i32) {
        if let Some(lock) = self.lock.take()
            && self.entry.locked
        {
            lock.unlock();
        }
        self.views.clear();
        if let Some(timer) = self.clock_timer.take() {
            self.loop_handle.remove(timer);
        }
        self.entry.reset();
        if !self.standby || self.orphan {
            self.exit = Some(code);
        }
    }

    /// Compositor đã thoát hay thôi dùng bản này. Đã khoá, hay đã xin khoá mà chưa có trả lời, thì còn ở lại:
    /// thoát lúc đó chỉ để lại màn hình che mà không ai nhận mật khẩu (mở khoá, hay bị từ chối, thì `release`
    /// thoát).
    fn stdin_closed(&mut self) {
        self.orphan = true;
        if self.lock.is_none() {
            self.exit = Some(0);
        }
    }

    fn outputs_changed(&mut self) {
        // Màn hình mới hay đổi tỉ lệ lúc đang chờ: vẽ thử lại để lần khoá sau không phải xin thêm bộ nhớ.
        if self.warmed && self.lock.is_none() {
            self.warm_up();
        }
    }

    /// Vẽ thử cho mọi màn hình: font và hình chữ được nạp, pool đủ chỗ cho hai khung của mỗi màn hình (khung
    /// thứ hai tới khi compositor còn giữ khung đầu).
    fn warm_up(&mut self) {
        let small = self.subcompositor.is_some() && self.viewporter.is_some();
        let fractional = self.fractional.is_some() && self.viewporter.is_some();
        let sizes: Vec<(u32, u32, f32)> = self
            .output_state
            .outputs()
            .filter_map(|o| self.output_state.info(&o))
            .filter_map(|i| {
                let logical = i.logical_size?;
                let mode = i.modes.iter().find(|m| m.current && fractional).map(|m| m.dimensions);
                let scale = mode.and_then(|mode| output_scale(mode, logical)).unwrap_or(i.scale_factor.max(1) as f32);
                Some((logical.0.max(0) as u32, logical.1.max(0) as u32, ui_kit::scale::buffer_scale(scale, fractional)))
            })
            .collect();
        let wrong = Status::Wrong { attempts: 2, message: "Wrong password".into() };
        let mut held = Vec::new();
        for (w, h, scale) in sizes {
            let mut canvases = Vec::new();
            for (time, typed, status) in [("01:23", 0, &Status::Idle), ("45:67", 9, &Status::Checking), ("89:00", 0, &wrong)] {
                let frame = draw::View { time, date: &self.date, user: &self.display_name, typed, status, caps_lock: true };
                let parts = if small { draw::parts(&mut self.fonts, &frame, w, h, scale) } else { None };
                canvases = match parts {
                    Some(parts) => parts.map(|p| draw::draw_part(&mut self.fonts, &frame, w, h, scale, p)).into(),
                    None => vec![draw::draw(&mut self.fonts, &frame, w, h, scale)],
                };
            }
            for canvas in &canvases {
                held.extend([wl::opaque_buffer(&mut self.pool, canvas), wl::opaque_buffer(&mut self.pool, canvas)]);
            }
            held.push(wl::opaque_buffer(&mut self.pool, &Canvas::new(1, 1, PAGE)));
        }
    }

    /// Dựng bề mặt khoá cho một màn hình.
    fn add_view(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let Some(lock) = &self.lock else { return };
        if self.views.iter().any(|v| v.output == output) {
            return;
        }
        let surface = self.compositor.create_surface(qh);
        // Tỉ lệ lẻ cần cả hai: fractional-scale báo tỉ lệ, viewport đặt cỡ logic cho ảnh.
        let viewport = self.viewporter.as_ref().map(|vp| vp.get_viewport(&surface, qh, NoEvents));
        let fractional = match (&self.fractional, &viewport) {
            (Some(f), Some(_)) => Some(f.get_fractional_scale(&surface, qh, OnScale(Locker::scale_changed))),
            _ => None,
        };
        let children = self.subcompositor.as_ref().zip(self.viewporter.as_ref()).map(|(sub, vp)| {
            [(); 2].map(|()| {
                let (sub, child) = sub.create_subsurface(surface.clone(), qh);
                Child { viewport: vp.get_viewport(&child, qh, NoEvents), surface: child, sub }
            })
        });
        let scale = self.output_state.info(&output).map_or(1, |i| i.scale_factor.max(1)) as f32;
        let surface = lock.create_lock_surface(surface, &output, qh);
        self.views.push(View { output, surface, viewport, fractional, children, backdrop: None, size: (0, 0), scale });
    }

    /// Compositor báo tỉ lệ mới cho bề mặt khoá của một màn hình.
    fn scale_changed(&mut self, proxy: &WpFractionalScaleV1, scale: f32) {
        if let Some(i) = self.views.iter().position(|v| v.fractional.as_ref() == Some(proxy)) {
            self.views[i].scale = scale;
            self.draw_view(i);
        }
    }

    fn draw_all(&mut self) {
        for i in 0..self.views.len() {
            self.draw_view(i);
        }
    }

    fn draw_view(&mut self, i: usize) {
        let Some(view) = self.views.get_mut(i) else { return };
        let (w, h) = view.size;
        if w == 0 || h == 0 {
            return;
        }
        // Không có viewport thì ảnh phải đúng bằng cỡ logic × một tỉ lệ nguyên.
        let scale = ui_kit::scale::buffer_scale(view.scale, view.viewport.is_some());
        let frame = draw::View {
            time: &self.clock,
            date: &self.date,
            user: &self.display_name,
            typed: self.entry.password.chars(),
            status: &self.entry.status,
            caps_lock: self.entry.caps_lock,
        };
        let surface = view.surface.wl_surface();
        let parts = view.children.as_ref().and_then(|_| draw::parts(&mut self.fonts, &frame, w, h, scale));
        if let (Some(children), Some(parts)) = (&view.children, parts) {
            let key = (w, h, scale.to_bits());
            let fresh = view.backdrop != Some(key);
            if fresh {
                let whole = Part { x: 0, y: 0, w, h };
                view.backdrop = None;
                if !attach(&mut self.pool, surface, view.viewport.as_ref(), whole, scale, &Canvas::new(1, 1, PAGE)) {
                    return;
                }
            }
            let mut complete = true;
            // Dòng gợi ý không đổi theo trạng thái: chỉ vẽ lại khi màn hình đổi cỡ hay tỉ lệ.
            for (child, part) in children.iter().zip(parts).take(if fresh { 2 } else { 1 }) {
                let canvas = draw::draw_part(&mut self.fonts, &frame, w, h, scale, part);
                if attach(&mut self.pool, &child.surface, Some(&child.viewport), part, scale, &canvas) {
                    child.sub.set_position(part.x as i32, part.y as i32);
                    child.surface.commit();
                } else {
                    complete = false;
                }
            }
            // Thiếu mảnh nào thì lần vẽ sau làm lại cả.
            view.backdrop = complete.then_some(key);
        } else {
            let canvas = draw::draw(&mut self.fonts, &frame, w, h, scale);
            if !attach(&mut self.pool, surface, view.viewport.as_ref(), Part { x: 0, y: 0, w, h }, scale, &canvas) {
                return;
            }
            if view.backdrop.take().is_some() {
                for child in view.children.iter().flatten() {
                    child.surface.attach(None, 0, 0);
                    child.surface.commit();
                }
            }
        }
        // Subsurface ở chế độ đồng bộ: mọi thay đổi ở trên hiện cùng lúc với lần commit này.
        surface.commit();
    }

    fn key(&mut self, event: KeyEvent) {
        // Phím lặp còn lại sau khi mở khoá không được gõ vào lần khoá sau.
        if self.lock.is_none() || self.entry.status == Status::Checking {
            return;
        }
        let k = event.keysym;
        if k == Keysym::Return || k == Keysym::KP_Enter {
            self.submit();
            return;
        }
        let entry = &mut self.entry;
        if k == Keysym::BackSpace {
            if entry.ctrl { entry.password.clear() } else { entry.password.pop() }
        } else if k == Keysym::Escape || (entry.ctrl && (k == Keysym::u || k == Keysym::U)) {
            entry.password.clear();
        } else if let Some(text) = event.utf8.as_deref().filter(|t| !entry.ctrl && !t.chars().any(char::is_control)) {
            entry.password.push_str(text);
        } else {
            return;
        }
        entry.status = if entry.password.is_empty() { Status::Idle } else { Status::Typing };
        self.draw_all();
    }

    /// Enter: kiểm tra mật khẩu ở luồng riêng để màn hình vẫn vẽ "Đang kiểm tra…".
    fn submit(&mut self) {
        if self.entry.password.is_empty() {
            return;
        }
        self.entry.status = Status::Checking;
        self.draw_all();
        let job = Check { epoch: self.entry.epoch, password: self.entry.password.take() };
        if let Err(mpsc::SendError(Check { mut password, .. })) = self.auth.send(job) {
            // Luồng kiểm đã chết: thoát, màn hình vẫn che, bấm phím là compositor mở bản mới.
            platform::secret::wipe_string(&mut password);
            eprintln!("tre-lock: luồng kiểm mật khẩu đã dừng");
            self.exit = Some(1);
        }
    }

    fn auth_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Ready if self.standby => {
                self.warm_up();
                self.warmed = true;
                platform::memlock::lock_all("tre-lock");
            }
            Reply::Ready => {}
            Reply::Accent => self.draw_all(),
            Reply::Checked(epoch, result) => match self.entry.checked(epoch, result) {
                Next::Unlock => self.release(0),
                Next::Redraw => self.draw_all(),
                Next::Nothing => {}
            },
        }
    }
}

/// Tỉ lệ thật của một màn hình (bậc 1/120 của wp_fractional_scale) từ độ phân giải và cỡ logic: chưa có bề mặt
/// khoá thì compositor chưa báo tỉ lệ lẻ. So cạnh dài: màn hình xoay 90° đổi chỗ hai cạnh của cỡ logic.
fn output_scale(mode: (i32, i32), logical: (i32, i32)) -> Option<f32> {
    let (mode, logical) = (mode.0.max(mode.1), logical.0.max(logical.1));
    (mode > 0 && logical > 0).then(|| (mode as f32 / logical as f32 * 120.0).round() / 120.0)
}

/// Gắn `canvas` (ảnh của mảnh `part`) vào `surface`, chưa commit. `false`: không có chỗ cho ảnh.
fn attach(pool: &mut SlotPool, surface: &WlSurface, viewport: Option<&WpViewport>, part: Part, scale: f32, canvas: &Canvas) -> bool {
    let Some(buffer) = wl::opaque_buffer(pool, canvas) else { return false };
    if buffer.attach_to(surface).is_err() {
        return false;
    }
    wl::set_scale(surface, viewport, (part.w as i32, part.h as i32), scale);
    surface.damage_buffer(0, 0, canvas.width as i32, canvas.height as i32);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(entry: &mut Entry) {
        entry.password.push_str("abc");
        entry.status = Status::Checking;
        entry.locked = true;
    }

    #[test]
    fn unlocking_forgets_everything_about_the_last_lock() {
        let mut entry = Entry::default();
        typed(&mut entry);
        assert_eq!(entry.checked(0, Err("Wrong password".into())), Next::Redraw);
        (entry.caps_lock, entry.ctrl, entry.unlock_pending) = (true, true, true);
        entry.reset();
        assert!(entry.password.is_empty() && entry.status == Status::Idle);
        assert_eq!((entry.attempts, entry.caps_lock, entry.ctrl, entry.locked, entry.unlock_pending, entry.epoch), (0, false, false, false, false, 1));
    }

    #[test]
    fn a_result_for_an_earlier_lock_never_unlocks_this_one() {
        let mut entry = Entry::default();
        typed(&mut entry);
        // Compositor bỏ lần khoá trong lúc PAM còn đang kiểm, rồi khoá lại.
        entry.reset();
        entry.locked = true;
        assert_eq!(entry.checked(0, Ok(())), Next::Nothing);
        assert!(!entry.unlock_pending);
        assert_eq!(entry.checked(1, Ok(())), Next::Unlock);
    }

    #[test]
    fn the_scale_of_an_output_comes_from_its_mode_and_logical_size() {
        // Cỡ logic đã làm tròn (3840 / 2,25 = 1706,67), màn hình xoay dọc, cỡ chưa biết.
        assert_eq!(output_scale((3840, 2160), (1707, 960)), Some(2.25));
        assert_eq!(output_scale((1920, 1080), (864, 1536)), Some(1.25));
        assert_eq!(output_scale((2560, 1440), (2560, 1440)), Some(1.0));
        assert_eq!(output_scale((0, 0), (1707, 960)), None);
    }

    #[test]
    fn a_right_password_before_locked_waits_for_it() {
        let mut entry = Entry::default();
        assert_eq!(entry.checked(0, Ok(())), Next::Nothing);
        assert!(entry.unlock_pending);
    }
}
