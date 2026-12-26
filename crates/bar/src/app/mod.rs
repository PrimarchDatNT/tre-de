#![cfg(target_os = "linux")]
//! Client layer-shell: thanh bar neo trên cùng màn hình (giữ riêng 34 px), và trung tâm điều khiển
//! mở ra từ bar. Vẽ bằng bộ nhớ dùng chung (wl_shm). Vòng lặp calloop nhận: sự kiện Wayland, tin
//! IPC từ compositor, trạng thái máy từ luồng chạy lệnh (`services::system`), khay ứng dụng chạy
//! nền từ luồng D-Bus (`services::tray`), đồng hồ.
//!
//! - Trung tâm điều khiển là một bề mặt layer-shell lớp Overlay ở góc phải trên, giữ bàn phím khi
//!   mở (gõ mật khẩu Wi-Fi, Esc để lùi/đóng). Kèm một bề mặt trong suốt phủ cả màn hình bên dưới nó:
//!   bấm ra ngoài bảng là đóng.
//! - Phím âm lượng / độ sáng: compositor chuyển phím qua IPC; bar đổi mức ngay trên giao diện, gửi
//!   việc cho backend và hiện bảng mức (OSD): bề mặt lớp Overlay ở giữa phía dưới, không nhận chuột,
//!   tự ẩn sau một lúc.
//! - Phím phát nhạc: gửi việc cho luồng MPRIS (`services::mpris`), bảng mức hiện tên bài; bài đổi trong lúc
//!   bảng còn hiện (bấm bài tiếp) thì bảng cập nhật theo.
//! - Menu ứng dụng (nút `+`, hoặc phím Super bấm một mình — compositor báo qua IPC): bề mặt lớp
//!   Overlay giữ bàn phím, kèm bề mặt trong suốt phủ màn hình để bấm ra ngoài là đóng. App được
//!   compositor chạy (lệnh IPC `Launch`), để nó là con của compositor như mọi app khác.
//! - Thanh bar đang ẩn (Super+Shift+F, hay cửa sổ toàn màn hình che nó) thì phím Super mở bảng gộp giữa màn
//!   hình (`hub.rs`): chọn desktop, menu ứng dụng, trung tâm điều khiển trong một bề mặt.
//! - Màn hình tỉ lệ cao: compositor báo tỉ lệ lẻ qua wp_fractional_scale, vẽ ảnh đúng số pixel thật
//!   rồi dùng viewport đặt cỡ logic. Không có hai giao thức đó thì dùng tỉ lệ nguyên.
//! - Lịch sử clipboard (`clipboard.rs`, như Klipper): trình quản lý clipboard qua ext-data-control;
//!   Super+V (compositor báo qua IPC) mở thẳng trang Clipboard của trung tâm điều khiển.

mod accent;
mod apps_menu;
mod clipboard;
mod controls;
mod display;
mod hub;
mod media;
mod nav;
mod picker;
mod surfaces;
mod wayland;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicI32;
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::reexports::calloop::channel;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopHandle, RegistrationToken};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{wl_keyboard, wl_pointer};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::WpFractionalScaleV1,
};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::Shm;

use ui_kit::wl::{NoEvents, OnScale};

use crate::link::{self, CompositorLink, FromCompositor};
use crate::services::system::{self, Backend};
use crate::model::apps::App;
use crate::services::apps as app_files;
use crate::services::disk;
use crate::ui::bar::{Fonts, HEIGHT, Hit, Region};
use crate::services::icons::IconFinder;
use crate::ui::hub::{HeadHit, Hub};
use crate::ui::hub_windows::List;
use crate::ui::launcher::{self, Launcher};
use crate::services::mpris::{self, Mpris};
use crate::model::player::Player;
use crate::ui::osd::Osd;
use crate::ui::panel::{self, PRegion};
use crate::model::system::System;
use crate::services::tray::{self, Tray};
use crate::model::scroll::ScrollAcc;
use crate::model::startup::{Part, Startup};
use crate::model::tray::{MenuItem, TrayItem};
use ui_kit::Icon;

