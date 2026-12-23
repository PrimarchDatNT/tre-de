//! Bảng gộp giữa màn hình, mở bằng Super khi không có thanh bar: đầu bảng chọn desktop và ghi pin, ngày giờ;
//! bên trái các cửa sổ đang mở (`hub_windows`, khi màn hình đủ rộng), giữa danh sách app (`launcher`), bên
//! phải trung tâm điều khiển (`panel`).
//!
//! Mỗi khung là một ảnh vẽ lại theo phần như khi nó đứng riêng; [`Hub::render`] chỉ chép các vùng vừa vẽ lại
//! của từng khung vào ảnh chung. Đi một dòng app thì hai dòng được vẽ và chép, các khung kia không động tới.
//! Ảnh giữ lại sau khi đóng: mở lần sau chỉ vẽ phần đổi so với lần trước.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};
use textrender::{Canvas, Rgb};
use ui_kit::{Icon, Region};
use ui_kit::palette::{FG, HOVER, LINE, MUTED, RED, SELECTED, SURFACE, accent};
use ui_kit::retained::{Damage, Frame, Node, NodePainter, PixelRect, Pointer, Rect};

use super::bar::Fonts;
use super::desktop_tabs::{self, DeskTab, PILL_TALL, PILL_W};
use super::glyphs::battery_icon;
use super::hub_windows::{self, Item, List, WINS_W, WinHit};
use super::launcher::{self, Icons, Launcher};
use super::panel::{self, PRegion};
use crate::model::apps::App;
use crate::model::system::Battery;

pub const RADIUS: f32 = 16.0;
/// Bảng cách mép màn hình ít nhất chừng này.
const MARGIN: f32 = 8.0;
/// Chiều cao đầu bảng, chưa tính đường kẻ dưới nó.
const HEAD_H: f32 = 58.0;
/// Số dòng app nhiều nhất.
const ROWS: usize = 9;
/// Danh sách app bắt đầu ở đây (ô tìm kiếm cách đường kẻ 14 px, như cột bên phải).
const APPS_Y: f32 = HEAD_H + 2.0;
/// Danh sách app (kể cả lề) lấn sang lề trái của cột bên phải chừng này: hai khung cách nhau 12 px.
const OVERLAP: f32 = 14.0;
/// Ranh giới chép ảnh giữa hai khung, tính từ mép trái cột bên phải: bên trái nó là thanh cuộn của danh sách
/// app, bên phải là khung của thanh trượt.
const SEAM: f32 = 10.0;
/// Danh sách app rộng nhất.
const APPS_W: f32 = 568.0;
/// Danh sách app hẹp hơn chừng này thì bỏ khung cửa sổ.
const APPS_MIN: f32 = 340.0;

/// Bố cục theo cỡ màn hình, pixel logic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    /// Số dòng app.
    pub rows: usize,
    /// Bề rộng khung cửa sổ; 0: màn hình hẹp, không có.
    pub wins: f32,
}

impl Layout {
    /// Bảng to nhất vừa màn hình `screen` (rộng, cao); không biết cỡ thì cỡ đầy đủ.
    pub fn fit(screen: Option<(f32, f32)>) -> Self {
        let (w, h) = screen.unwrap_or((f32::INFINITY, f32::INFINITY));
        let most = APPS_Y + launcher::height(ROWS);
        let rows = launcher::rows_in((h - 2.0 * MARGIN - 2.0).min(most) - APPS_Y).min(ROWS);
        let full = APPS_W - OVERLAP + panel::WIDTH;
        let room = w - 2.0 * MARGIN;
        let wins = if room >= WINS_W + APPS_MIN - OVERLAP + panel::WIDTH { WINS_W } else { 0.0 };
        let width = room.min(wins + full).max(panel::WIDTH + 240.0);
        // Đáy cách nút nguồn 14 px như lề của cột bên phải.
        Self { width, height: APPS_Y + launcher::height(rows) + 2.0, rows, wins }
    }

    fn column_x(&self) -> f32 {
        self.width - panel::WIDTH
    }

    fn apps_w(&self) -> f32 {
        self.column_x() + OVERLAP - self.wins
    }

    /// Chiều cao khung cửa sổ: dưới đường kẻ của đầu bảng tới đáy.
    pub fn wins_h(&self) -> f32 {
        self.height - HEAD_H - 1.0
    }

    /// Chiều cao phần thân của cột bên phải.
    pub fn body(&self) -> f32 {
        self.height - HEAD_H
    }
}

/// Chỗ bấm ở đầu bảng.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadHit {
    Desk(u8),
    /// Ngày giờ: mở / đóng lịch ở cột bên phải.
    Date,
}

