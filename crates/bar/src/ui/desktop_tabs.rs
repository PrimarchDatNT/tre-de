//! Ba tab chọn desktop ở đầu thanh bar, theo từng kiểu ([`DesktopTabs`]): hình, chỗ bấm. Trang Accent
//! color cũng vẽ chúng bằng module này để xem trước từng kiểu.
//!
//! Kiểu chéo (mọi kiểu trừ `Classic`): ba tab xếp theo các mép nghiêng `/ / /`, biểu tượng đặc. Toạ độ
//! ngang của mép nghiêng tính ở giữa chiều cao thanh bar; mép lệch sang phải khi lên trên.

use ipc::DesktopTabs;
use textrender::Renderer;
use ui_kit::palette::{FG, HOVER, MUTED, TAB_HOVER, TILE, accent, on_accent};
use ui_kit::{Painter, lucide};

use super::bar::{HEIGHT, PILL_H, PILL_Y};

/// Biểu tượng nét viền của kiểu `Classic`, theo kiểu xếp cửa sổ của desktop 1 (một cửa sổ đầy màn
/// hình), 2 (chia cột), 3 (cửa sổ nổi); cỡ, lề hai bên và khoảng cách giữa hai nút.
pub const ICONS: [&str; 3] = [lucide::APP_WINDOW, lucide::COLUMNS_2, lucide::COPY];
const ICON: f32 = 13.0;
const ICON_PAD: f32 = 10.0;
const GAP: f32 = 3.0;

/// Đa giác, mỗi đỉnh `(x, y, bo góc)`.
type Polygon = [(f32, f32, f32)];

/// Ba biểu tượng đó dạng đặc (Lucide chỉ có nét viền): mỗi biểu tượng vài đa giác trên lưới 24 × 24
/// như Lucide.
const FILLED: [&[&Polygon]; 3] = [
    &[
        &[(2.0, 4.0, 2.5), (22.0, 4.0, 2.5), (22.0, 8.0, 0.0), (2.0, 8.0, 0.0)],
        &[(2.0, 10.5, 0.0), (22.0, 10.5, 0.0), (22.0, 20.0, 2.5), (2.0, 20.0, 2.5)],
    ],
    &[
        &[(3.0, 3.0, 2.5), (10.9, 3.0, 0.0), (10.9, 21.0, 0.0), (3.0, 21.0, 2.5)],
        &[(13.1, 3.0, 0.0), (21.0, 3.0, 2.5), (21.0, 21.0, 2.5), (13.1, 21.0, 0.0)],
    ],
    &[
        &[(9.0, 9.0, 2.5), (22.0, 9.0, 2.5), (22.0, 22.0, 2.5), (9.0, 22.0, 2.5)],
        // Cửa sổ phía sau: hình chữ L, chừa một khe quanh cửa sổ phía trước.
        &[(2.0, 2.0, 2.5), (15.0, 2.0, 2.5), (15.0, 6.8, 0.0), (6.8, 6.8, 2.5), (6.8, 15.0, 0.0), (2.0, 15.0, 2.5)],
    ],
];
const FILLED_ICON: f32 = 14.0;

/// Giữa chiều cao thanh bar (không kể đường kẻ dưới).
const MID: f32 = (HEIGHT as f32 - 1.0) / 2.0;
/// Mép nghiêng 20° so với phương đứng: lên một pixel thì sang phải chừng này.
const SLOPE: f32 = 0.363_970_24;

/// Số đo của một kiểu chéo.
struct Slant {
    /// Mép trái của tab đầu, và bề rộng mỗi tab (tính cả nửa khe hai bên), ở giữa chiều cao.
    x0: f32,
    step: f32,
    /// Khe giữa hai tab.
    gap: f32,
    /// Bo góc ở mép nghiêng.
    bo: f32,
    /// Mép ngoài cùng bên trái, bên phải của cả dải đứng thẳng, bo góc chừng này; `None`: cũng nghiêng.
    left: Option<f32>,
    right: Option<f32>,
    /// Cao hết thanh bar, không chừa lề trên dưới như các nút khác.
    full: bool,
}

impl Slant {
    /// Mép trên của tab.
    fn top(&self) -> f32 {
        if self.full { 0.0 } else { PILL_Y }
    }
}