/// Bảng điều khiển cách mép dưới thanh bar và mép phải màn hình chừng này pixel.
const PANEL_GAP: i32 = 6;

/// Kết quả đọc đĩa ở luồng nền, gửi về vòng lặp chính.
enum Loaded {
    /// Danh sách app (`apps_loaded`).
    Apps(Vec<App>),
    /// Số lần mở từng app, đọc một lần lúc bar mở, trước danh sách app đầu tiên.
    Counts(HashMap<String, u32>),
    /// Biểu tượng menu luồng nền vừa tìm ra (tên → file ảnh, `None`: không có), theo thứ tự menu; đợt
    /// cuối kèm bộ tìm biểu tượng, cho app có sau này (`menu_icons_found`).
    MenuIcons(Vec<(String, Option<PathBuf>)>, Option<IconFinder>),
    /// Biểu tượng tab luồng đĩa vừa tìm (`tab_icon_found`).
    TabIcon(disk::TabIcon),
}
const PANEL_RIGHT: i32 = 8;

/// Bảng mức hiện bao lâu sau lần bấm phím cuối (như KDE).
const OSD_TIMEOUT: Duration = Duration::from_millis(1800);
/// Viên ghi desktop (Super+1 / 2 / 3) hiện bao lâu sau lần bấm cuối.
const DESK_PILL_TIMEOUT: Duration = Duration::from_secs(1);
/// Cửa sổ chọn chế độ hiển thị (Super+P) tự ẩn sau chừng này; bấm Super+P lần nữa thì kéo dài.
const PICKER_TIMEOUT: Duration = Duration::from_secs(6);
/// Sau lần bấm phím cuối chừng này, mới tin lại mức đọc từ máy (đọc giữa chừng có thể là mức cũ).
const MEDIA_HOLD: Duration = Duration::from_millis(1000);
/// Phím tua tới/lui bao nhiêu (như KDE: 5 giây).
const SEEK_US: i64 = 5_000_000;

/// Menu ứng dụng đang mở.
struct LauncherView {
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    configured: bool,
    /// Bề mặt trong suốt phủ màn hình: bấm vào là đóng menu.
    catcher: LayerSurface,
    catcher_viewport: Option<WpViewport>,
    /// Cỡ compositor vừa cho `catcher`, chưa gắn ảnh (`fill_catchers`).
    catcher_size: Option<(u32, u32)>,
    /// Lần vẽ gần nhất và ảnh BGRA đã bo góc gửi compositor (như bảng điều khiển).
    frame: Option<(launcher::Drawn, Vec<u8>)>,
}

/// Bảng mức (OSD) đang hiện.
struct OsdView {
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    configured: bool,
    shown: Osd,
    /// Lần vẽ gần nhất và ảnh BGRA đã bo góc gửi compositor.
    frame: Option<(crate::ui::osd::Drawn, Vec<u8>)>,
}

/// Cửa sổ chọn chế độ hiển thị (Super+P) đang mở.
struct PickerView {
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    configured: bool,
    /// Bề mặt trong suốt phủ màn hình: bấm vào là đóng.
    catcher: LayerSurface,
    catcher_viewport: Option<WpViewport>,
    /// Ẩn lúc này.
    until: Instant,
}

/// Bàn phím đang ở khung nào của bảng gộp.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    Apps,
    Head(HeadHit),
    /// Khung cửa sổ đang mở; dòng đang chọn ở `win_list`.
    Windows,
    /// Cột bên phải; nút đang chọn ở `Ui::focus`.
    Column,
}

/// Trang, nút đang chọn của cột bên phải ở một lần vẽ bảng gộp (để biết lúc nào phải cuộn).
type HubShown = (panel::Page, panel::ClipView, usize, Option<panel::PanelHit>);

