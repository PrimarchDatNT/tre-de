//! Trang chính của trung tâm điều khiển: ô Wi-Fi / Bluetooth / Night Light / Clipboard / Display, nút Accent, thanh trượt
//! âm lượng / độ sáng, pin, ô "đang phát", app chạy nền, lịch tháng, nút nguồn.
//!
//! Trong bảng gộp (`Extra::body`, xem `hub`) trang này cao cố định: không có pin (nằm ở đầu bảng) và lịch
//! (trang riêng, bấm ngày giờ), nút nguồn ghim ở đáy, app chạy nền tự xếp dày hơn cho vừa chỗ còn lại.


use chrono::{Datelike, NaiveDate};
use textrender::{Renderer, Rgb};
use ui_kit::palette::{accent, CONTROL, DIM, FG, HOVER, MUTED, on_accent, RED, TILE, TRACK};

use crate::model::player::{Playback, Player};
use crate::model::system::{Battery, System};
use crate::model::tray::{Status, TrayItem};
use crate::ui::glyphs::{
    I_BT, I_CLIP, I_MUSIC, I_NEXT, I_NIGHT, I_PAUSE, I_PLAY, I_PREV, I_SUN, I_WIFI, battery_icon, volume_icon,
};


use super::*;
use crate::model::calendar::{month_grid as days_of, shifted_month};

/// Chiều cao ô "đang phát".
const MEDIA_H: f32 = 64.0;
/// Chiều cao một ô (Wi-Fi, Display…).
const TILE_H: f32 = 58.0;

#[allow(clippy::too_many_arguments)]
pub(super) fn main_page(
    c: &mut Nodes,
    sys: &System,
    tray: &[TrayItem],
    player: Option<&Player>,
    extra: &Extra,
    ui: &Ui,
    today: NaiveDate,
) -> f32 {
    let y = tiles(c, sys, extra, PAD);
    let mut y = sliders(c, sys, y);
    if let Some(body) = extra.body {
        let power_y = body - PAD - POWER_D;
        y = media(c, player, y);
        if !tray.is_empty() {
            line(c, y + 4.0);
            y = tray_section(c, y + 14.0, tray, Some(power_y - 14.0));
        }
        return pinned_power(c, sys, ui, y, body);
    }
    if let Some(bat) = sys.battery {
        // Biểu tượng 14 px, chữ 12 px giữa `y + 11`.
        put(c, 0.0, y - 3.0, FULL, 28.0, Part::Battery { y, bat });
        y += 26.0;
    }
    y = media(c, player, y);
    if !tray.is_empty() {
        line(c, y + 4.0);
        y = tray_section(c, y + 14.0, tray, None);
    }

    line(c, y + 4.0);
    y += 16.0;
    y = calendar(c, y, ui, today);
    line(c, y + 4.0);
    y += 18.0;

    power_row(c, ui, y);
    y += POWER_D;
    put_power_note(c, sys, ui, y + 14.0);
    y + 28.0
}

/// Phần dòng chữ của hàng nút nguồn, giữa ở `y`.
fn put_power_note(c: &mut Nodes, sys: &System, ui: &Ui, y: f32) {
    let focus = match ui.focus {
        Some(PanelHit::Power(pw)) => Some(pw),
        _ => None,
    };
    put(c, 0.0, y - 7.0, FULL, 14.0, Part::PowerNote { y, confirm: ui.confirm, focus, status: status_text(sys) });
}

/// Trang lịch của bảng gộp (bấm ngày giờ ở đầu bảng), nút nguồn vẫn ở đáy.
pub(super) fn calendar_page(c: &mut Nodes, sys: &System, extra: &Extra, ui: &Ui, today: NaiveDate) -> f32 {
    let y = calendar(c, PAD, ui, today);
    match extra.body {
        Some(body) => pinned_power(c, sys, ui, y, body),
        None => y + PAD,
    }
}

