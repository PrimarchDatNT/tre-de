//! Khung cửa sổ đang mở ở cột trái của bảng gộp (`hub`): nhóm theo desktop (đang xem trước) rồi theo màn
//! hình phụ, mỗi dòng biểu tượng và tiêu đề. Gõ ở ô tìm app thì lọc luôn ở đây.
//!
//! Dựng từ state thành danh sách [`Part`] rồi chỉ vẽ lại phần đổi, như menu ứng dụng. Số phần chỉ theo
//! chiều cao khung (chỗ trống là phần không vẽ gì), nên lọc, cuộn không phải vẽ lại cả khung. `app` lo phím.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::HashMap;

use ui_kit::Icon;
use ui_kit::palette::{accent, DIM, FG, HOVER, LINE, MUTED, RAISE, ROW_HOVER, SELECTED};
use ui_kit::retained::{Node, NodePainter, Rect};

use crate::model::apps::{app_display_name, has_words};
use crate::ui::bar::Fonts;
use crate::ui::desktop_tabs::ICONS;

/// Bề rộng khung (pixel logic).
pub const WINS_W: f32 = 276.0;
/// Danh sách cách mép trên (ngang ô tìm app) và mép dưới khung chừng này.
const LIST_Y: f32 = 13.0;
const PAD_BOTTOM: f32 = 14.0;
const HEADER_H: f32 = 28.0;
const ROW_H: f32 = 38.0;
const ROW_X: f32 = 10.0;
const ROW_W: f32 = WINS_W - 2.0 * ROW_X;
const ICON: f32 = 20.0;
const CLOSE_D: f32 = 26.0;
/// Nút chuyển sang desktop khác, bên trái nút ×.
const MOVE_W: f32 = 22.0;
const MOVE_GAP: f32 = 3.0;

/// Chỗ bấm trong khung.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinHit {
    Row(u64),
    Close(u64),
    /// Chuyển cửa sổ sang desktop 1, 2 hoặc 3.
    Move(u64, u8),
}

/// Một nhóm cửa sổ.
#[derive(Clone, Debug, PartialEq)]
pub enum Group {
    Desk(u8),
    /// Màn hình phụ, tên cổng.
    Screen(String),
}

/// Một cửa sổ.
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub id: u64,
    /// Các desktop chuyển nó sang được.
    pub moves: Vec<u8>,
    pub app_id: String,
    pub name: String,
    pub title: String,
    pub minimized: bool,
    pub focused: bool,
}

/// Một mục của danh sách.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Header { group: Group, current: bool },
    Window(Win),
}

impl Item {
    fn height(&self) -> f32 {
        match self {
            Item::Header { .. } => HEADER_H,
            Item::Window(_) => ROW_H,
        }
    }

    pub fn window(&self) -> Option<&Win> {
        match self {
            Item::Window(w) => Some(w),
            Item::Header { .. } => None,
        }
    }
}

/// Danh sách theo `query`: desktop đang xem, các desktop còn lại, rồi từng màn hình phụ; mọi từ của `query`
/// (bỏ dấu) phải có trong tên app hay tiêu đề. Nhóm không còn cửa sổ nào thì không có đầu nhóm.
pub fn items(state: &ipc::State, names: &HashMap<String, String>, query: &str) -> Vec<Item> {
    let mut groups = vec![Group::Desk(state.desk)];
    groups.extend((1..=3).filter(|d| *d != state.desk).map(Group::Desk));
    for screen in state.side_windows().filter_map(|w| w.screen.as_ref()) {
        let group = Group::Screen(screen.clone());
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    let mut out = Vec::new();
    for group in groups {
        let mut header = Some(Item::Header { current: group == Group::Desk(state.desk), group: group.clone() });
        let here = state.windows.iter().filter(|w| match &group {
            Group::Desk(d) => w.screen.is_none() && w.desk == *d,
            Group::Screen(s) => w.screen.as_ref() == Some(s),
        });
        for w in here {
            let name = app_display_name(&w.app_id, names);
            if !has_words(&format!("{name} {}", w.title), query) {
                continue;
            }
            out.extend(header.take());
            out.push(Item::Window(Win {
                id: w.id,
                moves: w.moves(),
                app_id: w.app_id.clone(),
                name,
                title: w.title.clone(),
                minimized: w.minimized,
                focused: state.focused == Some(w.id),
            }));
        }
    }
    out
}

fn windows(items: &[Item]) -> impl Iterator<Item = (usize, &Win)> {
    items.iter().enumerate().filter_map(|(i, item)| Some((i, item.window()?)))
}

/// Chiều cao phần danh sách của khung cao `h`.
fn list_h(h: f32) -> f32 {
    h - LIST_Y - PAD_BOTTOM
}

/// Mục cuộn được xa nhất: từ đó tới cuối vừa khung.
fn max_scroll(items: &[Item], h: f32) -> usize {
    let mut used = 0.0;
    let mut first = items.len();
    while first > 0 && used + items[first - 1].height() <= list_h(h) {
        first -= 1;
        used += items[first].height();
    }
    first
}

/// Chỗ đang chọn và đang cuộn của khung.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    /// Cửa sổ đang chọn bằng bàn phím: mã, và thứ mấy trong các cửa sổ (đóng nó thì chọn cửa sổ vào chỗ đó).
    pub selected: Option<(u64, usize)>,
    /// Mục đầu tiên đang thấy.
    pub scroll: usize,
    pub hover: Option<WinHit>,
    /// Vị trí mục của cửa sổ đang chọn lần trước: nó dời chỗ thì cuộn theo.
    at: usize,
}