impl HeadHit {
    /// Chỗ kế bên trái (`left`) hay bên phải; `None`: hết hàng.
    pub fn next(self, left: bool) -> Option<Self> {
        Some(match (self, left) {
            (HeadHit::Desk(1), true) | (HeadHit::Date, false) => return None,
            (HeadHit::Desk(d), true) => HeadHit::Desk(d - 1),
            (HeadHit::Desk(3), false) => HeadHit::Date,
            (HeadHit::Desk(d), false) => HeadHit::Desk(d + 1),
            (HeadHit::Date, true) => HeadHit::Desk(3),
        })
    }
}

/// Một phần của đầu bảng.
#[derive(Clone, Debug, PartialEq)]
pub enum HeadPart {
    Desk { tab: DeskTab, active: bool },
    Title(u8),
    When(When),
    Line,
}

/// Pin, ngày, giờ ở góc phải (một nút).
#[derive(Clone, Debug, PartialEq)]
pub struct When {
    x: f32,
    w: f32,
    battery: Option<(&'static str, Rgb, String)>,
    date: String,
    clock: String,
    /// Lịch đang mở.
    on: bool,
}

type HeadFrame = Frame<HeadPart, HeadHit>;

const PILL_AT: (f32, f32) = (14.0, (HEAD_H - PILL_TALL) / 2.0);
const TITLE_X: f32 = PILL_AT.0 + PILL_W + 14.0;
const WHEN_PAD: f32 = 10.0;
const WHEN_GAP: f32 = 12.0;

/// Mọi thứ đầu bảng và danh sách app đọc.
pub struct View<'a> {
    pub desk: u8,
    pub clock: &'a str,
    pub today: NaiveDate,
    pub battery: Option<Battery>,
    pub calendar: bool,
    pub head: Pointer<HeadHit>,
    pub apps: &'a [App],
    pub menu: &'a Launcher,
    pub icons: &'a Icons,
    /// Bàn phím đang ở danh sách app.
    pub apps_active: bool,
    /// Khung cửa sổ: danh sách đã lọc, chỗ chọn, biểu tượng theo `app_id`, bàn phím đang ở đó.
    pub windows: &'a [Item],
    pub list: &'a List,
    pub tab_icons: &'a HashMap<String, Option<Icon>>,
    pub windows_active: bool,
}

fn compose_head(fonts: &mut Fonts, v: &View, width: f32, scale: f32) -> Vec<Node<HeadPart>> {
    let mut c = Vec::with_capacity(6);
    let mut put = |x, y, w, h, props| c.push(Node { rect: Rect::new(x, y, w, h), props });
    for tab in desktop_tabs::pill() {
        let (x0, x1) = tab.pill_span(PILL_AT.0);
        put(x0, PILL_AT.1, x1 - x0, PILL_TALL, HeadPart::Desk { tab, active: tab.d == v.desk });
    }
    put(TITLE_X, 0.0, 140.0, HEAD_H, HeadPart::Title(v.desk));
    let battery = v.battery.map(|b| {
        let color = if b.charging {
            accent()
        } else if b.percent <= 15 {
            RED
        } else {
            FG
        };
        (battery_icon(b.percent), color, format!("{}%", b.percent))
    });
    // Như mockup: "Wed 23 Dec".
    let (day, month) = (platform::time::DAYS[v.today.weekday().num_days_from_monday() as usize], platform::time::MONTHS[v.today.month0() as usize]);
    let date = format!("{} {} {}", &day[..3], v.today.day(), &month[..3]);
    let mut w = 2.0 * WHEN_PAD + fonts.width(&date, 14.0, scale) + WHEN_GAP + fonts.width(v.clock, 16.0, scale);
    if let Some((icon, _, text)) = &battery {
        w += fonts.width(icon, 18.0, scale) + 6.0 + fonts.width(text, 14.0, scale) + WHEN_GAP;
    }
    let w = w.ceil();
    let when = When { x: width - 8.0 - w, w, battery, date, clock: v.clock.to_string(), on: v.calendar };
    put(when.x, 10.0, w, HEAD_H - 20.0, HeadPart::When(when));
    put(PILL_AT.0, HEAD_H, width - 2.0 * PILL_AT.0, 1.0, HeadPart::Line);
    c
}

