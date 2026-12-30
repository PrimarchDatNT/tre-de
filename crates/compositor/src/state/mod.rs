#![cfg(target_os = "linux")]
//! Trạng thái của compositor và việc đặt cửa sổ lên màn hình.

pub mod accent;
pub mod arrange;
pub mod decor;
pub mod desks;
pub mod displays;
pub mod frame;
pub mod geometry;
pub mod launch;
pub mod lock;
pub mod night;
pub mod outputs;
pub mod screen_power;
pub mod surface;

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use layout::{Dir, NodeId, WinId};
use smithay::desktop::{PopupManager, Space, Window};
use smithay::input::{Seat, SeatState};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{EventLoop, Interest, LoopHandle, LoopSignal, Mode as LoopMode, PostAction, RegistrationToken};
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::{Display, DisplayHandle};
use smithay::utils::{Logical, Point};
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::pointer_gestures::PointerGesturesState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::shell::wlr_layer::WlrLayerShellState;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::input::pointer::CursorImageStatus;
use smithay::wayland::dmabuf::{DmabufGlobal, DmabufState};
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::idle_inhibit::IdleInhibitManagerState;
use smithay::wayland::input_method::InputMethodManagerState;
use smithay::wayland::virtual_keyboard::VirtualKeyboardManagerState;
use smithay::wayland::xdg_activation::XdgActivationState;
use smithay::wayland::xdg_foreign::XdgForeignState;
use smithay::wayland::xdg_toplevel_tag::XdgToplevelTagManager;
use smithay::wayland::session_lock::SessionLockManagerState;
use smithay::wayland::text_input::TextInputManagerState;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::socket::ListeningSocketSource;

use crate::input::keymap::Keymap;
use crate::domain::input::{CursorShape, Mod};
use crate::ports::{ProcessLauncher, Spawner};
use crate::render::backend::{Backend, NoBackend};
use crate::render::cursor::DndIcon;
use crate::domain::config::Config;
use crate::domain::font_settings::{FontSettings, Subpixels};
use crate::render::decorations::{DecoCache, DividerSpec};
use crate::state::decor::{DecoHit, DecorUi};
use crate::state::desks::{Desk, Desks, tile_area};
use crate::services::ipc_server::Ipc;
use crate::state::lock::{Lock, LockCommand};

/// Mở các app tự khởi động (`app::session::autostart`): thiết lập chữ của phiên, Xwayland có mở theo
/// nhu cầu không.
pub type Autostart = fn(&mut dyn Spawner, Option<&FontSettings>, bool, &[String]);

/// Một khe kéo được: giữa ô `index` và `index + 1` của nhóm `split`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DividerRef {
    pub split: NodeId,
    pub index: usize,
    pub dir: Dir,
}

/// Vạch chừa ra chừng này ở mỗi đầu khe.
const LINE_INSET: f32 = 28.0;
/// Vùng bắt khe để kéo đổi tỉ lệ rộng hơn khe chừng này pixel mỗi bên.
const DIVIDER_GRIP: f32 = 3.0;

/// Giữ phím bao lâu thì bắt đầu lặp, và lặp bao nhiêu lần mỗi giây (gửi cho app, và dùng cho phím
/// âm lượng / độ sáng compositor tự lặp).
pub const REPEAT_DELAY_MS: u64 = 200;
pub const REPEAT_RATE: u64 = 25;

pub struct Comp {
    pub start_time: Instant,
    /// Có khi máy đang thiếu RAM (`check_memory`, mỗi giây): timer báo vẽ thưa cho cửa sổ bị che
    /// (`send_covered_frames`).
    pub low_memory: Option<RegistrationToken>,
    pub socket_name: OsString,
    pub display_handle: DisplayHandle,
    pub loop_handle: LoopHandle<'static, LoopData>,
    pub space: Space<Window>,
    pub loop_signal: LoopSignal,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    #[allow(dead_code)] // chỉ để global sống suốt phiên
    pub xdg_decoration_state: XdgDecorationState,
    pub layer_shell_state: WlrLayerShellState,
    pub shm_state: ShmState,
    #[allow(dead_code)] // chỉ để global sống suốt phiên
    pub output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Comp>,
    pub data_device_state: DataDeviceState,
    /// Dán bằng nút giữa chuột, và data-control cho trình quản lý clipboard (`wayland::seat`).
    pub selection: crate::wayland::seat::Selection,
    pub session_lock_state: SessionLockManagerState,
    pub popups: PopupManager,
    pub seat: Seat<Self>,