impl List {
    /// Theo danh sách mới. `active`: bàn phím đang ở khung, dòng đang chọn phải thấy khi nó đổi chỗ.
    pub fn sync(&mut self, items: &[Item], h: f32, active: bool) {
        let found = self.selected.and_then(|(id, pos)| {
            windows(items).enumerate().find(|(_, (_, w))| w.id == id).map(|(p, (i, w))| (w.id, p, i)).or_else(|| {
                let pos = pos.min(windows(items).count().checked_sub(1)?);
                windows(items).nth(pos).map(|(i, w)| (w.id, pos, i))
            })
        });
        let found = found.or_else(|| windows(items).next().map(|(i, w)| (w.id, 0, i)));
        let moved = found.is_some_and(|(id, _, i)| self.selected.is_none_or(|(old, _)| old != id) || self.at != i);
        self.selected = found.map(|(id, pos, _)| (id, pos));
        self.at = found.map_or(0, |(_, _, i)| i);
        self.scroll = self.scroll.min(max_scroll(items, h));
        if active && moved {
            self.reveal(items, h);
        }
    }

    /// Chọn cửa sổ thứ `pos` (quá cuối thì cửa sổ cuối) và cuộn cho thấy nó.
    pub fn select(&mut self, items: &[Item], pos: usize, h: f32) {
        let Some(last) = windows(items).count().checked_sub(1) else { return };
        let pos = pos.min(last);
        if let Some((i, w)) = windows(items).nth(pos) {
            (self.selected, self.at) = (Some((w.id, pos)), i);
            self.reveal(items, h);
        }
    }

    /// Cuộn vừa đủ để thấy dòng đang chọn, cả đầu nhóm ngay trên nó.
    pub fn reveal(&mut self, items: &[Item], h: f32) {
        let at = self.at;
        if at >= items.len() {
            return;
        }
        let top = if at > 0 && items[at - 1].window().is_none() { at - 1 } else { at };
        self.scroll = self.scroll.min(top);
        while self.scroll < at && items[self.scroll..=at].iter().map(Item::height).sum::<f32>() > list_h(h) {
            self.scroll += 1;
        }
    }

    /// Cuộn `delta` mục (bánh xe chuột).
    pub fn scroll_by(&mut self, items: &[Item], delta: i32, h: f32) {
        self.scroll = (self.scroll as i64 + delta as i64).clamp(0, max_scroll(items, h) as i64) as usize;
    }

    /// Các mục đang thấy trọn, kèm mép trên của mỗi mục trong khung.
    fn rows(&self, items: &[Item], h: f32) -> Vec<(usize, f32)> {
        let mut y = LIST_Y;
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate().skip(self.scroll) {
            // Đầu nhóm không đứng một mình ở đáy: phải còn chỗ cho dòng đầu của nó.
            let below = if item.window().is_none() { ROW_H } else { 0.0 };
            if y + item.height() + below > LIST_Y + list_h(h) {
                break;
            }
            out.push((i, y));
            y += item.height();
        }
        out
    }

