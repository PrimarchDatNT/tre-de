#![cfg(target_os = "linux")]
//! Ảnh thanh tiêu đề và viền do compositor vẽ cho cửa sổ tự do (Desktop 3, lớp nổi), khung xem
//! trước khi kéo chạm mép (Desktop 3) hay kéo sang ô khác (Desktop 2), viền màu nhấn mảnh quanh ô
//! đang chọn ở Desktop 2: giữ trên GPU giữa các khung hình. Chỗ bấm, chỗ rê chuột ở `state::decor`; vẽ
//! chữ thanh tiêu đề bằng CPU ở `ui::titlebar`.

use std::collections::HashMap;

use layout::WinId;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::backend::renderer::element::Id;
use smithay::backend::renderer::element::solid::SolidColorBuffer;
use smithay::backend::renderer::utils::CommitCounter;
use smithay::desktop::Window;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size, Transform};
use ui_kit::palette::{self, rgba};

use crate::state::desks::Rectangle32;
use crate::ui::titlebar::{self, Fonts, Spec};

/// Một cửa sổ cần vẽ thanh tiêu đề: mã, cửa sổ, khung (pixel logic trên cả màn hình), trạng thái.
pub type DecoSpec = (WinId, Window, Rectangle32, Spec);

/// Vạch cần vẽ trên khe của Desktop 2: ô trên cùng (vạch vẽ ngay trên nó), góc trên trái, cỡ.
pub type DividerSpec = (Window, Point<f64, Logical>, Size<i32, Logical>);

const BORDER: [f32; 4] = rgba(palette::LINE, 1.0);

/// Màu nhấn với độ trong suốt `a` (màu đã nhân sẵn với độ trong suốt, như bộ vẽ cần).
fn accent(a: f32) -> [f32; 4] {
    rgba(palette::accent(), a)
}

/// Viền khung xem trước dày chừng này pixel.
const PREVIEW_LINE: i32 = 2;

/// Thanh tiêu đề và viền của một cửa sổ, sẵn sàng để vẽ.
pub struct DecoFrame {
    pub window: Window,
    /// Khung (thanh tiêu đề + nội dung), pixel logic trên cả màn hình.
    pub frame: Rectangle32,
    pub maximized: bool,
    spec: Option<(Spec, u64)>,
    /// Ảnh thanh tiêu đề và kích thước của nó (pixel thật).
    pub title: Option<(MemoryRenderBuffer, (i32, i32))>,
    /// Viền trên, dưới, trái, phải.
    pub borders: [SolidColorBuffer; 4],
}

impl DecoFrame {
    fn new(window: Window) -> Self {
        Self {
            window,
            frame: Rectangle::default(),
            maximized: false,
            spec: None,
            title: None,
            borders: Default::default(),
        }
    }

    /// Vị trí (pixel logic, trên cả màn hình) của từng viền, cùng thứ tự với `borders`.
    pub fn border_rects(&self) -> [Rectangle32; 4] {
        let f = self.frame;
        let (x, y, w, h) = (f.loc.x, f.loc.y, f.size.w, f.size.h);
        [
            Rectangle::new((x - 1, y - 1).into(), (w + 2, 1).into()),
            Rectangle::new((x - 1, y + h).into(), (w + 2, 1).into()),
            Rectangle::new((x - 1, y).into(), (1, h).into()),
            Rectangle::new((x + w, y).into(), (1, h).into()),
        ]
    }
}

/// Khung xem trước ô cửa sổ sẽ được xếp vào khi thả chuột (kéo chạm mép màn hình).
#[derive(Default)]
pub struct SnapPreview {
    pub rect: Option<Rectangle32>,
    pub fill: SolidColorBuffer,
    /// Viền trên, dưới, trái, phải.
    pub lines: [SolidColorBuffer; 4],
}

impl SnapPreview {
    /// Đặt khung ở `rect` (không có: không vẽ), tô màu nhấn hiện tại.
    fn set(&mut self, rect: Option<Rectangle32>) {
        self.rect = rect;
        if let Some((fill, lines)) = self.rects() {
            self.fill.update(fill.size, accent(0.16));
            for (buffer, rect) in self.lines.iter_mut().zip(lines) {
                buffer.update(rect.size, accent(0.85));
            }
        }
    }