/// Hàng nút nguồn ở đáy phần thân cao `body` (nội dung hết ở `y`; dài quá thì hàng nút lùi xuống theo),
/// lời báo nằm ngay trên nó. Trả về chiều cao trang.
fn pinned_power(c: &mut Nodes, sys: &System, ui: &Ui, y: f32, body: f32) -> f32 {
    // Phần ở trên đã chừa 6 px dưới nó; 14 px là vừa một dòng chữ.
    let y = (body - PAD - POWER_D).max(y + 8.0);
    put_power_note(c, sys, ui, y - 7.0);
    power_row(c, ui, y);
    y + POWER_D + PAD
}

/// Cỡ nút nguồn.
const POWER_D: f32 = 40.0;

/// Hàng nút nguồn.
fn power_row(c: &mut Nodes, ui: &Ui, y: f32) {
    let (n, d) = (Power::ALL.len() as f32, POWER_D);
    let gap = (WIDTH - 2.0 * PAD - n * d) / (n - 1.0);
    for (i, pw) in Power::ALL.iter().enumerate() {
        let x = PAD + i as f32 * (d + gap);
        put(c, x, y, d, d, Part::Power { x, y, power: *pw, confirm: ui.confirm == Some(*pw) });
    }
}

/// Ô "đang phát" (khi có trình phát nhạc); trả về chỗ bắt đầu phần sau.
fn media(c: &mut Nodes, player: Option<&Player>, y: f32) -> f32 {
    let Some(pl) = player else { return y };
    put(c, PAD, y + 6.0, WIDTH - 2.0 * PAD, MEDIA_H, Part::Media { y: y + 6.0, player: pl.clone() });
    y + 6.0 + MEDIA_H + 6.0
}

/// Các ô từ `y`; trả về chỗ bắt đầu phần sau.
fn tiles(c: &mut Nodes, sys: &System, extra: &Extra, mut y: f32) -> f32 {
    // Hai ô Wi-Fi và Bluetooth.
    let tw = (WIDTH - 2.0 * PAD - 10.0) / 2.0;
    let wifi_sub = match &sys.wifi {
        None => "Unavailable".to_string(),
        Some(w) if !w.enabled => "Off".into(),
        Some(w) => w.active().map_or("Not connected".into(), |n| n.ssid.clone()),
    };
    // Ô Wi-Fi luôn hiện đủ vạch sóng: cường độ sóng đã có trên thanh bar và trong danh sách mạng.
    let wifi_on = sys.wifi.as_ref().is_some_and(|w| w.enabled);
    Tile::put(c, PAD, y, tw, I_WIFI, "Wi-Fi", wifi_sub, wifi_on, sys.wifi.is_some(), PanelHit::WifiToggle, PanelHit::WifiOpen);
    let bt_sub = match &sys.bluetooth {
        None => "Unavailable".to_string(),
        Some(bt) if !bt.powered => "Off".into(),
        Some(bt) => {
            let names: Vec<&str> = bt.connected().map(|d| d.name.as_str()).collect();
            if names.is_empty() { "On".into() } else { names.join(", ") }
        }
    };
    let bt_on = sys.bluetooth.as_ref().is_some_and(|b| b.powered);
    Tile::put(c, PAD + tw + 10.0, y, tw, I_BT, "Bluetooth", bt_sub, bt_on, sys.bluetooth.is_some(), PanelHit::BtToggle, PanelHit::BtOpen);
    y += 58.0 + 10.0;
    // Night Light và Clipboard.
    let night = extra.night;
    let night_sub = super::pages::night_status(night);
    Tile::put(c, PAD, y, tw, I_NIGHT, "Night Light", night_sub, night.enabled && night.available, night.available, PanelHit::NightToggle, PanelHit::NightOpen);
    let clip_sub = if !extra.clip_available {
        "Unavailable".to_string()
    } else {
        extra.clip.items.first().map_or("Empty".to_string(), |e| e.lines().0)
    };
    Tile::put(c, PAD + tw + 10.0, y, tw, I_CLIP, "Clipboard", clip_sub, false, extra.clip_available, PanelHit::ClipOpen, PanelHit::ClipOpen);
    y += 58.0 + 10.0;
    // Display (chế độ, tỉ lệ của màn hình; chữ dài nên gần hết bề rộng) và nút vuông Accent color
    // (vòng tròn tô màu nhấn đang dùng).
    let display_sub = crate::model::display::summary(extra.outputs);
    let dw = WIDTH - 2.0 * PAD - 10.0 - TILE_H;
    Tile::put(c, PAD, y, dw, lucide::MONITOR, "Display", display_sub, false, true, PanelHit::DisplayOpen, PanelHit::DisplayOpen);
    let ax = WIDTH - PAD - TILE_H;
    put(c, ax, y, TILE_H, TILE_H, Part::AccentButton { x: ax, y });
    y + TILE_H + 12.0
}