    /// Thứ tự của cửa sổ đang thấy có tâm gần tầm `y` (của khung) nhất.
    pub fn nearest(&self, items: &[Item], y: f32, h: f32) -> Option<usize> {
        let far = |top: f32| (top + ROW_H / 2.0 - y).abs();
        let rows = self.rows(items, h);
        let (i, _) = rows.into_iter().filter(|(i, _)| items[*i].window().is_some()).min_by(|a, b| far(a.1).total_cmp(&far(b.1)))?;
        windows(items).position(|(j, _)| j == i)
    }
}

/// Một phần của khung.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Đường dọc ngăn với danh sách app.
    Line { h: f32 },
    Message { text: Option<&'static str>, cy: f32 },
    Scrollbar(Option<(f32, f32)>),
    Empty,
    Header { y: f32, group: Group, current: bool },
    Row(Row),
}

/// Một dòng cửa sổ.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    y: f32,
    id: u64,
    moves: Vec<u8>,
    name: String,
    title: String,
    minimized: bool,
    focused: bool,
    icon: Option<Icon>,
    /// Đang chọn bằng bàn phím (bàn phím ở khung này).
    selected: bool,
}

/// Dựng khung cao `h` thành danh sách phần. `active`: bàn phím đang ở đây; `searching`: đang lọc theo chữ.
pub fn compose(items: &[Item], list: &List, icons: &HashMap<String, Option<Icon>>, active: bool, searching: bool, h: f32) -> Vec<Node<Part>> {
    // Đầu nhóm là mục thấp nhất: khung không chứa được nhiều mục hơn chừng này.
    let slots = (list_h(h) / HEADER_H).max(0.0) as usize;
    let mut c = Vec::with_capacity(slots + 3);
    let mut put = |rect, props| c.push(Node { rect, props });
    put(Rect::new(WINS_W - 1.0, LIST_Y + 1.0, 1.0, h - 2.0 * (LIST_Y + 1.0)), Part::Line { h: h - 2.0 * (LIST_Y + 1.0) });
    let text = items.is_empty().then_some(if searching { "No matching windows" } else { "No open windows" });
    let cy = h / 2.0;
    put(Rect::new(0.0, cy - 13.0, WINS_W - 1.0, 26.0), Part::Message { text, cy });
    let rows = list.rows(items, h);
    let bar = (max_scroll(items, h) > 0).then(|| {
        let total: f32 = items.iter().map(Item::height).sum();
        let thumb = (list_h(h) * list_h(h) / total).max(24.0);
        (LIST_Y + (list_h(h) - thumb) * list.scroll as f32 / max_scroll(items, h) as f32, thumb)
    });
    put(Rect::new(WINS_W - 7.0, LIST_Y, 3.0, list_h(h)), Part::Scrollbar(bar));
    for slot in 0..slots {
        let Some(&(i, y)) = rows.get(slot) else {
            put(Rect::new(0.0, 0.0, 0.0, 0.0), Part::Empty);
            continue;
        };
        let part = match &items[i] {
            Item::Header { group, current } => Part::Header { y, group: group.clone(), current: *current },
            Item::Window(w) => Part::Row(Row {
                y,
                id: w.id,
                moves: w.moves.clone(),
                name: w.name.clone(),
                title: w.title.clone(),
                minimized: w.minimized,
                focused: w.focused,
                icon: icons.get(&w.app_id).cloned().flatten(),
                selected: active && list.selected.is_some_and(|(id, _)| id == w.id),
            }),
        };
        put(Rect::new(ROW_X, y, ROW_W, items[i].height()), part);
    }
    c
}

