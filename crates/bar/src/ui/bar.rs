//! Vẽ thanh bar lên một ảnh bằng CPU. Dùng chung cho bản chạy thật (layer-shell) và bản xem
//! trước PNG. Toạ độ trong file này tính bằng pixel logic, nhân `scale` khi vẽ.

use std::collections::HashMap;

use ipc::{State, WindowInfo};

use textrender::{Renderer, Rgb};
use ui_kit::palette::{accent, CONTROL, DIM, FG, HOVER, LINE, MUTED, PAGE, RAISE, RED};
use ui_kit::retained::{Damage, Node, NodePainter, Rect};
use ui_kit::{Icon, Painter};

use crate::model::startup::DOTS;
use crate::model::system::System;
use crate::model::tray::{Status, TrayItem};
use crate::ui::glyphs::{I_BT, I_CLIP, I_LOCK, I_WIFI, I_WIFI_OFF, I_WIRED, battery_icon, volume_icon, wifi_icon, wifi_partial};
use crate::ui::desktop_tabs::{self, DeskTab};
use ui_kit::lucide;

/// Chiều cao thanh bar, kể cả đường kẻ 1 px bên dưới. Cũng là vùng bar giữ riêng trên màn hình.
pub const HEIGHT: u32 = 34;

const ICON_CLOSE: &str = lucide::X;

/// Chiều cao, mép trên của nút và tab trên thanh bar.
pub const PILL_H: f32 = 24.0;
pub const PILL_Y: f32 = (HEIGHT as f32 - 1.0 - PILL_H) / 2.0;
const TITLE_MAX: f32 = 150.0;
/// Tên app trên tab rút gọn tới chừng này thì thôi, chuyển sang tab chỉ có biểu tượng.
const TITLE_MIN: f32 = 44.0;
/// Khoảng cách giữa hai tab.
const TAB_GAP: f32 = 2.0;
/// Tab chỉ có biểu tượng, và nút `‹ N` / `N ›` ở hai đầu dải tab khi phải cuộn.
const ICON_TAB_W: f32 = 9.0 + TAB_ICON + 9.0;
const CHIP_W: f32 = 40.0;
/// Đầu nhóm tab của một màn hình phụ, đứng sau khoảng cách của tab trước: vạch ngăn ở
/// `GROUP_LINE_X`, biểu tượng màn hình (mờ, không bấm được) ở `GROUP_ICON_X`, rộng `GROUP_W` cả
/// khoảng trống tới tab đầu của nhóm.
const ICON_SCREEN: &str = lucide::MONITOR;
const SCREEN_ICON: f32 = 13.0;
const GROUP_LINE_X: f32 = 6.0;
const GROUP_ICON_X: f32 = GROUP_LINE_X + 1.0 + 7.0;
const GROUP_W: f32 = GROUP_ICON_X + SCREEN_ICON + 9.0;

/// Chỗ bấm trên thanh bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Desk(u8),
    Tab(u64),
    Close(u64),
    /// Nút `+`: mở menu ứng dụng.
    Apps,
    /// Nút clipboard cạnh `+` (như biểu tượng Klipper của KDE): mở / đóng lịch sử clipboard.
    Clipboard,
    Lock,
    /// Nhóm biểu tượng trạng thái hoặc đồng hồ: mở / đóng trung tâm điều khiển.
    Controls,
    /// Biểu tượng của một app trong khay (chỉ số trong danh sách khay).
    Tray(usize),
    /// Nút `‹ N` / `N ›` ở hai đầu dải tab khi không đủ chỗ: bấm trái để cuộn một trang, bấm phải
    /// để mở danh sách mọi cửa sổ.
    TabsBack,
    TabsForward,
}

/// Bề rộng các phần của một tab đủ (pixel logic): tên app (đã cắt ở [`TITLE_MAX`]), PID, nút đóng.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabSize {
    pub title: f32,
    pub pid: f32,
    pub close: f32,
}

/// Tab vẽ thế nào khi không đủ chỗ (như thanh tác vụ của KDE, thanh tab của Firefox): đủ; bỏ PID và
/// rút tên app đều nhau; chỉ biểu tượng; chỉ biểu tượng và cuộn được, hai đầu có nút ghi số tab ẩn.
/// Tab của cửa sổ đang chọn luôn vẽ đủ (biểu tượng, tên app, PID, nút đóng), như tab của Chrome.
#[derive(Clone, Debug, PartialEq)]
pub enum TabLayout {
    Full,
    /// Tên app tối đa chừng này (pixel logic), không có PID.
    Shrunk(f32),
    IconsOnly,
    /// Hiện `count` tab (chỉ biểu tượng) bắt đầu từ tab thứ `first`; `first` tab ẩn bên trái, còn lại
    /// ẩn bên phải.
    Scroll { first: usize, count: usize },
}

fn full_w(t: &TabSize) -> f32 {
    9.0 + TAB_ICON + 7.0 + t.title + t.pid + 9.0 + t.close + 7.0
}

fn shrunk_w(t: &TabSize, max_title: f32) -> f32 {
    9.0 + TAB_ICON + 7.0 + t.title.min(max_title) + 9.0 + t.close + 7.0
}

fn total(widths: impl Iterator<Item = f32>) -> f32 {
    let (sum, n) = widths.fold((0.0, 0), |(s, n), w| (s + w, n + 1));
    sum + TAB_GAP * (n as f32 - 1.0).max(0.0)
}

/// Chọn cách vẽ các tab `tabs` trong `avail` pixel logic; `focused`: vị trí tab của cửa sổ đang chọn
/// (luôn vẽ đủ). Khi phải cuộn: `scroll` là tab đầu muốn hiện (lăn chuột, bấm nút đổi nó), `reveal`:
/// đưa tab đang chọn vào tầm nhìn (cửa sổ vừa đổi).
pub fn tab_layout(avail: f32, tabs: &[TabSize], focused: Option<usize>, scroll: usize, reveal: bool) -> TabLayout {
    let focused = focused.filter(|f| *f < tabs.len());
    // Bề rộng mọi tab khi tab đang chọn vẽ đủ, các tab khác vẽ theo `other`.
    let width = |other: &dyn Fn(&TabSize) -> f32| total(tabs.iter().enumerate().map(|(i, t)| if Some(i) == focused { full_w(t) } else { other(t) }));
    if total(tabs.iter().map(full_w)) <= avail {
        return TabLayout::Full;
    }
    if width(&|t| shrunk_w(t, TITLE_MIN)) <= avail {
        // Tên dài nhất vừa chỗ: tìm nhị phân giữa TITLE_MIN và TITLE_MAX.
        let (mut lo, mut hi) = (TITLE_MIN, TITLE_MAX);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if width(&|t| shrunk_w(t, mid)) <= avail { lo = mid } else { hi = mid }
        }
        return TabLayout::Shrunk(lo.floor());
    }
    if width(&|_| ICON_TAB_W) <= avail {
        return TabLayout::IconsOnly;
    }
    // Hai nút ở hai đầu luôn chiếm chỗ (tab không xô lệch khi một bên hết tab ẩn); tab đang chọn
    // chiếm chỗ của một tab đủ.
    let room = avail - 2.0 * (CHIP_W + TAB_GAP);
    let extra = focused.map_or(0.0, |f| full_w(&tabs[f]) - ICON_TAB_W);
    let count = ((room - extra) / (ICON_TAB_W + TAB_GAP)).floor().max(1.0) as usize;
    let count = count.min(tabs.len());
    let mut first = scroll.min(tabs.len() - count);
    if let Some(r) = focused.filter(|_| reveal) {
        if r < first {
            first = r;
        } else if r >= first + count {
            first = r + 1 - count;
        }
    }
    TabLayout::Scroll { first, count }
}

/// Các cửa sổ trên dải tab: của desktop đang xem, rồi của từng màn hình phụ (mỗi màn hình một nhóm,
/// theo thứ tự compositor gửi; nhóm hiện ở mọi desktop).
pub struct Strip<'a> {
    pub wins: Vec<&'a WindowInfo>,
    /// Vị trí trong `wins` của tab đầu mỗi nhóm màn hình phụ.
    pub groups: Vec<usize>,
}

/// Gom cửa sổ của dải tab; cửa sổ một màn hình phụ luôn liền nhau, màn hình theo thứ tự gặp đầu tiên.
pub fn strip(state: &State) -> Strip<'_> {
    let mut wins: Vec<&WindowInfo> = state.current().collect();
    let mut screens: Vec<&str> = Vec::new();
    for s in state.side_windows().filter_map(|w| w.screen.as_deref()) {
        if !screens.contains(&s) {
            screens.push(s);
        }
    }
    let mut groups = Vec::new();
    for s in screens {
        groups.push(wins.len());
        wins.extend(state.side_windows().filter(|w| w.screen.as_deref() == Some(s)));
    }
    Strip { wins, groups }
}