/// Hai thanh trượt từ `y`; trả về chỗ bắt đầu phần sau.
fn sliders(c: &mut Nodes, sys: &System, mut y: f32) -> f32 {
    if let Some(a) = sys.audio {
        let v = a.volume.min(1.0);
        Slider::put(c, y, volume_icon(a.volume, a.muted), v, a.muted, Some(PanelHit::Mute), PanelHit::Volume, percent(v));
        y += 34.0;
    }
    if let Some(level) = sys.brightness {
        Slider::put(c, y, I_SUN, level, false, None, PanelHit::Brightness, percent(level));
        y += 34.0;
    }
    y
}

fn percent(value: f32) -> String {
    format!("{}%", (value * 100.0).round() as i32)
}

/// Một ô: vòng tròn bật/tắt (`toggle`) có biểu tượng, tên, chữ nhỏ; bấm phần còn lại để mở (`open`).
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    x: f32,
    y: f32,
    w: f32,
    icon: &'static str,
    title: &'static str,
    sub: String,
    on: bool,
    available: bool,
    toggle: PanelHit,
    open: PanelHit,
}

impl Tile {
    #[allow(clippy::too_many_arguments)]
    fn put(c: &mut Nodes, x: f32, y: f32, w: f32, icon: &'static str, title: &'static str, sub: String, on: bool, available: bool, toggle: PanelHit, open: PanelHit) {
        put(c, x, y, w, TILE_H, Part::Tile(Tile { x, y, w, icon, title, sub, on, available, toggle, open }));
    }
}

pub(super) fn tile(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, t: &Tile) {
    let Tile { x, y, w, icon, title, ref sub, on, available, toggle, open } = *t;
    let h = TILE_H;
    let bg = if available && (p.hovered(open) || p.hovered(toggle)) { HOVER } else { TILE };
    p.round_rect(x, y, w, h, 12.0, bg);
    let d = 34.0;
    let (cx, cy) = (x + 12.0 + d / 2.0, y + h / 2.0);
    let circle = if on { accent() } else if p.hovered(toggle) { CONTROL } else { TRACK };
    p.round_rect(cx - d / 2.0, cy - d / 2.0, d, d, d / 2.0, circle);
    let icon_color = match (on, available) {
        (true, _) => on_accent(),
        (false, true) => FG,
        (false, false) => DIM,
    };
    p.centered(r, icon, 16.0, cx, cy, icon_color);
    let tx = x + 12.0 + d + 10.0;
    let max = w - (tx - x) - 20.0;
    let base = p.mid(b, 13.0, y + 22.0);
    let t = p.fit(b, title, 13.0, max);
    p.text(b, &t, 13.0, tx, base, if available { FG } else { DIM });
    let base = p.mid(r, 11.0, y + 39.0);
    let s = p.fit(r, sub, 11.0, max);
    p.text(r, &s, 11.0, tx, base, MUTED);
    if available {
        p.centered(r, I_RIGHT, 12.0, x + w - 14.0, cy, DIM);
        p.region(x + 6.0, y + 6.0, d + 12.0, h - 12.0, toggle);
        p.button(x, y, w, h, 12.0, open);
    }
}

