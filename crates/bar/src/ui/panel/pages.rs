//! Các trang con của trung tâm điều khiển: Wi-Fi (mạng, ô mật khẩu), Bluetooth (thiết bị), Night
//! Light (nhiệt độ màu, lịch), menu của một app trong khay.


use textrender::Renderer;
use ui_kit::palette::{accent, CONTROL, DIM, FG, FIELD, HOVER, LINE, MUTED, on_accent, TILE};

use crate::model::system::{BtDevice, Network, System};
use crate::model::tray::{MenuItem, Toggle, TrayItem};
use crate::ui::glyphs::{
    I_BT, I_LOCK, I_NIGHT, I_SEARCH, I_WIFI, wifi_icon, wifi_partial,
};


use super::*;

/// Nút quay lại và tên trang.
pub(super) fn back_title(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, title: &str) {
    let y = PAD - 2.0;
    if p.hovered(PanelHit::Back) {
        p.round_rect(PAD - 4.0, y, 32.0, 32.0, 16.0, HOVER);
    }
    p.centered(r, I_LEFT, 15.0, PAD + 12.0, y + 16.0, FG);
    p.button(PAD - 4.0, y, 32.0, 32.0, 16.0, PanelHit::Back);
    let base = p.mid(b, 14.0, y + 16.0);
    p.text(b, title, 14.0, PAD + 34.0, base, FG);
}

/// Đầu trang con: nút quay lại, tên trang, công tắc, nút tìm (`scan`: biểu tượng, đang tìm) khi bật.
pub(super) fn switch_header(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, title: &str, on: bool, scan: Option<(&str, bool)>) {
    let y = PAD - 2.0;
    back_title(p, r, b, title);
    // Công tắc.
    let (sw, sh) = (40.0, 22.0);
    let sx = WIDTH - PAD - sw;
    let sy = y + 16.0 - sh / 2.0;
    p.round_rect(sx, sy, sw, sh, sh / 2.0, if on { accent() } else { CONTROL });
    let kx = if on { sx + sw - sh + 3.0 } else { sx + 3.0 };
    p.round_rect(kx, sy + 3.0, sh - 6.0, sh - 6.0, (sh - 6.0) / 2.0, FG);
    p.region(sx - 4.0, y, sw + 8.0, 32.0, PanelHit::Switch);
    p.ring(PanelHit::Switch, sx - 4.0, sy - 4.0, sw + 8.0, sh + 8.0, sh / 2.0 + 4.0, accent());
    if let (true, Some((scan_icon, scanning))) = (on, scan) {
        let bx = sx - 40.0;
        if p.hovered(PanelHit::Scan) {
            p.round_rect(bx, y, 32.0, 32.0, 16.0, HOVER);
        }
        p.centered(r, scan_icon, 13.0, bx + 16.0, y + 16.0, if scanning { accent() } else { MUTED });
        p.button(bx, y, 32.0, 32.0, 16.0, PanelHit::Scan);
    }
}

