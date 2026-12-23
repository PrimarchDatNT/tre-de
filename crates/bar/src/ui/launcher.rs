//! Menu ứng dụng: ô tìm kiếm ở trên, danh sách app (biểu tượng, tên, loại app) bên dưới. Gõ để lọc,
//! mũi tên để chọn, Enter để mở. Cũng là nửa trái của bảng gộp khi không có thanh bar (`hub`), khi đó
//! rộng và nhiều dòng hơn.
//!
//! Dựng từ state thành danh sách [`Part`] rồi chỉ vẽ lại phần đổi, như trung tâm điều khiển: đi một
//! dòng bằng mũi tên chỉ vẽ lại hai dòng. Số phần không đổi theo số app tìm thấy (dòng trống là một phần
//! không vẽ gì), nên gõ để lọc cũng không phải vẽ lại cả bảng. `app` lo bề mặt và phím.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use textrender::Rgb;
use ui_kit::Icon;
use ui_kit::palette::{accent, DIM, FG, FIELD, LINE, MUTED, ROW_HOVER, SELECTED, SURFACE, TRACK};
use ui_kit::retained::{Damage, Node, NodePainter, Rect};

use crate::model::apps::{App, has_words, search};
use crate::ui::bar::Fonts;

/// Cỡ của menu khi có thanh bar (pixel logic).
pub const WIDTH: f32 = 560.0;
pub const PAD: f32 = 12.0;
const SEARCH_H: f32 = 44.0;
const ROW_H: f32 = 52.0;
/// Số dòng app thấy cùng lúc khi có thanh bar.
pub const ROWS: usize = 7;
const LIST_Y: f32 = PAD + SEARCH_H + 8.0;
pub const HEIGHT: f32 = height(ROWS);
pub const RADIUS: f32 = 16.0;
/// Cỡ biểu tượng app.
pub const ICON: f32 = 32.0;

use crate::ui::glyphs::I_SEARCH;

/// Chiều cao của menu có `rows` dòng app.
pub const fn height(rows: usize) -> f32 {
    LIST_Y + rows as f32 * ROW_H + PAD
}

/// Số dòng app nhiều nhất mà menu cao không quá `h`.
pub fn rows_in(h: f32) -> usize {
    (((h - LIST_Y - PAD) / ROW_H).floor() as usize).max(1)
}

/// Biểu tượng app đã đọc, theo tên (`None`: không tìm thấy).
pub type Icons = HashMap<String, Option<Arc<Icon>>>;

/// Trạng thái của menu đang mở.
#[derive(Debug, PartialEq)]
pub struct Launcher {
    pub query: String,
    /// Chỉ số trong danh sách app, theo thứ tự hiện.
    pub results: Vec<usize>,
    /// Vị trí đang chọn trong `results`.
    pub selected: usize,
    /// Dòng đầu tiên đang thấy.
    pub scroll: usize,
    /// Vị trí con trỏ chuột đang rê lên.
    pub hover: Option<usize>,
    /// Số dòng thấy cùng lúc.
    pub rows: usize,
    /// Chữ tìm cũng lọc khung cửa sổ của bảng gộp: ô tìm kiếm ghi vậy.
    pub windows: bool,
}

impl Default for Launcher {
    fn default() -> Self {
        Self { query: String::new(), results: Vec::new(), selected: 0, scroll: 0, hover: None, rows: ROWS, windows: false }
    }
}

impl Launcher {
    /// Lọc lại theo từ khoá hiện tại; chọn app khớp nhất.
    pub fn refresh(&mut self, apps: &[App], counts: &HashMap<String, u32>) {
        self.results = search(apps, &self.query, counts);
        self.selected = 0;
        self.scroll = 0;
        self.hover = None;
    }

    /// App đang chọn có đủ chữ đang tìm trong tên. Không thì nó chỉ khớp mờ (mô tả, gõ tắt): cửa sổ có đúng
    /// chữ đó đáng mở hơn.
    pub fn named(&self, apps: &[App]) -> bool {
        self.results.get(self.selected).is_some_and(|&i| has_words(&apps[i].name, &self.query))
    }