    pub config: Config,
    /// Tỉ lệ tự đoán cho từng màn hình (theo tên), dùng khi cấu hình không đặt tỉ lệ.
    pub auto_scale: HashMap<String, f64>,
    /// Màn hình chính (thanh bar, menu ứng dụng, ba desktop): tên cổng; `None` là màn hình đầu tiên.
    /// Tính lại mỗi lần cắm / rút (`Comp::refresh_primary`). Xem `state::outputs::main_output`.
    pub primary: Option<String>,
    /// Màn hình người dùng chọn làm màn hình chính trong phiên này (tên cổng), kể cả màn hình không
    /// báo EDID (không nhớ được qua `outputs.json`). Rút màn hình đó thì quên.
    pub primary_choice: Option<String>,
    /// Nắp laptop đang gập.
    pub lid_closed: bool,
    /// Màn hình laptop đang tắt vì gập nắp khi cắm màn hình ngoài (tên cổng): mở nắp thì bật lại.
    pub lid_off: Option<String>,
    /// Soi gương: mọi màn hình hiện cùng một hình (thay vì xếp cạnh nhau). Xem `outputs_changed`.
    pub mirror: bool,
    /// Màn hình người dùng tắt (chế độ "chỉ màn hình kia"). Còn cắm nhưng không vẽ gì lên.
    pub outputs_off: HashSet<String>,
    /// Soi gương: tỉ lệ cũ của các màn hình phụ đã đổi tỉ lệ để hiện trọn màn hình chính, trả lại khi
    /// thôi soi gương (`Comp::apply_mirror_scales`).
    pub mirror_scales: HashMap<String, f64>,
    pub lock: Lock,

    pub desks: Desks,
    pub mod_key: Mod,
    /// Phím tắt người dùng tự đặt (`bind.`), nạp lại khi file cấu hình đổi (`services::keymap_watch`).
    pub keymap: Keymap,
    pub ipc: Ipc,

