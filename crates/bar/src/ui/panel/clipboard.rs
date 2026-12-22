//! Trang lịch sử clipboard của trung tâm điều khiển (mở bằng nút clipboard trên bar, ô Clipboard hoặc
//! Super+V), như Klipper của KDE:
//! - danh sách: ô tìm, lọc "Starred" khi có mục đã ghim, mới nhất trước (chữ, tệp đã chép hoặc ảnh
//!   nhỏ); bấm một mục để đặt lại vào clipboard; rê chuột / chọn thì hiện nút ghim, mã QR, sửa, xoá;
//!   nút xoá hết (bấm hai lần, giữ mục đã ghim);
//! - mã QR của một mục chữ, chép được ra dạng ảnh;
//! - sửa chữ của một mục (Enter lưu, Shift+Enter xuống dòng, Esc huỷ).

use std::sync::Arc;

use textrender::Renderer;
use ui_kit::palette::{accent, DIM, FG, FIELD, HOVER, LINE, MUTED, on_accent, RED, ROW_HOVER, SELECTED, TILE, TRACK, YELLOW};

use crate::model::clipboard::{Content, Entry, History};
use crate::model::editor::{self, Editor, line_of};
use crate::model::qr::BORDER;
use crate::ui::glyphs::I_SEARCH;

use super::*;

/// Số dòng thấy cùng lúc (còn lại cuộn chuột hoặc phím mũi tên).
pub const ROWS: usize = 8;
const ROW_H: f32 = 44.0;
const THUMB: f32 = 32.0;
const I_CLOSE: &str = ui_kit::lucide::X;
/// Ô sửa chữ: cỡ chữ, chiều cao mỗi dòng, số dòng thấy, bề rộng vùng chữ.
const EDIT_SIZE: f32 = 13.0;
const EDIT_LINE: f32 = 19.0;
pub const EDIT_ROWS: usize = 12;
const EDIT_TEXT_W: f32 = WIDTH - 2.0 * PAD - 20.0;

/// Đi lên / xuống `delta` mục trong danh sách `len` mục đã lọc; cuộn để mục đang chọn luôn thấy.
pub fn move_selection(ui: &mut Ui, len: usize, delta: i32) {
    if len == 0 {
        ui.clip_selected = 0;
        ui.clip_scroll = 0;
        return;
    }
    ui.clip_selected = (ui.clip_selected as i64 + delta as i64).clamp(0, len as i64 - 1) as usize;
    if ui.clip_selected < ui.clip_scroll {
        ui.clip_scroll = ui.clip_selected;
    } else if ui.clip_selected >= ui.clip_scroll + ROWS {
        ui.clip_scroll = ui.clip_selected + 1 - ROWS;
    }
}

/// Cuộn `delta` dòng (bánh xe chuột), không quá đầu, không quá cuối.
pub fn scroll(ui: &mut Ui, len: usize, delta: i32) {
    let max = len.saturating_sub(ROWS) as i64;
    ui.clip_scroll = (ui.clip_scroll as i64 + delta as i64).clamp(0, max) as usize;
}

/// Các dòng hiện của chữ đang sửa (ngắt theo bề rộng ô sửa ở tỉ lệ `scale`), dùng chung cho vẽ và
/// cho phím lên / xuống.
pub fn edit_lines(r: &mut Renderer, scale: f32, text: &str) -> Vec<(usize, usize)> {
    let mut buf = [0u8; 4];
    editor::wrap(text, EDIT_TEXT_W, |c| ui_kit::text::measure(r, c.encode_utf8(&mut buf), EDIT_SIZE, scale))
}

pub(super) fn clipboard_page(c: &mut Nodes, clip: &History, available: bool, ui: &Ui, scale: f32) -> f32 {
    match ui.clip_view {
        ClipView::Qr(i) => qr_page(c, clip, i, ui, scale),
        ClipView::Edit => match &ui.clip_edit {
            Some(ed) => edit_page(c, ed),
            None => list_page(c, clip, available, ui),
        },
        ClipView::List => list_page(c, clip, available, ui),
    }
}

/// Bề rộng lớn nhất của nút xoá hết ("Press again to clear" cỡ 12 px và lề).
const CLEAR_W: f32 = 180.0;