fn slant(style: DesktopTabs) -> Option<Slant> {
    Some(match style {
        DesktopTabs::Classic => return None,
        DesktopTabs::Strip => Slant { x0: 8.0, step: 36.0, gap: 2.0, bo: 0.0, left: Some(6.0), right: Some(6.0), full: false },
        // Góc dưới bên trái của mảnh đầu thẳng với mép trái của các kiểu kia.
        DesktopTabs::Slices => Slant { x0: 6.0 + SLOPE * PILL_H / 2.0, step: 37.0, gap: 4.0, bo: 3.0, left: None, right: None, full: false },
        DesktopTabs::Edge => Slant { x0: 0.0, step: 40.0, gap: 2.0, bo: 0.0, left: Some(0.0), right: None, full: true },
    })
}

/// Viên ba tab đứng riêng, ngoài thanh bar (viên hiện khi bấm Super+1 / 2 / 3, đầu bảng gộp): kiểu
/// `Strip`, phóng to chừng này.
const PILL_ZOOM: f32 = 4.0 / 3.0;
/// Cỡ viên đó.
pub const PILL_W: f32 = 3.0 * 36.0 * PILL_ZOOM;
pub const PILL_TALL: f32 = PILL_H * PILL_ZOOM;

/// Ba tab của viên đứng riêng.
pub fn pill() -> [DeskTab; 3] {
    layout(DesktopTabs::Strip, |_, _| 0.0).0
}

/// Một tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeskTab {
    style: DesktopTabs,
    /// Desktop nó chọn: 1, 2 hoặc 3.
    pub d: u8,
    /// Chỗ bấm ở giữa chiều cao.
    x: f32,
    w: f32,
}

