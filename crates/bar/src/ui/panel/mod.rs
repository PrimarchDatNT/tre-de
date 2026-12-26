//! Trung tâm điều khiển: bảng mở từ thanh bar (bấm nhóm biểu tượng trạng thái hoặc đồng hồ).
//!
//! - Trang chính: ô bật/tắt Wi-Fi và Bluetooth (bấm vòng tròn để bật/tắt, bấm phần còn lại để mở
//!   danh sách), thanh trượt âm lượng và độ sáng, pin, lịch tháng, hàng nút nguồn.
//! - Trang Wi-Fi: các mạng tìm thấy, bấm để kết nối, mạng có mật khẩu thì hiện ô nhập ngay dưới.
//! - Trang Bluetooth: thiết bị đã ghép đôi (bấm để kết nối/ngắt), thiết bị mới (bấm để ghép đôi).
//! - Trang Night Light: công tắc, thanh trượt nhiệt độ màu, lịch.
//! - Trang Clipboard: lịch sử clipboard (`clipboard.rs`).
//! - Trang Display: tỉ lệ, tần số quét, độ phân giải của từng màn hình (`display.rs`).
//! - Trang Accent color: màu nhấn của theme, chọn trong bảng hay tự gõ mã; kiểu ba tab chọn desktop
//!   (`accent.rs`).
//! - Trang Windows: mọi cửa sổ trên dải tab (của desktop đang xem, rồi của từng màn hình phụ), mở
//!   bằng bấm phải vào nút ở hai đầu dải tab (`windows.rs`).
//! - Menu của một tab (bấm phải vào tab, bung ngay dưới tab, hẹp hơn bảng): tên, tiêu đề cửa sổ,
//!   chuyển sang desktop khác, thu nhỏ, đóng (`tab_menu.rs`).
//! - Trang Calendar: lịch tháng, chỉ có trong bảng gộp khi không có thanh bar (`ui::hub`), nơi trang chính
//!   không đủ chỗ cho lịch.
//!
//! Đi bằng bàn phím: `Ui::focus` là chỗ đang chọn, vẽ khung quanh nó; đường đi giữa các chỗ ở `ui::focus`.
//!
//! Như Compose: [`compose`] dựng bảng từ state thành danh sách [`Part`] (props và vùng vẽ của từng
//! phần, chưa vẽ gì); [`draw_frame`] vẽ cả, [`update_frame`] chỉ vẽ lại phần có props đổi hay có chỗ
//! rê chuột đổi (`ui_kit::retained`). App dựng lại bảng sau mỗi loạt sự kiện, không tự báo phần nào
//! cần vẽ. Phần này chỉ vẽ (CPU, textrender) và cho biết vùng bấm; dùng chung cho bản chạy thật và
//! bản xem trước PNG. Toạ độ tính bằng pixel logic, nhân `scale` khi vẽ.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod accent;
pub mod clipboard;
mod display;
mod main_page;
mod pages;
pub mod sample;
mod tab_menu;
mod windows;

use chrono::NaiveDate;
use textrender::{Renderer, Rgb};
use ui_kit::palette::{accent, LINE, MUTED, RED, SURFACE};
use ui_kit::retained::{Damage, Node, NodePainter, Pointer, Rect};
use ui_kit::{Icon, Region};

use crate::model::display::{Mode, Resolution};
use crate::model::player::Player;
use crate::model::qr::Qr;
use crate::model::system::{Battery, BtDevice, Network, System};
use crate::model::tray::{MenuItem, TrayItem};
use crate::ui::bar::Fonts;
use crate::ui::glyphs::I_LOCK;
use ui_kit::lucide;

pub use ui_kit::hit_test;
pub use pages::{NIGHT_MAX, NIGHT_MIN};

/// Bề rộng bảng, pixel logic.
pub const WIDTH: f32 = 360.0;
/// Bề rộng menu của một tab.
pub const MENU_WIDTH: f32 = 260.0;
pub(super) const PAD: f32 = 14.0;
/// Bo góc của bảng.
pub const RADIUS: f32 = 12.0;

pub(super) const I_RIGHT: &str = lucide::CHEVRON_RIGHT;
pub(super) const I_LEFT: &str = lucide::CHEVRON_LEFT;
pub(super) const I_CHECK: &str = lucide::CHECK;
pub(super) const I_REFRESH: &str = lucide::REFRESH_CW;
pub(super) use crate::ui::glyphs::I_BOLT;

/// Trang đang xem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Main,
    Wifi,
    Bluetooth,
    /// Menu của một app trong khay (`Ui::tray_key`).
    Tray,
    NightLight,
    Clipboard,
    Display,
    Accent,
    Windows,
    /// Menu của tab cửa sổ `Ui::tab_menu`.
    TabMenu,
    /// Lịch tháng, trong bảng gộp.
    Calendar,
}

impl Page {
    /// Bề rộng của bảng khi mở trang này.
    pub fn width(self) -> f32 {
        if self == Page::TabMenu { MENU_WIDTH } else { WIDTH }
    }
}

/// Việc trong menu của một tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAction {
    MoveTo(u8),
    Minimize,
    Close,
    /// Đóng mọi cửa sổ của cùng app.
    CloseApp,
}

/// Trang Clipboard đang xem gì.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClipView {
    #[default]
    List,
    /// Mã QR của mục này (vị trí trong lịch sử).
    Qr(usize),
    Edit,
}

/// Nút nguồn. `PowerOff` cùng tên với `Action::PowerOff`.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Lock,
    /// Khoá rồi tắt màn hình (bấm phím, chạm chuột thì sáng lại).
    ScreenOff,
    Logout,
    Suspend,
    Reboot,
    PowerOff,
}