pub fn draw_part(fonts: &mut Fonts, p: &mut NodePainter<WinHit>, part: &Part) {
    let r = &mut fonts.regular;
    match part {
        Part::Line { h } => {
            let k = p.scale;
            let w = k.round().max(1.0);
            let x = (WINS_W * k).round() - w;
            let (y0, y1) = (((LIST_Y + 1.0) * k).round(), ((LIST_Y + 1.0 + h) * k).round());
            p.canvas.fill_rect(x as i32, y0 as i32, w as u32, (y1 - y0).max(0.0) as u32, LINE);
        }
        Part::Message { text: Some(msg), cy } => p.centered(r, msg, 13.0, WINS_W / 2.0, *cy, MUTED),
        Part::Scrollbar(Some((y, h))) => p.round_rect(WINS_W - 7.0, *y, 3.0, *h, 1.5, LINE),
        Part::Header { y, group, current } => {
            let cy = y + HEADER_H / 2.0;
            let (icon, label) = match group {
                Group::Desk(d) => (ICONS[(*d as usize).clamp(1, 3) - 1], format!("Desktop {d}")),
                Group::Screen(port) => (ui_kit::lucide::MONITOR, port.clone()),
            };
            let color = if *current { accent() } else { DIM };
            p.centered(r, icon, 12.0, ROW_X + 14.0, cy, color);
            let label = p.fit_trimmed(r, &label, 11.0, ROW_W - 34.0);
            p.text_mid(r, &label, 11.0, ROW_X + 26.0, cy, color);
        }
        Part::Row(row) => draw_row(fonts, p, row),
        Part::Message { text: None, .. } | Part::Scrollbar(None) | Part::Empty => {}
    }
}

