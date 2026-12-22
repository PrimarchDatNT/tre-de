//! Trang Windows: mọi cửa sổ trên dải tab (bấm phải vào nút `‹ N` / `N ›` của dải tab khi thanh bar
//! hết chỗ), cùng thứ tự: của desktop đang xem, rồi của từng màn hình phụ (đầu nhóm ghi tên cổng).
//! Mỗi dòng: biểu tượng, tên app, tiêu đề cửa sổ, PID; bấm để chuyển tới, nút × để đóng.

use std::collections::HashMap;

use textrender::Renderer;
use ui_kit::Icon;
use ui_kit::palette::{accent, DIM, FG, HOVER, MUTED, RAISE, ROW_HOVER, SELECTED};

use super::*;

const ROW_H: f32 = 44.0;
const ICON: f32 = 22.0;
/// Hiện tối đa chừng này dòng (bảng không dài quá màn hình).
const MAX_ROWS: usize = 18;

pub(super) fn windows_page(
    c: &mut Nodes,
    state: &ipc::State,
    names: &HashMap<String, String>,
    icons: &HashMap<String, Option<Icon>>,
) -> f32 {
    let mut y = header(c, format!("Desktop {} windows", state.desk), None, None);
    let crate::ui::bar::Strip { wins, groups } = crate::ui::bar::strip(state);
    let desk_windows = groups.first().copied().unwrap_or(wins.len());
    if desk_windows == 0 {
        text(c, Text::center("No windows on this desktop", 12.0, MUTED, WIDTH / 2.0, y + 20.0));
        y += 44.0;
        if wins.is_empty() {
            return y + PAD;
        }
    }
    for (i, win) in wins.iter().enumerate().take(MAX_ROWS) {
        if groups.contains(&i) {
            // Biểu tượng 12 px và chữ 11 px giữa `y + 16`.
            put(c, 0.0, y, FULL, LABEL_H, Part::ScreenLabel { y, screen: win.screen.clone().unwrap_or_default() });
            y += LABEL_H;
        }
        let row = Row {
            y,
            id: win.id,
            name: crate::model::apps::app_display_name(&win.app_id, names),
            title: win.title.clone(),
            pid: win.pid,
            minimized: win.minimized,
            focused: state.focused == Some(win.id),
            icon: icons.get(&win.app_id).cloned().flatten(),
        };
        put(c, PAD - 6.0, y + 2.0, WIDTH - 2.0 * PAD + 12.0, ROW_H - 4.0, Part::WindowRow(row));
        y += ROW_H;
    }
    if wins.len() > MAX_ROWS {
        let more = format!("…and {} more (Alt+Tab to reach them)", wins.len() - MAX_ROWS);
        text(c, Text::center(more, 11.0, DIM, WIDTH / 2.0, y + 12.0));
        y += 24.0;
    }
    y + PAD - 4.0
}

/// Một cửa sổ ở hàng `y`: biểu tượng (không có thì chữ cái đầu của `name`), tên app, tiêu đề, PID;
/// nút × khi rê chuột.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    y: f32,
    id: u64,
    name: String,
    title: String,
    pid: Option<u32>,
    minimized: bool,
    focused: bool,
    icon: Option<Icon>,
}

pub(super) fn window_row(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, row: &Row) {
    let Row { y, id, ref name, ref title, pid, minimized, focused, ref icon } = *row;
    let (hit, close) = (PanelHit::Window(id), PanelHit::WindowClose(id));
    let hover = p.hovered(hit) || p.hovered(close);
    let (x, w) = (PAD - 6.0, WIDTH - 2.0 * PAD + 12.0);
    if focused {
        p.round_rect(x, y + 2.0, w, ROW_H - 4.0, 10.0, SELECTED);
    } else if hover {
        p.round_rect(x, y + 2.0, w, ROW_H - 4.0, 10.0, ROW_HOVER);
    }
    let cy = y + ROW_H / 2.0;
    let ix = PAD + 2.0;
    match icon {
        Some(icon) => p.icon(icon, ix, cy - ICON / 2.0, ICON),
        None => {
            let letter: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
            p.round_rect(ix, cy - ICON / 2.0, ICON, ICON, 5.0, RAISE);
            p.centered(r, &letter, 12.0, ix + ICON / 2.0, cy, FG);
        }
    }
    // Bên phải: nút × khi rê chuột, không thì PID.
    let right = WIDTH - PAD - 2.0;
    let d = 26.0;
    let text_end = if hover {
        let bx = right - d;
        if p.hovered(close) {
            p.round_rect(bx, cy - d / 2.0, d, d, d / 2.0, HOVER);
        }
        let color = if p.hovered(close) { FG } else { MUTED };
        p.centered(r, ui_kit::lucide::X, 13.0, bx + d / 2.0, cy, color);
        p.button(bx, cy - d / 2.0, d, d, d / 2.0, close);
        bx - 6.0
    } else if let Some(pid) = pid {
        let label = pid.to_string();
        let lw = p.measure(r, &label, 10.0);
        p.right(r, &label, 10.0, right, cy, DIM);
        right - lw - 10.0
    } else {
        right
    };
    let tx = ix + ICON + 10.0;
    let max = text_end - tx;
    let font: &mut Renderer = if focused { &mut *b } else { &mut *r };
    let first = p.fit_trimmed(font, name, 13.0, max);
    let color = if minimized { DIM } else { FG };
    if title.is_empty() {
        p.text_mid(font, &first, 13.0, tx, cy, color);
    } else {
        p.text_mid(font, &first, 13.0, tx, cy - 8.0, color);
        let title = p.fit_trimmed(r, title, 11.0, max);
        p.text_mid(r, &title, 11.0, tx, cy + 10.0, MUTED);
    }
    if focused {
        p.round_rect(x + 2.0, cy - 8.0, 3.0, 16.0, 1.5, accent());
    }
    p.region(x, y + 2.0, w, ROW_H - 4.0, hit);
}

const LABEL_H: f32 = 28.0;

/// Đầu nhóm cửa sổ của một màn hình phụ: biểu tượng màn hình và tên cổng, mờ.
pub(super) fn screen_label(p: &mut PanelPainter, r: &mut Renderer, y: f32, screen: &str) {
    let cy = y + 16.0;
    p.centered(r, ui_kit::lucide::MONITOR, 12.0, PAD + 8.0, cy, DIM);
    p.text_mid(r, screen, 11.0, PAD + 22.0, cy, DIM);
}
