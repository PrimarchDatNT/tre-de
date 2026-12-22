//! Trang Accent color: màu nhấn của theme (desktop đang xem, công tắc đang bật, viền cửa sổ đang
//! chọn…). Bảng màu chọn sẵn, hoặc tự gõ mã màu. Chọn xong compositor ghi vào cấu hình và báo mọi
//! phần của TRE. Cuối trang là kiểu ba tab chọn desktop trên thanh bar.

use ipc::DesktopTabs;
use textrender::Renderer;
use ui_kit::palette::{
    self, ACCENT_PRESETS, DIM, FG, FIELD, HOVER, LINE, MUTED, PAGE, SURFACE, accent, on_accent, on_color,
};

use crate::ui::{bar, desktop_tabs};

use super::*;

/// Số ô màu mỗi hàng, cỡ ô.
const COLS: usize = 5;
const SWATCH: f32 = 40.0;
const ROW: f32 = 54.0;
/// Ô nhập mã màu.
const FIELD_H: f32 = 36.0;
const APPLY_W: f32 = 72.0;
/// Ô chọn kiểu tab desktop: hai ô mỗi hàng, trong ô là một khúc thanh bar cỡ thật và tên kiểu.
const STYLE_GAP: f32 = 8.0;
const STYLE_W: f32 = (WIDTH - 2.0 * PAD - STYLE_GAP) / 2.0;
const STYLE_PAD: f32 = 8.0;
const STYLE_H: f32 = STYLE_PAD + bar::HEIGHT as f32 + 24.0;

pub(super) fn accent_page(c: &mut Nodes, ui: &Ui, tabs: DesktopTabs) -> f32 {
    let mut y = header(c, "Accent color", None, None);
    let current = accent();
    let gap = (WIDTH - 2.0 * PAD - COLS as f32 * SWATCH) / (COLS as f32 - 1.0);
    for (i, (_, color)) in ACCENT_PRESETS.iter().enumerate() {
        let (col, row) = (i % COLS, i / COLS);
        let x = PAD + col as f32 * (SWATCH + gap);
        let sy = y + 4.0 + row as f32 * ROW;
        // Vòng ngoài khi chọn / rê chuột rộng hơn ô 4 px mỗi bên.
        put(c, x - 4.0, sy - 4.0, SWATCH + 8.0, SWATCH + 8.0, Part::Swatch { i, x, y: sy, color: *color, selected: *color == current });
    }
    let rows = ACCENT_PRESETS.len().div_ceil(COLS) as f32;
    y += 4.0 + rows * ROW;
    let label = format!("{} · {}", palette::accent_name(current), palette::hex(current));
    text(c, Text::center(label, 12.0, MUTED, WIDTH / 2.0, y + 6.0));
    y += 22.0;
    line(c, y);
    y += 14.0;
    // Tự gõ mã màu.
    text(c, Text::left("Custom color", 13.0, FG, PAD + 2.0, y + 8.0).bold());
    y += 22.0;
    put(c, PAD - 1.0, y - 1.0, WIDTH - 2.0 * PAD + 2.0, FIELD_H + 2.0, Part::AccentField { y, input: ui.accent_input.clone() });
    y += FIELD_H + 10.0;
    let editing = ui.accent_input.as_deref();
    let ok = editing.and_then(palette::parse_hex).is_some();
    let (hint, color) = match editing {
        Some(t) if !t.is_empty() && !ok => ("Type 3 or 6 hex digits, e.g. 3daee9", MUTED),
        Some(_) => ("Enter to apply · Esc to cancel", DIM),
        None => ("Click the field to type a hex code", DIM),
    };
    text(c, Text::left(hint, 11.0, color, PAD + 2.0, y + 6.0).fit(WIDTH - 2.0 * PAD));
    y += 24.0;
    line(c, y);
    y += 14.0;
    text(c, Text::left("Desktop tabs", 13.0, FG, PAD + 2.0, y + 8.0).bold());
    y += 24.0;
    for (i, style) in DesktopTabs::ALL.into_iter().enumerate() {
        let x = PAD + (i % 2) as f32 * (STYLE_W + STYLE_GAP);
        let sy = y + (i / 2) as f32 * (STYLE_H + STYLE_GAP);
        // Viền của ô đang chọn rộng hơn ô 2 px mỗi bên.
        put(c, x - 2.0, sy - 2.0, STYLE_W + 4.0, STYLE_H + 4.0, Part::TabStyle { style, x, y: sy, selected: style == tabs });
    }
    y + 2.0 * STYLE_H + STYLE_GAP + PAD
}