    /// Vị trí (pixel logic, trên cả màn hình) của nền và từng viền.
    pub fn rects(&self) -> Option<(Rectangle32, [Rectangle32; 4])> {
        let r = self.rect?;
        let t = PREVIEW_LINE;
        let (x, y, w, h) = (r.loc.x, r.loc.y, r.size.w, r.size.h);
        let line = |x, y, w, h| Rectangle::new((x, y).into(), (w, h).into());
        Some((
            line(x + t, y + t, w - 2 * t, h - 2 * t),
            [line(x, y, w, t), line(x, y + h - t, w, t), line(x, y + t, t, h - 2 * t), line(x + w - t, y + t, t, h - 2 * t)],
        ))
    }
}

/// Viền ô đang chọn ở Desktop 2 dày chừng này pixel logic. Các ô nằm sát nhau (không có khe) nên
/// viền vẽ đè lên mép trong của ô; mảnh hơn một pixel thật thì vẽ nhạt đi (xem [`hairline`]).
pub const FOCUS_RING: f64 = 0.3;

/// Viền dày `logical` pixel logic trên màn hình tỉ lệ `scale`: số pixel thật (ít nhất 1) và độ đậm.
/// Mảnh hơn một pixel thật thì vẽ một pixel nhạt theo đúng phần nó phủ, như khử răng cưa một
/// đường mảnh (0,3 px ở tỉ lệ 1 = một pixel đậm 30%).
pub fn hairline(logical: f64, scale: f64) -> (i32, f32) {
    let px = logical * scale;
    if px < 1.0 { (1, px.max(0.0) as f32) } else { (px.round() as i32, 1.0) }
}

/// Viền màu nhấn mảnh quanh ô đang chọn ở Desktop 2, vẽ đè lên mép trong của ô.
pub struct TileRing {
    /// Cửa sổ của ô đang chọn; `None`: không vẽ.
    pub window: Option<Window>,
    /// Ô của cửa sổ (pixel logic, trên cả màn hình).
    pub rect: Rectangle32,
    /// Độ dày (pixel thật) và màu (đã nhân độ đậm) của viền.
    pub thickness: i32,
    pub color: [f32; 4],
    /// Mã của bốn cạnh trên, dưới, trái, phải, và bộ đếm đổi màu (để bộ vẽ biết vùng nào cần vẽ lại).
    pub ids: [Id; 4],
    pub commit: CommitCounter,
}

impl Default for TileRing {
    fn default() -> Self {
        Self {
            window: None,
            rect: Rectangle::default(),
            thickness: 0,
            color: [0.0; 4],
            ids: std::array::from_fn(|_| Id::new()),
            commit: CommitCounter::default(),
        }
    }
}

impl TileRing {
    /// Bốn cạnh trên, dưới, trái, phải của viền, pixel thật tính từ góc màn hình `out_loc`. Mép ô
    /// làm tròn theo cùng cách với cửa sổ nên viền khớp đúng mép cửa sổ.
    pub fn edges(&self, out_loc: Point<i32, Logical>, scale: f64) -> [Rectangle<i32, Physical>; 4] {
        let r = self.rect;
        let at = |x: i32, y: i32| (Point::<i32, Logical>::from((x, y)) - out_loc).to_physical_precise_round::<f64, i32>(scale);
        let (a, b) = (at(r.loc.x, r.loc.y), at(r.loc.x + r.size.w, r.loc.y + r.size.h));
        let (w, h) = (b.x - a.x, b.y - a.y);
        let t = self.thickness.min(w / 2).min(h / 2).max(0);
        let line = |x, y, w: i32, h: i32| Rectangle::new((x, y).into(), (w.max(0), h.max(0)).into());
        [line(a.x, a.y, w, t), line(a.x, b.y - t, w, t), line(a.x, a.y + t, t, h - 2 * t), line(b.x - t, a.y + t, t, h - 2 * t)]
    }
}

/// Vạch màu nhấn trên khe đang kéo hoặc đang rê chuột ở Desktop 2: trên mọi ô, dưới cửa sổ nổi.
#[derive(Default)]
pub struct DividerLine {
    /// Ô trên cùng, vạch vẽ ngay trên nó; `None`: không vẽ.
    window: Option<Window>,
    /// Góc trên trái, pixel logic trên cả màn hình.
    pub loc: Point<f64, Logical>,
    pub buffer: SolidColorBuffer,
}