/// Trung tâm điều khiển (hay bảng gộp) đang mở.
struct PanelView {
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    configured: bool,
    /// Bảng gộp giữa màn hình: ảnh ở `Bar::hub`, không ở `frame`; `drawn`: bề mặt đã có ảnh.
    hub: bool,
    drawn: bool,
    /// Bề rộng, chiều cao đang xin compositor (pixel logic).
    width: u32,
    height: u32,
    regions: Vec<PRegion>,
    /// Bề mặt trong suốt phủ màn hình: bấm vào là đóng bảng.
    catcher: LayerSurface,
    catcher_viewport: Option<WpViewport>,
    /// Cỡ compositor vừa cho `catcher`, chưa gắn ảnh (`fill_catchers`).
    catcher_size: Option<(u32, u32)>,
    /// Thanh trượt đang kéo.
    slider: Option<PRegion>,
    /// Lần vẽ gần nhất (ảnh, các phần đã vẽ) và ảnh BGRA đã bo góc gửi compositor: lần sau chỉ vẽ lại
    /// phần đổi lên đó.
    frame: Option<(panel::Frame, Vec<u8>)>,
}

struct Bar {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    pool: SlotPool,
    layer: LayerSurface,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    viewporter: Option<WpViewporter>,
    /// Có cả hai thì vẽ được ở tỉ lệ lẻ.
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    loop_handle: LoopHandle<'static, Bar>,
    qh: QueueHandle<Bar>,

    configured: bool,
    width: u32,
    scale: f32,
    exit: bool,

    fonts: Fonts,
    state: ipc::State,
    clock: String,
    hover: Option<Hit>,
    regions: Vec<Region>,
    /// Lần vẽ gần nhất của thanh bar: lần sau chỉ vẽ lại phần đổi lên đó.
    drawn: Option<crate::ui::bar::Drawn>,
    /// Đầu ghi của socket IPC, để gửi lệnh cho compositor.
    link: Box<dyn CompositorLink>,

    system: System,
    backend: Backend,
    panel: Option<PanelView>,
    ui: panel::Ui,
    /// Mật khẩu Wi-Fi đang gõ (chỉ số ký tự đi vào phần vẽ).
    password: String,

    tray: Tray,
    tray_items: Vec<TrayItem>,
    /// Menu của app đang xem trong bảng (khoá app, các mục).
    tray_menu: Option<(String, Vec<MenuItem>)>,
    tray_scroll: ScrollAcc,

    /// Ảnh của bảng gộp: giữ lại khi đóng, lần mở sau chỉ vẽ phần đổi. Thanh bar hiện lại thì bỏ.
    hub: Option<Hub>,
    hub_shown: Option<HubShown>,
    zone: Zone,
    /// Khung cửa sổ của bảng gộp: chỗ chọn, chỗ cuộn, chỗ rê; phần lẻ của lần cuộn bàn di chuột.
    win_list: List,
    win_scroll: f64,
    /// Chỗ rê chuột ở đầu bảng gộp.
    head_hover: Option<HeadHit>,
    /// Con trỏ đang ở đây trên bảng gộp; `None`: ở ngoài, hay đang dùng bàn phím.
    hub_at: Option<(f32, f32)>,
    /// Bảng đang được dùng bằng bàn phím (`nav.rs`): bấm chuột thì thôi, để không hiện khung chọn.
    keyboard_nav: bool,
    /// Phím (mã phím) vừa bấm một nút: lặp của nó không làm gì nữa tới lần bấm sau, không thì giữ phím chạy
    /// tiếp vào trang, ô mật khẩu vừa mở (hay đóng hết cửa sổ này tới cửa sổ khác). Nhớ đúng phím đó chứ
    /// không chỉ một cờ: bấm thêm Shift thì phím đang giữ vẫn lặp.
    key_spent: Option<u32>,
    /// Chỗ bàn phím sẽ dừng ở lần vẽ kế tiếp, và vùng của nút đang chọn ở lần vẽ gần nhất.
    goal: Option<nav::Goal>,
    focus_at: Option<PRegion>,