/// Nút vuông mở trang Accent color: vòng tròn tô màu nhấn đang dùng, biểu tượng bảng màu.
pub(super) fn accent_button(p: &mut PanelPainter, r: &mut Renderer, x: f32, y: f32) {
    let hit = PanelHit::AccentOpen;
    let bg = if p.hovered(hit) { HOVER } else { TILE };
    p.round_rect(x, y, TILE_H, TILE_H, 12.0, bg);
    let d = 34.0;
    let c = x + TILE_H / 2.0;
    p.round_rect(c - d / 2.0, y + (TILE_H - d) / 2.0, d, d, d / 2.0, accent());
    p.centered(r, lucide::PALETTE, 16.0, c, y + TILE_H / 2.0, on_accent());
    p.button(x, y, TILE_H, TILE_H, 12.0, hit);
}

/// Hàng pin: biểu tượng, đang sạc, phần trăm.
pub(super) fn battery(p: &mut PanelPainter, r: &mut Renderer, y: f32, bat: &Battery) {
    let cy = y + 11.0;
    let icon_w = p.measure(r, battery_icon(bat.percent), 14.0);
    let base = p.mid(r, 14.0, cy);
    let color = if bat.percent <= 15 && !bat.charging { RED } else { MUTED };
    p.text(r, battery_icon(bat.percent), 14.0, PAD + 2.0, base, color);
    let mut x = PAD + 2.0 + icon_w + 10.0;
    if bat.charging {
        let base = p.mid(r, 12.0, cy);
        x += p.text(r, I_BOLT, 13.0, x, base, accent()) + 6.0;
    }
    let text = if bat.full {
        "Fully charged".to_string()
    } else if bat.charging {
        format!("{}% · Charging", bat.percent)
    } else {
        format!("{}% remaining", bat.percent)
    };
    let base = p.mid(r, 12.0, cy);
    p.text(r, &text, 12.0, x, base, MUTED);
}

