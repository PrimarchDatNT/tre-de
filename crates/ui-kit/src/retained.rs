//! Vẽ lại theo node, như Compose. Mỗi lần cần vẽ, bề mặt dựng lại danh sách [`Node`] từ state: mỗi
//! node có props (mọi thứ nó đọc khi vẽ) và vùng nó vẽ lên. Dựng danh sách chưa vẽ gì nên rẻ, chạy
//! được sau mỗi loạt sự kiện. [`Frame::update`] so danh sách mới với lần vẽ trước theo vị trí và chỉ vẽ
//! lại node đổi:
//!
//! - node đổi khi props hay vùng khác, khi chỗ rê chuột đổi câu trả lời của
//!   [`NodePainter::hovered`] cho một hit node đã hỏi lúc vẽ, hoặc khi chỗ đang chọn bằng bàn phím
//!   ([`Pointer::focus`]) vào hay ra khỏi một vùng bấm của nó;
//! - số node, cỡ ảnh, tỉ lệ hay màu nhấn khác thì vẽ lại cả.
//!
//! Vẽ lại một phần ra đúng từng điểm ảnh như vẽ cả, miễn là mỗi node chỉ vẽ trong vùng của nó và chỉ
//! đọc props của nó (cùng tỉ lệ, màu nhấn). Vùng các node được chồng nhau: node không đổi mà chồng lên
//! vùng phải vẽ lại thì cũng được vẽ lại, nhưng chỉ giữ phần nằm trong vùng đó.

use std::ops::{Deref, DerefMut};

use textrender::{Canvas, Rgb};

use crate::{Painter, Region, palette};

/// Hình chữ nhật, pixel logic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
}

/// Hình chữ nhật, pixel của ảnh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl PixelRect {
    /// Mọi điểm ảnh `rect` chạm tới ở tỉ lệ `scale`, cắt theo ảnh `width` × `height`.
    pub fn cover(rect: Rect, scale: f32, width: u32, height: u32) -> Self {
        let (w, h) = (width as f32, height as f32);
        let x0 = (rect.x * scale).floor().clamp(0.0, w);
        let y0 = (rect.y * scale).floor().clamp(0.0, h);
        let x1 = ((rect.x + rect.w) * scale).ceil().clamp(x0, w);
        let y1 = ((rect.y + rect.h) * scale).ceil().clamp(y0, h);
        Self { x: x0 as i32, y: y0 as i32, w: (x1 - x0) as u32, h: (y1 - y0) as u32 }
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w as i32 && y < self.y + self.h as i32
    }

    pub fn intersects(&self, o: &PixelRect) -> bool {
        !self.is_empty()
            && !o.is_empty()
            && self.x < o.x + o.w as i32
            && o.x < self.x + self.w as i32
            && self.y < o.y + o.h as i32
            && o.y < self.y + self.h as i32
    }
}

/// Một node: vùng nó vẽ lên (pixel logic; mọi điểm ảnh nó vẽ phải nằm trong) và props.
#[derive(Clone, Debug, PartialEq)]
pub struct Node<P> {
    pub rect: Rect,
    pub props: P,
}

/// Người dùng đang trỏ vào đâu: bằng chuột, và bằng bàn phím (mũi tên, Tab).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer<H> {
    pub hover: Option<H>,
    pub focus: Option<H>,
}

/// Bề mặt không đi bằng bàn phím: chỉ có chỗ rê chuột.
impl<H> From<Option<H>> for Pointer<H> {
    fn from(hover: Option<H>) -> Self {
        Self { hover, focus: None }
    }
}

/// Khung quanh chỗ đang chọn bằng bàn phím: hình, bo góc, màu.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ring {
    shape: Shape,
    color: Rgb,
}

/// Hình của khung: chữ nhật và bo góc, hay bốn đỉnh `(x, y, bo góc)` cho nút mép chéo.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Round(Rect, f32),
    Polygon([(f32, f32, f32); 4]),
}

/// Độ dày của khung, và bo góc khi node không tự khai ([`NodePainter::ring`]).
const RING: f32 = 2.0;
const RING_RADIUS: f32 = 10.0;

/// Bút vẽ của một node: vẽ như [`Painter`], ghi vùng bấm, trả lời chuột có đang ở một hit không và
/// nhớ các hit đã được hỏi. Khung quanh chỗ đang chọn bằng bàn phím do [`Frame`] vẽ, sau khi node vẽ
/// xong: node không phải hỏi, chỉ khai hình của khung khi nó khác vùng bấm.
pub struct NodePainter<'a, H> {
    p: Painter<'a>,
    hover: Option<H>,
    regions: Vec<Region<H>>,
    asked: Vec<H>,
    rings: Vec<(H, Ring)>,
}