    osd: Option<OsdView>,
    /// Hẹn giờ ẩn bảng mức.
    osd_timer: Option<RegistrationToken>,
    picker: Option<PickerView>,
    /// Đang có hẹn giờ ẩn cửa sổ chọn chế độ hiển thị.
    picker_timer: bool,
    /// Bấm Super+P lúc chưa biết đủ hai màn hình: đã hỏi lại compositor, chờ trả lời để mở.
    picker_wanted: bool,
    /// Vừa bấm phím âm lượng / độ sáng: tới lúc này vẫn giữ mức đã đặt, không lấy mức đọc từ máy.
    media_hold: Option<Instant>,
    /// Vừa kéo thanh nhiệt độ Night Light: tới lúc này giữ mức đang kéo, không lấy mức compositor báo
    /// lại (là mức của lần đặt trước).
    night_hold: Option<Instant>,

    mpris: Mpris,
    /// Trình phát nhạc đang chọn (luồng MPRIS báo về).
    player: Option<Player>,
    /// Vừa bấm phím phát nhạc này: tới lúc đó, trình phát đổi gì thì bảng mức cập nhật theo.
    player_follow: Option<(Instant, ipc::MediaKey)>,

    launcher: Option<LauncherView>,
    menu: Launcher,
    /// Các app (đọc ở luồng nền lúc bar mở, đọc lại mỗi lần mở menu) và số lần mở từng app.
    apps: Vec<App>,
    app_counts: HashMap<String, u32>,
    /// Biểu tượng app đã đọc theo tên (`None`: không tìm thấy).
    app_icons: launcher::Icons,
    /// Luồng nền tìm trước biểu tượng menu (`warm_menu_icons`, một lần): đã bắt đầu chưa, mã luồng khi
    /// đang chạy (0: chưa chạy hoặc đã xong), file ảnh nó tìm ra theo tên, và bộ tìm nó gửi về lúc xong.
    menu_icons_warming: bool,
    menu_icons_tid: Arc<AtomicI32>,
    menu_icon_paths: HashMap<String, Option<PathBuf>>,
    icon_finder: Option<IconFinder>,
    /// Phần lẻ của lần cuộn bàn di chuột trên menu.
    menu_scroll: f64,
    /// Tên app theo mã, cho tab cửa sổ (đọc ở luồng nền lúc bar mở, và mỗi lần mở menu ứng dụng).
    app_names: HashMap<String, String>,
    /// Tên biểu tượng (`Icon=` trong file .desktop) theo mã app, cho tab cửa sổ.
    app_icon_names: HashMap<String, String>,
    /// Biểu tượng app trên tab, theo app_id; đọc ở cỡ `tab_icon_px`, đổi tỉ lệ thì đọc lại.
    tab_icons: HashMap<String, Option<Icon>>,
    tab_icon_px: u32,
    /// Lượt biểu tượng tab hiện tại (`Disk::generation`), và lượt đã gửi yêu cầu tìm cho từng app_id: khác
    /// lượt hiện tại thì gửi yêu cầu mới, biểu tượng cũ vẫn vẽ tới khi có kết quả.
    tab_icon_gen: u64,
    tab_icon_asked: HashMap<String, u64>,
    /// Luồng đĩa: tìm biểu tượng tab, ghi số lần mở app (luồng chính không chờ đĩa).
    disk: disk::Disk,
    /// Lệnh mở / đóng của compositor nhận trong loạt sự kiện này, chạy sau loạt (`apply_toggles`).
    pending_toggles: Vec<ipc::BarSurface>,
    /// App_id mà tab chỉ có biểu tượng chung (chưa tìm ra hình của app): tìm lại khi app mở cửa sổ mới.
    tab_icon_misses: HashSet<String>,
    /// Cửa sổ đã thấy (để biết cửa sổ nào mới mở).
    tab_icon_seen: HashSet<u64>,
    /// Lần gần nhất đọc lại danh sách app cho biểu tượng tab (không đọc dồn dập).
    apps_reload_at: Option<Instant>,
    /// Gửi kết quả đọc ở luồng nền (danh sách app, biểu tượng menu) về vòng lặp chính.
    loaded_tx: channel::Sender<Loaded>,
    /// Lịch sử clipboard.
    clip: clipboard::Clip,
    /// Phần lẻ của lần cuộn bàn di chuột trên danh sách clipboard.
    clip_scroll_acc: f64,
    /// Các phần bar đọc lúc mở đã xong chưa (spinner trên bar), và lúc bar mở.
    startup: Startup,
    started: Instant,
    /// Màn hình compositor báo (trang Display), lúc hết giờ giữ chế độ vừa đổi, đang đếm ngược.
    outputs: Vec<ipc::OutputInfo>,
    display_deadline: Option<Instant>,
    display_ticking: bool,
    /// Phím bổ trợ đang giữ (Shift+Enter, Ctrl+C trên trang Clipboard).
    mods: smithay_client_toolkit::seat::keyboard::Modifiers,
    /// Dải tab khi phải cuộn: tab đầu đang hiện, số tab thấy (0: không cuộn), phần lẻ của lần lăn
    /// bàn di chuột; cửa sổ vừa được chọn thì đưa tab của nó vào tầm nhìn ở lần vẽ sau.
    tab_scroll: usize,
    tab_page: usize,
    tab_scroll_acc: f64,
    reveal_focused: bool,
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Ổ đang ghi dồn thì một dòng log vào session.log cũng bắt luồng ghi chờ: để luồng riêng chờ
    // (platform::logpipe).
    platform::logpipe::detach("tre-bar");
    // RAM và swap cùng hết thì bấm Super vẫn phải hiện được bảng (platform::memlock).
    platform::memlock::lock_memory("thanh bar");
    // Cả binary và thư viện nhỏ vào RAM ngay (luồng nền): bảng mở lần đầu không chờ ổ.
    platform::memlock::preload("thanh bar");
    // Màu nhấn người dùng chọn (`accent = …` trong ~/.config/tre/config).
    ui_kit::palette::load_accent();
    let desktop_tabs = platform::xdg::app_config_dir()
        .and_then(|d| std::fs::read_to_string(d.join("config")).ok())
        .and_then(|text| crate::model::desktop_tabs::from_config(&text))
        .unwrap_or_default();
    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<'static, Bar> = EventLoop::try_new()?;
    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;