fn draw_head(fonts: &mut Fonts, p: &mut NodePainter<HeadHit>, part: &HeadPart) {
    let r = &mut fonts.regular;
    match part {
        HeadPart::Desk { tab, active } => {
            let hit = HeadHit::Desk(tab.d);
            let hovered = p.hovered(hit);
            tab.draw_pill(p, r, PILL_AT, *active, hovered);
            for (x, y, w, h) in tab.pill_hit_rects(PILL_AT) {
                p.region(x, y, w, h, hit);
            }
            // Khung theo mép chéo của tab.
            let outline = tab.pill_outline(PILL_AT, p.scale);
            p.ring_polygon(hit, outline, if *active { FG } else { accent() });
        }
        HeadPart::Title(desk) => {
            p.text_mid(r, &format!("Desktop {desk}"), 18.0, TITLE_X, HEAD_H / 2.0, FG);
        }
        HeadPart::When(when) => {
            let bg = if when.on { Some(SELECTED) } else { p.hovered(HeadHit::Date).then_some(HOVER) };
            let h = HEAD_H - 20.0;
            if let Some(bg) = bg {
                p.round_rect(when.x, 10.0, when.w, h, 10.0, bg);
            }
            p.button(when.x, 10.0, when.w, h, 10.0, HeadHit::Date);
            let cy = HEAD_H / 2.0;
            let mut x = when.x + WHEN_PAD;
            if let Some((icon, color, text)) = &when.battery {
                x += p.text_mid(r, icon, 18.0, x, cy, *color) + 6.0;
                x += p.text_mid(r, text, 14.0, x, cy, MUTED) + WHEN_GAP;
            }
            x += p.text_mid(r, &when.date, 14.0, x, cy, MUTED) + WHEN_GAP;
            p.text_mid(r, &when.clock, 16.0, x, cy, FG);
        }
        HeadPart::Line => {
            let k = p.scale;
            let (x, y) = ((PILL_AT.0 * k).round() as i32, (HEAD_H * k).round() as i32);
            let w = p.canvas.width.saturating_sub(2 * x as u32);
            p.canvas.fill_rect(x, y, w, k.round().max(1.0) as u32, LINE);
        }
    }
}

/// Vùng của bảng dưới một điểm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Head(Option<HeadHit>),
    Windows(Option<WinHit>),
    /// Danh sách app; toạ độ dọc của menu.
    Apps(f32),
    /// Cột bên phải; toạ độ của trang.
    Column(f32, f32),
}

/// Bảng gộp đã vẽ.
pub struct Hub {
    pub layout: Layout,
    scale: f32,
    canvas: Canvas,
    /// Ảnh BGRA đã bo góc gửi compositor.
    pub argb: Vec<u8>,
    head: Option<HeadFrame>,
    windows: Option<Frame<hub_windows::Part, WinHit>>,
    apps: Option<launcher::Drawn>,
    /// Cột bên phải: trang vẽ trọn chiều cao của nó, cuộn khi dài hơn khung.
    pub column: Option<panel::Frame>,
    /// Chỗ đang cuộn của cột đó (pixel logic), và chỗ đã chép lên ảnh (pixel thật).
    scroll: f32,
    shown_scroll: i32,
    accent: Rgb,
}