/// Ô "đang phát": ảnh bìa, tên bài, "ca sĩ · app", nút bài trước / phát-dừng / bài sau.
pub(super) fn media_card(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, y: f32, pl: &Player) {
    let (x, w) = (PAD, WIDTH - 2.0 * PAD);
    p.round_rect(x, y, w, MEDIA_H, 12.0, TILE);
    let art = 44.0;
    let (ax, ay) = (x + 10.0, y + (MEDIA_H - art) / 2.0);
    match &pl.art {
        Some(icon) => p.image(icon, ax, ay, art, 8.0, TILE),
        None => {
            p.round_rect(ax, ay, art, art, 8.0, TRACK);
            p.centered(r, I_MUSIC, 18.0, ax + art / 2.0, ay + art / 2.0, MUTED);
        }
    }
    // Nút, từ phải sang trái.
    let d = 30.0;
    let cy = y + MEDIA_H / 2.0;
    let next_x = x + w - 10.0 - d;
    let play_x = next_x - d - 4.0;
    let prev_x = play_x - d - 4.0;
    let playing = pl.status == Playback::Playing;
    let can_toggle = if playing { pl.can_pause } else { pl.can_play };
    let button = |p: &mut PanelPainter, r: &mut Renderer, bx: f32, icon: &str, enabled: bool, main: bool, hit: PanelHit| {
        let hover = enabled && p.hovered(hit);
        let (bg, fg) = match (main, enabled) {
            (true, true) => (Some(accent()), on_accent()),
            (true, false) => (Some(TRACK), DIM),
            (false, true) => (hover.then_some(HOVER), FG),
            (false, false) => (None, DIM),
        };
        if let Some(bg) = bg {
            p.round_rect(bx, cy - d / 2.0, d, d, d / 2.0, bg);
        }
        p.centered(r, icon, if main { 15.0 } else { 16.0 }, bx + d / 2.0, cy, fg);
        if enabled {
            p.button_on(main, bx, cy - d / 2.0, d, d, d / 2.0, hit);
        }
    };
    button(p, r, prev_x, I_PREV, pl.can_prev, false, PanelHit::MediaPrev);
    button(p, r, play_x, if playing { I_PAUSE } else { I_PLAY }, can_toggle, true, PanelHit::MediaPlayPause);
    button(p, r, next_x, I_NEXT, pl.can_next, false, PanelHit::MediaNext);
    // Tên bài và "ca sĩ · app".
    let tx = ax + art + 12.0;
    let max = prev_x - 8.0 - tx;
    let name = pl.display_name();
    let (title, sub) = if pl.title.is_empty() {
        (name, pl.artist.clone())
    } else {
        let sub = [pl.artist.as_str(), name.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        (pl.title.clone(), sub)
    };
    let title = p.fit(b, &title, 13.0, max);
    let base = p.mid(b, 13.0, if sub.is_empty() { cy } else { cy - 9.0 });
    p.text(b, &title, 13.0, tx, base, FG);
    if !sub.is_empty() {
        let sub = p.fit(r, &sub, 12.0, max);
        let base = p.mid(r, 12.0, cy + 10.0);
        p.text(r, &sub, 12.0, tx, base, MUTED);
    }
}

/// Thanh trượt ở hàng `y` kèm chữ `label` bên phải (giá trị đang chọn); bấm biểu tượng (`icon_hit`)
/// để tắt tiếng.
#[derive(Clone, Debug, PartialEq)]
pub struct Slider {
    y: f32,
    icon: &'static str,
    value: f32,
    muted: bool,
    icon_hit: Option<PanelHit>,
    hit: PanelHit,
    label: String,
}

impl Slider {
    /// Vùng vẽ: biểu tượng, rãnh, núm (to nhất 18 px khi rê, tâm ở `y + 16`) và chữ giá trị, trong
    /// `y + 4 .. y + 28` (chữ Warm / Cool của trang Night Light nằm ngay dưới).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn put(c: &mut Nodes, y: f32, icon: &'static str, value: f32, muted: bool, icon_hit: Option<PanelHit>, hit: PanelHit, label: String) {
        let slider = Slider { y, icon, value, muted, icon_hit, hit, label };
        put(c, PAD - 6.0, y + 4.0, WIDTH - 2.0 * PAD + 12.0, 24.0, Part::Slider(slider));
    }
}

pub(super) fn slider(p: &mut PanelPainter, r: &mut Renderer, s: &Slider) {
    let Slider { y, icon, value, muted, icon_hit, hit, ref label } = *s;
    let cy = y + 16.0;
    let icon_color = if icon_hit.is_some_and(|h| p.hovered(h)) { FG } else { MUTED };
    p.centered(r, icon, 16.0, PAD + 10.0, cy, icon_color);
    if let Some(h) = icon_hit {
        p.region(PAD - 4.0, y, 30.0, 32.0, h);
    }
    let (x0, x1) = (PAD + 34.0, WIDTH - PAD - 46.0);
    let len = x1 - x0;
    p.round_rect(x0, cy - 3.0, len, 6.0, 3.0, TRACK);
    let fill = if muted { DIM } else { accent() };
    let v = value.clamp(0.0, 1.0);
    if v > 0.0 {
        p.round_rect(x0, cy - 3.0, (len * v).max(6.0), 6.0, 3.0, fill);
    }
    let knob = if p.hovered(hit) { 18.0 } else { 16.0 };
    p.round_rect(x0 + len * v - knob / 2.0, cy - knob / 2.0, knob, knob, knob / 2.0, FG);
    p.right(r, label, 12.0, WIDTH - PAD, cy, MUTED);
    p.region(x0 - SLIDER_INSET, y, len + 2.0 * SLIDER_INSET, 32.0, hit);
    p.ring(hit, PAD - 4.0, y + 4.0, WIDTH - 2.0 * PAD + 8.0, 24.0, 8.0, accent());
}