/// Một thứ vẽ trên dải tab, từ trái sang.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StripItem {
    /// Đầu nhóm màn hình phụ ([`GROUP_W`]).
    Screen,
    /// Tab thứ `i` trong [`Strip::wins`].
    Tab(usize),
}

/// Thứ tự vẽ dải tab `n` tab, các nhóm màn hình phụ bắt đầu ở `groups`: tab đang hiện theo `layout`,
/// đầu nhóm đứng trước tab đầu của nhóm. Đang cuộn mà tab đầu tiên hiện nằm giữa một nhóm thì đầu
/// nhóm đó đứng trước nó, để vẫn biết đó là cửa sổ màn hình phụ. `tab_layout` luôn chừa chỗ cho mọi
/// đầu nhóm nên số đầu nhóm vẽ ra không bao giờ vượt chỗ đã chừa.
fn strip_items(layout: &TabLayout, n: usize, groups: &[usize]) -> Vec<StripItem> {
    let range = match *layout {
        TabLayout::Scroll { first, count } => first..first + count,
        _ => 0..n,
    };
    let in_group = |i: usize| groups.first().is_some_and(|&g| i >= g);
    let mut items = Vec::new();
    for i in range.clone() {
        if groups.contains(&i) || (i == range.start && in_group(i)) {
            items.push(StripItem::Screen);
        }
        items.push(StripItem::Tab(i));
    }
    items
}

/// Một vùng bấm được: phần lớn chỉ tính theo chiều ngang (bar cao một hàng), trừ tab desktop kiểu chéo.
pub type Region = ui_kit::Region<Hit>;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn hit_test(regions: &[Region], x: f32, y: f32) -> Option<Hit> {
    ui_kit::hit_test(regions, x, y)
}

pub struct Fonts {
    pub(crate) regular: Renderer,
    pub(crate) bold: Renderer,
    /// Bề rộng và chữ đã cắt (chữ thường) đo lúc dựng thanh bar, nhớ lại giữa các lần dựng (như
    /// `remember` của Compose): bar dựng lại sau mỗi loạt sự kiện, đo lại mọi tên tab thì tốn ~0,3 ms
    /// với 30 tab. Khoá có cỡ chữ, tỉ lệ (và bề rộng tối đa) dạng bit.
    widths: HashMap<(String, u32, u32), f32>,
    fits: HashMap<(String, u32, u32, u32), String>,
}

impl Fonts {
    /// Chữ: Google Sans (thường 400, đậm 700); biểu tượng lấy từ font Lucide (thiếu biểu tượng nào
    /// thì lấy từ RobotoMono Nerd Font Propo). Máy không có Google Sans thì dùng RobotoMono Nerd Font
    /// Propo, không có nữa thì một font đơn cách thường gặp.
    pub fn load() -> Option<Self> {
        let pair = ui_kit::fonts::load_pair((400.0, 700.0), ui_kit::fonts::NERD_BOLD)?;
        Some(Self { regular: pair.first, bold: pair.second, widths: HashMap::new(), fits: HashMap::new() })
    }

    /// `ui_kit::text::measure` bằng chữ thường, đã nhớ.
    pub fn width(&mut self, s: &str, size: f32, scale: f32) -> f32 {
        let key = (s.to_string(), size.to_bits(), scale.to_bits());
        if let Some(w) = self.widths.get(&key) {
            return *w;
        }
        // Chữ đã đo chỉ tăng dần (đồng hồ, tên cửa sổ mới): quá nhiều thì đo lại từ đầu.
        if self.widths.len() >= MEMO_MAX {
            self.widths.clear();
        }
        let w = ui_kit::text::measure(&mut self.regular, s, size, scale);
        self.widths.insert(key, w);
        w
    }

    /// Bề rộng của đồng hồ `clock` vẽ kiểu chữ số đều ([`clock_cells`]), đã nhớ.
    fn clock_width(&mut self, clock: &str, size: f32, scale: f32) -> f32 {
        clock_cells(clock, |s| self.width(s, size, scale)).iter().map(|(_, _, cell)| cell).sum()
    }

    /// `ui_kit::text::fit` bằng chữ thường, đã nhớ.
    fn fit(&mut self, s: &str, size: f32, max: f32, scale: f32) -> String {
        let key = (s.to_string(), size.to_bits(), max.to_bits(), scale.to_bits());
        if let Some(t) = self.fits.get(&key) {
            return t.clone();
        }
        if self.fits.len() >= MEMO_MAX {
            self.fits.clear();
        }
        let t = ui_kit::text::fit(&mut self.regular, s, size, max, scale);
        self.fits.insert(key, t.clone());
        t
    }
}

/// Số chữ đã đo [`Fonts`] nhớ tối đa.
const MEMO_MAX: usize = 2048;

/// Những gì cần để vẽ một khung hình của thanh bar.
pub struct Frame<'a> {
    pub state: &'a State,
    pub clock: &'a str,
    pub hover: Option<Hit>,
    pub system: &'a System,
    /// Trung tâm điều khiển đang mở (nhóm biểu tượng được tô nền).
    pub panel_open: bool,
    /// App trong khay ứng dụng chạy nền.
    pub tray: &'a [TrayItem],
    /// Nút clipboard: `None` khi bar không đọc được clipboard (compositor không có ext-data-control),
    /// `Some(true)` khi lịch sử clipboard đang mở.
    pub clipboard: Option<bool>,
    /// Tên app theo mã (từ file .desktop), cho chữ trên tab cửa sổ.
    pub names: &'a std::collections::HashMap<String, String>,
    /// Biểu tượng app theo app_id của cửa sổ (`IconFinder::load_app_icon`), đã đọc ở cỡ
    /// `TAB_ICON` × tỉ lệ. Thiếu thì tab vẽ chữ cái đầu của tên app.
    pub tab_icons: &'a std::collections::HashMap<String, Option<Icon>>,
    /// Khi phải cuộn dải tab: tab đầu muốn hiện, và có cần đưa tab của cửa sổ đang chọn vào tầm nhìn
    /// không (cửa sổ vừa đổi).
    pub tab_scroll: usize,
    pub reveal_focused: bool,
    /// Lúc vừa vào phiên: khung của spinner chờ các phần của bar đọc xong (các chấm braille đang
    /// sáng, `model::startup`); `None` khi đã xong.
    pub startup: Option<u8>,
}

/// Cỡ biểu tượng app trên tab cửa sổ (pixel logic).
pub const TAB_ICON: f32 = 16.0;



/// Chữ nằm giữa theo chiều dọc của thanh bar (đường chân chữ làm tròn theo pixel thật để mọi chữ
/// trên bar thẳng hàng); trả về bề rộng (pixel logic).
fn text(p: &mut Painter, r: &mut Renderer, s: &str, size: f32, x: f32, color: Rgb) -> f32 {
    let center = (HEIGHT as f32 - 1.0) / 2.0 * p.scale;
    p.text_in_row(r, s, size, x, center, color)
}

/// Nút chỉ có một biểu tượng (khoá màn hình, `+`, clipboard), và ô của một app trong khay.
const BUTTON_W: f32 = 26.0;
const TRAY_SLOT: f32 = 26.0;

/// Một phần của thanh bar, như `panel::Part`: mang mọi thứ hàm vẽ của nó đọc (trừ tỉ lệ, màu nhấn,
/// chỗ rê chuột), vẽ trong dải của nó (từ `x`, cao tới đường kẻ dưới), chưa vẽ gì khi dựng.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Đường kẻ dưới thanh bar.
    Line,
    Desk { tab: DeskTab, active: bool },
    Controls(Controls),
    Button { button: Button, x: f32 },
    Tray(TraySlot),
    Spinner { bits: u8, x0: f32 },
    /// Nút `‹ N` / `N ›` ở một đầu dải tab cuộn được; `hidden`: số tab ẩn phía đó.
    Chip { x: f32, hit: Hit, hidden: usize },
    /// Đầu nhóm tab của một màn hình phụ; `line`: có tab đứng trước (vẽ vạch ngăn).
    Screen { x: f32, line: bool },
    Tab(Tab),
}

/// Nút chỉ có một biểu tượng bên trái nhóm trạng thái.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Lock,
    Apps,
    /// `open`: lịch sử clipboard đang mở.
    Clipboard { open: bool },
}