impl Hub {
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            scale: 0.0,
            canvas: Canvas::new(1, 1, SURFACE),
            argb: Vec::new(),
            head: None,
            windows: None,
            apps: None,
            column: None,
            scroll: 0.0,
            shown_scroll: 0,
            accent: accent(),
        }
    }

    /// Cỡ ảnh, pixel thật.
    pub fn size(&self) -> (u32, u32) {
        (self.canvas.width, self.canvas.height)
    }

    /// Cuộn được xa nhất (0: trang vừa khung).
    fn max_scroll(&self) -> f32 {
        let page = self.column.as_ref().map_or(0.0, |f| f.canvas.height as f32 / self.scale.max(0.1));
        (page - self.layout.body()).max(0.0)
    }

    /// Cuộn cột bên phải `delta` pixel logic.
    pub fn scroll_by(&mut self, delta: f32) {
        self.scroll = (self.scroll + delta).clamp(0.0, self.max_scroll());
    }

    /// Về đầu trang (vừa sang trang khác).
    pub fn scroll_home(&mut self) {
        self.scroll = 0.0;
    }

    /// Cuộn vừa đủ để thấy trọn `region` của trang (chỗ bàn phím vừa tới).
    pub fn reveal(&mut self, region: &PRegion) {
        const EDGE: f32 = 12.0;
        let view = self.layout.body();
        let low = region.y1 + EDGE - view;
        let high = region.y0 - EDGE;
        self.scroll = self.scroll.max(low).min(high.max(0.0)).clamp(0.0, self.max_scroll());
    }

    /// Chỗ trên trang đang nằm ngang tầm `y` của menu app, để đi ngang sang.
    pub fn column_y(&self, menu_y: f32) -> f32 {
        menu_y + APPS_Y - HEAD_H + self.scroll
    }

    /// Mép trái của cột bên phải (để kéo thanh trượt: chuột ra ngoài cột vẫn tính theo cột).
    pub fn column_x(&self) -> f32 {
        self.layout.column_x()
    }

    pub fn spot(&self, x: f32, y: f32) -> Spot {
        if y < HEAD_H {
            let regions: Vec<Region<HeadHit>> = self.head.as_ref().map(|h| h.regions()).unwrap_or_default();
            Spot::Head(ui_kit::hit_test(&regions, x, y))
        } else if x < self.layout.wins {
            let regions: Vec<Region<WinHit>> = self.windows.as_ref().map(|w| w.regions()).unwrap_or_default();
            Spot::Windows(ui_kit::hit_test(&regions, x, y - HEAD_H - 1.0))
        } else if x < self.layout.column_x() + SEAM {
            Spot::Apps(y - APPS_Y)
        } else {
            Spot::Column(x - self.layout.column_x(), y - HEAD_H + self.scroll)
        }
    }

    /// Đưa ảnh về trạng thái `v` ở tỉ lệ `scale`. Cột bên phải ([`Hub::column`]) đã được nơi gọi vẽ xong,
    /// `column` là phần nó vừa vẽ lại. Trả về phần ảnh chung đã đổi.
    pub fn render(&mut self, fonts: &mut Fonts, v: &View, column: Damage, scale: f32) -> Damage {
        let Layout { width, height, .. } = self.layout;
        let (w, h) = ((width * scale).round() as u32, (height * scale).round() as u32);
        let full = (w, h) != self.size() || scale != self.scale || accent() != self.accent || self.argb.is_empty();
        if full {
            self.canvas = Canvas::new(w, h, SURFACE);
            (self.scale, self.accent, self.head, self.windows, self.apps) = (scale, accent(), None, None, None);
        }
        let px = |v: f32| (v * scale).round() as i32;
        // Đường kẻ dưới đầu bảng thuộc về đầu bảng; các khung dưới bắt đầu ngay sau nó.
        let top = px(HEAD_H) + scale.round().max(1.0) as i32;
        let seam = px(self.layout.column_x()) + px(SEAM);
        let mut out = Vec::new();

        let nodes = compose_head(fonts, v, width, scale);
        let size = (w, top as u32);
        let draw = |p: &mut NodePainter<HeadHit>, part: &HeadPart| draw_head(fonts, p, part);
        let (head, damage) = match self.head.take() {
            Some(mut head) => {
                let damage = head.update(nodes, size, scale, v.head, draw);
                (head, damage)
            }
            None => (HeadFrame::new(nodes, size, scale, SURFACE, v.head, draw), Damage::Full),
        };
        copy(&mut self.canvas, &head.canvas, &damage, (0, 0), PixelRect { x: 0, y: 0, w, h: top as u32 }, &mut out);
        self.head = Some(head);

        let left = px(self.layout.wins);
        if left > 0 {
            let nodes = hub_windows::compose(v.windows, v.list, v.tab_icons, v.windows_active, !v.menu.query.trim().is_empty(), self.layout.wins_h());
            let size = (left as u32, h - top as u32);
            let draw = |p: &mut NodePainter<WinHit>, part: &hub_windows::Part| hub_windows::draw_part(fonts, p, part);
            let (windows, damage) = match self.windows.take() {
                Some(mut windows) => {
                    let damage = windows.update(nodes, size, scale, v.list.hover, draw);
                    (windows, damage)
                }
                None => (Frame::new(nodes, size, scale, SURFACE, v.list.hover, draw), Damage::Full),
            };
            let area = PixelRect { x: 0, y: top, w: size.0, h: size.1 };
            copy(&mut self.canvas, &windows.canvas, &damage, (0, top), area, &mut out);
            self.windows = Some(windows);
        }

        let apps_w = self.layout.apps_w();
        let (apps, damage) = match self.apps.take() {
            Some(mut apps) => {
                let damage = launcher::update(fonts, &mut apps, v.apps, v.menu, v.icons, apps_w, v.apps_active, scale);
                (apps, damage)
            }
            None => (launcher::draw(fonts, v.apps, v.menu, v.icons, apps_w, v.apps_active, scale), Damage::Full),
        };
        let area = PixelRect { x: left, y: top, w: (seam - left) as u32, h: h - top as u32 };
        copy(&mut self.canvas, &apps.canvas, &damage, (left, px(APPS_Y)), area, &mut out);
        self.apps = Some(apps);

        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
        let scroll = px(self.scroll);
        let damage = if full || scroll != self.shown_scroll { Damage::Full } else { column };
        self.shown_scroll = scroll;
        if let Some(column) = &self.column
            && damage != Damage::None
        {
            let origin = (px(self.layout.column_x()), px(HEAD_H) - scroll);
            let area = PixelRect { x: seam, y: top, w: w - seam as u32, h: h - top as u32 };
            copy(&mut self.canvas, &column.canvas, &damage, origin, area, &mut out);
            self.column_scrollbar(origin, area, &mut out);
        }

        let damage = match (full, out.is_empty()) {
            (true, _) => Damage::Full,
            (_, true) => Damage::None,
            _ => Damage::Rects(out),
        };
        crate::ui::refresh_popup_argb(&self.canvas, &damage, scale, RADIUS, &mut self.argb);
        damage
    }

    /// Thanh cuộn mảnh sát mép phải khi trang dài hơn khung, vẽ đè sau mỗi lần chép cột.
    fn column_scrollbar(&mut self, origin: (i32, i32), area: PixelRect, out: &mut Vec<PixelRect>) {
        let max = self.max_scroll();
        let Some(column) = self.column.as_ref().filter(|_| max > 0.0) else { return };
        let scale = self.scale;
        // Lề phải của trang chỉ có nền: xoá vạch cũ bằng cách chép lại dải đó.
        let strip = PixelRect::cover(Rect::new(self.layout.width - 6.0, area.y as f32 / scale, 4.0, area.h as f32 / scale), scale, self.canvas.width, self.canvas.height);
        copy_strip(&mut self.canvas, &column.canvas, strip, origin);
        let view = self.layout.body();
        let (y0, room) = (HEAD_H + 8.0, view - 8.0 - RADIUS);
        let h = (room * view / (view + max)).max(24.0);
        let y = y0 + (room - h) * self.scroll / max;
        let mut p = ui_kit::Painter::new(&mut self.canvas, scale);
        p.round_rect(self.layout.width - 5.5, y, 3.0, h, 1.5, LINE);
        if !out.contains(&strip) {
            out.push(strip);
        }
    }
}