impl Power {
    pub(super) const ALL: [Power; 6] = [Power::Lock, Power::ScreenOff, Power::Logout, Power::Suspend, Power::Reboot, Power::PowerOff];

    pub(super) fn icon(self) -> &'static str {
        match self {
            Power::Lock => I_LOCK,
            Power::ScreenOff => lucide::MONITOR_OFF,
            Power::Logout => lucide::LOG_OUT,
            Power::Suspend => lucide::MOON,
            Power::Reboot => lucide::ROTATE_CW,
            Power::PowerOff => lucide::POWER,
        }
    }

    /// Việc nguy hiểm (mất việc đang làm) thì phải bấm hai lần.
    pub fn needs_confirm(self) -> bool {
        matches!(self, Power::Logout | Power::Reboot | Power::PowerOff)
    }

    /// Tên nút, hiện khi rê chuột hay chọn bằng bàn phím.
    pub(super) fn name(self) -> &'static str {
        match self {
            Power::Lock => "Lock",
            Power::ScreenOff => "Lock and turn off screen",
            Power::Logout => "Log out",
            Power::Suspend => "Sleep",
            Power::Reboot => "Restart",
            Power::PowerOff => "Shut down",
        }
    }

    pub(super) fn confirm_text(self) -> &'static str {
        match self {
            Power::Logout => "Press again to log out",
            Power::Reboot => "Press again to restart",
            _ => "Press again to shut down",
        }
    }
}

/// Chỗ bấm trong bảng.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanelHit {
    WifiToggle,
    WifiOpen,
    BtToggle,
    BtOpen,
    Mute,
    /// Thanh trượt âm lượng: giá trị lấy theo vị trí con trỏ.
    Volume,
    Brightness,
    MonthPrev,
    MonthNext,
    MonthToday,
    Power(Power),
    Back,
    /// Công tắc bật/tắt ở đầu trang Wi-Fi/Bluetooth.
    Switch,
    /// Tìm lại mạng / tìm thiết bị.
    Scan,
    Network(usize),
    PasswordConnect,
    PasswordCancel,
    Device(usize),
    /// Một app trong mục "Background apps" (chỉ số trong danh sách khay).
    TrayItem(usize),
    /// Một mục trong menu của app.
    MenuItem(i32),
    /// Nút của ô "đang phát".
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    /// Ô Night Light: vòng tròn bật/tắt, phần còn lại mở trang của nó.
    NightToggle,
    NightOpen,
    /// Thanh trượt nhiệt độ màu ban đêm.
    NightTemp,
    /// Ô Clipboard: mở lịch sử.
    ClipOpen,
    /// Một mục trong lịch sử (vị trí trong lịch sử, không phải trong danh sách đã lọc).
    ClipItem(usize),
    /// Nút × của một mục.
    ClipDelete(usize),
    /// Xoá hết lịch sử trừ mục đã ghim (bấm hai lần).
    ClipClear,
    /// Nút ghim / mã QR / sửa của một mục (vị trí trong lịch sử).
    ClipStar(usize),
    ClipQr(usize),
    ClipEdit(usize),
    /// Lọc: mọi mục / chỉ mục đã ghim.
    ClipShowAll,
    ClipShowStarred,
    /// Trang mã QR: chép mã ra dạng ảnh.
    ClipQrCopy,
    /// Trang sửa: lưu / huỷ.
    ClipEditSave,
    ClipEditCancel,
    /// Trang Windows: chuyển tới / đóng một cửa sổ.
    Window(u64),
    WindowClose(u64),
    /// Một mục trong menu của tab.
    TabMenu(TabAction),
    /// Ô Display: mở trang của nó.
    DisplayOpen,
    /// Nút − (`false`) / + (`true`) tỉ lệ của màn hình thứ `.0` trong danh sách.
    DisplayScale(usize, bool),
    /// Chọn tần số quét (mHz) ở độ phân giải đang dùng của màn hình thứ `.0`.
    DisplayRate(usize, i32),
    /// Chọn độ phân giải (rộng, cao) cho màn hình thứ `.0`.
    DisplayResolution(usize, i32, i32),
    /// Giữ / quay lại chế độ vừa đổi.
    DisplayKeep,
    DisplayRevert,
    /// Chip chế độ màn hình ở đầu trang: `false` = Extend, `true` = Mirror.
    DisplayMode(bool),
    /// Bấm ngôi sao: chọn màn hình thứ `.0` làm màn hình chính.
    DisplayPrimary(usize),
    /// Nút nguồn của màn hình thứ `.0`: tắt (`false`) / bật (`true`).
    DisplayOn(usize, bool),
    /// Ô Accent color: mở trang của nó.
    AccentOpen,
    /// Một màu trong bảng chọn sẵn (`palette::ACCENT_PRESETS`).
    AccentPreset(usize),
    /// Ô gõ mã màu, nút áp dụng mã đang gõ.
    AccentField,
    AccentApply,
    /// Một kiểu vẽ ba tab chọn desktop (trang Accent color).
    DesktopTabs(ipc::DesktopTabs),
}

/// Một vùng bấm được (pixel logic, gốc là góc trên trái của bảng).
pub type PRegion = Region<PanelHit>;

/// Tỉ lệ (0 tới 1) của điểm `x` trên thanh trượt của vùng `region`.
pub fn slider_value(region: &PRegion, x: f32) -> f32 {
    let (x0, x1) = (region.x0 + SLIDER_INSET, region.x1 - SLIDER_INSET);
    ((x - x0) / (x1 - x0)).clamp(0.0, 1.0)
}

pub(super) const SLIDER_INSET: f32 = 8.0;