fn draw_row(fonts: &mut Fonts, p: &mut NodePainter<WinHit>, row: &Row) {
    let r = &mut fonts.regular;
    let Row { y, id, ref moves, ref name, ref title, minimized, focused, ref icon, selected } = *row;
    let (hit, close) = (WinHit::Row(id), WinHit::Close(id));
    let on_close = p.hovered(close);
    let on_move = moves.iter().copied().find(|d| p.hovered(WinHit::Move(id, *d)));
    let hover = p.hovered(hit) || on_close || on_move.is_some();
    if selected {
        p.round_rect(ROW_X, y + 2.0, ROW_W, ROW_H - 4.0, 8.0, SELECTED);
    } else if hover {
        p.round_rect(ROW_X, y + 2.0, ROW_W, ROW_H - 4.0, 8.0, ROW_HOVER);
    }
    let cy = y + ROW_H / 2.0;
    let ix = ROW_X + 8.0;
    match icon {
        Some(icon) => p.icon(icon, ix, cy - ICON / 2.0, ICON),
        None => {
            let letter: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
            p.round_rect(ix, cy - ICON / 2.0, ICON, ICON, 5.0, RAISE);
            p.centered(r, &letter, 11.0, ix + ICON / 2.0, cy, FG);
        }
    }
    let mut end = ROW_X + ROW_W - 8.0;
    if hover || selected {
        let bx = ROW_X + ROW_W - 4.0 - CLOSE_D;
        if on_close {
            p.round_rect(bx, cy - CLOSE_D / 2.0, CLOSE_D, CLOSE_D, CLOSE_D / 2.0, HOVER);
        }
        p.centered(r, ui_kit::lucide::X, 13.0, bx + CLOSE_D / 2.0, cy, if on_close { FG } else { MUTED });
        // Thêm trước vùng của dòng: nút × và các nút số được ưu tiên.
        p.region(bx, cy - CLOSE_D / 2.0, CLOSE_D, CLOSE_D, close);
        end = bx;
        for &d in moves.iter().rev() {
            end -= MOVE_W + MOVE_GAP;
            let on = on_move == Some(d);
            p.round_rect(end, cy - MOVE_W / 2.0, MOVE_W, MOVE_W, 6.0, if on { HOVER } else { RAISE });
            p.centered(r, &d.to_string(), 11.0, end + MOVE_W / 2.0, cy, if on { FG } else { MUTED });
            p.region(end - MOVE_GAP / 2.0, cy - CLOSE_D / 2.0, MOVE_W + MOVE_GAP, CLOSE_D, WinHit::Move(id, d));
        }
        end -= 6.0;
    }
    let tx = ix + ICON + 10.0;
    let text = if title.is_empty() { name } else { title };
    let text = p.fit_trimmed(r, text, 13.0, end - tx);
    p.text_mid(r, &text, 13.0, tx, cy, if minimized { DIM } else { FG });
    if focused {
        p.round_rect(ROW_X + 2.0, cy - 8.0, 3.0, 16.0, 1.5, accent());
    }
    p.region(ROW_X, y + 2.0, ROW_W, ROW_H - 4.0, hit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use textrender::Canvas;
    use ui_kit::palette::SURFACE;
    use ui_kit::retained::{Frame, PixelRect};

    fn win(id: u64, desk: u8, title: &str, app_id: &str, screen: Option<&str>) -> ipc::WindowInfo {
        ipc::WindowInfo { id, title: title.into(), app_id: app_id.into(), desk, minimized: false, floating: false, pid: None, screen: screen.map(Into::into) }
    }

    fn state(windows: Vec<ipc::WindowInfo>) -> ipc::State {
        ipc::State { desk: 2, windows, ..Default::default() }
    }

    /// Đầu nhóm ghi tên nhóm, cửa sổ ghi mã.
    fn names_of(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                Item::Header { group: Group::Desk(d), .. } => format!("D{d}"),
                Item::Header { group: Group::Screen(s), .. } => s.clone(),
                Item::Window(w) => w.id.to_string(),
            })
            .collect()
    }

    #[test]
    fn groups_current_desk_first_then_screens() {
        let s = state(vec![
            win(1, 1, "a", "foot", None),
            win(2, 2, "b", "foot", None),
            win(3, 0, "c", "vlc", Some("HDMI-A-1")),
            win(4, 2, "d", "foot", None),
        ]);
        let found = items(&s, &HashMap::new(), "");
        assert_eq!(names_of(&found), ["D2", "2", "4", "D1", "1", "HDMI-A-1", "3"], "desktop 3 trống thì không có đầu nhóm");
        assert!(matches!(found[0], Item::Header { current: true, .. }));
        assert!(matches!(found[3], Item::Header { current: false, .. }));
    }

    #[test]
    fn search_needs_every_word_without_diacritics() {
        let s = state(vec![
            win(1, 1, "Ghi chú họp Đà Nẵng", "org.gnome.TextEditor", None),
            win(2, 2, "Trang chủ", "firefox", None),
        ]);
        let names = HashMap::from([("firefox".to_string(), "Firefox".to_string())]);
        assert_eq!(names_of(&items(&s, &names, "da  NANG")), ["D1", "1"]);
        assert_eq!(names_of(&items(&s, &names, "fire chu")), ["D2", "2"], "tên app và tiêu đề đều tính");
        assert!(items(&s, &names, "nang firefox").is_empty(), "thiếu một từ là không khớp");
    }

    fn many(n: u64) -> ipc::State {
        state((1..=n).map(|i| win(i, if i <= n / 2 { 2 } else { 3 }, "t", "foot", None)).collect())
    }

    #[test]
    fn closing_the_selected_window_selects_its_place() {
        let mut s = many(4);
        let mut list = List::default();
        list.select(&items(&s, &HashMap::new(), ""), 1, 500.0);
        assert_eq!(list.selected, Some((2, 1)));
        s.windows.remove(1);
        list.sync(&items(&s, &HashMap::new(), ""), 500.0, true);
        assert_eq!(list.selected, Some((3, 1)), "cửa sổ vào đúng chỗ, dù ở nhóm khác");
        s.windows.pop();
        s.windows.pop();
        list.sync(&items(&s, &HashMap::new(), ""), 500.0, true);
        assert_eq!(list.selected, Some((1, 0)), "hết chỗ thì cửa sổ cuối");
        s.windows.clear();
        list.sync(&items(&s, &HashMap::new(), ""), 500.0, true);
        assert_eq!(list.selected, None);
    }

    fn visible(list: &List, items: &[Item], h: f32) -> std::ops::Range<usize> {
        list.scroll..list.scroll + list.rows(items, h).len()
    }

    #[test]
    fn scrolling_keeps_the_selection_visible() {
        let all = items(&many(20), &HashMap::new(), "");
        let h = 200.0;
        let mut list = List::default();
        for pos in (0..20).chain((0..20).rev()) {
            list.select(&all, pos, h);
            let at = windows(&all).nth(pos).unwrap().0;
            let seen = visible(&list, &all, h);
            assert!(seen.contains(&at), "cửa sổ {pos}: thấy {seen:?}");
            // Dòng đầu nhóm đang chọn thì thấy cả đầu nhóm.
            assert!(all[at - 1].window().is_some() || seen.contains(&(at - 1)), "cửa sổ {pos}: {seen:?}");
        }
        assert_eq!(list.scroll, 0);
        list.scroll_by(&all, 100, h);
        assert_eq!(visible(&list, &all, h).end, all.len(), "không cuộn quá cuối");
        let scroll = list.scroll;
        list.sync(&all, h, true);
        assert_eq!(list.scroll, scroll, "lăn chuột xa dòng đang chọn thì không bị kéo về");
    }

    /// Số phần chỉ theo chiều cao khung: đóng cửa sổ, lọc không làm vẽ lại cả khung.
    #[test]
    fn node_count_follows_the_height_only() {
        let count = |windows: u64| compose(&items(&many(windows), &HashMap::new(), ""), &List::default(), &HashMap::new(), false, false, 500.0).len();
        assert_eq!(count(0), count(1));
        assert_eq!(count(0), count(40));
    }

    /// Rê tới dòng nào thì dòng đó có nút sang các desktop khác desktop đang chứa nó; màn hình phụ thì cả ba; cửa sổ nổi
    /// (tre-taskman) không theo desktop nào nên không có.
    #[test]
    fn hovered_row_offers_the_other_desktops() {
        let Some(mut fonts) = Fonts::load() else { return };
        let floating = ipc::WindowInfo { floating: true, ..win(3, 2, "c", "tre-taskman", None) };
        let s = state(vec![win(1, 2, "a", "foot", None), win(2, 0, "b", "vlc", Some("HDMI-A-1")), floating]);
        let all = items(&s, &HashMap::new(), "");
        let mut moves = |hover: Option<WinHit>| -> Vec<WinHit> {
            let nodes = compose(&all, &List::default(), &HashMap::new(), false, false, 500.0);
            let frame = Frame::new(nodes, (WINS_W as u32, 500), 1.0, SURFACE, hover, |p, part| draw_part(&mut fonts, p, part));
            let mut found: Vec<_> = frame.regions().iter().map(|r| r.hit).filter(|h| matches!(h, WinHit::Move(..))).collect();
            found.sort_by_key(|h| format!("{h:?}"));
            found
        };
        assert_eq!(moves(None), []);
        assert_eq!(moves(Some(WinHit::Row(1))), [WinHit::Move(1, 1), WinHit::Move(1, 3)]);
        assert_eq!(moves(Some(WinHit::Move(1, 3))), [WinHit::Move(1, 1), WinHit::Move(1, 3)], "rê trên nút thì nút không biến mất");
        assert_eq!(moves(Some(WinHit::Row(2))), [1, 2, 3].map(|d| WinHit::Move(2, d)));
        assert_eq!(moves(Some(WinHit::Row(3))), []);
    }

    #[test]
    fn parts_draw_inside_their_rect() {
        let Some(mut fonts) = Fonts::load() else { return };
        let mut s = many(20);
        s.windows[0].title = "Một tiêu đề cửa sổ rất dài không thể vừa một dòng của khung này được".into();
        s.windows.push(win(30, 0, "", "vlc", Some("HDMI-A-1-tên-cổng-rất-dài-không-vừa-được-khung-này-đâu")));
        s.focused = Some(1);
        let icon = Icon { w: 4, h: 4, rgba: [9, 200, 90, 255].repeat(16) };
        let icons = HashMap::from([("vlc".to_string(), Some(icon))]);
        let h = 547.0;
        let all = items(&s, &HashMap::new(), "");
        let mut lists = [List::default(), List::default()];
        lists[0].select(&all, 0, h);
        lists[1].select(&all, 20, h);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let size = ((WINS_W * scale).round() as u32, (h * scale).round() as u32);
            for (list, items) in lists.iter().map(|l| (l, &all[..])).chain([(&lists[0], &[][..])]) {
                for node in compose(items, list, &icons, true, true, h) {
                    let px = PixelRect::cover(node.rect, scale, size.0, size.1);
                    let mut spots = vec![None, Some(WinHit::Row(1)), Some(WinHit::Close(1))];
                    if let Part::Row(row) = &node.props {
                        spots.extend([WinHit::Row(row.id), WinHit::Close(row.id), WinHit::Move(row.id, 1), WinHit::Move(row.id, 3)].map(Some));
                    }
                    for hover in spots {
                        let alone = Frame::new(vec![node.clone()], size, scale, SURFACE, hover, |p, part| draw_part(&mut fonts, p, part));
                        let canvas: &Canvas = &alone.canvas;
                        for (i, pixel) in canvas.pixels.chunks(3).enumerate() {
                            let (x, y) = ((i as u32 % size.0) as i32, (i as u32 / size.0) as i32);
                            assert!(px.contains(x, y) || pixel == SURFACE, "tỉ lệ {scale}: {:?} vẽ ra ngoài {px:?} tại ({x}, {y})", node.props);
                        }
                    }
                }
            }
        }
    }
}
