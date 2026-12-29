//! Menu của một tab cửa sổ (bấm phải vào tab, kể cả tab chỉ còn biểu tượng), như menu của thanh tác
//! vụ KDE: tên app, PID và tiêu đề cửa sổ (đọc được cả khi tab đã thu gọn), chuyển sang desktop
//! khác, thu nhỏ (cửa sổ tự do ở Desktop 3 hay trên màn hình phụ), đóng, đóng mọi cửa sổ của app.

use textrender::Renderer;
use ui_kit::palette::{DIM, FG, MUTED, RAISE, RED, ROW_HOVER};

use super::*;

const ROW_H: f32 = 32.0;
const PAD_M: f32 = 8.0;
const ICON: f32 = 20.0;

/// Biểu tượng kiểu xếp cửa sổ của từng desktop (như nút desktop trên thanh bar).
fn desk_icon(desk: u8) -> &'static str {
    match desk {
        1 => lucide::APP_WINDOW,
        2 => lucide::COLUMNS_2,
        _ => lucide::COPY,
    }
}

pub(super) fn tab_menu(c: &mut Nodes, extra: &Extra, ui: &Ui) -> f32 {
    let w = MENU_WIDTH;
    let Some(win) = ui.tab_menu.and_then(|id| extra.state.windows.iter().find(|w| w.id == id)) else {
        text(c, Text::center("This window is gone", 12.0, MUTED, w / 2.0, PAD_M + 20.0));
        return PAD_M + 44.0;
    };
    let name = crate::model::apps::app_display_name(&win.app_id, extra.names);
    // Đầu menu: biểu tượng, tên app · PID, tiêu đề cửa sổ (hai dòng giữa `y + 18`).
    let mut y = PAD_M + 4.0;
    let head = Head {
        y,
        head: match win.pid {
            Some(pid) => format!("{name} · {pid}"),
            None => name.clone(),
        },
        title: win.title.clone(),
        icon: extra.icons.get(&win.app_id).cloned().flatten(),
        name: name.clone(),
    };
    put(c, 0.0, y - 2.0, FULL, 40.0, Part::TabHead(head));
    y += 40.0;
    line_at(c, PAD_M, y, MENU_WIDTH - 2.0 * PAD_M);
    y += 6.0;
    // Chuyển sang desktop khác (cửa sổ màn hình phụ có `desk` 0: cả ba desktop của màn hình chính);
    // thu nhỏ (chỉ cửa sổ tự do: Desktop 3, màn hình phụ, lớp nổi).
    let top = y;
    for desk in win.moves() {
        y = row_node(c, y, desk_icon(desk), format!("Move to Desktop {desk}"), TabAction::MoveTo(desk), FG);
    }
    if minimizable(win) {
        y = row_node(c, y, lucide::MINUS, "Minimize".into(), TabAction::Minimize, FG);
    }
    if y > top {
        y += 2.0;
        line_at(c, PAD_M, y, MENU_WIDTH - 2.0 * PAD_M);
        y += 6.0;
    }
    y = row_node(c, y, lucide::X, "Close".into(), TabAction::Close, RED);
    let same = extra.state.windows.iter().filter(|w| w.app_id == win.app_id).count();
    if same > 1 {
        y = row_node(c, y, lucide::X, format!("Close all {same} {name} windows"), TabAction::CloseApp, RED);
    }
    y + PAD_M
}

/// Đầu menu ở hàng `y`: biểu tượng (không có thì chữ cái đầu của `name`), "tên app · PID", tiêu đề.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    y: f32,
    name: String,
    head: String,
    title: String,
    icon: Option<ui_kit::Icon>,
}

pub(super) fn head(p: &mut PanelPainter, r: &mut Renderer, b: &mut Renderer, h: &Head) {
    let w = MENU_WIDTH;
    let ix = PAD_M + 6.0;
    let cy = h.y + 18.0;
    match &h.icon {
        Some(icon) => p.icon(icon, ix, cy - ICON / 2.0, ICON),
        None => {
            let letter: String = h.name.chars().next().unwrap_or('?').to_uppercase().collect();
            p.round_rect(ix, cy - ICON / 2.0, ICON, ICON, 5.0, RAISE);
            p.centered(r, &letter, 11.0, ix + ICON / 2.0, cy, FG);
        }
    }
    let tx = ix + ICON + 10.0;
    let max = w - tx - PAD_M - 4.0;
    let head = p.fit_trimmed(b, &h.head, 13.0, max);
    if h.title.is_empty() {
        p.text_mid(b, &head, 13.0, tx, cy, FG);
    } else {
        p.text_mid(b, &head, 13.0, tx, cy - 8.0, FG);
        let title = p.fit_trimmed(r, &h.title, 11.0, max);
        p.text_mid(r, &title, 11.0, tx, cy + 10.0, MUTED);
    }
}

/// Cửa sổ tự do (Desktop 3, màn hình phụ, lớp nổi) đang hiện thì thu nhỏ được.
fn minimizable(win: &ipc::WindowInfo) -> bool {
    (win.desk == 3 || win.screen.is_some() || win.floating) && !win.minimized
}

/// Một mục ở hàng `y`: biểu tượng và chữ; rê chuột thì tô nền (mục đóng thì chữ đỏ).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    y: f32,
    icon: &'static str,
    label: String,
    action: TabAction,
    hover_color: Rgb,
}

fn row_node(c: &mut Nodes, y: f32, icon: &'static str, label: String, action: TabAction, hover_color: Rgb) -> f32 {
    put(c, PAD_M - 2.0, y, MENU_WIDTH - 2.0 * PAD_M + 4.0, ROW_H, Part::TabRow(Row { y, icon, label, action, hover_color }));
    y + ROW_H
}

pub(super) fn row(p: &mut PanelPainter, r: &mut Renderer, row: &Row) {
    let Row { y, icon, ref label, action, hover_color } = *row;
    let hit = PanelHit::TabMenu(action);
    let hovered = p.hovered(hit);
    let (x, w) = (PAD_M - 2.0, MENU_WIDTH - 2.0 * PAD_M + 4.0);
    if hovered {
        p.round_rect(x, y, w, ROW_H, 8.0, ROW_HOVER);
    }
    let cy = y + ROW_H / 2.0;
    let color = if hovered { hover_color } else { FG };
    p.centered(r, icon, 13.0, PAD_M + 14.0, cy, if hovered { hover_color } else { DIM });
    let label = p.fit_trimmed(r, label, 13.0, MENU_WIDTH - PAD_M - 38.0 - PAD_M);
    p.text_mid(r, &label, 13.0, PAD_M + 32.0, cy, color);
    p.button(x, y, w, ROW_H, 8.0, hit);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_and_side_windows_can_minimize() {
        let w = |desk, screen: Option<&str>, minimized| ipc::WindowInfo {
            id: 1,
            title: String::new(),
            app_id: "a".into(),
            desk,
            minimized,
            floating: false,
            pid: None,
            screen: screen.map(Into::into),
        };
        assert!(minimizable(&w(3, None, false)));
        assert!(minimizable(&w(0, Some("HDMI-A-1"), false)));
        assert!(!minimizable(&w(0, Some("HDMI-A-1"), true)), "đã thu nhỏ");
        assert!(!minimizable(&w(1, None, false)) && !minimizable(&w(2, None, false)));
        assert!(minimizable(&ipc::WindowInfo { floating: true, ..w(1, None, false) }), "lớp nổi");
    }
}
