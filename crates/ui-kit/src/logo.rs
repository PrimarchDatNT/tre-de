//! Biểu tượng TRE: ô vuông bo góc, hai rãnh trong suốt (một ngang, một chéo) thành chữ T nghiêng và chia
//! ô thành ba dóng tre. Vẽ bằng ba đa giác nên nơi dùng không cần thư viện SVG. File cho hicolor và
//! README là `packaging/icons/tre.svg`: sửa hình thì sửa cả hai (test `matches_the_svg` so chúng).

use textrender::Rgb;

use crate::Painter;

/// Lưới của hình, như `viewBox` của file SVG.
const GRID: f32 = 256.0;
/// Bo góc ngoài.
const R: f32 = 44.0;

/// Bốn đỉnh `(x, y, bo góc)` trên lưới của hình.
type Corners = [(f32, f32, f32); 4];

/// Ba dóng tre và màu của chúng (cố định, không theo màu nhấn).
const PARTS: [(Rgb, Corners); 3] = [
    ([0x41, 0xc7, 0x7c], [(0.0, 0.0, R), (GRID, 0.0, R), (GRID, 64.0, 0.0), (0.0, 64.0, 0.0)]),
    ([0x23, 0x97, 0x5a], [(0.0, 96.0, 0.0), (113.2, 96.0, 0.0), (55.0, GRID, 0.0), (0.0, GRID, R)]),
    ([0x0e, 0x51, 0x30], [(147.2, 96.0, 0.0), (GRID, 96.0, 0.0), (GRID, GRID, R), (89.0, GRID, 0.0)]),
];

/// Hai đầu cung bo của đỉnh `i`: trên cạnh từ đỉnh trước tới, trên cạnh sang đỉnh sau. Đỉnh có bo của
/// hình đều là góc vuông, hai cạnh song song với trục.
fn arc_ends(corners: &Corners, i: usize) -> [(f32, f32); 2] {
    let (x, y, r) = corners[i];
    [corners[(i + 3) % 4], corners[(i + 1) % 4]].map(|(tx, ty, _)| {
        let len = (tx - x).hypot(ty - y);
        (x + (tx - x) / len * r, y + (ty - y) / len * r)
    })
}

/// Đường viền với góc bo chia thành đoạn thẳng ngắn. Không giao góc bo cho `Painter::polygon`: nó bo
/// nhiều nhất nửa cạnh, mà dóng trên và dóng trái có cạnh ngắn hơn hai lần bán kính nên góc sẽ bẹt.
fn outline(corners: &Corners) -> Vec<(f32, f32)> {
    const STEPS: u8 = 16;
    let mut points = Vec::new();
    for (i, &(x, y, r)) in corners.iter().enumerate() {
        if r == 0.0 {
            points.push((x, y));
            continue;
        }
        let [from, to] = arc_ends(corners, i);
        let (cx, cy) = (from.0 + to.0 - x, from.1 + to.1 - y);
        points.extend((0..=STEPS).map(|s| {
            let (sin, cos) = (f32::from(s) / f32::from(STEPS) * std::f32::consts::FRAC_PI_2).sin_cos();
            (cx + (from.0 - cx) * cos + (to.0 - cx) * sin, cy + (from.1 - cy) * cos + (to.1 - cy) * sin)
        }));
    }
    points
}

/// Vẽ biểu tượng cạnh `size`, góc trên bên trái ở `(x, y)` (pixel logic). `size` chia hết cho 8 thì mép
/// rãnh ngang rơi đúng vào điểm ảnh ở mọi tỉ lệ nguyên. Có `tint` thì cả ba dóng cùng màu đó.
pub fn draw(p: &mut Painter, x: f32, y: f32, size: f32, tint: Option<Rgb>) {
    let k = size / GRID;
    for (color, corners) in PARTS {
        let points: Vec<_> = outline(&corners).into_iter().map(|(px, py)| (x + px * k, y + py * k, 0.0)).collect();
        p.polygon(&points, tint.unwrap_or(color));
    }
}

#[cfg(test)]
mod tests {
    use textrender::Canvas;

    use super::*;

    /// Đường `d` của SVG vẽ đúng dóng đó.
    fn path(corners: &Corners) -> String {
        let mut d = String::new();
        for (i, &(_, _, r)) in corners.iter().enumerate() {
            let [from, to] = arc_ends(corners, i);
            d += &format!("{}{} {}", if i == 0 { "M" } else { "L" }, from.0, from.1);
            if r > 0.0 {
                d += &format!("A{r} {r} 0 0 1 {} {}", to.0, to.1);
            }
        }
        d + "Z"
    }

    #[test]
    fn matches_the_svg() {
        let color = include_str!("../../../packaging/icons/tre.svg");
        let symbolic = include_str!("../../../packaging/icons/tre-symbolic.svg");
        for ([r, g, b], corners) in PARTS {
            let d = path(&corners);
            let want = format!(r##"<path d="{d}" fill="#{r:02x}{g:02x}{b:02x}"/>"##);
            assert!(color.contains(&want), "tre.svg thiếu {want}");
            assert!(symbolic.contains(&format!(r#"d="{d}""#)), "tre-symbolic.svg thiếu {d}");
        }
    }

    /// Góc ngoài tròn như ô vuông bo góc cùng bán kính, kể cả ở dóng có cạnh ngắn.
    #[test]
    fn outer_corners_are_round() {
        let mut logo = Canvas::new(128, 128, [0; 3]);
        let mut square = logo.clone();
        draw(&mut Painter::new(&mut logo, 1.0), 0.0, 0.0, 128.0, None);
        square.fill_round_rect(0.0, 0.0, 128.0, 128.0, R / 2.0, [255; 3]);
        for (x, y) in (0..22).flat_map(|y| (0..22).map(move |x| (x, y))) {
            for (x, y) in [(x, y), (127 - x, y), (x, 127 - y), (127 - x, 127 - y)] {
                let i = (y * 128 + x) * 3;
                let (l, s) = (logo.pixels[i + 1], square.pixels[i + 1]);
                assert!((s > 8 || l < 60) && (s < 255 || l >= 0x51), "({x}, {y}): biểu tượng {l}, ô vuông {s}");
            }
        }
    }

    #[test]
    fn grooves_show_the_background() {
        const BG: Rgb = [9, 9, 9];
        for scale in [1.0, 1.5, 2.0] {
            let mut c = Canvas::new(200, 200, BG);
            draw(&mut Painter::new(&mut c, scale), 8.0, 8.0, 64.0, None);
            // Toạ độ trên lưới 256 của hình.
            let at = |gx: f32, gy: f32| {
                let px = |g: f32| ((8.0 + g / 4.0) * scale) as usize;
                let i = (px(gy) * 200 + px(gx)) * 3;
                <Rgb>::try_from(&c.pixels[i..i + 3]).unwrap()
            };
            assert_eq!([at(128.0, 32.0), at(40.0, 150.0), at(200.0, 180.0)], PARTS.map(|p| p.0), "ba dóng, tỉ lệ {scale}");
            assert_eq!([at(20.0, 80.0), at(236.0, 80.0), at(101.0, 176.0), at(2.0, 2.0), at(253.0, 253.0)], [BG; 5], "rãnh và góc bo, tỉ lệ {scale}");
        }
    }
}