/// Nhóm biểu tượng trạng thái và đồng hồ ở `x`, rộng `w`.
#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    x: f32,
    w: f32,
    icons: Vec<(&'static str, Rgb, Option<String>)>,
    clock: String,
    panel_open: bool,
}

/// Ô của app thứ `i` trong khay; `letter`: chữ cái đầu tên app khi không có biểu tượng.
#[derive(Clone, Debug, PartialEq)]
pub struct TraySlot {
    i: usize,
    x: f32,
    icon: Option<Icon>,
    letter: String,
    attention: bool,
}

/// Tab của cửa sổ `id` ở `x`: chỉ biểu tượng, hay ghi tên (`named`). `on`: cửa sổ đang chọn;
/// `letter`: chữ cái đầu tên app khi không có biểu tượng.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    x: f32,
    id: u64,
    on: bool,
    minimized: bool,
    icon: Option<Icon>,
    letter: String,
    named: Option<Named>,
}

/// Tab ghi tên rộng `w`: tên app (đã cắt), PID (rỗng ở tab rút gọn), bề rộng nút đóng.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    w: f32,
    title: String,
    pid: String,
    close_w: f32,
}

/// Thanh bar đã vẽ: ảnh và các phần trên nó (`ui_kit::retained`).
pub type Drawn = ui_kit::retained::Frame<Part, Hit>;

type BarPainter<'a> = NodePainter<'a, Hit>;

/// Bề rộng "tới mép phải" của đường kẻ dưới (cắt theo ảnh).
const FULL: f32 = 100_000.0;

fn put(c: &mut Vec<Node<Part>>, x: f32, w: f32, part: Part) {
    c.push(Node { rect: Rect::new(x, 0.0, w, HEIGHT as f32 - 1.0), props: part });
}

/// Cỡ ảnh thanh bar rộng `width` pixel logic ở tỉ lệ `scale`.
fn size(width: u32, scale: f32) -> (u32, u32) {
    ((width as f32 * scale).round() as u32, (HEIGHT as f32 * scale).round() as u32)
}

/// Dựng thanh bar rộng `width` pixel logic ở tỉ lệ `scale` thành danh sách phần (chưa vẽ gì), và cách
/// xếp dải tab (để nhớ chỗ đang cuộn).
///
/// Từ trái sang: nút desktop, rồi dải tab lấy hết chỗ còn lại. Từ phải sang: nhóm trạng thái và đồng
/// hồ, nút khoá, `+`, clipboard, khay ứng dụng, spinner lúc vừa vào phiên. Các phần theo đúng thứ tự
/// vẽ, nên vùng bấm cũng vậy: `hit_test` lấy vùng đầu tiên chứa chỗ bấm.
pub fn compose(fonts: &mut Fonts, f: &Frame, width: u32, scale: f32) -> (Vec<Node<Part>>, TabLayout) {
    let mut c = Vec::new();
    // Đường kẻ dày một điểm ảnh thật ở đáy ảnh: vùng hai pixel logic luôn chứa nó.
    c.push(Node { rect: Rect::new(0.0, HEIGHT as f32 - 2.0, FULL, 2.0), props: Part::Line });
    let tabs_start = desk_tabs(&mut c, fonts, f, scale);
    let group_x = controls_group(&mut c, fonts, f, width, scale);
    let mut end = buttons(&mut c, f, group_x);
    end = tray_icons(&mut c, f, end);
    if let Some(bits) = f.startup {
        end = startup_spinner(&mut c, bits, end);
    }
    let layout = tabs(&mut c, fonts, f, scale, tabs_start, end - 10.0);
    (c, layout)
}

/// Vẽ cả thanh bar (xem [`compose`]).
pub fn draw(fonts: &mut Fonts, f: &Frame, width: u32, scale: f32) -> (Drawn, TabLayout) {
    let (nodes, layout) = compose(fonts, f, width, scale);
    let drawn = Drawn::new(nodes, size(width, scale), scale, PAGE, f.hover, |p, part| draw_part(fonts, p, part));
    (drawn, layout)
}

/// Đưa thanh bar đang hiện `drawn` về trạng thái `f`: chỉ vẽ lại phần đổi.
pub fn update(fonts: &mut Fonts, drawn: &mut Drawn, f: &Frame, width: u32, scale: f32) -> (Damage, TabLayout) {
    let (nodes, layout) = compose(fonts, f, width, scale);
    let damage = drawn.update(nodes, size(width, scale), scale, f.hover, |p, part| draw_part(fonts, p, part));
    (damage, layout)
}

/// Vẽ một phần. Chỉ đọc props của nó (và màu nhấn, chỗ rê chuột qua `p.hovered`).
fn draw_part(fonts: &mut Fonts, p: &mut BarPainter, part: &Part) {
    let r = &mut fonts.regular;
    match part {
        Part::Line => {
            let (w_px, h_px) = (p.canvas.width, p.canvas.height);
            let line = desktop_tabs::line_px(p.scale);
            p.canvas.fill_rect(0, (h_px - line) as i32, w_px, line, LINE);
        }
        Part::Desk { tab, active } => desk_tab(p, r, tab, *active),
        Part::Controls(g) => controls(p, r, g),
        Part::Button { button, x } => icon_button_of(p, r, *button, *x),
        Part::Tray(t) => tray_slot(p, r, t),
        Part::Spinner { bits, x0 } => spinner(p, *bits, *x0),
        Part::Chip { x, hit, hidden } => chip(p, r, *x, *hit, *hidden),
        Part::Screen { x, line } => screen_header(p, r, *x, *line),
        Part::Tab(t) => tab(p, r, t),
    }
}

/// Ba tab chọn desktop, theo kiểu người dùng chọn. Trả về chỗ dải tab bắt đầu.
fn desk_tabs(c: &mut Vec<Node<Part>>, fonts: &mut Fonts, f: &Frame, scale: f32) -> f32 {
    let (tabs, end) = desktop_tabs::layout(f.state.desktop_tabs, |icon, size| fonts.width(icon, size, scale));
    for tab in tabs {
        let (x0, x1) = tab.span();
        put(c, x0, x1 - x0, Part::Desk { tab, active: f.state.desk == tab.d });
    }
    end + 10.0
}

fn desk_tab(p: &mut BarPainter, r: &mut Renderer, tab: &DeskTab, active: bool) {
    let hovered = p.hovered(Hit::Desk(tab.d));
    tab.draw(p, r, (0.0, 0.0), active, hovered);
    for (x, y, w, h) in tab.hit_rects() {
        p.region(x, y, w, h, Hit::Desk(tab.d));
    }
}

/// Biểu tượng trạng thái trong nhóm bên phải: mạng (dây hoặc Wi-Fi), Bluetooth, âm lượng, pin (kèm
/// phần trăm).
fn status_icons(sys: &System) -> Vec<(&'static str, Rgb, Option<String>)> {
    let mut icons = Vec::new();
    // Một biểu tượng mạng, như GNOME, KDE: đang cắm dây thì là mạng dây (NetworkManager ưu tiên nó
    // làm đường ra mạng: metric 100, Wi-Fi 600), kể cả khi Wi-Fi cũng đang kết nối hay đang tắt.
    match (sys.wired, &sys.wifi) {
        (Some(true), _) => icons.push((I_WIRED, FG, None)),
        (_, Some(w)) => match (w.enabled, w.active()) {
            (false, _) => icons.push((I_WIFI_OFF, DIM, None)),
            (true, Some(n)) => icons.push((wifi_icon(n.signal), FG, None)),
            (true, None) => icons.push((wifi_icon(0), DIM, None)),
        },
        // Máy chỉ có mạng dây, chưa cắm.
        (Some(false), None) => icons.push((I_WIRED, DIM, None)),
        (None, None) => {}
    }
    if let Some(bt) = &sys.bluetooth
        && bt.powered
    {
        let color = if bt.connected().next().is_some() { accent() } else { FG };
        icons.push((I_BT, color, None));
    }
    if let Some(a) = sys.audio {
        icons.push((volume_icon(a.volume, a.muted), if a.muted { DIM } else { FG }, None));
    }
    if let Some(bat) = sys.battery {
        let color = if bat.percent <= 15 && !bat.charging { RED } else if bat.charging { accent() } else { FG };
        icons.push((battery_icon(bat.percent), color, Some(format!("{}%", bat.percent))));
    }
    icons
}