    /// Khe đang được kéo.
    pub drag: Option<DividerRef>,
    /// Khe đang nằm dưới con trỏ.
    pub hover_divider: Option<DividerRef>,
    /// Bề mặt nằm dưới con trỏ và gốc của nó, như đã báo cho app lần gần nhất.
    pub(crate) pointer_on: Option<geometry::SurfaceAt>,
    pub cursor: CursorShape,
    /// Lần bấm khe gần nhất, để nhận ra bấm đúp.
    pub last_divider_click: Option<(DividerRef, Instant)>,
    /// Cú bấm vừa rồi do compositor dùng (bấm vào khe), nên lần thả nút cũng không gửi cho app.
    pub swallow_release: bool,
    /// Cử chỉ touchpad vừa bật màn hình: bỏ, không gửi cho app, tới lần kết thúc (`input::gestures`).
    pub swallow_gesture: crate::input::gestures::Swallow,
    /// Phím âm lượng / độ sáng đang giữ và lặp lại.
    pub media_repeat: Option<crate::input::media::Repeat>,
    /// Đang giữ phím Super mà chưa bấm phím, nút chuột nào khác.
    pub super_alone: bool,
    /// Vừa thả phím Super bấm một mình: báo bar mở menu ứng dụng.
    pub launcher_request: bool,
    /// Đang chạy làm màn hình đăng nhập (`tre --greeter`): phím tắt không chạy, như lúc khoá.
    pub greeter: bool,
    /// Màu chỗ không có gì che: `CLEAR`, hay nền của màn hình đăng nhập (`/etc/tre/greeter.conf`).
    pub clear: [f32; 4],
    /// Hình con trỏ trong lúc kéo cửa sổ tự do (ưu tiên hơn hình theo khe).
    pub grab_cursor: Option<CursorShape>,
    /// Cửa sổ tự do đang được kéo đổi cỡ.
    pub resizing: Option<WinId>,
    /// Đang kéo cửa sổ chạm mép màn hình: ô nó sẽ được xếp vào khi thả chuột.
    pub snap_preview: Option<(WinId, layout::Snap)>,
    /// Đang giữ Shift kéo cửa sổ tự do: chia đôi màn hình với cửa sổ dưới con trỏ khi thả chuột.
    pub split_preview: Option<(WinId, layout::SplitDrop)>,
    /// Vùng (màn hình dưới con trỏ) của `snap_preview` / `split_preview`: thả ra thì xếp theo vùng đó.
    pub preview_area: Option<layout::Geo>,
    /// Cửa sổ tự do đang được kéo di chuyển (đã kéo đi thật), để nhấn / nhả Shift đổi khung xem trước.
    pub moving: Option<WinId>,
    /// Đang kéo một cửa sổ ở Desktop 2: chỗ nó sẽ vào khi thả chuột.
    pub tile_drop: Option<(WinId, layout::DropTarget)>,
    /// Đang kéo một ô của Desktop 2 trên màn hình phụ: thả ra thì nó thành cửa sổ tự do của màn hình
    /// đó (tên cổng), ở chỗ này.
    pub tile_to_side: Option<(WinId, String, layout::Geo)>,
    /// Đã hẹn xếp lại cửa sổ ở vòng sự kiện tới (xem `arrange_soon`).
    arrange_queued: bool,
    /// Thanh tiêu đề và viền của cửa sổ tự do (Desktop 3).
    pub decor: DecorUi,
    /// Ảnh thanh tiêu đề và viền đã vẽ (giữ giữa các khung hình).
    pub deco_cache: DecoCache,
    /// `outputs.json` trong RAM.
    pub saved_outputs: crate::services::disk::SavedOutputs,