/// Ảnh thanh tiêu đề và viền của các cửa sổ đang hiện, giữ lại giữa các khung hình (chỉ vẽ lại khi
/// có gì đổi).
#[derive(Default)]
pub struct DecoCache {
    /// Nạp font lần đầu cần vẽ; `Some(None)` là đã thử mà không có font.
    fonts: Option<Option<Fonts>>,
    /// Font đang nạp ở luồng nền ([`Self::preload_fonts`]).
    loading: Option<std::thread::JoinHandle<Option<Fonts>>>,
    frames: HashMap<WinId, DecoFrame>,
    pub preview: SnapPreview,
    /// Chỗ thả khi kéo một ô ở Desktop 2 sang chỗ khác.
    pub drop: SnapPreview,
    pub ring: TileRing,
    divider: DividerLine,
}

impl DecoCache {
    /// Nạp font thanh tiêu đề ở luồng nền (đọc file font, hỏi fc-match): lần vẽ đầu không phải chờ ổ.
    pub fn preload_fonts(&mut self) {
        self.preload_with(Fonts::load);
    }

    fn preload_with(&mut self, load: impl FnOnce() -> Option<Fonts> + Send + 'static) {
        match std::thread::Builder::new().name("deco-fonts".into()).spawn(load) {
            Ok(thread) => self.loading = Some(thread),
            Err(e) => eprintln!("Không nạp sẵn được font thanh tiêu đề: {e}"),
        }
    }

    /// Thanh tiêu đề của cửa sổ `window`, nếu có.
    pub fn frame_for(&self, window: &Window) -> Option<&DecoFrame> {
        self.frames.values().find(|f| &f.window == window)
    }

    /// Viền ô đang chọn, nếu `window` là cửa sổ của ô đó.
    pub fn ring_for(&self, window: &Window) -> Option<&TileRing> {
        self.ring.window.as_ref().filter(|w| *w == window).map(|_| &self.ring)
    }

    /// Vạch trên khe, nếu `window` là ô nằm ngay dưới nó.
    pub fn divider_for(&self, window: &Window) -> Option<&DividerLine> {
        self.divider.window.as_ref().filter(|w| *w == window).map(|_| &self.divider)
    }

    /// Bỏ vạch trên khe tới lần chuẩn bị sau (ảnh chụp màn hình không có nó).
    pub fn hide_divider(&mut self) {
        self.divider.window = None;
    }

    /// Chuẩn bị phần của Desktop 2 cho lần vẽ tới: viền quanh ô `rect` của cửa sổ đang chọn
    /// (`ring`) trên màn hình tỉ lệ `scale`, khung xem trước chỗ thả `drop`, vạch trên khe `divider`.
    pub fn update_tiles(
        &mut self,
        ring: Option<(Window, Rectangle32)>,
        drop: Option<Rectangle32>,
        divider: Option<DividerSpec>,
        scale: f64,
    ) {
        self.hide_divider();
        if let Some((window, loc, size)) = divider {
            self.divider.buffer.update(size, accent(1.0));
            self.divider.loc = loc;
            self.divider.window = Some(window);
        }
        self.ring.window = None;
        if let Some((window, rect)) = ring {
            let (thickness, alpha) = hairline(FOCUS_RING, scale);
            let color = accent(alpha);
            if (thickness, color) != (self.ring.thickness, self.ring.color) {
                self.ring.commit.increment();
            }
            self.ring.thickness = thickness;
            self.ring.color = color;
            self.ring.rect = rect;
            self.ring.window = Some(window);
        }
        self.drop.set(drop);
    }