fn calendar(c: &mut Nodes, y: f32, ui: &Ui, today: NaiveDate) -> f32 {
    let (year, month) = shifted_month(today, ui.month);
    let title = format!("{} {year}", platform::time::MONTHS[month as usize - 1]);
    put(c, 0.0, y, FULL, 28.0, Part::MonthHead { y, title, today_button: ui.month != 0 });
    let y = y + 34.0;
    // Tên ngày (chữ 11 px giữa `y + 9`) và 6 hàng ngày.
    put(c, 0.0, y - 4.0, FULL, 4.0 + 24.0 + 30.0 * 6.0, Part::MonthGrid { y, year, month, today });
    y + 24.0 + 30.0 * 6.0
}

pub(super) fn month_head(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, y: f32, title: &str, today_button: bool) {
    let tw = p.measure(b, title, 13.0);
    let title_color = if p.hovered(PanelHit::MonthToday) { accent() } else { FG };
    let base = p.mid(b, 13.0, y + 14.0);
    p.text(b, title, 13.0, PAD + 2.0, base, title_color);
    if today_button {
        p.region(PAD, y, tw + 8.0, 28.0, PanelHit::MonthToday);
    }
    for (hit, icon, x) in [(PanelHit::MonthPrev, I_LEFT, WIDTH - PAD - 62.0), (PanelHit::MonthNext, I_RIGHT, WIDTH - PAD - 28.0)] {
        if p.hovered(hit) {
            p.round_rect(x, y, 28.0, 28.0, 14.0, HOVER);
        }
        p.centered(r, icon, 14.0, x + 14.0, y + 14.0, MUTED);
        p.button(x, y, 28.0, 28.0, 14.0, hit);
    }
}

pub(super) fn month_grid(p: &mut PanelPainter, r: &mut Renderer, y: f32, year: i32, month: u32, today: NaiveDate) {
    let cw = (WIDTH - 2.0 * PAD) / 7.0;
    for (i, name) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
        p.centered(r, name, 11.0, PAD + cw * (i as f32 + 0.5), y + 9.0, DIM);
    }
    let y = y + 24.0;
    let ch = 30.0;
    for (i, (date, inside)) in days_of(year, month).iter().enumerate() {
        let (row, col) = (i / 7, i % 7);
        let cx = PAD + cw * (col as f32 + 0.5);
        let cy = y + ch * (row as f32 + 0.5);
        let is_today = *date == today;
        if is_today {
            p.round_rect(cx - 13.0, cy - 13.0, 26.0, 26.0, 13.0, accent());
        }
        let color = match (is_today, *inside) {
            (true, _) => on_accent(),
            (false, true) => FG,
            (false, false) => DIM,
        };
        p.centered(r, &date.day().to_string(), 12.0, cx, cy, color);
    }
}

pub(super) fn power_note(p: &mut PanelPainter, r: &mut Renderer, y: f32, confirm: Option<Power>, focus: Option<Power>, status: Option<&(String, Rgb)>) {
    let (s, color) = if let Some(pw) = confirm {
        (pw.confirm_text(), RED)
    } else if let Some((s, color)) = status {
        (s.as_str(), *color)
    } else if let Some(pw) = Power::ALL.into_iter().find(|pw| p.hovered(PanelHit::Power(*pw))).or(focus) {
        (pw.name(), MUTED)
    } else {
        return;
    };
    let s = p.fit(r, s, 11.0, WIDTH - 2.0 * PAD);
    p.centered(r, &s, 11.0, WIDTH / 2.0, y, color);
}

pub(super) fn power_button(p: &mut PanelPainter, r: &mut Renderer, x: f32, y: f32, pw: Power, confirm: bool) {
    let d = 40.0;
    let bg = if confirm {
        RED
    } else if p.hovered(PanelHit::Power(pw)) {
        HOVER
    } else {
        TILE
    };
    p.round_rect(x, y, d, d, d / 2.0, bg);
    p.centered(r, pw.icon(), 15.0, x + d / 2.0, y + d / 2.0, if confirm { FG } else { MUTED });
    p.button_on(confirm, x, y, d, d, d / 2.0, PanelHit::Power(pw));
}