impl<'a, H: Copy + PartialEq> NodePainter<'a, H> {
    pub fn new(canvas: &'a mut Canvas, scale: f32, hover: Option<H>) -> Self {
        Self { p: Painter::new(canvas, scale), hover, regions: Vec::new(), asked: Vec::new(), rings: Vec::new() }
    }

    /// Vùng bấm bo góc `radius` (hình nút vẽ ở đó); chọn bằng bàn phím thì viền theo hình này.
    pub fn button(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, hit: H) {
        self.button_on(false, x, y, w, h, radius, hit);
    }

    /// Như [`Self::button`]; `filled`: nút đang tô màu nhấn, viền phải khác màu đó mới thấy.
    #[allow(clippy::too_many_arguments)]
    pub fn button_on(&mut self, filled: bool, x: f32, y: f32, w: f32, h: f32, radius: f32, hit: H) {
        self.region(x, y, w, h, hit);
        self.ring(hit, x, y, w, h, radius, if filled { palette::FG } else { palette::accent() });
    }

    /// Hình khung của `hit` khi được chọn bằng bàn phím (không khai: vùng bấm của nó, bo góc vừa, màu
    /// nhấn). Khung nằm trong mép hình này; `color` khác màu nhấn khi hình tô bằng màu nhấn.
    #[allow(clippy::too_many_arguments)]
    pub fn ring(&mut self, hit: H, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgb) {
        self.rings.push((hit, Ring { shape: Shape::Round(Rect::new(x, y, w, h), radius), color }));
    }

    /// Như [`Self::ring`], cho hình không phải chữ nhật (xem [`Painter::polygon`]).
    pub fn ring_polygon(&mut self, hit: H, corners: [(f32, f32, f32); 4], color: Rgb) {
        self.rings.push((hit, Ring { shape: Shape::Polygon(corners), color }));
    }

    pub fn region(&mut self, x: f32, y: f32, w: f32, h: f32, hit: H) {
        self.regions.push(Region::rect(x, y, w, h, hit));
    }

    /// Vùng bấm theo chiều ngang, cao suốt ([`Region::span`]).
    pub fn span(&mut self, x0: f32, x1: f32, hit: H) {
        self.regions.push(Region::span(x0, x1, hit));
    }

    /// Chuột có đang ở `hit` không. Node chỉ được biết chỗ rê chuột qua đây.
    pub fn hovered(&mut self, hit: H) -> bool {
        if !self.asked.contains(&hit) {
            self.asked.push(hit);
        }
        self.hover == Some(hit)
    }

    /// Khung của `hit`, nếu nó là một vùng bấm của node: hình node khai, không thì phần vùng bấm nằm trong
    /// vùng vẽ `rect` của node (vùng bấm được phép rộng hơn chỗ node vẽ).
    fn ring_of(&self, hit: H, rect: Rect) -> Option<Ring> {
        let region = self.regions.iter().find(|r| r.hit == hit)?;
        if let Some((_, ring)) = self.rings.iter().find(|(h, _)| *h == hit) {
            return Some(*ring);
        }
        let (x0, y0) = (region.x0.max(rect.x), region.y0.max(rect.y));
        let (x1, y1) = (region.x1.min(rect.x + rect.w), region.y1.min(rect.y + rect.h));
        (x1 > x0 && y1 > y0).then(|| Ring { shape: Shape::Round(Rect::new(x0, y0, x1 - x0, y1 - y0), RING_RADIUS), color: palette::accent() })
    }

    /// Vùng bấm đã ghi.
    pub fn regions(&self) -> &[Region<H>] {
        &self.regions
    }

    /// Các hit đã hỏi [`Self::hovered`].
    pub fn asked(&self) -> &[H] {
        &self.asked
    }
}

impl<'a, H> Deref for NodePainter<'a, H> {
    type Target = Painter<'a>;

    fn deref(&self) -> &Painter<'a> {
        &self.p
    }
}

impl<H> DerefMut for NodePainter<'_, H> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.p
    }
}

/// Node đã vẽ lên ảnh.
#[derive(Clone)]
struct Shown<P, H> {
    node: Node<P>,
    px: PixelRect,
    regions: Vec<Region<H>>,
    /// Các hit node đã hỏi `hovered`, và hit trong số đó chuột đang ở lúc vẽ.
    asked: Vec<H>,
    seen: Option<H>,
    /// Vùng bấm của node đang được chọn bằng bàn phím lúc vẽ.
    focused: Option<H>,
}