    /// Hình con trỏ app đang yêu cầu (backend phần cứng tự vẽ con trỏ theo đây).
    pub cursor_status: CursorImageStatus,
    /// Icon đi theo con trỏ trong lúc app kéo thả.
    pub dnd_icon: Option<DndIcon>,
    /// Nơi compositor vẽ ra: phần cứng (udev) hoặc cửa sổ lồng (winit); `NoBackend` lúc chưa mở
    /// màn hình.
    pub backend: Box<dyn Backend>,
    /// Cho app gửi ảnh nằm sẵn trên GPU (chỉ có khi chạy trên phần cứng).
    pub dmabuf: Option<(DmabufState, DmabufGlobal)>,
    /// App xin đưa cửa sổ ra trước (xem `state::launch`).
    pub xdg_activation_state: XdgActivationState,
    /// Cửa sổ của app này làm cửa sổ cha cho hộp thoại của app khác (hộp chọn tệp của portal).
    pub xdg_foreign_state: XdgForeignState,
    /// Bề mặt layer-shell (thanh bar…) chưa có màn hình nào để hiện: màn hình của nó vừa rút, hay
    /// nó mở lúc không có màn hình. Cắm màn hình vào thì đặt lên đó (`outputs_changed`).
    pub orphan_layers: Vec<smithay::desktop::LayerSurface>,
    /// Bề mặt layer-shell xin riêng một màn hình (hình nền, dock của từng màn hình) và tên màn hình đó:
    /// màn hình đó tắt thì tạm nằm ở màn hình chính, bật lại thì về (`Comp::outputs_changed`). Bề mặt
    /// không xin màn hình nào (thanh bar, bảng của nó, menu ứng dụng…) luôn theo màn hình chính.
    pub layer_homes: Vec<(smithay::desktop::LayerSurface, String)>,
    /// Lần gần nhất người dùng bấm biểu tượng của app ở khay hay mục trong menu của nó (bar báo bằng
    /// `TrayClicked`): app được đưa cửa sổ của nó ra trước trong chốc lát (`domain::activation`).
    /// Kèm tiến trình sở hữu biểu tượng, nếu bar hỏi được.
    pub tray_clicked: Option<(std::time::Instant, Option<u32>)>,
    /// Serial của cú bấm chuột gần nhất vào thanh bar hay thông báo (layer-shell lớp Top / Overlay):
    /// mã kích hoạt mang cú bấm đó (mako khi bấm thông báo) được dùng (`domain::activation`).
    pub layer_press: Option<smithay::utils::Serial>,
    /// Số liệu khung hình, số lần app vẽ (`domain::stats`; `tre --stats`).
    pub stats: crate::domain::stats::FrameStats,
    /// Mở chương trình con (app, terminal, màn khoá…) và dọn khi chúng thoát.
    pub launcher: Box<dyn ProcessLauncher>,
    /// Night Light: màn hình ngả vàng ban đêm (`state::night`).
    pub night: crate::state::night::Night,
    /// Có app vừa ngắt kết nối (đặt ở `ClientState::disconnected`, xử lý cuối mỗi vòng sự kiện).
    pub clients_gone: Arc<AtomicBool>,
    /// Tiến trình xwayland-satellite đang chạy (cửa sổ của app X11 tới qua kết nối của nó).
    pub xwayland_pid: Arc<AtomicU32>,
    /// Việc đã mở xwayland-satellite.
    pub xwayland_job: Option<crate::ports::JobId>,
    /// Socket X11 chờ app X11 đầu tiên rồi mới mở xwayland-satellite (`services::xwayland`).
    pub xwayland: Option<crate::services::xwayland::Xwayland>,
    /// Màn hình đang tắt (`state::screen_power`): không vẽ gì, thao tác bất kỳ thì bật lại.
    pub screens_off: bool,
    /// Lần tắt màn hình gần nhất.
    pub screens_off_at: std::time::Instant,
    /// Lúc xin tắt màn hình, đang chờ khoá xong (`state::screen_power`).
    pub screen_off_requested: Option<std::time::Instant>,
    /// App tự khởi động đang chờ thanh bar vẽ khung đầu tiên (xem `run_pending_autostart`); nhận
    /// thiết lập chữ của phiên để chép sang gsettings, và Xwayland có mở theo nhu cầu không.
    pub pending_autostart: Option<Autostart>,
    /// Trình quản lý tiến trình chạy chờ sẵn (Ctrl+Shift+Esc).
    pub taskman: crate::services::taskman::Taskman,
    /// Giữ buffer GPU của app và của TRE trong RAM (`None`: chạy lồng, GPU không hợp hay bị tắt).
    pub gpu_hold: Option<crate::services::gpu_hold::GpuHold>,
    /// Cách xếp điểm con của màn hình đầu tiên (`backend::udev::connectors`).
    pub screen_subpixels: Option<Subpixels>,
    /// Thiết lập chữ của phiên, quyết định lúc vào phiên (`app::session::apply_text_settings`).
    pub text_settings: Option<FontSettings>,
    /// Lúc compositor bắt đầu chạy (ghi vào log thanh bar hiện sau bao lâu).
    pub started: std::time::Instant,
    /// Chế độ hiển thị vừa đổi bằng `tre --output`, đang chờ xác nhận (`state::displays`).
    pub output_change: Option<crate::state::displays::PendingChange>,
}