/// Phần chung của hai hình chữ nhật.
fn clip(a: PixelRect, b: PixelRect) -> PixelRect {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w as i32).min(b.x + b.w as i32), (a.y + a.h as i32).min(b.y + b.h as i32));
    PixelRect { x: x0, y: y0, w: (x1 - x0).max(0) as u32, h: (y1 - y0).max(0) as u32 }
}

/// Chép phần `damage` của ảnh một khung vào ảnh chung: góc của khung đặt ở `origin`, chỉ trong `area` (cả
/// khung thì phần `area` khung không phủ tới tô nền). Ghi các vùng đã đổi vào `out`.
fn copy(canvas: &mut Canvas, src: &Canvas, damage: &Damage, origin: (i32, i32), area: PixelRect, out: &mut Vec<PixelRect>) {
    let whole = [PixelRect { x: 0, y: 0, w: src.width, h: src.height }];
    let rects: &[PixelRect] = match damage {
        Damage::None => return,
        Damage::Full => {
            canvas.fill_rect(area.x, area.y, area.w, area.h, SURFACE);
            out.push(area);
            &whole
        }
        Damage::Rects(rects) => rects,
    };
    for r in rects {
        let to = clip(PixelRect { x: r.x + origin.0, y: r.y + origin.1, ..*r }, area);
        if to.is_empty() {
            continue;
        }
        canvas.blit_rect(src, ((to.x - origin.0) as u32, (to.y - origin.1) as u32), (to.x as u32, to.y as u32), (to.w, to.h));
        if *damage != Damage::Full {
            out.push(to);
        }
    }
}