impl<P: PartialEq, H: Copy + PartialEq> Shown<P, H> {
    fn paint(canvas: &mut Canvas, scale: f32, at: Pointer<H>, node: Node<P>, draw: &mut impl FnMut(&mut NodePainter<H>, &P)) -> Self {
        let px = PixelRect::cover(node.rect, scale, canvas.width, canvas.height);
        let (regions, asked) = paint(canvas, scale, at, &node, draw);
        Self { seen: seen(at.hover, &asked), focused: focused(at.focus, &regions), node, px, regions, asked }
    }

    fn changed(&self, node: &Node<P>, at: Pointer<H>) -> bool {
        self.node != *node || seen(at.hover, &self.asked) != self.seen || focused(at.focus, &self.regions) != self.focused
    }
}

/// Ảnh đang hiện của một bề mặt và các node đã vẽ lên nó.
#[derive(Clone)]
pub struct Frame<P, H> {
    pub canvas: Canvas,
    scale: f32,
    bg: Rgb,
    accent: Rgb,
    shown: Vec<Shown<P, H>>,
}

/// Phần ảnh [`Frame::update`] đã vẽ lại.
#[derive(Debug, PartialEq)]
pub enum Damage {
    None,
    Full,
    Rects(Vec<PixelRect>),
}

impl Damage {
    /// Phần vẽ lại của hai lần `update` liền nhau.
    pub fn and(self, later: Damage) -> Damage {
        match (self, later) {
            (Damage::Full, _) | (_, Damage::Full) => Damage::Full,
            (Damage::None, d) | (d, Damage::None) => d,
            (Damage::Rects(mut a), Damage::Rects(b)) => {
                for r in b {
                    if !a.contains(&r) {
                        a.push(r);
                    }
                }
                Damage::Rects(a)
            }
        }
    }
}

impl<P: PartialEq, H: Copy + PartialEq> Frame<P, H> {
    /// Vẽ cả: ảnh `width` × `height` pixel nền `bg`, rồi các node theo thứ tự.
    pub fn new(
        nodes: Vec<Node<P>>,
        (width, height): (u32, u32),
        scale: f32,
        bg: Rgb,
        at: impl Into<Pointer<H>>,
        mut draw: impl FnMut(&mut NodePainter<H>, &P),
    ) -> Self {
        let at = at.into();
        let mut canvas = Canvas::new(width, height, bg);
        let shown = nodes.into_iter().map(|node| Shown::paint(&mut canvas, scale, at, node, &mut draw)).collect();
        Self { canvas, scale, bg, accent: palette::accent(), shown }
    }

    /// Đưa ảnh về danh sách node mới: chỉ vẽ lại node đổi (xem đầu module).
    pub fn update(
        &mut self,
        nodes: Vec<Node<P>>,
        size: (u32, u32),
        scale: f32,
        at: impl Into<Pointer<H>>,
        mut draw: impl FnMut(&mut NodePainter<H>, &P),
    ) -> Damage {
        let at = at.into();
        if nodes.len() != self.shown.len()
            || size != (self.canvas.width, self.canvas.height)
            || scale != self.scale
            || palette::accent() != self.accent
        {
            *self = Self::new(nodes, size, scale, self.bg, at, draw);
            return Damage::Full;
        }
        let changed: Vec<bool> = self.shown.iter().zip(&nodes).map(|(s, n)| s.changed(n, at)).collect();
        if !changed.contains(&true) {
            return Damage::None;
        }
        // Vùng phải vẽ lại: chỗ cũ và chỗ mới của mọi node đổi.
        let mut damage: Vec<PixelRect> = Vec::new();
        for (s, n) in self.shown.iter().zip(&nodes).zip(&changed).filter(|(_, c)| **c).map(|(pair, _)| pair) {
            for r in [s.px, PixelRect::cover(n.rect, scale, size.0, size.1)] {
                if !r.is_empty() && !damage.contains(&r) {
                    damage.push(r);
                }
            }
        }
        for r in &damage {
            self.canvas.fill_rect(r.x, r.y, r.w, r.h, self.bg);
        }
        for ((s, node), changed) in self.shown.iter_mut().zip(nodes).zip(changed) {
            if changed {
                *s = Shown::paint(&mut self.canvas, scale, at, node, &mut draw);
            } else if damage.iter().any(|d| d.intersects(&s.px)) {
                // Node không đổi chồng lên vùng vẽ lại: vẽ lại nó, rồi trả phần ngoài vùng đó như cũ.
                let before = copy_rect(&self.canvas, s.px);
                paint(&mut self.canvas, scale, at, &s.node, &mut draw);
                restore_outside(&mut self.canvas, s.px, &before, &damage);
            }
        }
        Damage::Rects(damage)
    }