/// Nhóm biểu tượng trạng thái và đồng hồ sát mép phải; bấm vào thì mở / đóng trung tâm điều khiển.
/// Trả về mép trái của nhóm.
fn controls_group(c: &mut Vec<Node<Part>>, fonts: &mut Fonts, f: &Frame, width: u32, scale: f32) -> f32 {
    let icons = status_icons(f.system);
    let clock_w = fonts.clock_width(f.clock, 12.0, scale);
    let icons_w: f32 = icons
        .iter()
        .map(|(i, _, label)| fonts.width(i, 13.0, scale) + label.as_ref().map_or(0.0, |l| 4.0 + fonts.width(l, 11.0, scale)) + 10.0)
        .sum();
    let w = 10.0 + icons_w + clock_w + 10.0;
    let x = width as f32 - 6.0 - w;
    put(c, x, w, Part::Controls(Controls { x, w, icons, clock: f.clock.to_string(), panel_open: f.panel_open }));
    x
}

fn controls(p: &mut BarPainter, r: &mut Renderer, g: &Controls) {
    let hover = p.hovered(Hit::Controls);
    if g.panel_open {
        p.round_rect(g.x, PILL_Y, g.w, PILL_H, 5.0, RAISE);
    } else if hover {
        p.round_rect(g.x, PILL_Y, g.w, PILL_H, 5.0, HOVER);
    }
    let mut ix = g.x + 10.0;
    for (icon, color, label) in &g.icons {
        if wifi_partial(icon) {
            text(p, r, I_WIFI, 13.0, ix, CONTROL);
        }
        ix += text(p, r, icon, 13.0, ix, *color);
        if let Some(l) = label {
            ix += 4.0 + text(p, r, l, 11.0, ix + 4.0, MUTED);
        }
        ix += 10.0;
    }
    let color = if g.panel_open || hover { FG } else { MUTED };
    let scale = p.scale;
    for (ch, offset, cell) in clock_cells(&g.clock, |s| ui_kit::text::measure(r, s, 12.0, scale)) {
        text(p, r, &ch, 12.0, ix + offset, color);
        ix += cell;
    }
    p.span(g.x, g.x + g.w, Hit::Controls);
}

/// Đồng hồ vẽ kiểu chữ số đều (như `tnum` của OpenType): mỗi chữ số nằm giữa một ô rộng bằng chữ số rộng
/// nhất của font, ký tự khác rộng đúng như nó. Google Sans có chữ số rộng hẹp khác nhau; vẽ liền thì mỗi
/// phút nhóm trạng thái rộng ra hay hẹp lại, mọi nút bên trái xê dịch và phải vẽ lại. Trả về từng ký tự,
/// chỗ đặt nó trong ô, bề rộng ô; `width` đo bề rộng một chuỗi (pixel logic).
fn clock_cells(clock: &str, mut width: impl FnMut(&str) -> f32) -> Vec<(String, f32, f32)> {
    let digit = ('0'..='9').map(|d| width(&d.to_string())).fold(0.0, f32::max);
    clock
        .chars()
        .map(|c| {
            let s = c.to_string();
            let w = width(&s);
            let cell = if c.is_ascii_digit() { digit } else { w };
            (s, (cell - w) / 2.0, cell)
        })
        .collect()
}

/// Nút khoá màn hình, nút `+` (menu ứng dụng) và nút clipboard (lịch sử clipboard, như Klipper của
/// KDE; chỉ khi bar đọc được clipboard), xếp từ phải sang trái, bên trái nhóm trạng thái ở `group_x`.
/// Trả về chỗ khay ứng dụng kết thúc bên phải.
fn buttons(c: &mut Vec<Node<Part>>, f: &Frame, group_x: f32) -> f32 {
    let lock_x = group_x - 4.0 - BUTTON_W;
    put(c, lock_x, BUTTON_W, Part::Button { button: Button::Lock, x: lock_x });
    let plus_x = lock_x - 2.0 - BUTTON_W;
    put(c, plus_x, BUTTON_W, Part::Button { button: Button::Apps, x: plus_x });
    let Some(open) = f.clipboard else { return plus_x - 6.0 };
    let clip_x = plus_x - 2.0 - BUTTON_W;
    put(c, clip_x, BUTTON_W, Part::Button { button: Button::Clipboard { open }, x: clip_x });
    clip_x - 6.0
}

fn icon_button_of(p: &mut BarPainter, r: &mut Renderer, button: Button, x: f32) {
    let hit = match button {
        Button::Lock => Hit::Lock,
        Button::Apps => Hit::Apps,
        Button::Clipboard { .. } => Hit::Clipboard,
    };
    let hover = p.hovered(hit);
    match button {
        Button::Lock => icon_button(p, r, x, (I_LOCK, 12.0), hover.then_some(HOVER), if hover { FG } else { MUTED }),
        Button::Apps => icon_button(p, r, x, ("+", 16.0), hover.then_some(HOVER), FG),
        Button::Clipboard { open } => {
            let bg = if open { Some(RAISE) } else if hover { Some(HOVER) } else { None };
            icon_button(p, r, x, (I_CLIP, 13.0), bg, if open || hover { FG } else { MUTED });
        }
    }
    p.span(x, x + BUTTON_W, hit);
}

/// Nút rộng [`BUTTON_W`] chỉ có một biểu tượng ở giữa: `glyph` là (chữ, cỡ chữ); `bg`: nền khi đang
/// mở hay rê chuột.
fn icon_button(p: &mut Painter, regular: &mut Renderer, x: f32, (glyph, size): (&str, f32), bg: Option<Rgb>, color: Rgb) {
    if let Some(bg) = bg {
        p.round_rect(x, PILL_Y, BUTTON_W, PILL_H, 5.0, bg);
    }
    let w = p.measure(regular, glyph, size);
    text(p, regular, glyph, size, x + (BUTTON_W - w) / 2.0, color);
}

/// Khay ứng dụng chạy nền, xếp từ phải sang trái kết thúc ở `end`: chỉ app đang hoạt động (app chạy
/// nền im lặng thì xem trong bảng). Trả về mép trái của khay.
fn tray_icons(c: &mut Vec<Node<Part>>, f: &Frame, mut end: f32) -> f32 {
    for (i, item) in f.tray.iter().enumerate().rev() {
        if item.status == Status::Passive {
            continue;
        }
        let x = end - TRAY_SLOT;
        let letter = match item.icon {
            Some(_) => String::new(),
            None => item.name().chars().next().unwrap_or('?').to_uppercase().collect(),
        };
        let attention = item.status == Status::NeedsAttention;
        put(c, x, TRAY_SLOT, Part::Tray(TraySlot { i, x, icon: item.icon.clone(), letter, attention }));
        end = x;
    }
    end
}

fn tray_slot(p: &mut BarPainter, r: &mut Renderer, t: &TraySlot) {
    let x = t.x;
    if p.hovered(Hit::Tray(t.i)) {
        p.round_rect(x, PILL_Y, TRAY_SLOT, PILL_H, 5.0, HOVER);
    }
    match &t.icon {
        Some(icon) => p.icon(icon, x + (TRAY_SLOT - 16.0) / 2.0, (HEIGHT as f32 - 1.0) / 2.0 - 8.0, 16.0),
        None => {
            let lw = p.measure(r, &t.letter, 11.0);
            p.round_rect(x + (TRAY_SLOT - 16.0) / 2.0, PILL_Y + 4.0, 16.0, 16.0, 4.0, RAISE);
            text(p, r, &t.letter, 11.0, x + (TRAY_SLOT - lw) / 2.0, FG);
        }
    }
    if t.attention {
        p.round_rect(x + TRAY_SLOT - 9.0, PILL_Y + 3.0, 5.0, 5.0, 2.5, accent());
    }
    p.span(x, x + TRAY_SLOT, Hit::Tray(t.i));
}

/// Chấm của spinner: cỡ, khoảng cách (lưới 2×3).
const DOT: f32 = 3.0;
const DOT_GAP: f32 = 2.0;
const SPINNER_W: f32 = 2.0 * DOT + DOT_GAP;

/// Spinner chờ các phần của bar đọc xong, lúc vừa vào phiên, bên trái `end`. Trả về chỗ dải tab
/// phải dừng.
fn startup_spinner(c: &mut Vec<Node<Part>>, bits: u8, end: f32) -> f32 {
    let x0 = (end - 8.0 - SPINNER_W).round();
    put(c, x0, SPINNER_W, Part::Spinner { bits, x0 });
    x0 - 4.0
}

