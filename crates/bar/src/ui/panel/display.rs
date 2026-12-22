//! Trang Display: chế độ màn hình (mở rộng / soi gương), chọn màn hình chính, bật / tắt từng màn
//! hình, rồi mỗi màn hình một nhóm (tỉ lệ − / +, tần số quét, độ phân giải), như System Settings →
//! Display của KDE. Đổi chế độ xong thì hiện hộp "Keep / Revert" đếm ngược (compositor tự quay lại
//! khi hết giờ).

use textrender::Renderer;
use ui_kit::palette::{accent, DIM, FG, HOVER, LINE, MUTED, on_accent, RED, TILE, TRACK};

use crate::model::display::{self, MAX_SCALE, MIN_SCALE, Mode, Resolution};

use super::*;

/// Chiều cao một dòng độ phân giải.
const ROW_H: f32 = 30.0;

pub(super) fn display_page(c: &mut Nodes, r: &mut Renderer, scale: f32, outputs: &[ipc::OutputInfo], ui: &Ui) -> f32 {
    let mut y = header(c, "Display", None, None);
    if let Some(secs) = ui.display_confirm {
        put(c, PAD - 2.0, y, WIDTH - 2.0 * PAD + 4.0, CONFIRM_H, Part::DisplayConfirm { y, secs });
        y += CONFIRM_H + 12.0;
    }
    if outputs.is_empty() {
        text(c, Text::center("Loading displays…", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        y += 44.0;
    }
    if outputs.len() >= 2 {
        // Hai chip Extend / Mirror ở đầu trang (chỉ khi cắm từ hai màn hình).
        text(c, Text::left("Display mode", 12.0, MUTED, PAD + 2.0, y + 8.0));
        y += 22.0;
        put(c, PAD, y, WIDTH - 2.0 * PAD, CHIP_H, Part::DisplayModes { y, current: display::mode(outputs) });
        y += CHIP_H + 14.0;
    }
    for (i, o) in outputs.iter().enumerate() {
        if i > 0 {
            line(c, y + 2.0);
            y += 14.0;
        }
        y = output_section(c, r, scale, y, i, o, ui.display_confirm.is_some());
    }
    if let Some(err) = &ui.display_error {
        text(c, Text::center(err.as_str(), 11.0, RED, WIDTH / 2.0, y + 12.0).fit(WIDTH - 2.0 * PAD));
        y += 26.0;
    }
    y + PAD
}

const CHIP_H: f32 = 30.0;
const CONFIRM_H: f32 = 84.0;

/// Hai chip Extend / Mirror; chip của chế độ đang dùng tô màu nhấn.
pub(super) fn mode_chips(p: &mut PanelPainter, b: &mut Renderer, y: f32, current: Mode) {
    let chip_h = CHIP_H;
    let gap = 8.0;
    let w = (WIDTH - 2.0 * PAD - gap) / 2.0;
    for (mirror, x) in [(false, PAD), (true, PAD + w + gap)] {
        let hit = PanelHit::DisplayMode(mirror);
        let mode = if mirror { Mode::Mirror } else { Mode::Extend };
        let active = current == mode;
        let (bg, fg) = if active {
            (accent(), on_accent())
        } else if p.hovered(hit) {
            (HOVER, FG)
        } else {
            (TRACK, FG)
        };
        p.round_rect(x, y, w, chip_h, chip_h / 2.0, bg);
        p.centered(b, mode.label(), 12.0, x + w / 2.0, y + chip_h / 2.0, fg);
        if !active {
            p.button(x, y, w, chip_h, chip_h / 2.0, hit);
        }
    }
}

/// Hộp "Keep these display settings?" với nút Revert, Keep.
pub(super) fn confirm_box(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, y: f32, secs: u32) {
    let (x, w, h) = (PAD - 2.0, WIDTH - 2.0 * PAD + 4.0, CONFIRM_H);
    p.round_rect(x, y, w, h, 12.0, TILE);
    p.text_mid(b, "Keep these display settings?", 13.0, x + 12.0, y + 18.0, FG);
    let left = format!("Reverting in {secs} s");
    p.text_mid(r, &left, 11.0, x + 12.0, y + 36.0, MUTED);
    let bw = 84.0;
    let by = y + h - 12.0 - 30.0;
    let keep_x = x + w - 12.0 - bw;
    let revert_x = keep_x - 8.0 - bw;
    let revert_bg = if p.hovered(PanelHit::DisplayRevert) { HOVER } else { LINE };
    p.round_rect(revert_x, by, bw, 30.0, 8.0, revert_bg);
    p.centered(b, "Revert", 12.0, revert_x + bw / 2.0, by + 15.0, FG);
    p.button(revert_x, by, bw, 30.0, 8.0, PanelHit::DisplayRevert);
    p.round_rect(keep_x, by, bw, 30.0, 8.0, accent());
    p.centered(b, "Keep", 12.0, keep_x + bw / 2.0, by + 15.0, on_accent());
    p.button_on(true, keep_x, by, bw, 30.0, 8.0, PanelHit::DisplayKeep);
}

/// Nút tròn nhỏ: ngôi sao chọn màn hình chính, nút nguồn bật / tắt màn hình.
#[allow(clippy::too_many_arguments)]
fn round_button(p: &mut PanelPainter, r: &mut Renderer, hit: PanelHit, icon: &str, x: f32, cy: f32, active: bool, dim: bool) {
    let d = 28.0;
    let y = cy - d / 2.0;
    let (bg, fg) = if active {
        (accent(), on_accent())
    } else if p.hovered(hit) {
        (HOVER, if dim { DIM } else { FG })
    } else {
        (TILE, if dim { DIM } else { FG })
    };
    p.round_rect(x, y, d, d, d / 2.0, bg);
    p.centered(r, icon, 14.0, x + d / 2.0, cy, fg);
    p.button_on(active, x, y, d, d, d / 2.0, hit);
}

/// Đầu nhóm của màn hình thứ `i`: tên, cổng, nút ngôi sao (màn hình chính), nút nguồn.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    y: f32,
    i: usize,
    port: String,
    title: String,
    enabled: bool,
    primary: bool,
}

/// Một màn hình: tên, nút nguồn, ngôi sao màn hình chính, tỉ lệ, tần số quét, độ phân giải.
/// `waiting`: đang chờ giữ / quay lại (không cho đổi tiếp chế độ). `r`, `scale` để đo chip tần số.
#[allow(clippy::too_many_arguments)]
fn output_section(c: &mut Nodes, r: &mut Renderer, scale: f32, y: f32, i: usize, o: &ipc::OutputInfo, waiting: bool) -> f32 {
    // Hàng tên giữa `y + 12`, nút tròn 28 px.
    let head = Head { y, i, port: o.name.clone(), title: display::title(o).to_string(), enabled: o.enabled, primary: o.primary };
    put(c, 0.0, y - 2.0, FULL, 28.0, Part::OutputHead(head));
    let mut y = y + 30.0;

    if !o.enabled {
        text(c, Text::left("Turned off", 11.0, MUTED, PAD + 2.0, y + 8.0).fit(WIDTH - 2.0 * PAD));
        return y + 22.0;
    }

    put(c, 0.0, y, FULL, 32.0, Part::OutputScale { y, i, scale: o.scale });
    y += 40.0;

    if o.modes.is_empty() {
        text(c, Text::left("Resolution follows the window when TRE runs nested", 11.0, DIM, PAD + 2.0, y + 8.0).fit(WIDTH - 2.0 * PAD));
        return y + 22.0;
    }

    // Tần số quét ở độ phân giải đang dùng: các nút nhỏ, xuống dòng khi hết chỗ.
    text(c, Text::left("Refresh rate", 12.0, MUTED, PAD + 2.0, y + 8.0));
    y += 22.0;
    let mut x = PAD;
    for mhz in display::current_rates(o) {
        let label = display::rate_label(mhz);
        let w = ui_kit::text::measure(r, &label, 12.0, scale) + 22.0;
        if x + w > WIDTH - PAD {
            x = PAD;
            y += RATE_H + 6.0;
        }
        let chip = Chip { i, x, y, w, mhz, label, current: display::is_current_rate(o, mhz), waiting };
        put(c, x, y, w, RATE_H, Part::RateChip(chip));
        x += w + 6.0;
    }
    y += RATE_H + 12.0;

    // Độ phân giải, lớn nhất trước.
    text(c, Text::left("Resolution", 12.0, MUTED, PAD + 2.0, y + 8.0));
    y += 22.0;
    for res in display::resolutions(o) {
        put(c, PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, ROW_H, Part::Resolution { y, i, res, waiting });
        y += ROW_H;
    }
    y + 4.0
}

pub(super) fn output_head(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, h: &Head) {
    let Head { y, i, ref port, ref title, enabled, primary } = *h;
    let cy = y + 12.0;
    p.centered(r, lucide::MONITOR, 15.0, PAD + 10.0, cy, if enabled { FG } else { DIM });
    let d = 28.0;
    let power_x = WIDTH - PAD - d;
    let star_x = power_x - d - 6.0;
    let port_w = p.measure(r, port, 11.0);
    p.right(r, port, 11.0, star_x - 8.0, cy, if enabled { DIM } else { MUTED });
    let name_w = (star_x - 8.0 - port_w - 10.0 - PAD - 30.0).max(40.0);
    let name = p.fit(b, title, 13.0, name_w);
    p.text_mid(b, &name, 13.0, PAD + 30.0, cy, if enabled { FG } else { DIM });
    // Ngôi sao: chọn màn hình chính (màn hình đang tắt thì bấm ngôi sao vừa bật vừa chọn).
    round_button(p, r, PanelHit::DisplayPrimary(i), lucide::STAR, star_x, cy, primary, !enabled);
    // Nút nguồn: tắt màn hình đang bật / bật lại màn hình đang tắt (compositor từ chối tắt màn cuối).
    round_button(p, r, PanelHit::DisplayOn(i, !enabled), lucide::POWER, power_x, cy, !enabled, !enabled);
}

/// Tỉ lệ: − 150% +.
pub(super) fn scale_row(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, y: f32, i: usize, scale: f64) {
    let cy = y + 16.0;
    p.text_mid(r, "Scale", 12.0, PAD + 2.0, cy, MUTED);
    let d = 30.0;
    let plus_x = WIDTH - PAD - d;
    let label_w = 56.0;
    let minus_x = plus_x - label_w - d;
    for (hit, icon, x, enabled) in [
        (PanelHit::DisplayScale(i, false), lucide::MINUS, minus_x, scale > MIN_SCALE + 1e-9),
        (PanelHit::DisplayScale(i, true), lucide::PLUS, plus_x, scale < MAX_SCALE - 1e-9),
    ] {
        let bg = if enabled && p.hovered(hit) { HOVER } else { TILE };
        p.round_rect(x, cy - d / 2.0, d, d, d / 2.0, bg);
        p.centered(r, icon, 14.0, x + d / 2.0, cy, if enabled { FG } else { DIM });
        if enabled {
            p.button(x, cy - d / 2.0, d, d, d / 2.0, hit);
        }
    }
    p.centered(b, &display::scale_label(scale), 13.0, minus_x + d + label_w / 2.0, cy, FG);
}

/// Chiều cao chip tần số quét.
const RATE_H: f32 = 28.0;

/// Chip tần số quét `mhz` của màn hình thứ `i`, ở (x, y) rộng `w`.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    i: usize,
    x: f32,
    y: f32,
    w: f32,
    mhz: i32,
    label: String,
    current: bool,
    waiting: bool,
}