/// Trạng thái giao diện của bảng (không phải trạng thái máy).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ui {
    pub page: Page,
    /// Lệch bao nhiêu tháng so với tháng hiện tại.
    pub month: i32,
    pub hover: Option<PanelHit>,
    /// Chỗ đang chọn bằng bàn phím; `None` tới khi người dùng bấm mũi tên hay Tab.
    pub focus: Option<PanelHit>,
    /// Đang nhập mật khẩu cho mạng này, và số ký tự đã gõ (mật khẩu không bao giờ vào phần vẽ).
    pub password: Option<(String, usize)>,
    /// Nút nguồn đang chờ bấm lần hai.
    pub confirm: Option<Power>,
    /// App đang xem menu (trang `Page::Tray`).
    pub tray_key: Option<String>,
    /// Đường vào menu con: id các mục đã bấm, từ gốc.
    pub menu_path: Vec<i32>,
    /// Bảng mở thẳng vào một trang con (Super+V): Esc đóng bảng luôn, không về trang chính.
    pub direct: bool,
    /// Trang Clipboard: chữ đang gõ để tìm, mục đang chọn (trong danh sách đã lọc), dòng đầu đang
    /// thấy, nút xoá hết đang chờ bấm lần hai.
    pub clip_query: String,
    pub clip_selected: usize,
    pub clip_scroll: usize,
    pub clip_confirm_clear: bool,
    /// Trang Clipboard đang xem danh sách, mã QR của một mục, hay đang sửa một mục.
    pub clip_view: ClipView,
    /// Chỉ hiện mục đã ghim.
    pub clip_starred: bool,
    /// Đang sửa (khi `clip_view` là `Edit`).
    pub clip_edit: Option<crate::model::editor::Editor>,
    /// Lời báo ngắn dưới trang (vừa chép mã QR…).
    pub clip_note: Option<String>,
    /// Cửa sổ của menu tab đang mở (trang `TabMenu`).
    pub tab_menu: Option<u64>,
    /// Trang Display: vừa đổi chế độ, còn chừng này giây để giữ (compositor tự quay lại khi hết).
    pub display_confirm: Option<u32>,
    /// Trang Display: lần đổi vừa rồi không được (lời compositor báo).
    pub display_error: Option<String>,
    /// Trang Accent color: mã màu đang gõ (không có `#`), `None` khi không gõ.
    pub accent_input: Option<String>,
}

impl Ui {
    /// Chỗ người dùng đang trỏ, bằng chuột và bằng bàn phím.
    pub fn pointer(&self) -> Pointer<PanelHit> {
        Pointer { hover: self.hover, focus: self.focus }
    }
}

/// Dữ liệu khác của bảng ngoài trạng thái máy, khay, trình phát nhạc.
pub struct Extra<'a> {
    /// Bảng nằm trong bảng gộp, phần thân cao chừng này (pixel logic).
    pub body: Option<f32>,
    pub clip: &'a crate::model::clipboard::History,
    /// Compositor có ext-data-control (bar đọc được clipboard).
    pub clip_available: bool,
    pub night: &'a ipc::NightLight,
    /// Các màn hình compositor báo (trang Display).
    pub outputs: &'a [ipc::OutputInfo],
    /// Cửa sổ, tên app, biểu tượng app (trang Windows).
    pub state: &'a ipc::State,
    pub names: &'a std::collections::HashMap<String, String>,
    pub icons: &'a std::collections::HashMap<String, Option<ui_kit::Icon>>,
}

/// Các mục của menu con đang xem, theo `path` (id các mục từ gốc).
pub fn submenu<'a>(menu: &'a [MenuItem], path: &[i32]) -> &'a [MenuItem] {
    let mut cur = menu;
    for id in path {
        match cur.iter().find(|m| m.id == *id) {
            Some(m) => cur = &m.children,
            None => break,
        }
    }
    cur
}

/// Bút vẽ của một phần: vẽ như `Painter`, ghi vùng bấm, hỏi chỗ đang rê chuột.
pub(super) type PanelPainter<'a> = NodePainter<'a, PanelHit>;

/// Ảnh đang hiện của bảng và các phần đã vẽ lên nó.
pub type Frame = ui_kit::retained::Frame<Part, PanelHit>;

/// Danh sách phần đang dựng.
pub(super) type Nodes = Vec<Node<Part>>;

/// Bề rộng "hết bảng" cho vùng vẽ của một phần (cắt theo ảnh).
pub(super) const FULL: f32 = 10_000.0;