/// Chép lại dải `strip` (toạ độ ảnh chung) từ ảnh `src` có góc ở `origin`.
fn copy_strip(canvas: &mut Canvas, src: &Canvas, strip: PixelRect, origin: (i32, i32)) {
    canvas.fill_rect(strip.x, strip.y, strip.w, strip.h, SURFACE);
    copy(canvas, src, &Damage::Rects(vec![PixelRect { x: strip.x - origin.0, y: strip.y - origin.1, ..strip }]), origin, clip(strip, PixelRect { x: origin.0, y: origin.1, w: src.width, h: src.height }), &mut Vec::new());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::panel::sample::Sample;
    use crate::ui::panel::{Page, PanelHit};
    use std::collections::HashMap;

    /// State của cả bảng cho test và ảnh xem trước.
    #[derive(Clone)]
    struct State {
        sample: Sample,
        desk: u8,
        clock: &'static str,
        head: Pointer<HeadHit>,
        apps_active: bool,
        moves: i32,
        scroll: f32,
        /// Khung cửa sổ: state từ compositor, chỗ chọn, chữ tìm, bàn phím đang ở đó.
        wins: ipc::State,
        list: List,
        query: &'static str,
        wins_active: bool,
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 23).unwrap()
    }

    fn state(page: &str) -> State {
        let wins = crate::ui::bar::sample_state();
        State { sample: Sample::new(page), desk: 2, clock: "21:36", head: None.into(), apps_active: true, moves: 0, scroll: 0.0, wins, list: List::default(), query: "", wins_active: false }
    }

    /// Đưa `hub` về state `s`, như `app::hub` làm sau mỗi loạt sự kiện.
    fn show(fonts: &mut Fonts, hub: &mut Hub, s: &State, scale: f32) -> Damage {
        let mut sample = s.sample.clone();
        sample.body = Some(hub.layout.body());
        let composed = sample.compose(fonts, today(), scale);
        let column = match hub.column.as_mut() {
            Some(frame) => panel::update_frame(fonts, frame, composed, scale, sample.ui.pointer()),
            None => {
                hub.column = Some(panel::draw_frame(fonts, composed, scale, sample.ui.pointer()));
                Damage::Full
            }
        };
        let apps: Vec<App> = (0..2).flat_map(|_| crate::model::apps::sample_apps()).collect();
        let mut menu = Launcher { rows: hub.layout.rows, windows: hub.layout.wins > 0.0, query: s.query.into(), ..Default::default() };
        menu.refresh(&apps, &HashMap::new());
        menu.move_by(s.moves);
        let windows = if hub.layout.wins > 0.0 { hub_windows::items(&s.wins, &HashMap::new(), s.query) } else { Vec::new() };
        let mut list = s.list.clone();
        list.sync(&windows, hub.layout.wins_h(), s.wins_active);
        hub.scale = scale;
        hub.scroll = 0.0;
        hub.scroll_by(s.scroll);
        let view = View {
            desk: s.desk,
            clock: s.clock,
            today: today(),
            battery: sample.sys.battery,
            calendar: sample.ui.page == Page::Calendar,
            head: s.head,
            apps: &apps,
            menu: &menu,
            icons: &HashMap::new(),
            apps_active: s.apps_active,
            windows: &windows,
            list: &list,
            tab_icons: &HashMap::new(),
            windows_active: s.wins_active,
        };
        hub.render(fonts, &view, column, scale)
    }

    /// Đi qua các state thường gặp: ảnh, ảnh BGRA vẽ lại từng phần phải đúng như vẽ cả; mở lại sau khi
    /// đóng không có gì đổi thì không vẽ gì; việc nhỏ chỉ đụng tới phần nhỏ.
    #[test]
    fn update_matches_full_draw() {
        let Some(mut fonts) = Fonts::load() else { return };
        type Edit = fn(&mut State);
        // (việc, sửa state, phần ảnh vẽ lại nhiều nhất).
        let steps: [(&str, Edit, f32); 26] = [
            ("không đổi gì", |_| {}, 0.0),
            ("xuống một dòng", |s| s.moves = 1, 0.16),
            ("bàn phím sang cột phải", |s| (s.apps_active, s.sample.ui.focus) = (false, Some(PanelHit::WifiOpen)), 0.2),
            ("đi giữa hai ô", |s| s.sample.ui.focus = Some(PanelHit::BtOpen), 0.05),
            ("kéo âm lượng", |s| s.sample.sys.audio.as_mut().unwrap().volume = 0.2, 0.03),
            ("lên đầu bảng", |s| (s.sample.ui.focus, s.head.focus) = (None, Some(HeadHit::Desk(3))), 0.06),
            ("sang tab đang chọn", |s| s.head.focus = Some(HeadHit::Desk(2)), 0.03),
            ("sang tab đầu", |s| s.head.focus = Some(HeadHit::Desk(1)), 0.03),
            ("sang desktop khác", |s| s.desk = 3, 0.03),
            ("rê ngày giờ", |s| s.head = Some(HeadHit::Date).into(), 0.03),
            ("phút sau", |s| s.clock = "21:37", 0.03),
            ("mở lịch", |s| s.sample = Sample::new("hub-calendar"), 0.45),
            ("trang dài hơn khung", |s| s.sample = Sample::new("display-keep"), 0.45),
            ("cuộn", |s| s.scroll = 90.0, 0.45),
            ("rê chuột khi đang cuộn", |s| s.sample.ui.hover = Some(PanelHit::DisplayRevert), 0.1),
            ("trang ngắn", |s| s.sample = Sample::new("night"), 0.45),
            ("về trang chính", |s| s.sample = Sample::new("hub"), 0.45),
            // Khung cửa sổ: một dòng ~2% bảng, cả khung ~23%.
            ("bàn phím sang khung cửa sổ", |s| (s.apps_active, s.wins_active) = (false, true), 0.08),
            ("xuống một cửa sổ", |s| s.list.selected = Some((4, 1)), 0.045),
            ("rê một cửa sổ", |s| s.list.hover = Some(WinHit::Row(1)), 0.025),
            ("rê nút ×", |s| s.list.hover = Some(WinHit::Close(1)), 0.025),
            ("rê nút chuyển desktop", |s| s.list.hover = Some(WinHit::Move(1, 3)), 0.025),
            ("đổi cửa sổ đang chọn", |s| s.wins.focused = Some(3), 0.045),
            ("đóng một cửa sổ", |s| s.wins.windows.retain(|w| w.id != 4), 0.45),
            ("tìm", |s| s.query = "fire", 0.8),
            ("không cửa sổ nào khớp", |s| s.query = "zzzz", 0.8),
        ];
        for screen in [Some((1920.0, 1080.0)), Some((1093.0, 614.0)), Some((800.0, 480.0))] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let mut s = state("hub");
                let mut hub = Hub::new(Layout::fit(screen));
                assert_eq!(show(&mut fonts, &mut hub, &s, scale), Damage::Full);
                for (what, edit, most) in steps {
                    edit(&mut s);
                    let damage = show(&mut fonts, &mut hub, &s, scale);
                    let mut fresh = Hub::new(hub.layout);
                    show(&mut fonts, &mut fresh, &s, scale);
                    let what = format!("{what}, màn {screen:?}, tỉ lệ {scale}");
                    assert!(hub.canvas.pixels == fresh.canvas.pixels, "{what}: ảnh khác vẽ cả");
                    assert!(hub.argb == fresh.argb, "{what}: BGRA khác");
                    let area = match &damage {
                        Damage::None => 0,
                        Damage::Full => panic!("{what}: vẽ lại cả bảng"),
                        Damage::Rects(r) => r.iter().map(|r| r.w * r.h).sum::<u32>(),
                    } as f32
                        / (hub.canvas.width * hub.canvas.height) as f32;
                    // Màn nhỏ thì cùng một ô chiếm phần lớn hơn.
                    let most = if screen == Some((1920.0, 1080.0)) { most } else { most * 2.2 };
                    assert!(area <= most, "{what}: vẽ lại {:.0}% bảng", area * 100.0);
                }
            }
        }
    }

    /// Khung bàn phím của ba tab desktop chỉ đổi điểm ảnh trong hình chéo của tab.
    #[test]
    fn desk_focus_ring_follows_the_slant() {
        let Some(mut fonts) = Fonts::load() else { return };
        for scale in [1.0, 1.5] {
            let mut s = state("hub");
            let mut hub = Hub::new(Layout::fit(None));
            show(&mut fonts, &mut hub, &s, scale);
            let plain = hub.canvas.pixels.clone();
            for tab in desktop_tabs::pill() {
                s.head.focus = Some(HeadHit::Desk(tab.d));
                show(&mut fonts, &mut hub, &s, scale);
                let mut shape = Canvas::new(hub.canvas.width, hub.canvas.height, [0, 0, 0]);
                ui_kit::Painter::new(&mut shape, scale).polygon(&tab.pill_outline(PILL_AT, scale), [255, 255, 255]);
                let changed: Vec<bool> = plain.chunks(3).zip(hub.canvas.pixels.chunks(3)).map(|(a, b)| a != b).collect();
                assert!(changed.contains(&true), "tab {}: không có khung", tab.d);
                let outside = changed.iter().zip(shape.pixels.chunks(3)).filter(|(c, p)| **c && p[0] == 0).count();
                assert_eq!(outside, 0, "tab {} ở tỉ lệ {scale}: khung chờm ra ngoài hình tab", tab.d);
            }
        }
    }

    #[test]
    fn layout_fits_the_screen() {
        let full = Layout::fit(Some((1920.0, 1080.0)));
        assert_eq!(full, Layout { width: 1190.0, height: 606.0, rows: 9, wins: WINS_W }, "ba cột đầy đủ");
        assert_eq!(Layout::fit(None), full);
        assert_eq!(Layout::fit(Some((1366.0, 768.0))), full, "lapHP");
        // Đủ chỗ cho danh sách app rộng 340 thì có khung cửa sổ.
        for (w, h, width, wins) in [
            (1707.0, 1067.0, 1190.0, WINS_W),
            (1280.0, 800.0, 1190.0, WINS_W),
            (1024.0, 600.0, 1008.0, WINS_W),
            (978.0, 600.0, 962.0, WINS_W),
            (977.0, 600.0, 914.0, 0.0),
            (900.0, 520.0, 884.0, 0.0),
        ] {
            let l = Layout::fit(Some((w, h)));
            let width = f32::min(width, w - 2.0 * MARGIN);
            assert_eq!((l.width, l.wins), (width, wins), "{w}×{h}");
            assert!(l.height <= h - 2.0 * MARGIN, "{w}×{h}: {l:?}");
            assert!(l.wins == 0.0 || l.apps_w() >= APPS_MIN, "{w}×{h}: {l:?}");
        }
        for (w, h) in [(1093.0, 614.0), (1024.0, 600.0), (853.0, 480.0), (960.0, 540.0)] {
            let l = Layout::fit(Some((w, h)));
            assert!(l.width <= w - 2.0 * MARGIN && l.height <= h - 2.0 * MARGIN && l.rows >= 5, "{w}×{h}: {l:?}");
        }
    }

    #[test]
    fn spots_map_to_the_panes() {
        let Some(mut fonts) = Fonts::load() else { return };
        let mut hub = Hub::new(Layout::fit(None));
        show(&mut fonts, &mut hub, &state("hub"), 1.0);
        // Ảnh danh sách app nằm ngay bên phải khung cửa sổ.
        let apps = &hub.apps.as_ref().unwrap().canvas;
        let (left, top, w) = (WINS_W as usize, APPS_Y as usize, apps.width as usize * 3);
        for y in 0..(apps.height as usize).min(hub.canvas.height as usize - top) {
            let at = ((y + top) * hub.canvas.width as usize + left) * 3;
            // Bỏ phần lề phải bị cột bên phải đè.
            let shared = w - (OVERLAP - SEAM) as usize * 3;
            assert_eq!(hub.canvas.pixels[at..at + shared], apps.pixels[y * w..y * w + shared], "dòng {y}");
        }
        assert_eq!(hub.spot(20.0, 20.0), Spot::Head(Some(HeadHit::Desk(1))));
        assert_eq!(hub.spot(150.0, 29.0), Spot::Head(Some(HeadHit::Desk(3))));
        assert_eq!(hub.spot(1166.0, 29.0), Spot::Head(Some(HeadHit::Date)));
        assert_eq!(hub.spot(400.0, 29.0), Spot::Head(None));
        let menu = Launcher { results: vec![0; 20], rows: 9, ..Default::default() };
        // Dòng app đầu tiên ở y = 124…176 của mockup.
        assert_eq!(hub.spot(376.0, 150.0), Spot::Apps(90.0));
        assert_eq!(hub.spot(277.0, 150.0), Spot::Apps(90.0), "ngay bên phải khung cửa sổ");
        assert_eq!(menu.row_at(90.0), Some(0));
        // Khung cửa sổ: đầu nhóm ở y = 72…100, dòng đầu (cửa sổ 3) ở 100…138.
        assert_eq!(hub.spot(100.0, 85.0), Spot::Windows(None), "đầu nhóm không bấm được");
        assert_eq!(hub.spot(100.0, 119.0), Spot::Windows(Some(WinHit::Row(3))));
        assert_eq!(hub.spot(245.0, 119.0), Spot::Windows(Some(WinHit::Row(3))), "chưa rê tới thì chưa có nút ×");
        let mut s = state("hub");
        s.list.hover = Some(WinHit::Row(3));
        show(&mut fonts, &mut hub, &s, 1.0);
        assert_eq!(hub.spot(245.0, 119.0), Spot::Windows(Some(WinHit::Close(3))));
        let moves = [197.0, 222.0].map(|x| hub.spot(x, 119.0));
        assert!(matches!(moves, [Spot::Windows(Some(WinHit::Move(3, a))), Spot::Windows(Some(WinHit::Move(3, b)))] if a < b), "{moves:?}");
        assert_eq!(hub.spot(100.0, 119.0), Spot::Windows(Some(WinHit::Row(3))));
        let Spot::Column(x, y) = hub.spot(856.0, 90.0) else { panic!("cột phải") };
        assert_eq!(ui_kit::hit_test(&hub.column.as_ref().unwrap().regions(), x, y), Some(PanelHit::WifiToggle));
    }

    /// Bàn phím đi tới đâu thì chỗ đó phải thấy trọn, ở cả hai đầu trang.
    #[test]
    fn reveal_keeps_the_focus_in_view() {
        let Some(mut fonts) = Fonts::load() else { return };
        let mut hub = Hub::new(Layout::fit(Some((1024.0, 600.0))));
        show(&mut fonts, &mut hub, &state("display-keep"), 1.0);
        let regions = hub.column.as_ref().unwrap().regions();
        for r in regions.iter().chain(regions.iter().rev()) {
            hub.reveal(r);
            assert!(r.y0 >= hub.scroll && r.y1 <= hub.scroll + hub.layout.body(), "{r:?} ở {}", hub.scroll);
        }
        hub.scroll_by(1e6);
        assert_eq!(hub.scroll, hub.max_scroll());
        hub.scroll_by(-1e6);
        assert_eq!(hub.scroll, 0.0);
    }

    #[test]
    fn head_goes_left_and_right() {
        let mut at = Some(HeadHit::Desk(1));
        let mut path = Vec::new();
        while let Some(hit) = at {
            path.push(hit);
            at = hit.next(false);
        }
        assert_eq!(path, [HeadHit::Desk(1), HeadHit::Desk(2), HeadHit::Desk(3), HeadHit::Date]);
        assert!(path.iter().skip(1).zip(&path).all(|(b, a)| b.next(true) == Some(*a)));
        assert_eq!(HeadHit::Desk(1).next(true), None);
    }
}