    /// Vùng bấm của mọi node, theo thứ tự vẽ.
    pub fn regions(&self) -> Vec<Region<H>> {
        self.shown.iter().flat_map(|s| s.regions.iter().copied()).collect()
    }
}

/// Vẽ một node, rồi khung quanh chỗ đang chọn bằng bàn phím nếu nó thuộc node; trả về vùng bấm node ghi
/// và các hit nó đã hỏi.
fn paint<P, H: Copy + PartialEq>(
    canvas: &mut Canvas,
    scale: f32,
    at: Pointer<H>,
    node: &Node<P>,
    draw: &mut impl FnMut(&mut NodePainter<H>, &P),
) -> (Vec<Region<H>>, Vec<H>) {
    let mut p = NodePainter::new(canvas, scale, at.hover);
    draw(&mut p, &node.props);
    if let Some(ring) = at.focus.and_then(|f| p.ring_of(f, node.rect)) {
        match ring.shape {
            Shape::Round(Rect { x, y, w, h }, radius) => p.round_stroke(x, y, w, h, radius, RING, ring.color),
            Shape::Polygon(corners) => p.polygon_stroke(&corners, RING, ring.color),
        }
    }
    (p.regions, p.asked)
}

fn focused<H: Copy + PartialEq>(focus: Option<H>, regions: &[Region<H>]) -> Option<H> {
    focus.filter(|f| regions.iter().any(|r| r.hit == *f))
}

fn seen<H: Copy + PartialEq>(hover: Option<H>, asked: &[H]) -> Option<H> {
    hover.filter(|h| asked.contains(h))
}

/// Điểm ảnh trong `r`, theo hàng.
fn copy_rect(canvas: &Canvas, r: PixelRect) -> Vec<u8> {
    let mut out = Vec::with_capacity((r.w * r.h * 3) as usize);
    for y in r.y..r.y + r.h as i32 {
        let start = (y as usize * canvas.width as usize + r.x as usize) * 3;
        out.extend_from_slice(&canvas.pixels[start..start + r.w as usize * 3]);
    }
    out
}