/// Một app trong mục "Background apps" (thứ `i` trong khay).
#[derive(Clone, Debug, PartialEq)]
pub struct TrayApp {
    i: usize,
    x: f32,
    y: f32,
    w: f32,
    name: String,
    icon: Option<ui_kit::Icon>,
    status: Status,
}

/// Số cột của lưới app chạy nền: hai; `rows` (số hàng còn chỗ) không đủ thì ba, rồi chỉ còn biểu tượng.
fn tray_columns(n: usize, rows: Option<usize>) -> usize {
    match rows {
        Some(rows) if n > 3 * rows => TRAY_ICON_COLUMNS,
        Some(rows) if n > 2 * rows => 3,
        _ => 2,
    }
}

const TRAY_ICON_COLUMNS: usize = 7;

/// Mục "Background apps": lưới, mỗi ô một app (biểu tượng + tên). `bottom`: không xuống quá chỗ này nếu
/// xếp dày hơn được.
fn tray_section(c: &mut Nodes, y: f32, tray: &[TrayItem], bottom: Option<f32>) -> f32 {
    text(c, Text::left("Background apps", 11.0, DIM, PAD + 2.0, y + 8.0));
    let mut y = y + 22.0;
    let ch = 36.0;
    let rows = bottom.map(|b| (((b - y + 8.0) / (ch + 8.0)).floor() as usize).max(1));
    let columns = tray_columns(tray.len(), rows);
    let cw = (WIDTH - 2.0 * PAD - 8.0 * (columns - 1) as f32) / columns as f32;
    for (i, item) in tray.iter().enumerate() {
        let (col, row) = (i % columns, i / columns);
        let x = PAD + col as f32 * (cw + 8.0);
        let cy = y + row as f32 * (ch + 8.0);
        let app = TrayApp { i, x, y: cy, w: cw, name: item.name().to_string(), icon: item.icon.clone(), status: item.status };
        put(c, x, cy, cw, ch, Part::TrayApp(app));
    }
    y += tray.len().div_ceil(columns) as f32 * (ch + 8.0) - 8.0;
    y + 6.0
}

pub(super) fn tray_app(p: &mut PanelPainter, r: &mut Renderer, a: &TrayApp) {
    let TrayApp { i, x, y: cy, w: cw, ref name, ref icon, status } = *a;
    let ch = 36.0;
    let hit = PanelHit::TrayItem(i);
    let bg = if p.hovered(hit) { HOVER } else { TILE };
    p.round_rect(x, cy, cw, ch, 10.0, bg);
    let color = if status == Status::Passive { MUTED } else { FG };
    if cw < 60.0 {
        // Ô hẹp: chỉ biểu tượng, app không có biểu tượng thì chữ cái đầu.
        match icon {
            Some(icon) => p.icon(icon, x + (cw - 18.0) / 2.0, cy + 9.0, 18.0),
            None => {
                let letter: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
                p.centered(r, &letter, 13.0, x + cw / 2.0, cy + ch / 2.0, color);
            }
        }
        if status == Status::NeedsAttention {
            p.round_rect(x + cw - 9.0, cy + 4.0, 5.0, 5.0, 2.5, accent());
        }
    } else {
        if let Some(icon) = icon {
            p.icon(icon, x + 10.0, cy + 9.0, 18.0);
        }
        let name = p.fit(r, name, 12.0, cw - 44.0 - 10.0);
        let base = p.mid(r, 12.0, cy + ch / 2.0);
        p.text(r, &name, 12.0, x + 36.0, base, color);
        if status == Status::NeedsAttention {
            p.round_rect(x + cw - 14.0, cy + ch / 2.0 - 3.0, 6.0, 6.0, 3.0, accent());
        }
    }
    p.button(x, cy, cw, ch, 10.0, hit);
}