impl Comp {
    pub fn new(
        event_loop: &mut EventLoop<'static, LoopData>,
        display: Display<Self>,
        mod_key: Mod,
        config: Config,
        lock_command: Option<LockCommand>,
        launcher: Box<dyn ProcessLauncher>,
    ) -> Self {
        let dh = display.handle();
        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let xdg_decoration_state = XdgDecorationState::new::<Self>(&dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let mut seat_state = SeatState::new();
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let selection = crate::wayland::seat::Selection::new(&dh);

        // Gõ tiếng Việt: bộ gõ (fcitx5) nói chuyện qua input-method, app nhận chữ qua text-input.
        // fcitx5 chỉ dùng input-method khi có cả virtual-keyboard (để trả lại các phím nó không
        // xử lý); thiếu nó thì fcitx5 bỏ qua, app Wayland (Slack, Chromium…) không gõ được tiếng Việt.
        TextInputManagerState::new::<Self>(&dh);
        InputMethodManagerState::new::<Self, _>(&dh, |_client| true);
        VirtualKeyboardManagerState::new::<Self, _>(&dh, |_client| true);
        // xwayland-satellite và nhiều app cần viewporter để co giãn ảnh; app vẽ sắc nét ở tỉ lệ lẻ
        // (1,25; 1,5…) nhờ fractional-scale cùng viewporter.
        ViewporterState::new::<Self>(&dh);
        FractionalScaleManagerState::new::<Self>(&dh);
        // Khoá màn hình (chương trình khoá nào hỗ trợ ext-session-lock cũng dùng được), và cho app
        // xin giữ màn hình không tự khoá khi đang xem video.
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&dh, |_client| true);
        IdleInhibitManagerState::new::<Self>(&dh);
        // App xin đưa cửa sổ ra trước (bấm biểu tượng ở khay, mở lại app đang chạy…): `state::launch`.
        let xdg_activation_state = XdgActivationState::new::<Self>(&dh);
        let xdg_foreign_state = XdgForeignState::new::<Self>(&dh);
        // Gwenview luôn tạo đối tượng pointer-gestures; thiếu global thì proxy null và nó chết SIGSEGV
        // khi huỷ (WaylandGestures). Cử chỉ touchpad thật chuyển cho app ở `input::gestures`.
        PointerGesturesState::new::<Self>(&dh);
        // Nhãn cửa sổ (xdg-toplevel-tag): chưa dùng, nhưng thiếu nó thì Spectacle trên KWindowSystem
        // 6.31 chết lúc mở màn chọn vùng (`wayland::xdg_toplevel_tag`).
        XdgToplevelTagManager::new::<Self>(&dh);

        let mut seat: Seat<Self> = seat_state.new_wl_seat(&dh, "seat0");
        // Bàn phím và chuột luôn có. Compositor thật trên phần cứng sẽ theo dõi thiết bị cắm/rút.
        seat.add_keyboard(Default::default(), REPEAT_DELAY_MS as i32, REPEAT_RATE as i32).expect("tạo bàn phím");
        seat.add_pointer();

        let socket_name = Self::init_wayland_listener(display, event_loop);
        let night = crate::state::night::Night::load(&config);
        let (keymap, warnings) = Keymap::new(&config.binds, mod_key);
        if let Some(path) = platform::xdg::app_config_dir().map(|d| d.join("config")) {
            for w in warnings {
                eprintln!("{}: {w}", path.display());
            }
        }

        Self {
            start_time: Instant::now(),
            low_memory: None,
            socket_name,
            display_handle: dh,
            loop_handle: event_loop.handle(),
            space: Space::default(),
            loop_signal: event_loop.get_signal(),
            compositor_state,
            xdg_shell_state,
            xdg_decoration_state,
            layer_shell_state,
            shm_state,
            output_manager_state,
            seat_state,
            data_device_state,
            selection,
            session_lock_state,
            popups: PopupManager::default(),
            seat,
            config,
            auto_scale: HashMap::new(),
            primary: None,
            primary_choice: None,
            lid_closed: crate::domain::displays::read_lid_closed(),
            lid_off: None,
            mirror: false,
            outputs_off: HashSet::new(),
            mirror_scales: HashMap::new(),
            lock: Lock::new(lock_command),
            desks: Desks::new(),
            mod_key,
            keymap,
            ipc: Ipc::default(),
            drag: None,
            hover_divider: None,
            pointer_on: None,
            cursor: CursorShape::Default,
            last_divider_click: None,
            swallow_release: false,
            swallow_gesture: Default::default(),
            media_repeat: None,
            super_alone: false,
            launcher_request: false,
            greeter: false,
            clear: crate::render::elements::CLEAR,
            grab_cursor: None,
            resizing: None,
            snap_preview: None,
            split_preview: None,
            preview_area: None,
            moving: None,
            tile_drop: None,
            tile_to_side: None,
            arrange_queued: false,
            decor: DecorUi::default(),
            deco_cache: DecoCache::default(),
            saved_outputs: crate::services::disk::SavedOutputs::load(),
            cursor_status: CursorImageStatus::default_named(),
            dnd_icon: None,
            backend: Box::new(NoBackend),
            dmabuf: None,
            xdg_activation_state,
            xdg_foreign_state,
            orphan_layers: Vec::new(),
            layer_homes: Vec::new(),
            tray_clicked: None,
            layer_press: None,
            stats: crate::domain::stats::FrameStats::default(),
            launcher,
            night,
            output_change: None,
            clients_gone: Arc::new(AtomicBool::new(false)),
            xwayland_pid: Default::default(),
            xwayland_job: None,
            xwayland: None,
            screens_off: false,
            screens_off_at: std::time::Instant::now(),
            screen_off_requested: None,
            pending_autostart: None,
            gpu_hold: None,
            taskman: Default::default(),
            screen_subpixels: None,
            text_settings: None,
            started: std::time::Instant::now(),
        }
    }