    let compositor = CompositorState::bind(&globals, &qh)?;
    let layer_shell = LayerShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;

    let surface = compositor.create_surface(&qh);
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, NoEvents).ok();
    let fractional_manager = globals.bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, NoEvents).ok();
    let (viewport, fractional) = match (&viewporter, &fractional_manager) {
        (Some(vp), Some(fm)) => (
            Some(vp.get_viewport(&surface, &qh, NoEvents)),
            Some(fm.get_fractional_scale(&surface, &qh, OnScale(Bar::scale_changed))),
        ),
        _ => (None, None),
    };
    let layer = layer_shell.create_layer_surface(&qh, surface, Layer::Top, Some("bar"), None);
    layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
    layer.set_size(0, HEIGHT);
    layer.set_exclusive_zone(HEIGHT as i32);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    // Commit đầu tiên chưa có ảnh; compositor trả lời bằng configure cho biết bề rộng.
    layer.commit();

    let fonts = Fonts::load().ok_or("không tìm thấy font nào để vẽ")?;
    let pool = SlotPool::new((1920 * HEIGHT * 4) as usize, &shm)?;
    let (link, channel) = link::connect();
    let (backend, system_channel) = system::spawn();
    let (tray, tray_channel) = tray::spawn();
    let devices_channel = crate::services::devices::spawn();
    let (mpris, mpris_channel) = mpris::spawn();
    let (clip_tx, clip_channel) = channel::channel();
    let clip = clipboard::Clip::new(&globals, &qh, clip_tx);

    // Danh sách app (tên và biểu tượng cho tab, menu ứng dụng) và số lần mở từng app đọc ở luồng nền:
    // lúc vừa vào phiên, đĩa còn nguội, đọc hai trăm file .desktop mất vài giây trên ổ cứng quay, mà
    // khung đầu tiên của thanh bar không cần tới (vào phiên chưa có cửa sổ nào).
    let (loaded_tx, loaded_channel) = channel::channel();
    let first_load = loaded_tx.clone();
    std::thread::spawn(move || {
        let _ = first_load.send(Loaded::Counts(app_files::load_counts()));
        let _ = first_load.send(Loaded::Apps(app_files::load_all()));
    });
    let mut bar = Bar {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        pool,
        layer,
        pointer: None,
        keyboard: None,
        viewporter,
        viewport,
        fractional,
        loop_handle: event_loop.handle(),
        qh: qh.clone(),
        configured: false,
        width: 0,
        scale: 1.0,
        exit: false,
        fonts,
        state: ipc::State { desk: 2, desktop_tabs, ..Default::default() },
        clock: platform::time::clock(),
        hover: None,
        regions: Vec::new(),
        drawn: None,
        link: Box::new(link),
        system: System::default(),
        backend,
        panel: None,
        ui: panel::Ui::default(),
        password: String::new(),
        tray,
        tray_items: Vec::new(),
        tray_menu: None,
        tray_scroll: ScrollAcc::default(),
        osd: None,
        hub: None,
        hub_shown: None,
        zone: Zone::Apps,
        win_list: List::default(),
        win_scroll: 0.0,
        head_hover: None,
        hub_at: None,
        keyboard_nav: false,
        key_spent: None,
        goal: None,
        focus_at: None,
        osd_timer: None,
        picker: None,
        picker_timer: false,
        picker_wanted: false,
        media_hold: None,
        night_hold: None,
        mpris,
        player: None,
        player_follow: None,
        launcher: None,
        menu: Launcher::default(),
        apps: Vec::new(),
        app_counts: HashMap::new(),
        app_icons: HashMap::new(),
        menu_icons_warming: false,
        menu_icons_tid: Arc::new(AtomicI32::new(0)),
        menu_icon_paths: HashMap::new(),
        icon_finder: None,
        menu_scroll: 0.0,
        app_names: HashMap::new(),
        app_icon_names: HashMap::new(),
        tab_icons: HashMap::new(),
        tab_icon_px: 0,
        tab_icon_gen: 0,
        tab_icon_asked: HashMap::new(),
        disk: {
            let tx = loaded_tx.clone();
            disk::Disk::spawn(move |icon| {
                let _ = tx.send(Loaded::TabIcon(icon));
            })
        },
        pending_toggles: Vec::new(),
        tab_icon_misses: HashSet::new(),
        tab_icon_seen: HashSet::new(),
        apps_reload_at: None,
        loaded_tx,
        clip,
        clip_scroll_acc: 0.0,
        startup: Startup::default(),
        started: Instant::now(),
        outputs: Vec::new(),
        display_deadline: None,
        display_ticking: false,
        mods: Default::default(),
        tab_scroll: 0,
        tab_page: 0,
        tab_scroll_acc: 0.0,
        reveal_focused: true,
    };
    // Theo dõi clipboard của seat compositor đã báo (seat báo sau thì ở `new_seat`).
    if let Some(seat) = bar.seat_state.seats().next() {
        bar.clip_attach(&seat);
    }

    if let Some(channel) = channel {
        event_loop
            .handle()
            .insert_source(channel, |event, _, bar| match event {
                channel::Event::Msg(FromCompositor::State(mut state)) => {
                    if bar.night_hold.is_some_and(|t| Instant::now() < t) {
                        state.night_light.temperature = bar.state.night_light.temperature;
                    }
                    if state.focused != bar.state.focused || state.desk != bar.state.desk {
                        bar.reveal_focused = true;
                    }
                    // Màu nhấn vừa đổi (ở trang Accent color của bar này hay bar khác): lần dựng sau vẽ
                    // lại cả theo màu mới.
                    if let Some(c) = ui_kit::palette::parse_hex(&state.accent) {
                        ui_kit::palette::set_accent(c);
                    }
                    let hidden_changed = state.bar_hidden != bar.state.bar_hidden;
                    let windows = bar.hub_at.map(|_| bar.win_items().0);
                    bar.state = state;
                    if hidden_changed {
                        bar.bar_hidden_changed();
                    }
                    if windows.is_some_and(|before| before != bar.win_items().0) {
                        bar.hub_windows_changed();
                    }
                }
                channel::Event::Msg(FromCompositor::Key(press)) => bar.media_key(press),
                channel::Event::Msg(FromCompositor::Toggle(t)) => bar.queue_toggle(t.toggle),
                channel::Event::Msg(FromCompositor::Outputs(outputs)) => bar.outputs_received(outputs),
                channel::Event::Msg(FromCompositor::Configure(result)) => bar.configure_received(result),
                channel::Event::Closed => {}
            })
            .map_err(|e| e.error)?;
    }
    event_loop
        .handle()
        .insert_source(system_channel, |event, _, bar| {
            if let channel::Event::Msg(system) = event {
                bar.system_changed(system);
            }
        })
        .map_err(|e| e.error)?;
    event_loop
        .handle()
        .insert_source(tray_channel, |event, _, bar| {
            if let channel::Event::Msg(update) = event {
                bar.tray_changed(update);
            }
        })
        .map_err(|e| e.error)?;
    // Bấm thông báo thiết bị vừa cắm: compositor mở Dolphin hoặc trình quản lý tệp mặc định (kèm mã
    // kích hoạt, cửa sổ ra trước).
    event_loop
        .handle()
        .insert_source(devices_channel, |event, _, bar| {
            if let channel::Event::Msg(launch) = event {
                bar.run_command(launch.command, launch.app_ids);
            }
        })
        .map_err(|e| e.error)?;
    event_loop
        .handle()
        .insert_source(loaded_channel, |event, _, bar| {
            if let channel::Event::Msg(loaded) = event {
                match loaded {
                    Loaded::Apps(all) => bar.apps_loaded(all),
                    Loaded::Counts(counts) => bar.app_counts = counts,
                    Loaded::MenuIcons(found, finder) => bar.menu_icons_found(found, finder),
                    Loaded::TabIcon(icon) => bar.tab_icon_found(icon),
                }
            }
        })
        .map_err(|e| e.error)?;
    event_loop
        .handle()
        .insert_source(clip_channel, |event, _, bar| {
            if let channel::Event::Msg(event) = event {
                bar.clip_event(event);
            }
        })
        .map_err(|e| e.error)?;
    event_loop
        .handle()
        .insert_source(mpris_channel, |event, _, bar| {
            if let channel::Event::Msg(player) = event {
                bar.player_changed(player);
            }
        })
        .map_err(|e| e.error)?;
    event_loop
        .handle()
        .insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, bar| {
            bar.clock = platform::time::clock();
            TimeoutAction::ToDuration(Duration::from_secs(5))
        })
        .map_err(|e| e.error)?;
    // Spinner chờ các phần của bar đọc xong: đánh thức vòng sự kiện mỗi bước của nó (12,5 lần một
    // giây) để bar vẽ bước mới, tới khi xong hết; lần vẽ cuối xoá spinner.
    event_loop
        .handle()
        .insert_source(Timer::immediate(), |_, _, bar| {
            if bar.startup.pending(bar.started.elapsed()) {
                TimeoutAction::ToDuration(crate::model::startup::STEP)
            } else {
                TimeoutAction::Drop
            }
        })
        .map_err(|e| e.error)?;

    // Thanh bar, menu ứng dụng, trung tâm điều khiển và bảng mức dựng lại sau mỗi loạt sự kiện (một lần cho cả loạt:
    // kéo thanh trượt sinh ra nhiều sự kiện rê chuột mỗi khung) và chỉ vẽ lại phần đổi; các handler
    // chỉ đổi state.
    while !bar.exit {
        event_loop.dispatch(None, &mut bar)?;
        bar.apply_toggles();
        // Biểu tượng tab: thanh bar và trang Windows của bảng cùng đọc, nạp trước khi dựng cả hai.
        bar.load_tab_icons();
        bar.render_launcher();
        bar.render_panel();
        bar.fill_catchers();
        bar.render_bar();
        bar.render_osd();
    }
    Ok(())
}