/// Chữ braille của spinner `dots` (ora) ở `x0`: vẽ từng chấm đang sáng trong `bits` (toạ độ nguyên
/// để chấm sắc nét).
fn spinner(p: &mut BarPainter, bits: u8, x0: f32) {
    let h = 3.0 * DOT + 2.0 * DOT_GAP;
    let y0 = ((HEIGHT as f32 - 1.0 - h) / 2.0).round();
    let lit = DOTS.iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0);
    for (_, &(col, row)) in lit {
        let (x, y) = (x0 + col as f32 * (DOT + DOT_GAP), y0 + row as f32 * (DOT + DOT_GAP));
        p.round_rect(x, y, DOT, DOT, DOT / 2.0, accent());
    }
}

/// Tab các cửa sổ của desktop đang xem rồi của từng màn hình phụ (`strip`), từ `x` tới `end`; không
/// đủ chỗ thì rút gọn (`tab_layout`, cả hai loại tab như một dải), phải cuộn thì hai đầu có nút
/// `‹ N` / `N ›` (N tab ẩn phía đó).
fn tabs(c: &mut Vec<Node<Part>>, fonts: &mut Fonts, f: &Frame, scale: f32, mut x: f32, end: f32) -> TabLayout {
    let Strip { wins, groups } = strip(f.state);
    let names: Vec<String> = wins.iter().map(|w| crate::model::apps::app_display_name(&w.app_id, f.names)).collect();
    let close_w = fonts.width(ICON_CLOSE, 11.0, scale);
    let sizes: Vec<TabSize> = wins
        .iter()
        .zip(&names)
        .map(|(w, name)| {
            let title = fonts.fit(name, 12.0, TITLE_MAX, scale);
            TabSize {
                title: fonts.width(&title, 12.0, scale),
                pid: w.pid.map_or(0.0, |pid| 5.0 + fonts.width(&pid.to_string(), 10.0, scale)),
                close: close_w,
            }
        })
        .collect();
    let focused = wins.iter().position(|w| f.state.focused == Some(w.id));
    // Chỗ cho đầu các nhóm màn hình phụ để riêng; không có màn hình phụ thì dải tab như trước.
    let groups_w = groups.len() as f32 * GROUP_W;
    let layout = tab_layout(end - x - groups_w, &sizes, focused, f.tab_scroll, f.reveal_focused);
    if let TabLayout::Scroll { first, .. } = layout {
        put(c, x, CHIP_W, Part::Chip { x, hit: Hit::TabsBack, hidden: first });
        x += CHIP_W + TAB_GAP;
    }
    let mut after_tab = false;
    for item in strip_items(&layout, wins.len(), &groups) {
        let StripItem::Tab(i) = item else {
            put(c, x, GROUP_W, Part::Screen { x, line: after_tab });
            x += GROUP_W;
            continue;
        };
        after_tab = true;
        let (win, name) = (wins[i], names[i].as_str());
        // Tab đang chọn luôn vẽ đủ; các tab khác theo cách thu gọn đã chọn.
        let standard = matches!(layout, TabLayout::Full) || Some(i) == focused;
        let named = if !standard && matches!(layout, TabLayout::IconsOnly | TabLayout::Scroll { .. }) {
            None
        } else {
            let max_title = match layout {
                TabLayout::Shrunk(t) if !standard => t,
                _ => TITLE_MAX,
            };
            // Tiêu đề cửa sổ hay dài và đổi liên tục (tên thư mục, trang web…): tab ghi tên app, PID.
            let title = fonts.fit(name, 12.0, max_title, scale);
            let pid = if standard { win.pid.map(|pid| pid.to_string()).unwrap_or_default() } else { String::new() };
            let title_w = fonts.width(&title, 12.0, scale);
            let pid_w = if pid.is_empty() { 0.0 } else { 5.0 + fonts.width(&pid, 10.0, scale) };
            let w = 9.0 + TAB_ICON + 7.0 + title_w + pid_w + 9.0 + close_w + 7.0;
            if x + w > end + 0.5 {
                break; // phòng sai số khi đo lại
            }
            Some(Named { w, title, pid, close_w })
        };
        let icon = f.tab_icons.get(&win.app_id).cloned().flatten();
        let letter = match icon {
            Some(_) => String::new(),
            None => name.chars().next().unwrap_or('?').to_uppercase().collect(),
        };
        let w = named.as_ref().map_or(ICON_TAB_W, |n| n.w);
        let on = f.state.focused == Some(win.id);
        put(c, x, w, Part::Tab(Tab { x, id: win.id, on, minimized: win.minimized, icon, letter, named }));
        x += w + TAB_GAP;
    }
    if let TabLayout::Scroll { first, count } = layout {
        put(c, x, CHIP_W, Part::Chip { x, hit: Hit::TabsForward, hidden: wins.len() - first - count });
    }
    layout
}

/// Đầu nhóm tab của một màn hình phụ ở `x`: vạch ngăn (khi có tab đứng trước) và biểu tượng màn hình
/// mờ. Không có vùng bấm.
fn screen_header(p: &mut BarPainter, regular: &mut Renderer, x: f32, line: bool) {
    if line {
        // Vạch dày đúng một điểm ảnh thật (như đường kẻ dưới bar), không nhoè ở tỉ lệ lẻ.
        let (k, h) = (p.scale, 14.0);
        let y = (HEIGHT as f32 - 1.0 - h) / 2.0;
        let lx = ((x + GROUP_LINE_X) * k).round() as i32;
        p.canvas.fill_rect(lx, (y * k).round() as i32, k.round().max(1.0) as u32, (h * k).round() as u32, LINE);
    }
    let icon_w = p.measure(regular, ICON_SCREEN, SCREEN_ICON);
    text(p, regular, ICON_SCREEN, SCREEN_ICON, x + GROUP_ICON_X + (SCREEN_ICON - icon_w) / 2.0, DIM);
}

/// Nền của một tab rộng `w`: tab của cửa sổ đang chọn nổi lên và có vạch màu nhấn bên dưới; rê chuột
/// thì sáng lên.
fn tab_background(p: &mut Painter, x: f32, w: f32, on: bool, hovered: bool) {
    match (on, hovered) {
        (true, _) => p.round_rect(x, PILL_Y, w, PILL_H, 5.0, RAISE),
        (false, true) => p.round_rect(x, PILL_Y, w, PILL_H, 5.0, HOVER),
        _ => {}
    }
    if on {
        p.round_rect(x + 6.0, PILL_Y + PILL_H - 2.0, w - 12.0, 2.0, 1.0, accent());
    }
}

/// Một tab: chỉ biểu tượng app (dải tab không đủ chỗ cho tên), hay biểu tượng, tên app, PID và nút
/// đóng.
fn tab(p: &mut BarPainter, r: &mut Renderer, t: &Tab) {
    let hovered = p.hovered(Hit::Tab(t.id)) || p.hovered(Hit::Close(t.id));
    let Some(n) = &t.named else {
        tab_background(p, t.x, ICON_TAB_W, t.on, hovered);
        tab_icon(p, r, t, t.x + 9.0);
        p.span(t.x, t.x + ICON_TAB_W, Hit::Tab(t.id));
        return;
    };
    tab_background(p, t.x, n.w, t.on, hovered);
    let mut tx = t.x + 9.0;
    tab_icon(p, r, t, tx);
    tx += TAB_ICON + 7.0;
    let title_color = match (t.on || hovered, t.minimized) {
        (true, _) => FG,
        (false, true) => DIM,
        (false, false) => MUTED,
    };
    tx += text(p, r, &n.title, 12.0, tx, title_color);
    if !n.pid.is_empty() {
        tx += 5.0 + text(p, r, &n.pid, 10.0, tx + 5.0, DIM);
    }
    tx += 9.0;
    let close_hover = p.hovered(Hit::Close(t.id));
    text(p, r, ICON_CLOSE, 11.0, tx, if close_hover { FG } else { MUTED });
    // Vùng nút đóng đứng trước để được bắt trước vùng tab.
    p.span(tx - 4.0, tx + n.close_w + 4.0, Hit::Close(t.id));
    p.span(t.x, t.x + n.w, Hit::Tab(t.id));
}