/// Ba tab kiểu `style`, và mép phải của cả cụm (chỗ tab cuối vẽ tới). `icon_w`: bề rộng một biểu tượng
/// (chữ, cỡ chữ).
pub fn layout(style: DesktopTabs, mut icon_w: impl FnMut(&'static str, f32) -> f32) -> ([DeskTab; 3], f32) {
    let mut x = slant(style).map_or(8.0, |s| s.x0);
    let tabs = [1u8, 2, 3].map(|d| {
        let (w, gap) = match slant(style) {
            Some(s) => (s.step, 0.0),
            None => ((icon_w(ICONS[d as usize - 1], ICON) + 2.0 * ICON_PAD).max(PILL_H), GAP),
        };
        let tab = DeskTab { style, d, x, w };
        x += w + gap;
        tab
    });
    let last = &tabs[2];
    let end = match slant(style) {
        // Tròn pixel: các tab cửa sổ phía sau nằm đúng lưới ở tỉ lệ 1.
        Some(s) => {
            let (gap, shift) = if s.right.is_some() { (0.0, 0.0) } else { (s.gap / 2.0, last.shifts(&s, s.top()).1) };
            (last.x + last.w - gap + shift).round()
        }
        None => last.x + last.w,
    };
    (tabs, end)
}

impl DeskTab {
    /// Độ lệch ngang của mép trái, mép phải ở độ cao `y`, so với giữa chiều cao.
    fn shifts(&self, s: &Slant, y: f32) -> (f32, f32) {
        let at = |straight: Option<f32>, outer: bool| if outer && straight.is_some() { 0.0 } else { (MID - y) * SLOPE };
        (at(s.left, self.d == 1), at(s.right, self.d == 3))
    }

    /// Dải ngang tab vẽ lên và nhận chuột.
    pub fn span(&self) -> (f32, f32) {
        let Some(s) = slant(self.style) else { return (self.x, self.x + self.w) };
        // Chỗ bấm chạy suốt chiều cao thanh bar, kể cả lề trên dưới của tab.
        let (left, _) = self.shifts(&s, HEIGHT as f32);
        let (_, right) = self.shifts(&s, 0.0);
        (self.x + left, self.x + self.w + right)
    }

    /// Chỗ bấm: các hình chữ nhật `(x, y, rộng, cao)`, chỉ một nếu mép đứng. Mép nghiêng thì mỗi hàng vài
    /// pixel một hình (lệch mép thật chưa tới một pixel); hai tab cạnh nhau không hở khe.
    pub fn hit_rects(&self) -> Vec<(f32, f32, f32, f32)> {
        const ROW: f32 = 2.0;
        let Some(s) = slant(self.style) else { return vec![(self.x, 0.0, self.w, HEIGHT as f32)] };
        (0..HEIGHT / ROW as u32)
            .map(|i| {
                let y = i as f32 * ROW;
                let (left, right) = self.shifts(&s, y + ROW / 2.0);
                (self.x + left, y, self.w + right - left, ROW)
            })
            .collect()
    }

    /// Chỗ bấm trong viên đứng riêng ở (`x`, `y`): các hàng của [`Self::hit_rects`], cắt theo chiều cao viên.
    pub fn pill_hit_rects(&self, at: (f32, f32)) -> Vec<(f32, f32, f32, f32)> {
        let (ox, oy) = Self::pill_origin(at);
        self.hit_rects()
            .into_iter()
            .filter_map(|(x, y, w, h)| {
                let (top, bottom) = (y.max(PILL_Y), (y + h).min(PILL_Y + PILL_H));
                (bottom > top).then_some(((ox + x) * PILL_ZOOM, (oy + top) * PILL_ZOOM, w * PILL_ZOOM, (bottom - top) * PILL_ZOOM))
            })
            .collect()
    }

    /// Tab của viên đứng riêng có góc trên trái ở (`x`, `y`): vùng vẽ (ngang, dọc) kể cả phần mép nghiêng.
    pub fn pill_span(&self, x: f32) -> (f32, f32) {
        let (x0, x1) = self.span();
        let at = |v: f32| x + ((v - pill()[0].x) * PILL_ZOOM).clamp(0.0, PILL_W);
        (at(x0), at(x1))
    }

    /// Bốn đỉnh của tab chéo trong thanh bar có góc trên trái ở (`ox`, `oy`).
    fn outline(&self, s: &Slant, (ox, oy): (f32, f32), scale: f32) -> [(f32, f32, f32); 4] {
        let (top, bottom) = (s.top(), if s.full { line_top(scale) } else { PILL_Y + PILL_H });
        let (left_top, right_top) = self.shifts(s, top);
        let (left_bottom, right_bottom) = self.shifts(s, bottom);
        // Mép ngoài đứng thẳng không có khe, bo góc riêng.
        let edge = |straight: Option<f32>, outer: bool| straight.filter(|_| outer).map_or((s.gap / 2.0, s.bo), |bo| (0.0, bo));
        let (left_gap, left_bo) = edge(s.left, self.d == 1);
        let (right_gap, right_bo) = edge(s.right, self.d == 3);
        let (left, right) = (ox + self.x + left_gap, ox + self.x + self.w - right_gap);
        [
            (left + left_top, oy + top, left_bo),
            (right + right_top, oy + top, right_bo),
            (right + right_bottom, oy + bottom, right_bo),
            (left + left_bottom, oy + bottom, left_bo),
        ]
    }

    /// Góc thanh bar (đã chia [`PILL_ZOOM`]) để tab rơi đúng vào viên đứng riêng ở (`x`, `y`).
    fn pill_origin((x, y): (f32, f32)) -> (f32, f32) {
        (x / PILL_ZOOM - pill()[0].x, y / PILL_ZOOM - PILL_Y)
    }

    /// Hình của tab trong viên đứng riêng ở (`x`, `y`), như [`Self::draw_pill`] vẽ.
    pub fn pill_outline(&self, at: (f32, f32), scale: f32) -> [(f32, f32, f32); 4] {
        let s = slant(self.style).expect("viên đứng riêng là kiểu chéo");
        self.outline(&s, Self::pill_origin(at), scale * PILL_ZOOM).map(|(x, y, bo)| (x * PILL_ZOOM, y * PILL_ZOOM, bo * PILL_ZOOM))
    }

    /// Vẽ tab của viên đứng riêng có góc trên trái ở (`x`, `y`).
    pub fn draw_pill(&self, p: &mut Painter, r: &mut Renderer, at: (f32, f32), active: bool, hovered: bool) {
        let k = p.scale * PILL_ZOOM;
        let mut zoomed = Painter::new(p.canvas, k);
        self.draw(&mut zoomed, r, Self::pill_origin(at), active, hovered);
    }

    /// Vẽ tab vào thanh bar có góc trên trái ở (`ox`, `oy`). `r`: font giao diện.
    pub fn draw(&self, p: &mut Painter, r: &mut Renderer, (ox, oy): (f32, f32), active: bool, hovered: bool) {
        let fg = match (active, hovered) {
            (true, _) => on_accent(),
            (false, true) => FG,
            (false, false) => MUTED,
        };
        let i = self.d as usize - 1;
        let Some(s) = slant(self.style) else {
            if active || hovered {
                p.round_rect(ox + self.x, oy + PILL_Y, self.w, PILL_H, 5.0, if active { accent() } else { HOVER });
            }
            let icon_w = p.measure(r, ICONS[i], ICON);
            p.text_in_row(r, ICONS[i], ICON, ox + self.x + (self.w - icon_w) / 2.0, (oy + MID) * p.scale, fg);
            return;
        };
        let bg = match (active, hovered) {
            (true, _) => accent(),
            (false, true) => TAB_HOVER,
            (false, false) => TILE,
        };
        p.polygon(&self.outline(&s, (ox, oy), p.scale), bg);
        // Biểu tượng: mọi đỉnh nằm đúng lưới điểm ảnh, để cạnh sắc ở tỉ lệ 1.
        let k = p.scale;
        let unit = FILLED_ICON * k / 24.0;
        let origin = |center: f32| (center * k - FILLED_ICON * k / 2.0).round();
        let (ix, iy) = (origin(ox + self.x + self.w / 2.0), origin(oy + MID));
        for shape in FILLED[i] {
            let corners: Vec<_> = shape.iter().map(|&(x, y, bo)| (ix + (x * unit).round(), iy + (y * unit).round(), bo * unit)).collect();
            p.canvas.fill_polygon(&corners, fg);
        }
    }
}

/// Mép trên của đường kẻ dưới thanh bar (dày một điểm ảnh thật ở tỉ lệ 1), pixel logic.
fn line_top(scale: f32) -> f32 {
    ((HEIGHT as f32 * scale).round() - line_px(scale) as f32) / scale
}

/// Bề dày đường kẻ dưới thanh bar, điểm ảnh thật.
pub fn line_px(scale: f32) -> u32 {
    scale.round().max(1.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLANTED: [DesktopTabs; 3] = [DesktopTabs::Strip, DesktopTabs::Slices, DesktopTabs::Edge];

    fn tab_at(tabs: &[DeskTab], x: f32, y: f32) -> Vec<u8> {
        let inside = |t: &&DeskTab| t.hit_rects().iter().any(|&(x0, y0, w, h)| x >= x0 && x < x0 + w && y >= y0 && y < y0 + h);
        tabs.iter().filter(inside).map(|t| t.d).collect()
    }

    /// Dọc theo dải tab, ở mọi độ cao: mỗi điểm thuộc nhiều nhất một tab, giữa tab đầu và tab cuối
    /// không có chỗ hở, và tab đổi theo đúng thứ tự.
    #[test]
    fn slanted_hit_areas_tile_without_gaps_or_overlap() {
        for style in SLANTED {
            let (tabs, end) = layout(style, |_, _| 13.0);
            for y in 0..HEIGHT {
                let y = y as f32 + 0.5;
                let hits: Vec<Vec<u8>> = (0..(end as u32 + 4) * 4).map(|i| tab_at(&tabs, i as f32 / 4.0, y)).collect();
                assert!(hits.iter().all(|h| h.len() <= 1), "{style:?}: hai tab chồng chỗ bấm ở y = {y}");
                let mut order: Vec<u8> = Vec::new();
                let inner = hits.iter().skip_while(|h| h.is_empty()).collect::<Vec<_>>();
                let last = inner.iter().rposition(|h| !h.is_empty()).unwrap();
                for h in &inner[..=last] {
                    assert_eq!(h.len(), 1, "{style:?}: hở chỗ bấm ở y = {y}");
                    if order.last() != h.first() {
                        order.extend(h.iter());
                    }
                }
                assert_eq!(order, [1, 2, 3], "{style:?}, y = {y}");
            }
        }
    }

    /// Mọi điểm ảnh một tab tô kín đều bấm trúng đúng tab đó.
    #[test]
    fn drawn_pixels_hit_their_tab() {
        let Some(mut fonts) = crate::ui::bar::Fonts::load() else { return };
        for style in SLANTED {
            let (tabs, end) = layout(style, |_, _| 13.0);
            for scale in [1.0, 1.25, 2.0] {
                for tab in &tabs {
                    let (w, h) = (((end + 8.0) * scale) as u32, (HEIGHT as f32 * scale).round() as u32);
                    let mut canvas = textrender::Canvas::new(w, h, [0, 0, 0]);
                    tab.draw(&mut Painter::new(&mut canvas, scale), &mut fonts.regular, (0.0, 0.0), false, false);
                    let mut filled = 0;
                    for (i, _) in canvas.pixels.chunks(3).enumerate().filter(|(_, c)| *c == TILE) {
                        let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
                        assert_eq!(tab_at(&tabs, x / scale, y / scale), [tab.d], "{style:?} ở tỉ lệ {scale}: ({x}, {y})");
                        filled += 1;
                    }
                    assert!(filled as f32 > 400.0 * scale * scale, "{style:?}: tab {} chỉ tô {filled} điểm ảnh", tab.d);
                }
            }
        }
    }

    /// Viên đứng riêng: mỗi điểm thuộc đúng một tab, và chỗ bấm theo mép nghiêng như hình vẽ.
    #[test]
    fn pill_hit_areas_follow_the_slant() {
        let at = (14.0, 13.0);
        let tabs = pill();
        let tab_at = |x: f32, y: f32| {
            let inside = |t: &&DeskTab| t.pill_hit_rects(at).iter().any(|&(x0, y0, w, h)| x >= x0 && x < x0 + w && y >= y0 && y < y0 + h);
            tabs.iter().filter(inside).map(|t| t.d).collect::<Vec<u8>>()
        };
        for j in 0..(PILL_TALL * 2.0) as u32 {
            for i in 0..(PILL_W * 2.0) as u32 {
                let (x, y) = (at.0 + i as f32 / 2.0 + 0.25, at.1 + j as f32 / 2.0 + 0.25);
                let hits = tab_at(x, y);
                assert_eq!(hits.len(), 1, "({x}, {y}) thuộc {hits:?}");
                for tab in &tabs {
                    let [tl, tr, br, bl] = tab.pill_outline(at, 1.0);
                    if y < tl.1 + 1.0 || y > bl.1 - 1.0 {
                        continue;
                    }
                    let t = (y - tl.1) / (bl.1 - tl.1);
                    let (left, right) = (tl.0 + (bl.0 - tl.0) * t, tr.0 + (br.0 - tr.0) * t);
                    if x >= left + 1.0 && x <= right - 1.0 {
                        assert_eq!(hits, [tab.d], "({x}, {y}) nằm trong hình tab {}", tab.d);
                    }
                }
            }
        }
        // Ranh giới chữ nhật cũ giữa tab 1 và 2: phía trên, ngay bên phải nó vẫn là tab 1; phía dưới,
        // ngay bên trái nó đã là tab 2.
        let edge = at.0 + PILL_W / 3.0;
        assert_eq!(tab_at(edge + 2.0, at.1 + 1.0), [1]);
        assert_eq!(tab_at(edge - 2.0, at.1 + PILL_TALL - 1.0), [2]);
    }

    /// Bấm vào chỗ thấy tab nào thì trúng tab đó: cạnh mép nghiêng, phía trên thuộc tab bên trái, phía
    /// dưới thuộc tab bên phải.
    #[test]
    fn slanted_edges_split_hits_like_they_look() {
        let (tabs, _) = layout(DesktopTabs::Strip, |_, _| 13.0);
        let edge = 8.0 + 36.0;
        assert_eq!(tab_at(&tabs, edge + 2.5, 6.0), [1]);
        assert_eq!(tab_at(&tabs, edge + 2.5, 27.0), [2]);
        assert_eq!(tab_at(&tabs, edge - 2.5, 6.0), [1]);
        assert_eq!(tab_at(&tabs, edge - 2.5, 27.0), [2]);
        // Kiểu sát mép: góc trên trái màn hình là tab 1.
        let (tabs, _) = layout(DesktopTabs::Edge, |_, _| 13.0);
        assert_eq!(tab_at(&tabs, 0.0, 0.0), [1]);
        assert_eq!(tab_at(&tabs, 0.0, 33.5), [1]);
    }
}