    /// Chọn lên/xuống `delta` dòng, cuộn theo để luôn thấy dòng đang chọn.
    pub fn move_by(&mut self, delta: i32) {
        let Some(last) = self.results.len().checked_sub(1) else { return };
        self.selected = (self.selected as i64 + delta as i64).clamp(0, last as i64) as usize;
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + self.rows {
            self.scroll = self.selected + 1 - self.rows;
        }
    }

    /// Đổi số dòng thấy cùng lúc: dòng đang chọn vẫn thấy, không hở cuối danh sách.
    pub fn set_rows(&mut self, rows: usize) {
        self.rows = rows;
        self.move_by(0);
        self.scroll_by(0);
    }

    /// Cuộn danh sách `delta` dòng (bánh xe chuột).
    pub fn scroll_by(&mut self, delta: i32) {
        let max = self.results.len().saturating_sub(self.rows);
        self.scroll = (self.scroll as i64 + delta as i64).clamp(0, max as i64) as usize;
    }

    /// Các vị trí trong `results` đang thấy.
    pub fn visible(&self) -> Range<usize> {
        self.scroll..(self.scroll + self.rows).min(self.results.len())
    }

    /// Vị trí trong `results` ở toạ độ `y` (pixel logic) của bảng.
    pub fn row_at(&self, y: f32) -> Option<usize> {
        if y < LIST_Y {
            return None;
        }
        let i = self.scroll + ((y - LIST_Y) / ROW_H) as usize;
        self.visible().contains(&i).then_some(i)
    }

    /// Tâm (theo chiều dọc) của dòng đang chọn, nếu nó đang thấy.
    pub fn selected_y(&self) -> Option<f32> {
        self.visible().contains(&self.selected).then(|| LIST_Y + ((self.selected - self.scroll) as f32 + 0.5) * ROW_H)
    }
}

/// Một phần của menu: mang mọi thứ hàm vẽ của nó đọc, trừ bề rộng menu (đổi bề rộng là đổi cỡ ảnh, vẽ
/// lại cả).
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Ô tìm kiếm; `active`: bàn phím đang ở đây (có con trỏ nhập).
    Search { query: String, active: bool, windows: bool },
    /// Lời báo giữa danh sách khi không có dòng nào.
    Message { text: Option<&'static str>, cy: f32 },
    Row(Option<Row>),
    /// Thanh cuộn mảnh khi danh sách dài hơn khung: chỗ bắt đầu, chiều cao.
    Scrollbar(Option<(f32, f32)>),
}

/// Một dòng app.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    y: f32,
    name: String,
    sub: String,
    icon: Option<Arc<Icon>>,
    bg: Option<Rgb>,
}

/// Menu đã vẽ: ảnh (chưa bo góc; xem [`crate::ui::popup_argb`]) và các phần trên nó.
pub type Drawn = ui_kit::retained::Frame<Part, ()>;