/// Trang menu của một app trong khay.
pub(super) fn tray_page(c: &mut Nodes, tray: &[TrayItem], menu: Option<&[MenuItem]>, ui: &Ui) -> f32 {
    let item = ui.tray_key.as_ref().and_then(|k| tray.iter().find(|t| t.key == *k));
    let name = item.map_or("App", |t| t.name()).to_string();
    let y = PAD - 2.0;
    put(c, 0.0, y, FULL, 32.0, Part::TrayHeader { name, icon: item.and_then(|t| t.icon.clone()) });
    let mut y = y + 42.0;

    let Some(menu) = menu else {
        text(c, Text::center("Loading menu…", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        return y + 44.0 + PAD;
    };
    let items: Vec<&MenuItem> = submenu(menu, &ui.menu_path).iter().filter(|m| m.visible).collect();
    if items.iter().all(|m| m.separator) {
        text(c, Text::center("This app has no menu", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        return y + 44.0 + PAD;
    }
    for m in items {
        if m.separator {
            line(c, y + 4.0);
            y += 9.0;
            continue;
        }
        let row = MenuRow { y, id: m.id, label: m.label.clone(), enabled: m.enabled, toggle: m.toggle, has_children: !m.children.is_empty() };
        put(c, PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, MENU_ROW_H, Part::MenuRow(row));
        y += MENU_ROW_H;
    }
    y + PAD
}

/// Đầu trang menu của app: nút quay lại, biểu tượng và tên app.
pub(super) fn tray_header(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, title: &str, icon: Option<&ui_kit::Icon>) {
    let y = PAD - 2.0;
    if p.hovered(PanelHit::Back) {
        p.round_rect(PAD - 4.0, y, 32.0, 32.0, 16.0, HOVER);
    }
    p.centered(r, I_LEFT, 15.0, PAD + 12.0, y + 16.0, FG);
    p.button(PAD - 4.0, y, 32.0, 32.0, 16.0, PanelHit::Back);
    let mut tx = PAD + 34.0;
    if let Some(icon) = icon {
        p.icon(icon, tx, y + 6.0, 20.0);
        tx += 28.0;
    }
    let name = p.fit(b, title, 14.0, WIDTH - PAD - tx);
    let base = p.mid(b, 14.0, y + 16.0);
    p.text(b, &name, 14.0, tx, base, FG);
}

const MENU_ROW_H: f32 = 34.0;

/// Một mục trong menu của app.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuRow {
    y: f32,
    id: i32,
    label: String,
    enabled: bool,
    toggle: Toggle,
    has_children: bool,
}

pub(super) fn menu_row(p: &mut PanelPainter, r: &mut Renderer, m: &MenuRow) {
    let (y, h) = (m.y, MENU_ROW_H);
    let hit = PanelHit::MenuItem(m.id);
    if m.enabled && p.hovered(hit) {
        p.round_rect(PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, h, 8.0, TILE);
    }
    let cy = y + h / 2.0;
    let color = if m.enabled { FG } else { DIM };
    match m.toggle {
        Toggle::Check(true) => p.centered(r, I_CHECK, 13.0, PAD + 8.0, cy, accent()),
        Toggle::Radio(on) => p.centered(r, if on { lucide::CIRCLE_DOT } else { lucide::CIRCLE }, 13.0, PAD + 8.0, cy, if on { accent() } else { DIM }),
        _ => {}
    }
    let label = p.fit(r, &m.label, 13.0, WIDTH - 2.0 * PAD - 28.0 - if m.has_children { 20.0 } else { 0.0 });
    let base = p.mid(r, 13.0, cy);
    p.text(r, &label, 13.0, PAD + 24.0, base, color);
    if m.has_children {
        p.centered(r, I_RIGHT, 12.0, WIDTH - PAD - 8.0, cy, DIM);
    }
    if m.enabled {
        p.button(PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, h, 8.0, hit);
    }
}

pub(super) fn wifi_page(c: &mut Nodes, sys: &System, ui: &Ui) -> f32 {
    let Some(wifi) = &sys.wifi else {
        let mut y = header(c, "Wi-Fi", Some(false), Some((I_REFRESH, false)));
        text(c, Text::center("No Wi-Fi adapter (or NetworkManager is missing)", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        y += 44.0;
        return y + PAD;
    };
    let mut y = header(c, "Wi-Fi", Some(wifi.enabled), Some((I_REFRESH, false)));
    if !wifi.enabled {
        text(c, Text::center("Wi-Fi is off", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        y += 44.0;
    } else if wifi.networks.is_empty() {
        text(c, Text::center("No networks found", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        y += 44.0;
    } else {
        for (i, net) in wifi.networks.iter().take(10).enumerate() {
            let password = ui.password.as_ref().filter(|(ssid, _)| *ssid == net.ssid).map(|(_, typed)| *typed);
            // Mạng đang hỏi mật khẩu: thêm ô nhập ngay dưới.
            let h = if password.is_some() { 40.0 + 46.0 } else { 40.0 };
            put(c, PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, h, Part::Network { y, i, net: net.clone(), password });
            y += h;
        }
    }
    status_line(c, sys, &mut y);
    y + PAD
}

/// Một mạng; `password`: đang hỏi mật khẩu của mạng này, đã gõ chừng này ký tự (mật khẩu không bao
/// giờ vào phần vẽ).
pub(super) fn network_row(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, y: f32, i: usize, net: &Network, password: Option<usize>) {
    let h = 40.0;
    let hit = PanelHit::Network(i);
    let asking = password.is_some();
    if p.hovered(hit) || asking {
        p.round_rect(PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, if asking { h + 46.0 } else { h }, 10.0, TILE);
    }
    let cy = y + h / 2.0;
    let icon = wifi_icon(net.signal);
    if wifi_partial(icon) {
        p.centered(r, I_WIFI, 15.0, PAD + 10.0, cy, CONTROL);
    }
    p.centered(r, icon, 15.0, PAD + 10.0, cy, if net.active { accent() } else { FG });
    let mut right = WIDTH - PAD - 2.0;
    if net.active {
        let w = p.measure(r, I_CHECK, 14.0);
        p.right(r, I_CHECK, 14.0, right, cy, accent());
        right -= w + 10.0;
    }
    if net.secure {
        let w = p.measure(r, I_LOCK, 13.0);
        p.right(r, I_LOCK, 13.0, right, cy, DIM);
        right -= w + 10.0;
    }
    let font: &mut Renderer = if net.active { &mut *b } else { &mut *r };
    let name = p.fit(font, &net.ssid, 13.0, right - (PAD + 30.0));
    let base = p.mid(font, 13.0, cy);
    p.text(font, &name, 13.0, PAD + 30.0, base, FG);
    p.region(PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, h, hit);
    let y = y + h;
    if let Some(typed) = password {
        // Ô mật khẩu (chỉ hiện chấm) với nút Kết nối, Huỷ.
        let fx = PAD + 4.0;
        let bw = 64.0;
        let fw = WIDTH - 2.0 * PAD - 8.0 - 2.0 * (bw + 6.0);
        p.round_rect(fx, y, fw, 34.0, 8.0, FIELD);
        if typed == 0 {
            let base = p.mid(r, 12.0, y + 17.0);
            p.text(r, "Password", 12.0, fx + 10.0, base, DIM);
        } else {
            let n = typed.min(((fw - 30.0) / 11.0) as usize);
            for j in 0..n {
                p.round_rect(fx + 12.0 + j as f32 * 11.0, y + 13.0, 7.0, 7.0, 3.5, FG);
            }
        }
        // Con trỏ nhập.
        let caret_x = fx + 12.0 + typed.min(((fw - 30.0) / 11.0) as usize) as f32 * 11.0;
        p.round_rect(caret_x, y + 8.0, 1.5, 18.0, 0.0, accent());
        let bx = fx + fw + 6.0;
        for (hit, label, bg, fg, x) in [
            (PanelHit::PasswordConnect, "Connect", accent(), on_accent(), bx),
            (PanelHit::PasswordCancel, "Cancel", if p.hovered(PanelHit::PasswordCancel) { HOVER } else { LINE }, FG, bx + bw + 6.0),
        ] {
            p.round_rect(x, y, bw, 34.0, 8.0, bg);
            p.centered(b, label, 12.0, x + bw / 2.0, y + 17.0, fg);
            p.button_on(hit == PanelHit::PasswordConnect, x, y, bw, 34.0, 8.0, hit);
        }
    }
}

pub(super) fn bt_page(c: &mut Nodes, sys: &System) -> f32 {
    let Some(bt) = &sys.bluetooth else {
        let mut y = header(c, "Bluetooth", Some(false), Some((I_SEARCH, false)));
        text(c, Text::center("No Bluetooth adapter", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        y += 44.0;
        return y + PAD;
    };
    let mut y = header(c, "Bluetooth", Some(bt.powered), Some((I_SEARCH, bt.scanning)));
    if !bt.powered {
        text(c, Text::center("Bluetooth is off", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        y += 44.0;
    } else {
        let paired: Vec<(usize, &BtDevice)> = bt.devices.iter().enumerate().filter(|(_, d)| d.paired).collect();
        let fresh: Vec<(usize, &BtDevice)> = bt.devices.iter().enumerate().filter(|(_, d)| !d.paired).collect();
        if paired.is_empty() && fresh.is_empty() {
            let msg = if bt.scanning { "Searching for devices…" } else { "No devices yet. Click the magnifier to search." };
            text(c, Text::center(msg, 12.0, MUTED, WIDTH / 2.0, y + 20.0));
            y += 44.0;
        }
        for (title, list) in [("My devices", paired), ("New devices", fresh)] {
            if list.is_empty() {
                continue;
            }
            text(c, Text::left(title, 11.0, DIM, PAD + 2.0, y + 10.0));
            y += 22.0;
            for (i, d) in list {
                put(c, PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, 40.0, Part::Device { y, i, device: d.clone() });
                y += 40.0;
            }
            y += 4.0;
        }
        if bt.scanning && !bt.devices.iter().all(|d| d.paired) {
            text(c, Text::center("Searching for devices…", 11.0, MUTED, WIDTH / 2.0, y + 10.0));
            y += 22.0;
        }
    }
    status_line(c, sys, &mut y);
    y + PAD
}

/// Trang Night Light: công tắc, trạng thái lúc này, thanh trượt nhiệt độ màu ban đêm, lịch.
pub(super) fn night_page(c: &mut Nodes, night: &ipc::NightLight) -> f32 {
    let mut y = header(c, "Night Light", Some(night.enabled && night.available), None);
    if !night.available {
        text(c, Text::center("Only available in a real session (not nested)", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        return y + 44.0 + PAD;
    }
    text(c, Text::left(night_status(night), 12.0, if night.active { accent() } else { MUTED }, PAD + 2.0, y + 8.0));
    y += 24.0;
    let span = (NIGHT_MAX - NIGHT_MIN) as f32;
    let value = (night.temperature.clamp(NIGHT_MIN, NIGHT_MAX) - NIGHT_MIN) as f32 / span;
    let label = format!("{}K", night.temperature);
    super::main_page::Slider::put(c, y, I_NIGHT, value, !night.enabled, None, PanelHit::NightTemp, label);
    y += 32.0;
    text(c, Text::left("Warm", 10.0, DIM, PAD + 34.0, y + 4.0));
    text(c, Text::right("Cool", 10.0, DIM, WIDTH - PAD - 46.0, y + 4.0));
    y += 20.0;
    let schedule = match (&night.schedule, night.sun) {
        (None, _) => "Schedule: always on".to_string(),
        (Some((from, until)), true) => format!("Schedule: sunset to sunrise ({from} – {until})"),
        (Some((from, until)), false) => format!("Schedule: {from} – {until}"),
    };
    text(c, Text::left(schedule, 12.0, FG, PAD + 2.0, y + 8.0).fit(WIDTH - 2.0 * PAD));
    y += 22.0;
    text(c, Text::left("Set the schedule in KDE System Settings, Night Light", 11.0, DIM, PAD + 2.0, y + 8.0).fit(WIDTH - 2.0 * PAD));
    y + 18.0 + PAD
}

/// Nhiệt độ màu ban đêm chọn được trên thanh trượt (như KDE).
pub const NIGHT_MIN: u32 = 1000;
pub const NIGHT_MAX: u32 = 6500;

/// Dòng trạng thái của Night Light (cũng là chữ nhỏ trên ô ở trang chính).
pub(super) fn night_status(night: &ipc::NightLight) -> String {
    match (&night.schedule, night.active) {
        _ if !night.available => "Unavailable".into(),
        _ if !night.enabled => "Off".into(),
        (None, _) => format!("On · {}K", night.temperature),
        (Some((_, until)), true) => format!("On until {until}"),
        (Some((from, _)), false) => format!("Starts at {from}"),
    }
}

pub(super) fn device_row(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, y: f32, i: usize, d: &BtDevice) {
    let h = 40.0;
    let hit = PanelHit::Device(i);
    if p.hovered(hit) {
        p.round_rect(PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, h, 10.0, TILE);
    }
    let cy = y + h / 2.0;
    p.centered(r, device_icon(d), 15.0, PAD + 10.0, cy, if d.connected { accent() } else { FG });
    let state = match (d.paired, d.connected) {
        (_, true) => ("Connected", accent()),
        (true, false) => ("Not connected", DIM),
        (false, false) => ("Pair", MUTED),
    };
    let sw = p.measure(r, state.0, 11.0);
    p.right(r, state.0, 11.0, WIDTH - PAD - 2.0, cy, state.1);
    let font: &mut Renderer = if d.connected { &mut *b } else { &mut *r };
    let name = p.fit(font, &d.name, 13.0, WIDTH - PAD - 2.0 - sw - 12.0 - (PAD + 30.0));
    let base = p.mid(font, 13.0, cy);
    p.text(font, &name, 13.0, PAD + 30.0, base, FG);
    p.region(PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, h, hit);
}

pub(super) fn device_icon(d: &BtDevice) -> &'static str {
    let i = d.icon.as_str();
    if i.starts_with("audio") {
        lucide::HEADPHONES
    } else if i == "input-keyboard" {
        lucide::KEYBOARD
    } else if i.starts_with("input-mouse") || i == "input-tablet" {
        lucide::MOUSE
    } else if i == "input-gaming" {
        lucide::GAMEPAD_2
    } else if i == "phone" {
        lucide::SMARTPHONE
    } else if i == "computer" {
        lucide::LAPTOP
    } else {
        I_BT
    }
}