    /// Chạy các app tự khởi động đang chờ (một lần): khi thanh bar vẽ khung đầu tiên, hoặc hết giờ chờ.
    /// Vừa vào phiên, đĩa còn nguội: fcitx5, cổng KDE, KDE Connect… mở cùng lúc với thanh bar thì
    /// giành nhau đọc ổ cứng, thanh bar hiện chậm vài giây (KDE cũng mở app sau khi panel đã lên).
    pub fn run_pending_autostart(&mut self, why: &str) {
        if let Some(autostart) = self.pending_autostart.take() {
            eprintln!("{why} sau {:.1} giây: mở các app tự khởi động.", self.started.elapsed().as_secs_f32());
            let (text, x11, allow) = (self.text_settings.clone(), self.xwayland.is_some(), self.config.autostart_allow.clone());
            self.launcher.run(Box::new(move |spawner| autostart(spawner, text.as_ref(), x11, &allow)));
            self.taskman.start(&mut *self.launcher);
            self.lock.start_standby(&mut *self.launcher);
        }
    }



    /// Khe dưới con trỏ, chỉ có ở Desktop 2. Vùng bắt rộng hơn khe [`DIVIDER_GRIP`] px mỗi bên cho dễ
    /// trúng (các ô nằm sát nhau thì khe rộng 0, vùng bắt đè lên mép hai cửa sổ).
    pub fn divider_at(&self, pos: Point<f64, Logical>) -> Option<DividerRef> {
        // Đang phóng to tạm: các khe đang ẩn dưới cửa sổ, không kéo được.
        if self.desks.desk != Desk::Two || self.desks.zoomed().is_some() {
            return None;
        }
        // Khe nằm dưới bảng đang mở: chuột là của bảng.
        if self.top_layer_under(pos) {
            return None;
        }
        let (px, py) = (pos.x as f32, pos.y as f32);
        let lay = self.desks.tree.layout(tile_area(self.usable_rect(), self.desks.tree.params.gap as i32));
        lay.dividers
            .iter()
            .find(|d| {
                let (gx, gy) = match d.dir {
                    Dir::Row => (DIVIDER_GRIP, 0.0),
                    Dir::Col => (0.0, DIVIDER_GRIP),
                };
                px >= d.rect.x - gx && px < d.rect.x + d.rect.w + gx && py >= d.rect.y - gy && py < d.rect.y + d.rect.h + gy
            })
            .map(|d| DividerRef { split: d.split, index: d.index, dir: d.dir })
    }