/// Nút ở một đầu dải tab cuộn được: mũi tên và số tab ẩn phía đó; không còn tab ẩn thì mờ. Vùng bấm
/// vẫn là vùng của dải tab (lăn chuột trên đó cũng cuộn).
fn chip(p: &mut BarPainter, regular: &mut Renderer, x: f32, hit: Hit, hidden: usize) {
    let hovered = hidden > 0 && p.hovered(hit);
    if hidden > 0 {
        p.round_rect(x, PILL_Y, CHIP_W, PILL_H, 5.0, if hovered { HOVER } else { RAISE });
    }
    let (arrow, back) = match hit {
        Hit::TabsBack => (lucide::CHEVRON_LEFT, true),
        _ => (lucide::CHEVRON_RIGHT, false),
    };
    let color = match (hidden > 0, hovered) {
        (false, _) => DIM,
        (true, true) => FG,
        (true, false) => MUTED,
    };
    let count = if hidden > 0 { hidden.to_string() } else { String::new() };
    let (aw, cw) = (p.measure(regular, arrow, 11.0), p.measure(regular, &count, 11.0));
    let gap = if count.is_empty() { 0.0 } else { 3.0 };
    let mut tx = x + (CHIP_W - aw - gap - cw) / 2.0;
    if back {
        tx += text(p, regular, arrow, 11.0, tx, color) + gap;
        text(p, regular, &count, 11.0, tx, color);
    } else {
        tx += text(p, regular, &count, 11.0, tx, color) + gap;
        text(p, regular, arrow, 11.0, tx, color);
    }
    p.span(x, x + CHIP_W, hit);
}

/// Biểu tượng app trên tab (cửa sổ thu nhỏ thì mờ đi); không có thì chữ cái đầu của tên app.
fn tab_icon(p: &mut Painter, regular: &mut Renderer, t: &Tab, x: f32) {
    match &t.icon {
        Some(icon) => {
            let opacity = if t.minimized { 0.45 } else { 1.0 };
            p.icon_faded(icon, x, (HEIGHT as f32 - 1.0) / 2.0 - TAB_ICON / 2.0, TAB_ICON, opacity);
        }
        None => {
            let lw = p.measure(regular, &t.letter, 11.0);
            p.round_rect(x, PILL_Y + 4.0, TAB_ICON, TAB_ICON, 4.0, RAISE);
            text(p, regular, &t.letter, 11.0, x + (TAB_ICON - lw) / 2.0, if t.minimized { DIM } else { FG });
        }
    }
}