/// Ô chọn kiểu tab desktop `style` ở (x, y): ba tab như trên thanh bar (đang xem desktop 2), tên kiểu.
pub(super) fn tab_style(p: &mut PanelPainter, r: &mut Renderer, style: DesktopTabs, x: f32, y: f32, selected: bool) {
    let hit = PanelHit::DesktopTabs(style);
    let hovered = p.hovered(hit);
    // Nền ô khác `TILE`: đó là nền của các tab chéo.
    if selected {
        p.round_rect(x - 2.0, y - 2.0, STYLE_W + 4.0, STYLE_H + 4.0, 10.0, accent());
    } else {
        p.round_rect(x - 1.0, y - 1.0, STYLE_W + 2.0, STYLE_H + 2.0, 9.0, LINE);
    }
    p.round_rect(x, y, STYLE_W, STYLE_H, 8.0, if hovered { HOVER } else { SURFACE });
    let (bx, by, bw) = (x + STYLE_PAD, y + STYLE_PAD, STYLE_W - 2.0 * STYLE_PAD);
    let bh = bar::HEIGHT as f32;
    p.round_rect(bx, by, bw, bh, 0.0, PAGE);
    p.round_rect(bx, by + bh - 1.0, bw, 1.0, 0.0, LINE);
    let k = p.scale;
    let (tabs, _) = desktop_tabs::layout(style, |icon, size| ui_kit::text::measure(r, icon, size, k));
    for tab in tabs {
        tab.draw(p, r, (bx, by), tab.d == 2, false);
    }
    let (name, color) = (style_name(style), if selected || hovered { FG } else { MUTED });
    p.centered(r, name, 12.0, x + STYLE_W / 2.0, by + bh + 12.0, color);
    p.button_on(selected, x, y, STYLE_W, STYLE_H, 8.0, hit);
}

fn style_name(style: DesktopTabs) -> &'static str {
    match style {
        DesktopTabs::Classic => "Classic",
        DesktopTabs::Strip => "Strip",
        DesktopTabs::Slices => "Slices",
        DesktopTabs::Edge => "Edge",
    }
}

/// Ô màu thứ `i` trong bảng chọn sẵn ở (x, y); `selected`: là màu nhấn đang dùng.
#[allow(clippy::too_many_arguments)]
pub(super) fn swatch(p: &mut PanelPainter, r: &mut Renderer, i: usize, x: f32, sy: f32, c: Rgb, selected: bool) {
    let hit = PanelHit::AccentPreset(i);
    if selected || p.hovered(hit) {
        // Vòng ngoài: sáng khi đang chọn, xám khi rê chuột.
        let ring = if selected { FG } else { HOVER };
        p.round_rect(
            x - 4.0,
            sy - 4.0,
            SWATCH + 8.0,
            SWATCH + 8.0,
            SWATCH / 2.0 + 4.0,
            ring,
        );
        p.round_rect(
            x - 2.0,
            sy - 2.0,
            SWATCH + 4.0,
            SWATCH + 4.0,
            SWATCH / 2.0 + 2.0,
            SURFACE,
        );
    }
    p.round_rect(x, sy, SWATCH, SWATCH, SWATCH / 2.0, c);
    if selected {
        p.centered(
            r,
            I_CHECK,
            16.0,
            x + SWATCH / 2.0,
            sy + SWATCH / 2.0,
            on_color(c),
        );
    }
    p.button(x - 4.0, sy - 4.0, SWATCH + 8.0, SWATCH + 8.0, SWATCH / 2.0 + 4.0, hit);
}

/// Ô gõ mã màu (`editing`: mã đang gõ) và nút Apply.
pub(super) fn field(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, y: f32, editing: Option<&str>) {
    let current = accent();
    let typed = editing.and_then(palette::parse_hex);
    let fw = WIDTH - 2.0 * PAD - APPLY_W - 8.0;
    let field_hit = PanelHit::AccentField;
    if editing.is_some() {
        p.round_rect(PAD - 1.0, y - 1.0, fw + 2.0, FIELD_H + 2.0, 9.0, accent());
    }
    let bg = if editing.is_none() && p.hovered(field_hit) {
        HOVER
    } else {
        FIELD
    };
    p.round_rect(PAD, y, fw, FIELD_H, 8.0, bg);
    // Màu đang gõ (hay màu đang dùng) ở đầu ô.
    let dot = 18.0;
    let dot_color = typed.unwrap_or(if editing.is_some() { LINE } else { current });
    p.round_rect(
        PAD + 10.0,
        y + (FIELD_H - dot) / 2.0,
        dot,
        dot,
        dot / 2.0,
        dot_color,
    );
    let text = match editing {
        Some(t) => format!("#{t}|"),
        None => palette::hex(current),
    };
    let base = p.mid(r, 13.0, y + FIELD_H / 2.0);
    p.text(
        r,
        &text,
        13.0,
        PAD + 10.0 + dot + 10.0,
        base,
        if editing.is_some() { FG } else { MUTED },
    );
    p.button(PAD, y, fw, FIELD_H, 8.0, field_hit);
    // Nút Apply: dùng được khi mã đang gõ hợp lệ.
    let ax = WIDTH - PAD - APPLY_W;
    let apply_hit = PanelHit::AccentApply;
    let ok = typed.is_some();
    let (abg, afg) = match (ok, p.hovered(apply_hit)) {
        (true, false) => (
            typed.map_or(accent(), |c| c),
            typed.map_or(on_accent(), on_color),
        ),
        (true, true) => (FG, SURFACE),
        (false, _) => (FIELD, DIM),
    };
    p.round_rect(ax, y, APPLY_W, FIELD_H, 8.0, abg);
    p.centered(b, "Apply", 12.0, ax + APPLY_W / 2.0, y + FIELD_H / 2.0, afg);
    if ok {
        p.button_on(true, ax, y, APPLY_W, FIELD_H, 8.0, apply_hit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_fit_in_two_rows() {
        assert_eq!(ACCENT_PRESETS.len().div_ceil(COLS), 2);
        let gap = (WIDTH - 2.0 * PAD - COLS as f32 * SWATCH) / (COLS as f32 - 1.0);
        assert!(gap >= 12.0, "vòng chọn không chạm ô bên cạnh");
    }
}