/// Dựng menu rộng `w` thành danh sách phần (chưa vẽ gì). `active`: bàn phím đang ở menu, không phải ở
/// chỗ khác của bảng gộp.
pub fn compose(apps: &[App], l: &Launcher, icons: &Icons, w: f32, active: bool) -> Vec<Node<Part>> {
    let mut c = Vec::with_capacity(l.rows + 3);
    let mut put = |rect, props| c.push(Node { rect, props });
    let list_h = l.rows as f32 * ROW_H;
    put(Rect::new(PAD, PAD, w - 2.0 * PAD, SEARCH_H), Part::Search { query: l.query.clone(), active, windows: l.windows });
    // máy nào cũng có app: danh sách rỗng là lần đọc đầu tiên lúc bar mở chưa xong
    let text = l.results.is_empty().then_some(if apps.is_empty() { "Loading apps…" } else { "No apps found" });
    let cy = LIST_Y + list_h / 2.0;
    put(Rect::new(0.0, cy - 13.0, w, 26.0), Part::Message { text, cy });
    let visible = l.visible();
    for row in 0..l.rows {
        let y = LIST_Y + row as f32 * ROW_H;
        let i = l.scroll + row;
        let part = visible.contains(&i).then(|| {
            let app = &apps[l.results[i]];
            // Bàn phím đang ở chỗ khác: dòng đang chọn mờ đi, để biết Enter lúc này không mở nó.
            let bg = match (i == l.selected, l.hover == Some(i)) {
                (true, _) if active => Some(SELECTED),
                (true, _) | (_, true) => Some(ROW_HOVER),
                _ => None,
            };
            Row { y, name: app.name.clone(), sub: app.subtitle().to_string(), icon: icons.get(&app.icon).cloned().flatten(), bg }
        });
        put(Rect::new(PAD, y, w - 2.0 * PAD, ROW_H), Part::Row(part));
    }
    let n = l.results.len();
    let bar = (n > l.rows).then(|| {
        let h = (list_h * l.rows as f32 / n as f32).max(24.0);
        (LIST_Y + (list_h - h) * l.scroll as f32 / (n - l.rows) as f32, h)
    });
    put(Rect::new(w - PAD / 2.0 - 2.0, LIST_Y, 3.0, list_h), Part::Scrollbar(bar));
    c
}

fn size(l: &Launcher, w: f32, k: f32) -> (u32, u32) {
    ((w * k).round() as u32, (height(l.rows) * k).round() as u32)
}

/// Vẽ cả menu ở tỉ lệ `k`.
pub fn draw(fonts: &mut Fonts, apps: &[App], l: &Launcher, icons: &Icons, w: f32, active: bool, k: f32) -> Drawn {
    Drawn::new(compose(apps, l, icons, w, active), size(l, w, k), k, SURFACE, None, |p, part| draw_part(fonts, p, w, part))
}

/// Đưa menu đang hiện `drawn` về trạng thái mới: chỉ vẽ lại phần đổi.
#[allow(clippy::too_many_arguments)]
pub fn update(fonts: &mut Fonts, drawn: &mut Drawn, apps: &[App], l: &Launcher, icons: &Icons, w: f32, active: bool, k: f32) -> Damage {
    drawn.update(compose(apps, l, icons, w, active), size(l, w, k), k, None, |p, part| draw_part(fonts, p, w, part))
}