/// Chép lại từ `before` (lấy bằng [`copy_rect`]) các điểm ảnh của `r` không nằm trong `keep`.
fn restore_outside(canvas: &mut Canvas, r: PixelRect, before: &[u8], keep: &[PixelRect]) {
    for (row, y) in (r.y..r.y + r.h as i32).enumerate() {
        for (col, x) in (r.x..r.x + r.w as i32).enumerate() {
            if keep.iter().any(|k| k.contains(x, y)) {
                continue;
            }
            let src = (row * r.w as usize + col) * 3;
            let dst = (y as usize * canvas.width as usize + x as usize) * 3;
            canvas.pixels[dst..dst + 3].copy_from_slice(&before[src..src + 3]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Node thử: hình chữ nhật bo góc (có điểm ảnh trộn ở mép), đổi màu khi rê chuột.
    #[derive(Clone, Debug, PartialEq)]
    struct Block {
        rect: Rect,
        color: Rgb,
    }

    fn draw(p: &mut NodePainter<usize>, b: &(usize, Block)) {
        let (i, b) = b;
        let color = if p.hovered(*i) { [255, 255, 255] } else { b.color };
        p.round_rect(b.rect.x, b.rect.y, b.rect.w, b.rect.h, 3.5, color);
        p.region(b.rect.x, b.rect.y, b.rect.w, b.rect.h, *i);
    }

    fn nodes(blocks: &[Block]) -> Vec<Node<(usize, Block)>> {
        blocks.iter().cloned().enumerate().map(|(i, b)| Node { rect: b.rect, props: (i, b) }).collect()
    }

    /// Vẽ lại một phần (node chồng nhau, sát nhau, dời chỗ, rê chuột) ra đúng như vẽ cả, ở tỉ lệ lẻ.
    #[test]
    fn update_matches_full_draw() {
        let a = Block { rect: Rect::new(2.0, 2.0, 30.0, 10.0), color: [200, 0, 0] };
        let b = Block { rect: Rect::new(20.0, 8.0, 30.0, 10.0), color: [0, 200, 0] };
        let c = Block { rect: Rect::new(2.0, 18.0, 30.0, 10.0), color: [0, 0, 200] };
        let moved = Block { rect: Rect::new(24.0, 10.5, 20.0, 9.0), ..b.clone() };
        let recolored = Block { color: [90, 90, 0], ..a.clone() };
        let steps: [(Vec<Block>, Option<usize>); 6] = [
            (vec![a.clone(), b.clone(), c.clone()], None),
            (vec![a.clone(), b.clone(), c.clone()], Some(1)),
            (vec![recolored.clone(), b.clone(), c.clone()], Some(1)),
            (vec![recolored.clone(), moved.clone(), c.clone()], Some(0)),
            (vec![a.clone(), moved, c.clone()], None),
            (vec![a, b, c], Some(2)),
        ];
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let size = ((60.0 * scale) as u32, (32.0 * scale) as u32);
            let mut frame = Frame::new(nodes(&steps[0].0), size, scale, [30, 30, 30], steps[0].1, draw);
            for (blocks, hover) in &steps[1..] {
                let damage = frame.update(nodes(blocks), size, scale, *hover, draw);
                assert!(matches!(damage, Damage::Rects(_)), "{damage:?}");
                let full = Frame::new(nodes(blocks), size, scale, [30, 30, 30], *hover, draw);
                assert!(frame.canvas.pixels == full.canvas.pixels, "tỉ lệ {scale}, {blocks:?}, chuột ở {hover:?}");
                assert_eq!(frame.regions(), full.regions());
            }
        }
    }

    /// Đi bằng bàn phím: khung chỉ làm vẽ lại node vừa rời và node vừa tới, ra đúng như vẽ cả; vùng bấm
    /// rộng hơn vùng vẽ thì khung vẫn nằm trong vùng vẽ.
    #[test]
    fn focus_ring_redraws_only_its_nodes() {
        let rects = [Rect::new(2.0, 2.0, 24.0, 12.0), Rect::new(30.0, 2.0, 24.0, 12.0), Rect::new(2.0, 18.0, 52.0, 12.0)];
        let nodes = || rects.iter().enumerate().map(|(i, r)| Node { rect: *r, props: i }).collect::<Vec<_>>();
        let draw = |p: &mut NodePainter<usize>, i: &usize| {
            let r = rects[*i];
            p.round_rect(r.x, r.y, r.w, r.h, 4.0, [60, 60, 60]);
            p.region(r.x - 5.0, r.y - 5.0, r.w + 10.0, r.h + 10.0, *i);
            if *i == 1 {
                p.ring(1, r.x, r.y, r.w, r.h, 4.0, [255, 255, 255]);
            }
        };
        let at = |focus| Pointer { hover: None, focus };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let size = ((56.0 * scale) as u32, (32.0 * scale) as u32);
            let bare = Frame::new(nodes(), size, scale, [0, 0, 0], at(None), draw);
            let mut frame = bare.clone();
            for (from, to) in [(None, Some(0)), (Some(0), Some(1)), (Some(1), Some(2)), (Some(2), Some(9)), (Some(9), None)] {
                let damage = frame.update(nodes(), size, scale, at(to), draw);
                let moved = [from, to].into_iter().flatten().filter(|i| *i < 3).count();
                match &damage {
                    Damage::Rects(r) => assert_eq!(r.len(), moved, "{from:?} → {to:?}"),
                    other => assert!(moved == 0 && *other == Damage::None, "{from:?} → {to:?}: {other:?}"),
                }
                let full = Frame::new(nodes(), size, scale, [0, 0, 0], at(to), draw);
                assert!(frame.canvas.pixels == full.canvas.pixels, "tỉ lệ {scale}, {from:?} → {to:?}");
                assert_eq!(frame.canvas.pixels != bare.canvas.pixels, to.is_some_and(|i| i < 3), "có khung khi và chỉ khi chọn một node");
                for (i, r) in rects.iter().enumerate().filter(|(i, _)| Some(*i) != to) {
                    let px = PixelRect::cover(*r, scale, size.0, size.1);
                    assert!(copy_rect(&frame.canvas, px) == copy_rect(&bare.canvas, px), "khung của {to:?} lấn sang node {i}");
                }
            }
        }
    }

    #[test]
    fn unchanged_nodes_draw_nothing() {
        let a = Block { rect: Rect::new(2.0, 2.0, 30.0, 10.0), color: [200, 0, 0] };
        let mut frame = Frame::new(nodes(std::slice::from_ref(&a)), (40, 20), 1.0, [0, 0, 0], None, draw);
        assert_eq!(frame.update(nodes(std::slice::from_ref(&a)), (40, 20), 1.0, Some(5), draw), Damage::None, "chuột ở hit node không hỏi");
        assert_eq!(frame.update(nodes(&[a.clone(), a]), (40, 20), 1.0, None, draw), Damage::Full, "số node đổi");
    }
}