pub(super) fn rate_chip(p: &mut PanelPainter, r: &mut Renderer, chip: &Chip) {
    let Chip { i, x, y, w, mhz, ref label, current, waiting } = *chip;
    let hit = PanelHit::DisplayRate(i, mhz);
    let (bg, fg) = match (current, !waiting && p.hovered(hit)) {
        (true, _) => (accent(), on_accent()),
        (false, true) => (HOVER, FG),
        (false, false) => (TRACK, FG),
    };
    p.round_rect(x, y, w, RATE_H, RATE_H / 2.0, bg);
    p.centered(r, label, 12.0, x + w / 2.0, y + RATE_H / 2.0, fg);
    if !current && !waiting {
        p.button(x, y, w, RATE_H, RATE_H / 2.0, hit);
    }
}

/// Một độ phân giải của màn hình thứ `i`.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolution_row(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, y: f32, i: usize, res: &Resolution, waiting: bool) {
    let hit = PanelHit::DisplayResolution(i, res.width, res.height);
    if !res.current && !waiting && p.hovered(hit) {
        p.round_rect(PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, ROW_H, 8.0, TILE);
    }
    let cy = y + ROW_H / 2.0;
    let font: &mut Renderer = if res.current { &mut *b } else { &mut *r };
    let text = format!("{} × {}", res.width, res.height);
    p.text_mid(font, &text, 13.0, PAD + 4.0, cy, if res.current { accent() } else { FG });
    let mut right = WIDTH - PAD - 2.0;
    if res.current {
        let w = p.measure(r, I_CHECK, 14.0);
        p.right(r, I_CHECK, 14.0, right, cy, accent());
        right -= w + 10.0;
    }
    // Tần số cao nhất ở độ phân giải này, kèm: chế độ màn hình đề nghị, hay lớn hơn tấm nền
    // (màn hình tự thu nhỏ, không nét hơn).
    let mut note = display::rate_label(res.rates[0]);
    if res.preferred {
        note = format!("Recommended · {note}");
    } else if res.scaled {
        note = format!("Scaled by display · {note}");
    }
    p.right(r, &note, 11.0, right, cy, DIM);
    if !res.current && !waiting {
        p.button(PAD - 6.0, y, WIDTH - 2.0 * PAD + 12.0, ROW_H, 8.0, hit);
    }
}