fn draw_part(fonts: &mut Fonts, p: &mut NodePainter<()>, width: f32, part: &Part) {
    let r = &mut fonts.regular;
    match part {
        Part::Search { query, active, windows } => {
            let (fx, fy, fw) = (PAD, PAD, width - 2.0 * PAD);
            p.round_rect(fx, fy, fw, SEARCH_H, 10.0, FIELD);
            let cy = fy + SEARCH_H / 2.0;
            p.text_mid(r, I_SEARCH, 15.0, fx + 14.0, cy, MUTED);
            let tx = fx + 44.0;
            let caret = if query.is_empty() {
                let hint = if *windows { "Search windows and apps…" } else { "Search apps…" };
                p.text_mid(r, hint, 15.0, tx + 6.0, cy, DIM);
                tx
            } else {
                let shown = p.fit_trimmed(r, query, 15.0, fw - 60.0);
                tx + p.text_mid(r, &shown, 15.0, tx, cy, FG) + 2.0
            };
            if *active {
                p.round_rect(caret, cy - 10.0, 2.0, 20.0, 1.0, accent());
            }
        }
        Part::Message { text: Some(msg), cy } => {
            let w = p.measure(r, msg, 13.0);
            p.text_mid(r, msg, 13.0, (width - w) / 2.0, *cy, MUTED);
        }
        Part::Row(Some(row)) => {
            let Row { y, ref name, ref sub, ref icon, bg } = *row;
            if let Some(bg) = bg {
                p.round_rect(PAD, y + 2.0, width - 2.0 * PAD, ROW_H - 4.0, 10.0, bg);
            }
            let (ix, iy) = (PAD + 12.0, y + (ROW_H - ICON) / 2.0);
            match icon {
                Some(icon) => p.icon(icon, ix, iy, ICON),
                None => {
                    p.round_rect(ix, iy, ICON, ICON, 8.0, TRACK);
                    let letter: String = name.chars().next().map(|ch| ch.to_uppercase().collect()).unwrap_or_default();
                    let w = p.measure(r, &letter, 15.0);
                    p.text_mid(r, &letter, 15.0, ix + (ICON - w) / 2.0, iy + ICON / 2.0, FG);
                }
            }
            let nx = ix + ICON + 12.0;
            let max = width - nx - PAD - 14.0;
            let cy = y + ROW_H / 2.0;
            let name = p.fit_trimmed(r, name, 14.0, max);
            p.text_mid(r, &name, 14.0, nx, if sub.is_empty() { cy } else { cy - 8.0 }, FG);
            if !sub.is_empty() {
                let sub = p.fit_trimmed(r, sub, 12.0, max);
                p.text_mid(r, &sub, 12.0, nx, cy + 10.0, MUTED);
            }
        }
        Part::Scrollbar(Some((y, h))) => p.round_rect(width - PAD / 2.0 - 2.0, *y, 3.0, *h, 1.5, LINE),
        Part::Message { text: None, .. } | Part::Row(None) | Part::Scrollbar(None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::apps::sample_apps;

    #[test]
    fn a_fuzzy_match_is_not_a_named_one() {
        let app = |name: &str, comment: &str| App { name: name.into(), comment: comment.into(), ..sample_apps()[0].clone() };
        let apps = [app("Terminal", "Zed's text rendering, your font"), app("Trình duyệt", "")];
        let l = |query: &str, results: Vec<usize>| Launcher { query: query.into(), results, ..Default::default() };
        assert!(l("term", vec![0]).named(&apps));
        assert!(l("duyet trinh", vec![1]).named(&apps));
        assert!(!l("zeta", vec![0]).named(&apps));
        assert!(!l("term", vec![]).named(&apps));
    }

    #[test]
    fn selection_moves_and_scrolls_to_stay_visible() {
        let mut apps = sample_apps();
        apps.extend(sample_apps().into_iter().map(|mut a| {
            a.id.push('2');
            a.name.push_str(" 2");
            a
        }));
        let mut l = Launcher::default();
        l.refresh(&apps, &HashMap::new());
        assert_eq!(l.results.len(), 18);
        assert_eq!(l.visible(), 0..ROWS);
        l.move_by(ROWS as i32);
        assert_eq!((l.selected, l.scroll), (ROWS, 1), "đi quá dòng cuối thì cuộn xuống");
        l.move_by(-100);
        assert_eq!((l.selected, l.scroll), (0, 0));
        l.move_by(100);
        assert_eq!(l.selected, 17);
        assert_eq!(l.visible(), 11..18);
        l.scroll_by(-3);
        assert_eq!(l.scroll, 8);
        l.scroll_by(100);
        assert_eq!(l.scroll, 11, "không cuộn quá cuối");
        // Vị trí chuột → dòng.
        assert_eq!(l.row_at(LIST_Y + 0.5 * ROW_H), Some(11));
        assert_eq!(l.row_at(LIST_Y - 1.0), None, "ô tìm kiếm không phải dòng nào");
        // Gõ từ khoá thì chọn lại từ đầu.
        l.query = "steam".into();
        l.refresh(&apps, &HashMap::new());
        assert_eq!((l.selected, l.scroll, l.results.len()), (0, 0, 2));
        assert_eq!(apps[l.results[l.selected]].name, "Steam");
        l.query = "zzz".into();
        l.refresh(&apps, &HashMap::new());
        assert!(l.results.get(l.selected).is_none());
        l.move_by(1);
        assert_eq!(l.selected, 0, "danh sách rỗng thì đứng yên");
    }

    #[test]
    fn changing_rows_keeps_the_selection_visible_without_a_gap() {
        let mut l = Launcher::default();
        l.refresh(&many_apps(), &HashMap::new());
        let len = l.results.len();
        l.move_by(len as i32);
        l.set_rows(4);
        assert_eq!(l.visible(), len - 4..len, "ít dòng đi: cuộn theo dòng đang chọn");
        l.set_rows(ROWS);
        assert_eq!(l.visible(), len - ROWS..len, "nhiều dòng lên: không hở cuối");
    }

    fn many_apps() -> Vec<App> {
        let mut apps = sample_apps();
        for n in 2..4 {
            apps.extend(sample_apps().into_iter().map(|mut a| {
                a.id.push_str(&n.to_string());
                a.name.push_str(&format!(" {n}"));
                a
            }));
        }
        apps
    }

    /// Đi mũi tên, cuộn, gõ, biểu tượng vừa đọc xong, bàn phím sang chỗ khác: vẽ lại phần đổi ra đúng như vẽ
    /// cả, và không bước nào phải vẽ lại cả menu.
    #[test]
    fn update_matches_full_draw() {
        let Some(mut fonts) = Fonts::load() else { return };
        let apps = many_apps();
        let none = HashMap::new();
        let icon = |c: u8| Some(Arc::new(Icon { w: 4, h: 4, rgba: [c, 200, 90, 255].repeat(16) }));
        let icons: Icons = apps.iter().enumerate().map(|(i, a)| (a.icon.clone(), icon(i as u8 * 9))).collect();
        type Edit = fn(&mut Launcher, &[App]);
        let steps: [(&str, Edit, bool, bool); 9] = [
            ("xuống một dòng", |l, _| l.move_by(1), true, false),
            ("biểu tượng đọc xong", |_, _| {}, true, true),
            ("rê chuột", |l, _| l.hover = Some(3), true, true),
            ("bàn phím sang cột phải", |_, _| {}, false, true),
            ("xuống quá trang", |l, _| l.move_by(12), true, true),
            ("cuộn", |l, _| l.scroll_by(-2), true, true),
            ("gõ", |l, a| (l.query = "te".into(), l.refresh(a, &HashMap::new())).1, true, true),
            ("không thấy app nào", |l, a| (l.query = "zzzz".into(), l.refresh(a, &HashMap::new())).1, true, true),
            ("xoá hết chữ", |l, a| (l.query.clear(), l.refresh(a, &HashMap::new())).1, true, true),
        ];
        for (w, rows) in [(WIDTH, ROWS), (568.0, 9)] {
            for k in [1.0, 1.25, 1.5, 2.0] {
                let mut l = Launcher { rows, ..Default::default() };
                l.refresh(&apps, &HashMap::new());
                let mut drawn = draw(&mut fonts, &apps, &l, &none, w, true, k);
                for (what, edit, active, loaded) in steps {
                    edit(&mut l, &apps);
                    let icons = if loaded { &icons } else { &none };
                    let damage = update(&mut fonts, &mut drawn, &apps, &l, icons, w, active, k);
                    assert!(matches!(&damage, Damage::Rects(_)), "{what}: {damage:?}");
                    let full = draw(&mut fonts, &apps, &l, icons, w, active, k);
                    assert!(drawn.canvas.pixels == full.canvas.pixels, "{what}, rộng {w}, tỉ lệ {k}");
                }
            }
        }
    }

    #[test]
    fn moving_one_row_redraws_two() {
        let Some(mut fonts) = Fonts::load() else { return };
        let apps = many_apps();
        let icons = HashMap::new();
        let mut l = Launcher::default();
        l.refresh(&apps, &HashMap::new());
        let mut drawn = draw(&mut fonts, &apps, &l, &icons, WIDTH, true, 1.0);
        l.move_by(1);
        let damage = update(&mut fonts, &mut drawn, &apps, &l, &icons, WIDTH, true, 1.0);
        assert!(matches!(&damage, Damage::Rects(r) if r.len() == 2), "{damage:?}");
        assert_eq!(update(&mut fonts, &mut drawn, &apps, &l, &icons, WIDTH, true, 1.0), Damage::None);
    }

    #[test]
    fn rows_fit_the_height() {
        assert_eq!(rows_in(height(9)), 9);
        assert_eq!(rows_in(height(9) - 1.0), 8);
        assert_eq!(rows_in(10.0), 1);
    }
}