/// Một phần của bảng (như một composable): props là mọi thứ nó đọc khi vẽ ([`draw_part`]), toạ độ
/// pixel logic. Đổi props thì chỉ phần đó được vẽ lại. Màu nhấn đọc thẳng từ `palette::accent()`:
/// đổi màu nhấn thì vẽ lại cả bảng.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Một dòng chữ.
    Text(Text),
    /// Đường kẻ ngang dày một pixel thật.
    Line { x: f32, y: f32, w: f32 },
    /// Đầu trang con: nút quay lại, tên trang; có `switch` thì thêm công tắc, có `scan` thì thêm nút
    /// tìm (biểu tượng, đang tìm) khi công tắc bật.
    Header { title: String, switch: Option<bool>, scan: Option<(&'static str, bool)> },
    /// Thanh trượt: âm lượng, độ sáng, nhiệt độ màu Night Light.
    Slider(main_page::Slider),

    // Trang chính.
    Tile(main_page::Tile),
    /// Nút vuông mở trang Accent color.
    AccentButton { x: f32, y: f32 },
    Battery { y: f32, bat: Battery },
    /// Ô "đang phát".
    Media { y: f32, player: Player },
    /// Một app trong mục "Background apps".
    TrayApp(main_page::TrayApp),
    /// Tên tháng (bấm để về tháng này khi `today_button`), nút tháng trước / sau.
    MonthHead { y: f32, title: String, today_button: bool },
    /// Tên các ngày trong tuần và lưới ngày của tháng.
    MonthGrid { y: f32, year: i32, month: u32, today: NaiveDate },
    /// Nút nguồn; `confirm`: đang chờ bấm lần hai.
    Power { x: f32, y: f32, power: Power, confirm: bool },
    /// Dòng chữ của hàng nút nguồn, giữa ở `y`: lời hỏi bấm lần hai, `status` (lỗi chỉ hiện vài
    /// giây), hay tên nút đang rê / đang chọn (`focus`). Luôn có mặt, kể cả khi trống: số phần đổi thì cả
    /// bảng bị vẽ lại.
    PowerNote { y: f32, confirm: Option<Power>, focus: Option<Power>, status: Option<(String, Rgb)> },

    // Wi-Fi, Bluetooth, menu của app trong khay.
    /// Một mạng; `password`: đang nhập mật khẩu cho mạng này, đã gõ chừng này ký tự.
    Network { y: f32, i: usize, net: Network, password: Option<usize> },
    Device { y: f32, i: usize, device: BtDevice },
    /// Đầu trang menu của app: nút quay lại, biểu tượng và tên app.
    TrayHeader { name: String, icon: Option<Icon> },
    MenuRow(pages::MenuRow),

    // Clipboard.
    /// Nút xoá hết lịch sử; `confirm`: đang chờ bấm lần hai.
    ClipClear { confirm: bool },
    ClipSearch { y: f32, query: String },
    /// Lọc mọi mục / mục đã ghim.
    ClipFilter { y: f32, starred: bool },
    ClipRow(clipboard::Row),
    /// Thanh cuộn mảnh của danh sách.
    Scrollbar { y: f32, h: f32 },
    Qr { y: f32, qr: Qr },
    QrCopy { y: f32 },
    EditField { y: f32, text: String, cursor: usize },
    EditButtons { y: f32 },

    // Display.
    /// Hộp "Keep these display settings?", còn `secs` giây.
    DisplayConfirm { y: f32, secs: u32 },
    /// Hai chip Extend / Mirror.
    DisplayModes { y: f32, current: Mode },
    /// Tên một màn hình, nút ngôi sao (màn hình chính), nút nguồn.
    OutputHead(display::Head),
    /// Tỉ lệ − / + của màn hình thứ `i`.
    OutputScale { y: f32, i: usize, scale: f64 },
    RateChip(display::Chip),
    Resolution { y: f32, i: usize, res: Resolution, waiting: bool },

    // Accent color.
    Swatch { i: usize, x: f32, y: f32, color: Rgb, selected: bool },
    /// Ô gõ mã màu và nút Apply; `input`: mã đang gõ.
    AccentField { y: f32, input: Option<String> },
    /// Ô chọn một kiểu tab desktop, vẽ sẵn ba tab kiểu đó.
    TabStyle { style: ipc::DesktopTabs, x: f32, y: f32, selected: bool },

    // Windows, menu của tab.
    /// Đầu nhóm cửa sổ của một màn hình phụ.
    ScreenLabel { y: f32, screen: String },
    WindowRow(windows::Row),
    TabHead(tab_menu::Head),
    TabRow(tab_menu::Row),
}

/// Một dòng chữ.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    s: String,
    size: f32,
    bold: bool,
    color: Rgb,
    at: At,
    fit: Fit,
}

/// Chỗ đặt chữ, nằm giữa theo chiều dọc quanh `cy`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Center { cx: f32, cy: f32 },
    Left { x: f32, cy: f32 },
    Right { x_end: f32, cy: f32 },
}

/// Cắt bớt chữ dài cho vừa bề rộng (`Painter::fit`, `fit_trimmed`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    No,
    Shrink(f32),
    Trim(f32),
}

impl Text {
    fn new(s: impl Into<String>, size: f32, color: Rgb, at: At) -> Self {
        Self { s: s.into(), size, bold: false, color, at, fit: Fit::No }
    }

    /// Căn giữa quanh (cx, cy).
    pub(super) fn center(s: impl Into<String>, size: f32, color: Rgb, cx: f32, cy: f32) -> Self {
        Self::new(s, size, color, At::Center { cx, cy })
    }

    /// Bắt đầu từ `x`.
    pub(super) fn left(s: impl Into<String>, size: f32, color: Rgb, x: f32, cy: f32) -> Self {
        Self::new(s, size, color, At::Left { x, cy })
    }

    /// Kết thúc ở `x_end`.
    pub(super) fn right(s: impl Into<String>, size: f32, color: Rgb, x_end: f32, cy: f32) -> Self {
        Self::new(s, size, color, At::Right { x_end, cy })
    }

    pub(super) fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    pub(super) fn fit(self, max: f32) -> Self {
        Self { fit: Fit::Shrink(max), ..self }
    }

    pub(super) fn trim(self, max: f32) -> Self {
        Self { fit: Fit::Trim(max), ..self }
    }
}

/// Bảng đã dựng: các phần theo thứ tự vẽ, bề rộng, chiều cao (pixel logic).
pub struct Composed {
    pub nodes: Vec<Node<Part>>,
    pub width: f32,
    pub height: f32,
}

impl Composed {
    /// Cỡ ảnh, pixel thật.
    fn size(&self, scale: f32) -> (u32, u32) {
        ((self.width * scale).round() as u32, ((self.height * scale).round() as u32).max(1))
    }
}