    /// Hình con trỏ theo khe đang kéo hoặc đang rê chuột.
    pub fn update_cursor(&mut self) {
        if let Some(shape) = self.grab_cursor {
            self.cursor = shape;
            return;
        }
        if let Some((_, DecoHit::Edge(edges))) = self.decor.hover {
            self.cursor = edges.cursor();
            return;
        }
        self.cursor = match self.drag.or(self.hover_divider).map(|d| d.dir) {
            Some(Dir::Row) => CursorShape::ResizeH,
            Some(Dir::Col) => CursorShape::ResizeV,
            None => CursorShape::Default,
        };
    }

    /// Vạch trên khe đang kéo hoặc đang rê chuột.
    pub(super) fn divider_line(&self) -> Option<DividerSpec> {
        let active = self.drag.or(self.hover_divider)?;
        if self.desks.desk != Desk::Two || self.desks.zoomed().is_some() {
            return None;
        }
        let lay = self.desks.tree.layout(tile_area(self.usable_rect(), self.desks.tree.params.gap as i32));
        let d = lay.dividers.iter().find(|d| d.split == active.split && d.index == active.index)?;
        let (x, y, w, h) = match d.dir {
            Dir::Row => (d.rect.x + d.rect.w / 2.0 - 1.5, d.rect.y + LINE_INSET, 3.0, d.rect.h - 2.0 * LINE_INSET),
            Dir::Col => (d.rect.x + LINE_INSET, d.rect.y + d.rect.h / 2.0 - 1.5, d.rect.w - 2.0 * LINE_INSET, 3.0),
        };
        if w < 1.0 || h < 1.0 {
            return None;
        }
        let is_tile = |w: &&Window| self.desks.id_of_window(w).is_some_and(|id| !self.desks.above_tiles(id));
        let top_tile = self.space.elements().rev().find(is_tile)?.clone();
        Some((top_tile, (x as f64, y as f64).into(), (w.round() as i32, h.round() as i32).into()))
    }

    fn init_wayland_listener(display: Display<Comp>, event_loop: &mut EventLoop<'static, LoopData>) -> OsString {
        let listening_socket = ListeningSocketSource::new_auto().expect("tạo socket Wayland");
        let socket_name = listening_socket.socket_name().to_os_string();
        let handle = event_loop.handle();
        handle
            .insert_source(listening_socket, |client_stream, _, data| {
                let client = ClientState { compositor_state: Default::default(), gone: data.state.clients_gone.clone() };
                if let Err(e) = data.display_handle.insert_client(client_stream, Arc::new(client)) {
                    eprintln!("Không nhận được client mới: {e}");
                }
            })
            .expect("đăng ký socket Wayland");
        handle
            .insert_source(Generic::new(display, Interest::READ, LoopMode::Level), |_, display, data| {
                // An toàn: display không bị huỷ trong lúc dispatch.
                unsafe {
                    display.get_mut().dispatch_clients(&mut data.state).expect("xử lý yêu cầu từ client");
                }
                // Mở/đóng cửa sổ, đổi tiêu đề, đổi con trỏ…, hay chỉ là việc vặt không đổi gì trên màn hình: xét lại
                // cảnh. App gửi khung mới thì `commit` đã gọi `queue_redraw`.
                data.state.backend.queue_recheck();
                Ok(PostAction::Continue)
            })
            .expect("đăng ký display");
        socket_name
    }




















}

pub struct ClientState {
    pub compositor_state: CompositorClientState,
    /// Cờ chung với `Comp::clients_gone`: app này vừa ngắt kết nối.
    gone: Arc<AtomicBool>,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {
        self.gone.store(true, Ordering::Relaxed);
    }
}

/// Dữ liệu của vòng sự kiện: `Comp` và đầu nối tới các app.
pub struct LoopData {
    pub state: Comp,
    pub display_handle: DisplayHandle,
}