fn list_page(c: &mut Nodes, clip: &History, available: bool, ui: &Ui) -> f32 {
    let top = header(c, "Clipboard", None, None);
    // Nút xoá hết (giữ mục đã ghim), bấm hai lần.
    if available && clip.items.iter().any(|e| !e.starred) {
        put(c, WIDTH - PAD - CLEAR_W, PAD + 1.0, CLEAR_W, 26.0, Part::ClipClear { confirm: ui.clip_confirm_clear });
    }
    let mut y = top;
    if !available {
        text(c, Text::center("Clipboard history needs a newer compositor", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        return y + 44.0 + PAD;
    }

    // Ô tìm: gõ khi bảng đang mở.
    let fh = 34.0;
    put(c, PAD, y, WIDTH - 2.0 * PAD, fh, Part::ClipSearch { y, query: ui.clip_query.clone() });
    y += fh + 8.0;

    // Lọc mọi mục / mục đã ghim (khi có mục đã ghim).
    if clip.any_starred() {
        put(c, PAD, y, WIDTH - 2.0 * PAD, 26.0, Part::ClipFilter { y, starred: ui.clip_starred });
        y += 34.0;
    }

    let results = clip.filter(&ui.clip_query, ui.clip_starred);
    if results.is_empty() {
        let msg = match (clip.items.is_empty(), ui.clip_starred) {
            (true, _) => "Nothing copied yet",
            (false, true) if ui.clip_query.is_empty() => "No starred items",
            _ => "No matches",
        };
        text(c, Text::center(msg, 12.0, MUTED, WIDTH / 2.0, y + 22.0));
        y += 44.0;
    } else {
        let start = ui.clip_scroll.min(results.len().saturating_sub(1));
        let end = (start + ROWS).min(results.len());
        for (row, &i) in results[start..end].iter().enumerate() {
            let row = Row::new(y, i, &clip.items[i], start + row == ui.clip_selected);
            put(c, PAD - 6.0, y + 2.0, WIDTH - 2.0 * PAD + 12.0, ROW_H - 4.0, Part::ClipRow(row));
            y += ROW_H;
        }
        // Thanh cuộn mảnh khi danh sách dài hơn khung.
        if results.len() > ROWS {
            let list_h = ROWS as f32 * ROW_H;
            let h = (list_h * ROWS as f32 / results.len() as f32).max(24.0);
            let sy = y - list_h + (list_h - h) * start as f32 / (results.len() - ROWS) as f32;
            put(c, WIDTH - PAD / 2.0 - 2.0, sy, 3.0, h, Part::Scrollbar { y: sy, h });
        }
    }
    let hint = ui.clip_note.as_deref().unwrap_or("Enter to copy  ·  Delete to remove  ·  Esc to close");
    text(c, Text::center(hint, 11.0, if ui.clip_note.is_some() { accent() } else { DIM }, WIDTH / 2.0, y + 14.0));
    y + 26.0 + PAD - 6.0
}

/// Nút xoá hết lịch sử (giữ mục đã ghim); `confirm`: đang chờ bấm lần hai.
pub(super) fn clear_button(p: &mut PanelPainter, r: &mut Renderer, confirm: bool) {
    let (label, bg, fg) = if confirm {
        ("Press again to clear", RED, FG)
    } else if p.hovered(PanelHit::ClipClear) {
        ("Clear history", HOVER, FG)
    } else {
        ("Clear history", TILE, MUTED)
    };
    let w = p.measure(r, label, 12.0) + 22.0;
    let (x, y) = (WIDTH - PAD - w, PAD + 1.0);
    p.round_rect(x, y, w, 26.0, 13.0, bg);
    p.centered(r, label, 12.0, x + w / 2.0, y + 13.0, fg);
    p.button_on(confirm, x, y, w, 26.0, 13.0, PanelHit::ClipClear);
}

/// Ô tìm, chữ đang gõ và con trỏ.
pub(super) fn search_field(p: &mut PanelPainter, r: &mut Renderer, y: f32, query: &str) {
    let (fx, fw, fh) = (PAD, WIDTH - 2.0 * PAD, 34.0);
    p.round_rect(fx, y, fw, fh, 8.0, FIELD);
    let cy = y + fh / 2.0;
    p.centered(r, I_SEARCH, 14.0, fx + 16.0, cy, DIM);
    let tx = fx + 32.0;
    if query.is_empty() {
        p.text_mid(r, "Type to search", 13.0, tx, cy, DIM);
        p.round_rect(tx - 2.0, cy - 9.0, 1.5, 18.0, 0.0, accent());
    } else {
        let shown = p.fit_trimmed(r, query, 13.0, fw - 50.0);
        let w = p.text_mid(r, &shown, 13.0, tx, cy, FG);
        p.round_rect(tx + w + 1.0, cy - 9.0, 1.5, 18.0, 0.0, accent());
    }
}

/// Hai nút lọc: mọi mục / mục đã ghim.
pub(super) fn filter_chips(p: &mut PanelPainter, r: &mut Renderer, y: f32, starred: bool) {
    let mut x = PAD;
    for (label, on, hit) in [("All", !starred, PanelHit::ClipShowAll), ("Starred", starred, PanelHit::ClipShowStarred)] {
        let w = p.measure(r, label, 12.0) + 24.0;
        let (bg, fg) = match (on, p.hovered(hit)) {
            (true, _) => (accent(), on_accent()),
            (false, true) => (HOVER, FG),
            (false, false) => (TRACK, FG),
        };
        p.round_rect(x, y, w, 26.0, 13.0, bg);
        p.centered(r, label, 12.0, x + w / 2.0, y + 13.0, fg);
        p.button_on(on, x, y, w, 26.0, 13.0, hit);
        x += w + 6.0;
    }
}

/// Nút tròn nhỏ trên một dòng (ghim, mã QR, sửa, xoá).
fn row_button(p: &mut PanelPainter, r: &mut Renderer, x: f32, cy: f32, icon: &str, hit: PanelHit, on: bool) {
    let d = 26.0;
    let hovered = p.hovered(hit);
    if hovered {
        p.round_rect(x, cy - d / 2.0, d, d, d / 2.0, HOVER);
    }
    let color = if on { YELLOW } else if hovered { FG } else { MUTED };
    p.centered(r, icon, 13.0, x + d / 2.0, cy, color);
    p.button(x, cy - d / 2.0, d, d, d / 2.0, hit);
}

/// Một mục (thứ `i` trong lịch sử) ở hàng `y`: chữ (hai dòng đầu), tệp đã chép (tên, thư mục) hoặc
/// ảnh nhỏ; mục đầu là thứ đang trong clipboard.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    y: f32,
    i: usize,
    selected: bool,
    lines: (String, Option<String>),
    /// Ảnh nhỏ (mục là ảnh).
    thumb: Option<Arc<Icon>>,
    /// Mục là tệp đã chép.
    files: bool,
    starred: bool,
    /// Chữ thường: có nút mã QR và sửa.
    plain: bool,
}

impl Row {
    fn new(y: f32, i: usize, entry: &Entry, selected: bool) -> Self {
        let thumb = match (&entry.content, &entry.thumb) {
            (Content::Image { .. }, Some(thumb)) => Some(thumb.clone()),
            _ => None,
        };
        let files = !entry.files().is_empty();
        Self { y, i, selected, lines: entry.lines(), thumb, files, starred: entry.starred, plain: entry.is_text() && !files }
    }
}

pub(super) fn row_view(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, row: &Row) {
    let Row { y, i, selected, ref lines, ref thumb, files, starred, plain } = *row;
    let buttons = [PanelHit::ClipStar(i), PanelHit::ClipQr(i), PanelHit::ClipEdit(i), PanelHit::ClipDelete(i)];
    let (hit, del) = (PanelHit::ClipItem(i), PanelHit::ClipDelete(i));
    let hover = p.hovered(hit) || buttons.iter().any(|h| p.hovered(*h));
    let (x, w) = (PAD - 6.0, WIDTH - 2.0 * PAD + 12.0);
    if selected {
        p.round_rect(x, y + 2.0, w, ROW_H - 4.0, 10.0, SELECTED);
    } else if hover {
        p.round_rect(x, y + 2.0, w, ROW_H - 4.0, 10.0, ROW_HOVER);
    }
    let cy = y + ROW_H / 2.0;
    let mut tx = PAD + 4.0;
    if let Some(thumb) = thumb {
        p.image(thumb, tx, cy - THUMB / 2.0, THUMB, 6.0, if selected { SELECTED } else if hover { ROW_HOVER } else { ui_kit::palette::SURFACE });
        tx += THUMB + 10.0;
    } else if files {
        p.centered(r, lucide::FILE, 16.0, tx + 10.0, cy, MUTED);
        tx += 28.0;
    }
    // Bên phải: các nút khi rê chuột / đang chọn; không thì sao (đã ghim) và ✓ (đang trong clipboard).
    let right = WIDTH - PAD - 2.0;
    let d = 26.0;
    let text_end = if hover || selected {
        // Mã QR và sửa chỉ cho chữ thường (không cho ảnh, tệp đã chép).
        let mut bx = right - d;
        row_button(p, r, bx, cy, I_CLOSE, del, false);
        if plain {
            bx -= d + 2.0;
            row_button(p, r, bx, cy, lucide::PENCIL, PanelHit::ClipEdit(i), false);
            bx -= d + 2.0;
            row_button(p, r, bx, cy, lucide::QR_CODE, PanelHit::ClipQr(i), false);
        }
        bx -= d + 2.0;
        row_button(p, r, bx, cy, lucide::STAR, PanelHit::ClipStar(i), starred);
        bx - 6.0
    } else {
        let mut mx = right - 6.0;
        if i == 0 {
            p.right(r, I_CHECK, 13.0, mx, cy, accent());
            mx -= p.measure(r, I_CHECK, 13.0) + 8.0;
        }
        if starred {
            p.right(r, lucide::STAR, 12.0, mx, cy, YELLOW);
            mx -= p.measure(r, lucide::STAR, 12.0) + 8.0;
        }
        mx.min(right - d - 8.0)
    };
    let max = text_end - tx;
    let (first, second) = lines;
    let font: &mut Renderer = if i == 0 { &mut *b } else { &mut *r };
    let first = p.fit_trimmed(font, first, 13.0, max);
    match second {
        Some(second) => {
            p.text_mid(font, &first, 13.0, tx, cy - 8.0, FG);
            let second = p.fit_trimmed(r, second, 11.0, max);
            p.text_mid(r, &second, 11.0, tx, cy + 10.0, MUTED);
        }
        None => {
            p.text_mid(font, &first, 13.0, tx, cy, FG);
        }
    }
    p.region(x, y + 2.0, w, ROW_H - 4.0, hit);
}

/// Trang mã QR của mục `i`: mã đen trên nền trắng (máy quét cần vậy), chữ của mục, nút chép ra ảnh.
fn qr_page(c: &mut Nodes, clip: &History, i: usize, ui: &Ui, scale: f32) -> f32 {
    let mut y = header(c, "QR code", None, None);
    let Some((entry, Content::Text(text_))) = clip.items.get(i).map(|e| (e, &e.content)) else {
        text(c, Text::center("This item is gone", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        return y + 44.0 + PAD;
    };
    let Some(qr) = entry.qr().cloned() else {
        text(c, Text::center("Too long for a QR code", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        return y + 44.0 + PAD;
    };
    let side = qr_side(&qr, scale) as f32 / scale;
    put(c, 0.0, y, WIDTH, side + 1.0, Part::Qr { y, qr });
    y += side + 12.0;
    // Chữ của mục (hai dòng đầu).
    for line in text_.lines().filter(|l| !l.trim().is_empty()).take(2) {
        text(c, Text::center(line.trim(), 12.0, MUTED, WIDTH / 2.0, y + 8.0).trim(WIDTH - 2.0 * PAD));
        y += 18.0;
    }
    y += 8.0;
    put(c, PAD, y, WIDTH - 2.0 * PAD, 30.0, Part::QrCopy { y });
    y += 38.0;
    if let Some(note) = &ui.clip_note {
        text(c, Text::center(note.as_str(), 11.0, accent(), WIDTH / 2.0, y + 6.0));
        y += 18.0;
    }
    y + PAD
}

/// Cạnh mã QR, pixel thật: mỗi ô một số nguyên điểm ảnh cho nét, mã rộng chừng 240 pixel logic.
fn qr_side(qr: &Qr, scale: f32) -> u32 {
    qr_cell(qr, scale) * qr.full_size() as u32
}

fn qr_cell(qr: &Qr, scale: f32) -> u32 {
    ((240.0 * scale) / qr.full_size() as f32).floor().max(1.0) as u32
}

pub(super) fn qr_code(p: &mut PanelPainter, y: f32, qr: &Qr) {
    let k = p.scale;
    let (px, side) = (qr_cell(qr, k), qr_side(qr, k));
    let x0 = ((WIDTH * k - side as f32) / 2.0).round() as i32;
    let y0 = (y * k).round() as i32;
    p.canvas.fill_rect(x0, y0, side, side, [0xff, 0xff, 0xff]);
    for cy in 0..qr.size {
        for cx in 0..qr.size {
            if qr.dark(cx, cy) {
                let (mx, my) = ((cx + BORDER) as u32 * px, (cy + BORDER) as u32 * px);
                p.canvas.fill_rect(x0 + mx as i32, y0 + my as i32, px, px, [0, 0, 0]);
            }
        }
    }
}

/// Nút chép mã QR ra dạng ảnh.
pub(super) fn qr_copy(p: &mut PanelPainter, b: &mut Renderer, y: f32) {
    let label = "Copy as image";
    let w = p.measure(b, label, 12.0) + 28.0;
    let bx = (WIDTH - w) / 2.0;
    let bg = if p.hovered(PanelHit::ClipQrCopy) { HOVER } else { TILE };
    p.round_rect(bx, y, w, 30.0, 8.0, bg);
    p.centered(b, label, 12.0, bx + w / 2.0, y + 15.0, FG);
    p.button(bx, y, w, 30.0, 8.0, PanelHit::ClipQrCopy);
}

/// Trang sửa chữ: ô nhiều dòng (ngắt theo bề rộng), con trỏ, nút Cancel / Save.
fn edit_page(c: &mut Nodes, ed: &Editor) -> f32 {
    let mut y = header(c, "Edit", None, None);
    let field_h = EDIT_ROWS as f32 * EDIT_LINE + 16.0;
    put(c, PAD, y, WIDTH - 2.0 * PAD, field_h, Part::EditField { y, text: ed.text.clone(), cursor: ed.cursor });
    y += field_h + 8.0;
    text(c, Text::center("Enter to save  ·  Shift+Enter for a new line  ·  Esc to cancel", 11.0, DIM, WIDTH / 2.0, y + 8.0));
    y += 22.0;
    let bw = EDIT_BUTTON_W;
    put(c, WIDTH - PAD - 2.0 * bw - 8.0, y, 2.0 * bw + 8.0, 30.0, Part::EditButtons { y });
    y + 30.0 + PAD
}

const EDIT_BUTTON_W: f32 = 84.0;

/// Ô sửa: các dòng thấy được của `text`, con trỏ ở `cursor`.
pub(super) fn edit_field(p: &mut PanelPainter, r: &mut Renderer, y: f32, text: &str, cursor: usize) {
    let field_h = EDIT_ROWS as f32 * EDIT_LINE + 16.0;
    p.round_rect(PAD, y, WIDTH - 2.0 * PAD, field_h, 8.0, FIELD);
    let lines = edit_lines(r, p.scale, text);
    let current = line_of(&lines, cursor);
    // Dòng có con trỏ luôn thấy: cuộn khi con trỏ xuống quá khung.
    let first = current.saturating_sub(EDIT_ROWS - 1);
    let tx = PAD + 10.0;
    for (row, &(s, e)) in lines.iter().enumerate().skip(first).take(EDIT_ROWS) {
        let cy = y + 8.0 + (row - first) as f32 * EDIT_LINE + EDIT_LINE / 2.0;
        p.text_mid(r, &text[s..e], EDIT_SIZE, tx, cy, FG);
        if row == current {
            let cx = tx + p.measure(r, &text[s..cursor.clamp(s, e)], EDIT_SIZE);
            p.round_rect(cx, cy - 8.0, 1.5, 16.0, 0.0, accent());
        }
    }
}

/// Nút Cancel / Save của trang sửa.
pub(super) fn edit_buttons(p: &mut PanelPainter, b: &mut Renderer, y: f32) {
    let bw = EDIT_BUTTON_W;
    let save_x = WIDTH - PAD - bw;
    let cancel_x = save_x - 8.0 - bw;
    let cancel_bg = if p.hovered(PanelHit::ClipEditCancel) { HOVER } else { LINE };
    p.round_rect(cancel_x, y, bw, 30.0, 8.0, cancel_bg);
    p.centered(b, "Cancel", 12.0, cancel_x + bw / 2.0, y + 15.0, FG);
    p.button(cancel_x, y, bw, 30.0, 8.0, PanelHit::ClipEditCancel);
    p.round_rect(save_x, y, bw, 30.0, 8.0, accent());
    p.centered(b, "Save", 12.0, save_x + bw / 2.0, y + 15.0, on_accent());
    p.button_on(true, save_x, y, bw, 30.0, 8.0, PanelHit::ClipEditSave);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_stays_visible() {
        let mut ui = Ui::default();
        move_selection(&mut ui, 20, 9);
        assert_eq!((ui.clip_selected, ui.clip_scroll), (9, 2));
        move_selection(&mut ui, 20, -100);
        assert_eq!((ui.clip_selected, ui.clip_scroll), (0, 0));
        move_selection(&mut ui, 20, 100);
        assert_eq!((ui.clip_selected, ui.clip_scroll), (19, 12));
        scroll(&mut ui, 20, 5);
        assert_eq!(ui.clip_scroll, 12, "không cuộn quá cuối");
        scroll(&mut ui, 5, -1);
        assert_eq!(ui.clip_scroll, 0, "danh sách ngắn hơn khung: không cuộn");
        move_selection(&mut ui, 0, 1);
        assert_eq!((ui.clip_selected, ui.clip_scroll), (0, 0));
    }
}