/// Thêm phần `part` vẽ trong hình chữ nhật (x, y, w, h).
pub(super) fn put(c: &mut Nodes, x: f32, y: f32, w: f32, h: f32, part: Part) {
    c.push(Node { rect: Rect::new(x, y, w, h), props: part });
}

/// Thêm một dòng chữ. Vùng vẽ: hết bề ngang, `size` trên dưới tâm dòng (đủ cho dấu tiếng Việt).
pub(super) fn text(c: &mut Nodes, t: Text) {
    let cy = match t.at {
        At::Center { cy, .. } | At::Left { cy, .. } | At::Right { cy, .. } => cy,
    };
    put(c, 0.0, cy - t.size, FULL, 2.0 * t.size, Part::Text(t));
}

/// Đường kẻ ngang hết bề rộng bảng (trừ lề) ở `y`.
pub(super) fn line(c: &mut Nodes, y: f32) {
    line_at(c, PAD, y, WIDTH - 2.0 * PAD);
}

/// Đường kẻ ngang từ `x`, dài `w`. Dày một pixel thật làm tròn: nằm trong 2 pixel logic.
pub(super) fn line_at(c: &mut Nodes, x: f32, y: f32, w: f32) {
    put(c, x, y, w, 2.0, Part::Line { x, y, w });
}