    /// Chuẩn bị thanh tiêu đề và viền cho lần vẽ tới (`wanted`: cửa sổ cần vẽ, khung và trạng thái
    /// của nó), và khung xem trước `preview`; `scale`: tỉ lệ màn hình. Chỉ vẽ lại ảnh khi tên, cỡ,
    /// trạng thái hay nút đang rê chuột đổi.
    pub fn update(&mut self, wanted: Vec<DecoSpec>, preview: Option<Rectangle32>, scale: f64) {
        self.preview.set(preview);

        let DecoCache { fonts, frames, loading, .. } = self;
        frames.retain(|id, _| wanted.iter().any(|(w, ..)| w == id));
        for (id, window, frame, spec) in wanted {
            let focused = spec.focused;
            let entry = frames.entry(id).or_insert_with(|| DecoFrame::new(window.clone()));
            entry.window = window;
            entry.frame = frame;
            entry.maximized = spec.maximized;
            let key = (spec, scale.to_bits());
            if entry.spec.as_ref() != Some(&key) {
                let fonts = loaded(fonts, loading);
                let canvas = titlebar::draw(fonts, &key.0, scale as f32);
                let argb = ui_kit::pixels::to_bgrx(&canvas);
                let size = (canvas.width as i32, canvas.height as i32);
                let opaque = vec![Rectangle::from_size(size.into())];
                let buffer = MemoryRenderBuffer::from_slice(&argb, Fourcc::Argb8888, size, 1, Transform::Normal, Some(opaque));
                entry.title = Some((buffer, size));
                entry.spec = Some(key);
            }
            let color = if focused { accent(1.0) } else { BORDER };
            let rects = entry.border_rects();
            for (buffer, rect) in entry.borders.iter_mut().zip(rects) {
                buffer.update(rect.size, color);
            }
        }
    }
}

/// Font đã nạp: chờ nốt luồng nạp sẵn nếu chưa xong, không nạp sẵn thì nạp ngay ở đây.
fn loaded<'a>(fonts: &'a mut Option<Option<Fonts>>, loading: &mut Option<std::thread::JoinHandle<Option<Fonts>>>) -> Option<&'a mut Fonts> {
    fonts.get_or_insert_with(|| loading.take().map_or_else(Fonts::load, |t| t.join().ok().flatten())).as_mut()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_title_bar_waits_for_the_preloaded_fonts() {
        let mut cache = DecoCache::default();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let started = std::time::Instant::now();
        cache.preload_with(move || {
            let _ = gate.recv_timeout(std::time::Duration::from_secs(10));
            None // khác với nạp tại chỗ: máy có font thì `Fonts::load` ra `Some`
        });
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "nạp ở luồng nền");
        release.send(()).unwrap();
        assert!(loaded(&mut cache.fonts, &mut cache.loading).is_none());
        assert!(matches!(cache.fonts, Some(None)) && cache.loading.is_none(), "lấy kết quả của luồng nạp sẵn");
    }

    #[test]
    fn hairline_thinner_than_a_pixel_is_one_faint_pixel() {
        assert_eq!(hairline(0.3, 1.0), (1, 0.3));
        let (t, a) = hairline(0.3, 2.0);
        assert_eq!(t, 1);
        assert!((a - 0.6).abs() < 1e-6);
        assert_eq!(hairline(0.3, 4.0), (1, 1.0));
        assert_eq!(hairline(2.0, 1.5), (3, 1.0));
    }

    #[test]
    fn ring_edges_sit_inside_the_tile() {
        let ring = TileRing { rect: Rectangle::new((10, 40).into(), (100, 50).into()), thickness: 1, ..Default::default() };
        let [top, bottom, left, right] = ring.edges((0, 0).into(), 1.0);
        assert_eq!((top.loc.x, top.loc.y, top.size.w, top.size.h), (10, 40, 100, 1));
        assert_eq!((bottom.loc.x, bottom.loc.y, bottom.size.w, bottom.size.h), (10, 89, 100, 1));
        assert_eq!((left.loc.x, left.loc.y, left.size.w, left.size.h), (10, 41, 1, 48));
        assert_eq!((right.loc.x, right.loc.y, right.size.w, right.size.h), (109, 41, 1, 48));
        // Tỉ lệ 1,5, màn hình thứ hai bắt đầu ở x = 1000 (logic).
        let ring = TileRing { rect: Rectangle::new((1010, 0).into(), (101, 51).into()), thickness: 1, ..Default::default() };
        let [top, _, _, right] = ring.edges((1000, 0).into(), 1.5);
        assert_eq!((top.loc.x, top.size.w), (15, 152));
        assert_eq!(right.loc.x + right.size.w, 167);
    }
}