/// Trạng thái mẫu cho bản xem trước: ba desktop, hai cửa sổ trên màn hình phụ HDMI-A-1 và một cửa
/// sổ đang thu nhỏ trên HDMI-A-2.
pub fn sample_state() -> State {
    let w = |id, title: &str, app_id: &str, desk| WindowInfo {
        id,
        title: title.into(),
        app_id: app_id.into(),
        desk,
        minimized: false,
        floating: false,
        pid: Some(1200 + id as u32 * 37),
        screen: None,
    };
    let side = |id, title: &str, app_id: &str, screen: &str| WindowInfo { screen: Some(screen.into()), ..w(id, title, app_id, 0) };
    State {
        desk: 2,
        windows: vec![
            w(1, "Wayland – ArchWiki — Mozilla Firefox", "firefox", 1),
            w(2, "desktop-ideas.md", "org.gnome.TextEditor", 1),
            w(3, "layout.rs — tre-de", "code", 2),
            w(4, "~/dev/shell", "foot", 2),
            w(5, "Files", "org.gnome.Nautilus", 2),
            w(6, "Wayland – ArchWiki — Mozilla Firefox", "firefox", 3),
            WindowInfo { minimized: true, ..w(7, "Music", "spotify", 3) },
            w(8, "~", "foot", 3),
            side(9, "Big Buck Bunny.mkv - VLC media player", "vlc", "HDMI-A-1"),
            side(10, "Saved Messages – Telegram", "telegram", "HDMI-A-1"),
            WindowInfo { minimized: true, ..side(11, "Downloads", "org.kde.dolphin", "HDMI-A-2") },
        ],
        focused: Some(4),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(n: usize) -> Vec<TabSize> {
        (0..n).map(|i| TabSize { title: 60.0 + i as f32 * 10.0, pid: 30.0, close: 10.0 }).collect()
    }

    #[test]
    fn one_network_icon_and_wired_wins() {
        let net = |sys: &System| status_icons(sys).first().map(|(icon, color, _)| (*icon, *color));
        let mut sys = crate::model::system::sample();
        sys.bluetooth = None;
        sys.audio = None;
        sys.battery = None;
        let wifi = sys.wifi.as_ref().and_then(|w| w.active()).map(|n| wifi_icon(n.signal)).unwrap();
        assert_eq!(net(&sys), Some((wifi, FG)), "chưa cắm dây: Wi-Fi");
        // Desktop cắm dây, USB Wi-Fi cũng đang kết nối: chỉ biểu tượng mạng dây.
        sys.wired = Some(true);
        assert_eq!(status_icons(&sys).len(), 1);
        assert_eq!(net(&sys), Some((I_WIRED, FG)));
        sys.wifi.as_mut().unwrap().enabled = false;
        assert_eq!(net(&sys), Some((I_WIRED, FG)), "Wi-Fi tắt cũng không hiện Wi-Fi tắt");
        // Máy không có Wi-Fi: cắm dây sáng, rút dây mờ; không có card mạng nào thì không hiện gì.
        sys.wifi = None;
        assert_eq!(net(&sys), Some((I_WIRED, FG)));
        sys.wired = Some(false);
        assert_eq!(net(&sys), Some((I_WIRED, DIM)));
        sys.wired = None;
        assert_eq!(net(&sys), None);
    }

    #[test]
    fn tabs_shrink_then_become_icons_then_overflow() {
        let t = tabs(4);
        let full = total(t.iter().map(full_w));
        assert_eq!(tab_layout(full, &t, Some(0), 0, false), TabLayout::Full);
        // Thiếu chút ít: bỏ PID, tên vẫn đủ dài; tab đang chọn vẫn đủ.
        let TabLayout::Shrunk(max) = tab_layout(full - 40.0, &t, Some(1), 0, false) else { panic!("phải rút gọn") };
        assert!((TITLE_MIN..=TITLE_MAX).contains(&max));
        let shrunk = total(t.iter().enumerate().map(|(i, x)| if i == 1 { full_w(x) } else { shrunk_w(x, max) }));
        assert!(shrunk <= full - 40.0);
        // Không đủ cả khi tên ngắn nhất: chỉ biểu tượng (trừ tab đang chọn).
        let icons = full_w(&t[2]) + TAB_GAP + 3.0 * (ICON_TAB_W + TAB_GAP);
        assert_eq!(tab_layout(icons, &t, Some(2), 0, false), TabLayout::IconsOnly);
        // Không đủ cả biểu tượng: dải tab cuộn được, hai đầu có nút.
        let many = tabs(20);
        let TabLayout::Scroll { first, count } = tab_layout(300.0, &many, None, 0, false) else { panic!("phải cuộn") };
        assert_eq!(first, 0);
        assert!(count as f32 * (ICON_TAB_W + TAB_GAP) + 2.0 * (CHIP_W + TAB_GAP) <= 300.0);
        // Lăn tới cuối: không quá tab cuối.
        assert_eq!(tab_layout(300.0, &many, None, 99, false), TabLayout::Scroll { first: 20 - count, count });
        // Tab đang chọn chiếm chỗ của một tab đủ: thấy ít tab hơn.
        let TabLayout::Scroll { count: with_focus, .. } = tab_layout(300.0, &many, Some(17), 0, false) else { panic!() };
        assert!(with_focus < count);
        // Cửa sổ vừa chọn ở chỗ đang ẩn: cuộn vừa đủ để thấy nó.
        assert_eq!(tab_layout(300.0, &many, Some(17), 0, true), TabLayout::Scroll { first: 18 - with_focus, count: with_focus });
        // Tab đang chọn ở bên trái chỗ đang xem: lùi về nó (số tab thấy tuỳ bề rộng tab đó).
        assert!(matches!(tab_layout(300.0, &many, Some(2), 10, true), TabLayout::Scroll { first: 2, .. }));
        assert_eq!(tab_layout(10.0, &many, None, 0, false), TabLayout::Scroll { first: 0, count: 1 }, "luôn hiện ít nhất một tab");
        assert_eq!(tab_layout(0.0, &[], None, 0, false), TabLayout::Full);
    }

    fn win(id: u64, desk: u8, screen: Option<&str>) -> WindowInfo {
        WindowInfo { id, title: String::new(), app_id: format!("app{id}"), desk, minimized: false, floating: false, pid: None, screen: screen.map(Into::into) }
    }

    #[test]
    fn side_windows_follow_desk_tabs_grouped_by_screen() {
        let mut state = State {
            desk: 2,
            windows: vec![
                win(1, 2, None),
                win(2, 1, None),
                win(3, 0, Some("HDMI-A-1")),
                win(4, 0, Some("DP-1")),
                win(5, 0, Some("HDMI-A-1")),
                win(6, 2, None),
            ],
            ..Default::default()
        };
        let ids = |s: &Strip| s.wins.iter().map(|w| w.id).collect::<Vec<_>>();
        // Tab của desktop trước, rồi từng màn hình theo thứ tự gặp đầu tiên; cửa sổ một màn hình liền nhau.
        let s = strip(&state);
        assert_eq!((ids(&s), s.groups.clone()), (vec![1, 6, 3, 5, 4], vec![2, 4]));
        // Nhóm màn hình phụ hiện ở mọi desktop, kể cả desktop trống.
        state.desk = 1;
        let s = strip(&state);
        assert_eq!((ids(&s), s.groups.clone()), (vec![2, 3, 5, 4], vec![1, 3]));
        state.desk = 3;
        assert_eq!(strip(&state).groups, vec![0, 2]);
        // Không có màn hình phụ: đúng các tab của desktop như trước.
        state.windows.retain(|w| w.screen.is_none());
        state.desk = 2;
        let s = strip(&state);
        assert_eq!((ids(&s), s.groups), (vec![1, 6], vec![]));
    }

    #[test]
    fn screen_icon_stands_before_each_visible_group() {
        use StripItem::{Screen, Tab};
        let groups = [2, 4];
        assert_eq!(strip_items(&TabLayout::Full, 5, &groups), vec![Tab(0), Tab(1), Screen, Tab(2), Tab(3), Screen, Tab(4)]);
        assert_eq!(strip_items(&TabLayout::IconsOnly, 2, &[0]), vec![Screen, Tab(0), Tab(1)], "desktop trống");
        // Cuộn: nhóm có tab đầu đang hiện thì có biểu tượng; tab đầu tiên hiện nằm giữa nhóm thì biểu
        // tượng của nhóm đó đứng đầu.
        assert_eq!(strip_items(&TabLayout::Scroll { first: 0, count: 2 }, 5, &groups), vec![Tab(0), Tab(1)]);
        assert_eq!(strip_items(&TabLayout::Scroll { first: 1, count: 2 }, 5, &groups), vec![Tab(1), Screen, Tab(2)]);
        assert_eq!(strip_items(&TabLayout::Scroll { first: 3, count: 2 }, 5, &groups), vec![Screen, Tab(3), Screen, Tab(4)]);
        // Không bao giờ vẽ nhiều biểu tượng hơn số nhóm (chỗ `tabs` chừa sẵn).
        for first in 0..5 {
            for count in 1..=5 - first {
                let items = strip_items(&TabLayout::Scroll { first, count }, 5, &groups);
                assert!(items.iter().filter(|i| **i == Screen).count() <= groups.len());
                assert_eq!(items.last(), Some(&Tab(first + count - 1)), "biểu tượng luôn đứng trước một tab");
            }
        }
        // Không có màn hình phụ: thứ tự vẽ như trước (mọi tab, hay các tab đang cuộn tới).
        let order = |items: Vec<StripItem>| items.into_iter().map(|i| if let Tab(i) = i { i } else { usize::MAX }).collect::<Vec<_>>();
        assert_eq!(order(strip_items(&TabLayout::Shrunk(60.0), 4, &[])), vec![0, 1, 2, 3]);
        assert_eq!(order(strip_items(&TabLayout::Scroll { first: 3, count: 4 }, 9, &[])), vec![3, 4, 5, 6]);
    }

    #[test]
    fn scrolling_strip_reveals_focused_side_tab_and_fits() {
        // 20 tab của desktop, rồi hai màn hình phụ: tab 20, 21 và tab 22.
        let sizes = tabs(23);
        let groups = [20, 22];
        // Đủ cho tab đủ dài nhất (338) và hai nút: hẹp hơn thì `tab_layout` vẫn hiện một tab dù không vừa.
        let avail = 600.0;
        let item_w = |item: &StripItem, focused: Option<usize>| match *item {
            StripItem::Screen => GROUP_W,
            StripItem::Tab(i) if Some(i) == focused => full_w(&sizes[i]) + TAB_GAP,
            StripItem::Tab(_) => ICON_TAB_W + TAB_GAP,
        };
        for focused in [Some(0), Some(19), Some(20), Some(21), Some(22), None] {
            for scroll in [0, 7, 99] {
                let layout = tab_layout(avail - groups.len() as f32 * GROUP_W, &sizes, focused, scroll, true);
                let TabLayout::Scroll { first, count } = layout else { panic!("phải cuộn") };
                let items = strip_items(&layout, sizes.len(), &groups);
                if let Some(f) = focused {
                    assert!((first..first + count).contains(&f) && items.contains(&StripItem::Tab(f)), "tab {f} phải hiện");
                }
                // Nút trái, khoảng cách, các tab (mỗi tab kèm khoảng cách sau nó) và đầu nhóm, nút phải.
                let used: f32 = CHIP_W + TAB_GAP + items.iter().map(|i| item_w(i, focused)).sum::<f32>() + CHIP_W;
                assert!(used <= avail, "{focused:?} cuộn {scroll}: {used} > {avail}");
            }
        }
    }

    /// Vẽ thật (cần font, máy không có thì bỏ qua): tab màn hình phụ có vùng bấm như tab thường,
    /// đứng sau tab của desktop, và vẫn bấm được khi dải tab phải cuộn.
    #[test]
    fn side_tabs_are_drawn_and_clickable() {
        let Some(mut fonts) = Fonts::load() else { return };
        let sys = crate::model::system::sample();
        let tray = crate::model::tray::sample_items();
        let names = crate::model::apps::name_map(&crate::model::apps::sample_apps());
        let icons = std::collections::HashMap::new();
        let draw_state = |fonts: &mut Fonts, state: &State, scale: f32| {
            let frame = Frame {
                state,
                clock: "12:34",
                hover: None,
                system: &sys,
                panel_open: false,
                tray: &tray,
                clipboard: Some(false),
                names: &names,
                tab_icons: &icons,
                tab_scroll: 0,
                reveal_focused: true,
                startup: None,
            };
            let (drawn, layout) = draw(fonts, &frame, 1280, scale);
            (drawn.regions(), layout)
        };
        let x_of = |regions: &[Region], hit: Hit| regions.iter().find(|r| r.hit == hit).map(|r| r.x0);
        for scale in [1.0, 1.25] {
            let mut state = sample_state();
            state.focused = Some(9);
            let (regions, layout) = draw_state(&mut fonts, &state, scale);
            for id in [9, 10, 11] {
                assert!(x_of(&regions, Hit::Tab(id)).is_some() && x_of(&regions, Hit::Close(id)).is_some(), "tab {id} ở tỉ lệ {scale}");
            }
            assert!(x_of(&regions, Hit::Tab(5)) < x_of(&regions, Hit::Tab(9)), "sau tab của desktop");
            assert!(regions.iter().all(|r| r.x1 <= 1280.0));
            // Nhiều cửa sổ: dải tab cuộn, tab màn hình phụ đang chọn vẫn hiện đủ.
            for i in 0..30 {
                state.windows.push(WindowInfo { app_id: "firefox".into(), pid: Some(4000 + i as u32), ..win(100 + i, 2, None) });
            }
            state.focused = Some(10);
            let (regions, layout_many) = draw_state(&mut fonts, &state, scale);
            assert!(matches!(layout_many, TabLayout::Scroll { .. }), "{layout:?} → {layout_many:?}");
            assert!(x_of(&regions, Hit::Close(10)).is_some(), "tab đang chọn vẽ đủ ở tỉ lệ {scale}");
            assert!(regions.iter().all(|r| r.x1 <= 1280.0));
        }
    }

    /// Trạng thái mẫu của thanh bar, sở hữu mọi thứ [`Frame`] mượn.
    #[derive(Clone)]
    struct Sample {
        state: State,
        sys: System,
        tray: Vec<TrayItem>,
        names: std::collections::HashMap<String, String>,
        icons: std::collections::HashMap<String, Option<Icon>>,
        clock: String,
        panel_open: bool,
        clipboard: Option<bool>,
        tab_scroll: usize,
        startup: Option<u8>,
        hover: Option<Hit>,
    }

    impl Sample {
        fn new() -> Self {
            let icon = |rgb: [u8; 3]| Some(Icon { w: 16, h: 16, rgba: [rgb[0], rgb[1], rgb[2], 255].repeat(256) });
            let icons = [("firefox", icon([230, 120, 30])), ("code", icon([40, 120, 220])), ("foot", None)];
            Self {
                state: sample_state(),
                sys: crate::model::system::sample(),
                tray: crate::model::tray::sample_items(),
                names: crate::model::apps::name_map(&crate::model::apps::sample_apps()),
                icons: icons.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
                clock: "12:34".into(),
                panel_open: false,
                clipboard: Some(false),
                tab_scroll: 0,
                startup: None,
                hover: None,
            }
        }

        /// Thêm `n` cửa sổ vào desktop đang xem (dải tab phải rút gọn, rồi cuộn).
        fn with_windows(mut self, n: u64) -> Self {
            for i in 0..n {
                let app = ["firefox", "code", "foot", "org.kde.dolphin"][i as usize % 4];
                self.state.windows.push(WindowInfo { app_id: app.into(), pid: Some(4000 + i as u32), ..win(100 + i, self.state.desk, None) });
            }
            self
        }

        fn frame(&self) -> Frame<'_> {
            Frame {
                state: &self.state,
                clock: &self.clock,
                hover: self.hover,
                system: &self.sys,
                panel_open: self.panel_open,
                tray: &self.tray,
                clipboard: self.clipboard,
                names: &self.names,
                tab_icons: &self.icons,
                tab_scroll: self.tab_scroll,
                reveal_focused: false,
                startup: self.startup,
            }
        }
    }

    const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

    fn samples() -> Vec<(&'static str, Sample)> {
        let mut minimized = Sample::new();
        minimized.state.desk = 3;
        let mut side = Sample::new();
        side.state.focused = Some(10);
        let mut busy = Sample::new();
        busy.startup = Some(0b1011);
        busy.panel_open = true;
        busy.clipboard = Some(true);
        let style = |desktop_tabs, desk| {
            let mut s = Sample::new();
            (s.state.desktop_tabs, s.state.desk) = (desktop_tabs, desk);
            s
        };
        vec![
            ("mẫu", Sample::new()),
            ("tab chéo liền", style(ipc::DesktopTabs::Strip, 1)),
            ("tab chéo rời", style(ipc::DesktopTabs::Slices, 2)),
            ("tab chéo sát mép", style(ipc::DesktopTabs::Edge, 3)),
            ("thu nhỏ", minimized),
            ("màn hình phụ", side),
            ("đang mở bảng", busy),
            ("rút gọn", Sample::new().with_windows(6)),
            ("cuộn", Sample::new().with_windows(30)),
        ]
    }

    /// Vẽ lại phần đổi lên `before` (vẽ từ trạng thái cũ) phải ra đúng như vẽ cả `after`.
    fn check(fonts: &mut Fonts, before: &Drawn, after: &Sample, scale: f32, what: &str) -> Damage {
        let mut drawn = before.clone();
        let (damage, _) = update(fonts, &mut drawn, &after.frame(), 1280, scale);
        let (full, _) = draw(fonts, &after.frame(), 1280, scale);
        assert!(drawn.canvas.pixels == full.canvas.pixels, "{what} ở tỉ lệ {scale}: ảnh khác vẽ cả");
        assert_eq!(drawn.regions(), full.regions(), "{what} ở tỉ lệ {scale}: vùng bấm");
        damage
    }

    /// Đồng hồ: chữ số chiếm ô đều nhau, nên đổi phút không đổi bề rộng.
    #[test]
    fn clock_digits_take_equal_cells() {
        let width = |s: &str| match s {
            "1" => 4.0,
            ":" => 2.0,
            _ => 7.0,
        };
        let cells = clock_cells("12:31", width);
        assert_eq!(cells.iter().map(|c| c.2).collect::<Vec<_>>(), [7.0, 7.0, 2.0, 7.0, 7.0]);
        assert_eq!(cells[0].1, 1.5, "chữ số hẹp nằm giữa ô");
        let total = |t: &str| clock_cells(t, width).iter().map(|c| c.2).sum::<f32>();
        assert_eq!(total("12:31"), total("12:58"));
    }

    /// Mỗi phần chỉ vẽ trong vùng của nó (vẽ lại một phần mới ra đúng), dù chuột ở đâu.
    #[test]
    fn parts_draw_inside_their_rect() {
        let Some(mut fonts) = Fonts::load() else { return };
        for (name, sample) in samples() {
            for scale in SCALES {
                let (nodes, _) = compose(&mut fonts, &sample.frame(), 1280, scale);
                let (w, h) = size(1280, scale);
                for node in &nodes {
                    let mut hovers = vec![None];
                    let mut i = 0;
                    while i < hovers.len() {
                        let mut canvas = textrender::Canvas::new(w, h, PAGE);
                        let mut p = BarPainter::new(&mut canvas, scale, hovers[i]);
                        draw_part(&mut fonts, &mut p, &node.props);
                        for hit in p.asked() {
                            if !hovers.contains(&Some(*hit)) {
                                hovers.push(Some(*hit));
                            }
                        }
                        let px = ui_kit::retained::PixelRect::cover(node.rect, scale, w, h);
                        for (j, c) in canvas.pixels.as_chunks::<3>().0.iter().enumerate() {
                            let (x, y) = ((j as u32 % w) as i32, (j as u32 / w) as i32);
                            assert!(px.contains(x, y) || *c == PAGE, "{name}, tỉ lệ {scale}: {:?} vẽ ra ngoài vùng ở ({x}, {y})", node.props);
                        }
                        i += 1;
                    }
                }
            }
        }
    }

    #[test]
    fn hover_redraw_matches_full_draw() {
        let Some(mut fonts) = Fonts::load() else { return };
        for (name, sample) in samples() {
            for scale in SCALES {
                let (before, _) = draw(&mut fonts, &sample.frame(), 1280, scale);
                let mut hits = vec![None];
                for r in before.regions() {
                    if !hits.contains(&Some(r.hit)) {
                        hits.push(Some(r.hit));
                    }
                }
                for hit in hits {
                    let after = Sample { hover: hit, ..sample.clone() };
                    let damage = check(&mut fonts, &before, &after, scale, &format!("{name}, chuột ở {hit:?}"));
                    assert_ne!(damage, Damage::Full, "rê chuột không vẽ lại cả");
                }
            }
        }
    }

    #[test]
    fn state_redraw_matches_full_draw() {
        let Some(mut fonts) = Fonts::load() else { return };
        type Change = (&'static str, fn(&mut Sample));
        let changes: [Change; 15] = [
            ("đồng hồ", |s| s.clock = "9:05".into()),
            ("nấc loa", |s| s.sys.audio.as_mut().unwrap().volume = 0.1),
            ("tắt tiếng", |s| s.sys.audio.as_mut().unwrap().muted = true),
            ("pin", |s| s.sys.battery.as_mut().unwrap().percent = 9),
            ("tắt Wi-Fi", |s| s.sys.wifi.as_mut().unwrap().enabled = false),
            ("mở bảng", |s| s.panel_open = true),
            ("mở clipboard", |s| s.clipboard = Some(true)),
            ("app cần chú ý", |s| s.tray[0].status = Status::NeedsAttention),
            ("đổi cửa sổ", |s| s.state.focused = Some(5)),
            ("thu nhỏ", |s| s.state.windows[3].minimized = true),
            ("đổi desktop", |s| s.state.desk = 1),
            ("đổi kiểu tab desktop", |s| s.state.desktop_tabs = ipc::DesktopTabs::Edge),
            ("spinner", |s| s.startup = Some(0b110)),
            ("cuộn dải tab", |s| s.tab_scroll = 5),
            ("đóng cửa sổ", |s| s.state.windows.retain(|w| w.id != 4)),
        ];
        let mut slanted = Sample::new();
        slanted.state.desktop_tabs = ipc::DesktopTabs::Strip;
        for (name, sample) in [("mẫu", Sample { startup: Some(0b1), ..Sample::new() }), ("cuộn", Sample::new().with_windows(30)), ("tab chéo", slanted)] {
            for scale in SCALES {
                let (before, _) = draw(&mut fonts, &sample.frame(), 1280, scale);
                for (what, change) in changes {
                    let mut after = sample.clone();
                    change(&mut after);
                    check(&mut fonts, &before, &after, scale, &format!("{name}: {what}"));
                }
            }
        }
        // Đồng hồ đổi: chỉ vẽ lại nhóm trạng thái.
        let sample = Sample::new();
        let (before, _) = draw(&mut fonts, &sample.frame(), 1280, 1.0);
        let after = Sample { clock: "12:35".into(), ..sample };
        assert!(matches!(check(&mut fonts, &before, &after, 1.0, "đồng hồ"), Damage::Rects(r) if r.len() == 1));
    }
}