/// Thêm đầu trang con (xem [`Part::Header`]); trả về chỗ bắt đầu nội dung.
pub(super) fn header(c: &mut Nodes, title: impl Into<String>, switch: Option<bool>, scan: Option<(&'static str, bool)>) -> f32 {
    let y = PAD - 2.0;
    put(c, 0.0, y, FULL, 32.0, Part::Header { title: title.into(), switch, scan });
    y + 32.0 + 10.0
}

/// Dựng bảng điều khiển cho trạng thái máy `sys`, khay `tray` (kèm menu của app đang xem, nếu đã lấy
/// về) và giao diện `ui`; `today` để vẽ lịch. `fonts`, `scale` để đo những chỗ bố cục theo bề rộng chữ.
#[allow(clippy::too_many_arguments)]
pub fn compose(
    fonts: &mut Fonts,
    sys: &System,
    tray: &[TrayItem],
    menu: Option<&[MenuItem]>,
    player: Option<&Player>,
    extra: &Extra,
    ui: &Ui,
    today: NaiveDate,
    scale: f32,
) -> Composed {
    let mut c = Vec::new();
    let y = match ui.page {
        Page::Main => main_page::main_page(&mut c, sys, tray, player, extra, ui, today),
        Page::Wifi => pages::wifi_page(&mut c, sys, ui),
        Page::Bluetooth => pages::bt_page(&mut c, sys),
        Page::Tray => pages::tray_page(&mut c, tray, menu, ui),
        Page::NightLight => pages::night_page(&mut c, extra.night),
        Page::Clipboard => clipboard::clipboard_page(&mut c, extra.clip, extra.clip_available, ui, scale),
        Page::Display => display::display_page(&mut c, &mut fonts.regular, scale, extra.outputs, ui),
        Page::Accent => accent::accent_page(&mut c, ui, extra.state.desktop_tabs),
        Page::Windows => windows::windows_page(&mut c, extra.state, extra.names, extra.icons),
        Page::TabMenu => tab_menu::tab_menu(&mut c, extra, ui),
        Page::Calendar => main_page::calendar_page(&mut c, sys, extra, ui, today),
    };
    Composed { nodes: c, width: ui.page.width(), height: y.ceil() }
}

/// Vẽ cả bảng; `at`: chỗ đang rê chuột, chỗ đang chọn bằng bàn phím.
pub fn draw_frame(fonts: &mut Fonts, composed: Composed, scale: f32, at: Pointer<PanelHit>) -> Frame {
    let size = composed.size(scale);
    Frame::new(composed.nodes, size, scale, SURFACE, at, |p, part| draw_part(fonts, p, part))
}

/// Đưa ảnh đang hiện `frame` về bảng vừa dựng: chỉ vẽ lại phần đổi.
pub fn update_frame(fonts: &mut Fonts, frame: &mut Frame, composed: Composed, scale: f32, at: Pointer<PanelHit>) -> Damage {
    let size = composed.size(scale);
    frame.update(composed.nodes, size, scale, at, |p, part| draw_part(fonts, p, part))
}

/// Vẽ một phần. Chỉ đọc props của nó (và màu nhấn).
fn draw_part(fonts: &mut Fonts, p: &mut PanelPainter, part: &Part) {
    let Fonts { regular: r, bold: b, .. } = fonts;
    match part {
        Part::Text(t) => draw_text(p, r, b, t),
        Part::Line { x, y, w } => {
            let k = p.scale;
            let t = k.round().max(1.0) as u32;
            p.canvas.fill_rect((x * k).round() as i32, (y * k).round() as i32, (w * k).round() as u32, t, LINE);
        }
        Part::Header { title, switch: None, .. } => pages::back_title(p, r, b, title),
        Part::Header { title, switch: Some(on), scan } => pages::switch_header(p, r, b, title, *on, *scan),
        Part::Slider(s) => main_page::slider(p, r, s),
        Part::Tile(t) => main_page::tile(p, r, b, t),
        Part::AccentButton { x, y } => main_page::accent_button(p, r, *x, *y),
        Part::Battery { y, bat } => main_page::battery(p, r, *y, bat),
        Part::Media { y, player } => main_page::media_card(p, r, b, *y, player),
        Part::TrayApp(a) => main_page::tray_app(p, r, a),
        Part::MonthHead { y, title, today_button } => main_page::month_head(p, r, b, *y, title, *today_button),
        Part::MonthGrid { y, year, month, today } => main_page::month_grid(p, r, *y, *year, *month, *today),
        Part::Power { x, y, power, confirm } => main_page::power_button(p, r, *x, *y, *power, *confirm),
        Part::PowerNote { y, confirm, focus, status } => main_page::power_note(p, r, *y, *confirm, *focus, status.as_ref()),
        Part::Network { y, i, net, password } => pages::network_row(p, r, b, *y, *i, net, *password),
        Part::Device { y, i, device } => pages::device_row(p, r, b, *y, *i, device),
        Part::TrayHeader { name, icon } => pages::tray_header(p, r, b, name, icon.as_ref()),
        Part::MenuRow(m) => pages::menu_row(p, r, m),
        Part::ClipClear { confirm } => clipboard::clear_button(p, r, *confirm),
        Part::ClipSearch { y, query } => clipboard::search_field(p, r, *y, query),
        Part::ClipFilter { y, starred } => clipboard::filter_chips(p, r, *y, *starred),
        Part::ClipRow(row) => clipboard::row_view(p, r, b, row),
        Part::Scrollbar { y, h } => p.round_rect(WIDTH - PAD / 2.0 - 2.0, *y, 3.0, *h, 1.5, LINE),
        Part::Qr { y, qr } => clipboard::qr_code(p, *y, qr),
        Part::QrCopy { y } => clipboard::qr_copy(p, b, *y),
        Part::EditField { y, text, cursor } => clipboard::edit_field(p, r, *y, text, *cursor),
        Part::EditButtons { y } => clipboard::edit_buttons(p, b, *y),
        Part::DisplayConfirm { y, secs } => display::confirm_box(p, r, b, *y, *secs),
        Part::DisplayModes { y, current } => display::mode_chips(p, b, *y, *current),
        Part::OutputHead(h) => display::output_head(p, r, b, h),
        Part::OutputScale { y, i, scale } => display::scale_row(p, r, b, *y, *i, *scale),
        Part::RateChip(chip) => display::rate_chip(p, r, chip),
        Part::Resolution { y, i, res, waiting } => display::resolution_row(p, r, b, *y, *i, res, *waiting),
        Part::Swatch { i, x, y, color, selected } => accent::swatch(p, r, *i, *x, *y, *color, *selected),
        Part::AccentField { y, input } => accent::field(p, r, b, *y, input.as_deref()),
        Part::TabStyle { style, x, y, selected } => accent::tab_style(p, r, *style, *x, *y, *selected),
        Part::ScreenLabel { y, screen } => windows::screen_label(p, r, *y, screen),
        Part::WindowRow(row) => windows::window_row(p, r, b, row),
        Part::TabHead(h) => tab_menu::head(p, r, b, h),
        Part::TabRow(row) => tab_menu::row(p, r, row),
    }
}

fn draw_text(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, t: &Text) {
    let font = if t.bold { b } else { r };
    let s = match t.fit {
        Fit::No => t.s.clone(),
        Fit::Shrink(max) => p.fit(font, &t.s, t.size, max),
        Fit::Trim(max) => p.fit_trimmed(font, &t.s, t.size, max),
    };
    match t.at {
        At::Center { cx, cy } => p.centered(font, &s, t.size, cx, cy, t.color),
        At::Left { x, cy } => {
            p.text_mid(font, &s, t.size, x, cy, t.color);
        }
        At::Right { x_end, cy } => p.right(font, &s, t.size, x_end, cy, t.color),
    }
}

/// Chữ và màu của dòng trạng thái, nếu có gì để báo.
pub(super) fn status_text(sys: &System) -> Option<(String, Rgb)> {
    match (&sys.busy, &sys.message) {
        (Some(busy), _) => Some((busy.clone(), MUTED)),
        (None, Some((text, error))) => Some((text.clone(), if *error { RED } else { accent() })),
        _ => None,
    }
}

/// Dòng trạng thái ở cuối bảng: việc đang làm, hoặc kết quả việc vừa làm.
pub(super) fn status_line(c: &mut Nodes, sys: &System, y: &mut f32) {
    if let Some((s, color)) = status_text(sys) {
        text(c, Text::center(s, 11.0, color, WIDTH / 2.0, *y + 16.0).fit(WIDTH - 2.0 * PAD));
        *y += 26.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sample::{PAGES, Sample};
    use ui_kit::retained::PixelRect;

    const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()
    }

    /// Chạy `f` cho mọi trang mẫu, mỗi luồng một trang (mỗi trang vài trăm lần vẽ).
    fn each_page(f: impl Fn(&'static str, &mut Fonts) + Sync) {
        if Fonts::load().is_none() {
            return;
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()).min(PAGES.len()) {
                s.spawn(|| {
                    let mut fonts = Fonts::load().expect("vừa nạp được");
                    while let Some(page) = PAGES.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        f(page, &mut fonts);
                    }
                });
            }
        });
    }

    /// Mọi phần chỉ vẽ trong vùng của nó (điều kiện để vẽ lại riêng một phần ra đúng): vẽ riêng từng phần
    /// lên ảnh trống, không trỏ vào đâu, rê chuột vào từng chỗ nó hỏi, chọn từng nút của nó bằng bàn phím;
    /// ngoài vùng của nó phải còn nguyên nền.
    #[test]
    fn parts_draw_inside_their_rect() {
        each_page(|page, fonts| {
            let sample = Sample::new(page);
            for scale in SCALES {
                let composed = sample.compose(fonts, today(), scale);
                let (w, h) = composed.size(scale);
                for node in &composed.nodes {
                    let px = PixelRect::cover(node.rect, scale, w, h);
                    let mut spots = vec![Pointer { hover: None, focus: None }];
                    let mut i = 0;
                    while i < spots.len() {
                        if i == 0 {
                            let mut canvas = textrender::Canvas::new(w, h, SURFACE);
                            let mut p = PanelPainter::new(&mut canvas, scale, None);
                            draw_part(fonts, &mut p, &node.props);
                            spots.extend(p.asked().iter().map(|hit| Pointer { hover: Some(*hit), focus: None }));
                            spots.extend(p.regions().iter().map(|r| Pointer { hover: None, focus: Some(r.hit) }));
                        }
                        let alone = Frame::new(vec![node.clone()], (w, h), scale, SURFACE, spots[i], |p, part| draw_part(fonts, p, part));
                        let canvas = &alone.canvas;
                        for y in 0..h as i32 {
                            for x in 0..w as i32 {
                                let o = (y as usize * w as usize + x as usize) * 3;
                                assert!(
                                    px.contains(x, y) || canvas.pixels[o..o + 3] == SURFACE,
                                    "trang {page}, tỉ lệ {scale}, {:?}: {:?} vẽ ra ngoài vùng {px:?} tại ({x}, {y})",
                                    spots[i],
                                    node.props
                                );
                            }
                        }
                        i += 1;
                    }
                }
            }
        });
    }

    /// Vẽ `before` cả bảng rồi đưa về `after` bằng [`update_frame`]: ảnh, ảnh BGRA bo góc và vùng bấm
    /// phải đúng như vẽ cả `after`. Trả về phần đã vẽ lại.
    fn check(fonts: &mut Fonts, before: &Frame, after: &Sample, scale: f32, what: &str) -> Damage {
        let mut frame = before.clone();
        let mut argb = crate::ui::popup_argb(&frame.canvas, scale, RADIUS);
        let composed = after.compose(fonts, today(), scale);
        let damage = update_frame(fonts, &mut frame, composed, scale, after.ui.pointer());
        crate::ui::refresh_popup_argb(&frame.canvas, &damage, scale, RADIUS, &mut argb);
        let composed = after.compose(fonts, today(), scale);
        let full = draw_frame(fonts, composed, scale, after.ui.pointer());
        assert!(frame.canvas.pixels == full.canvas.pixels, "{what} ở tỉ lệ {scale}: ảnh khác vẽ cả bảng");
        assert!(argb == crate::ui::popup_argb(&full.canvas, scale, RADIUS), "{what} ở tỉ lệ {scale}: BGRA khác");
        assert_eq!(frame.regions(), full.regions(), "{what} ở tỉ lệ {scale}: vùng bấm");
        damage
    }

    /// Rê chuột vào từng vùng bấm của mọi trang: chỉ vẽ lại vài phần, ra đúng như vẽ cả bảng.
    #[test]
    fn hover_redraw_matches_full_draw() {
        each_page(|page, fonts| {
            let base = Sample::new(page);
            for scale in SCALES {
                let composed = base.compose(fonts, today(), scale);
                let frame = draw_frame(fonts, composed, scale, base.ui.pointer());
                let mut hits: Vec<PanelHit> = Vec::new();
                for r in frame.regions() {
                    if !hits.contains(&r.hit) {
                        hits.push(r.hit);
                    }
                }
                for hover in hits.iter().copied().map(Some).chain([None]) {
                    let mut after = base.clone();
                    after.ui.hover = hover;
                    let damage = check(fonts, &frame, &after, scale, &format!("trang {page}, rê chuột {hover:?}"));
                    assert!(damage != Damage::Full, "trang {page}, rê chuột {hover:?}: vẽ lại cả bảng");
                }
                // Đi bằng bàn phím từ nút đầu sang từng nút: chỉ hai nút đó được vẽ lại.
                let mut from = base.clone();
                from.ui.focus = hits.first().copied();
                let composed = from.compose(fonts, today(), scale);
                let frame = draw_frame(fonts, composed, scale, from.ui.pointer());
                for hit in hits {
                    let mut after = from.clone();
                    after.ui.focus = Some(hit);
                    let damage = check(fonts, &frame, &after, scale, &format!("trang {page}, chọn {hit:?}"));
                    assert!(!matches!(&damage, Damage::Full), "trang {page}, chọn {hit:?}: vẽ lại cả bảng");
                    if let Damage::Rects(r) = damage {
                        // Nút nguồn thêm dòng tên nút.
                        let most = if matches!(hit, PanelHit::Power(_)) { 3 } else { 2 };
                        assert!(r.len() <= most, "trang {page}, chọn {hit:?}: vẽ lại {} phần", r.len());
                    }
                }
            }
        });
    }

    /// Đổi state thường gặp (kéo thanh trượt, tắt tiếng, chọn mục, gõ…): ra đúng như vẽ cả bảng; thanh
    /// trượt chỉ vẽ lại phần của nó.
    #[test]
    fn state_redraw_matches_full_draw() {
        let Some(mut fonts) = Fonts::load() else { return };
        fn audio(volume: f32, muted: bool) -> Option<crate::model::system::Audio> {
            Some(crate::model::system::Audio { volume, muted })
        }
        type Edit = fn(&mut Sample);
        let cases: [(&str, Edit, Edit, bool); 13] = [
            ("main", |s| s.sys.audio = audio(0.0, false), |s| s.sys.audio = audio(1.0, false), true),
            ("main", |s| (s.sys.audio, s.ui.hover) = (audio(0.73, false), Some(PanelHit::Volume)), |s| (s.sys.audio, s.ui.hover) = (audio(0.05, true), Some(PanelHit::Volume)), true),
            ("main", |s| (s.sys.audio, s.ui.hover) = (audio(1.0, true), Some(PanelHit::Mute)), |s| (s.sys.audio, s.ui.hover) = (audio(0.0, false), Some(PanelHit::Mute)), true),
            ("main", |s| s.sys.brightness = Some(0.02), |s| s.sys.brightness = Some(1.0), true),
            ("main", |s| (s.sys.brightness, s.ui.hover) = (Some(1.0), Some(PanelHit::Brightness)), |s| (s.sys.brightness, s.ui.hover) = (Some(0.3), Some(PanelHit::Brightness)), true),
            ("night", |s| (s.night.temperature, s.ui.hover) = (NIGHT_MIN, Some(PanelHit::NightTemp)), |s| (s.night.temperature, s.ui.hover) = (NIGHT_MAX, Some(PanelHit::NightTemp)), true),
            ("night", |s| s.night.enabled = false, |s| (s.night.enabled, s.night.temperature) = (false, NIGHT_MIN), true),
            ("night", |s| s.night.enabled = true, |s| s.night.enabled = false, false),
            ("main", |s| s.ui.confirm = None, |s| s.ui.confirm = Some(Power::Reboot), false),
            ("clipboard", |s| s.ui.clip_selected = 1, |s| s.ui.clip_selected = 2, false),
            ("clipboard", |s| s.ui.clip_scroll = 0, |s| s.ui.clip_scroll = 1, false),
            ("wifi", |s| s.ui.password = Some(("TP-Link_5G".into(), 6)), |s| s.ui.password = Some(("TP-Link_5G".into(), 7)), false),
            ("display-keep", |s| s.ui.display_confirm = Some(12), |s| s.ui.display_confirm = Some(11), false),
        ];
        for (page, before, after, slider) in cases {
            let (mut a, mut b) = (Sample::new(page), Sample::new(page));
            before(&mut a);
            after(&mut b);
            for scale in SCALES {
                let composed = a.compose(&mut fonts, today(), scale);
                let frame = draw_frame(&mut fonts, composed, scale, a.ui.pointer());
                let damage = check(&mut fonts, &frame, &b, scale, &format!("trang {page}"));
                if slider {
                    assert!(matches!(&damage, Damage::Rects(r) if r.len() == 1), "trang {page}: thanh trượt vẽ lại {damage:?}");
                }
            }
        }
    }

    /// Rê, chọn, hỏi bấm lần hai, báo trạng thái: chiều cao trang không đổi; rê vào nút nguồn thì tên
    /// nút được vẽ ra.
    #[test]
    fn power_note_keeps_height_and_shows_name() {
        let Some(mut fonts) = Fonts::load() else { return };
        type Edit = fn(&mut Sample);
        let edits: [Edit; 4] = [
            |s| s.ui.hover = Some(PanelHit::Power(Power::PowerOff)),
            |s| s.ui.focus = Some(PanelHit::Power(Power::PowerOff)),
            |s| s.ui.confirm = Some(Power::PowerOff),
            |s| s.sys.message = Some(("Connected".into(), false)),
        ];
        for page in ["main", "hub"] {
            let mut base = Sample::new(page);
            (base.ui.hover, base.ui.focus, base.ui.confirm, base.sys.busy, base.sys.message) = (None, None, None, None, None);
            let plain = base.compose(&mut fonts, today(), 1.0);
            for edit in edits {
                let mut after = base.clone();
                edit(&mut after);
                assert_eq!(after.compose(&mut fonts, today(), 1.0).height, plain.height, "trang {page}");
            }
            let note = plain.nodes.iter().find(|n| matches!(n.props, Part::PowerNote { .. })).expect("có dòng tên nút").rect;
            let (w, h) = plain.size(1.0);
            let px = PixelRect::cover(note, 1.0, w, h);
            let pixels = |fonts: &mut Fonts, s: &Sample| {
                let composed = s.compose(fonts, today(), 1.0);
                let frame = draw_frame(fonts, composed, 1.0, s.ui.pointer());
                let rows = px.y as usize..px.y as usize + px.h as usize;
                rows.flat_map(|y| frame.canvas.pixels[y * w as usize * 3..(y + 1) * w as usize * 3].to_vec()).collect::<Vec<u8>>()
            };
            let mut hovered = base.clone();
            hovered.ui.hover = Some(PanelHit::Power(Power::PowerOff));
            assert!(pixels(&mut fonts, &base) != pixels(&mut fonts, &hovered), "trang {page}: không vẽ tên nút");
            // Đang có lỗi để báo thì tên nút không được che nó.
            let mut failed = base.clone();
            failed.sys.message = Some(("Could not connect".into(), true));
            let message = pixels(&mut fonts, &failed);
            failed.ui.hover = hovered.ui.hover;
            assert!(message == pixels(&mut fonts, &failed), "trang {page}: tên nút che lời báo lỗi");
        }
    }

    #[test]
    fn regions_prefer_small_buttons() {
        let regions = [Region::rect(10.0, 10.0, 40.0, 40.0, PanelHit::WifiToggle), Region::rect(0.0, 0.0, 160.0, 60.0, PanelHit::WifiOpen)];
        assert_eq!(hit_test(&regions, 20.0, 20.0), Some(PanelHit::WifiToggle));
        assert_eq!(hit_test(&regions, 100.0, 20.0), Some(PanelHit::WifiOpen));
        assert_eq!(hit_test(&regions, 200.0, 20.0), None);
        let track = Region::rect(40.0, 0.0, 216.0, 32.0, PanelHit::Volume);
        assert_eq!(slider_value(&track, 48.0), 0.0);
        assert_eq!(slider_value(&track, 148.0), 0.5);
        assert_eq!(slider_value(&track, 500.0), 1.0);
    }
}
