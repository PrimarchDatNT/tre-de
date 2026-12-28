//! Ảnh biểu tượng (app trong khay, app trên tab, ảnh bìa bài hát) và cách vẽ thu nhỏ vào ô vuông.

use textrender::Canvas;

/// Ảnh RGBA đã nhân với độ trong suốt (premultiplied), theo hàng. `Eq` để `Arc<Icon>` so bằng con trỏ
/// trước (so props của node vẽ lại, [`crate::retained`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl Icon {
    /// Từ ảnh ARGB32 thứ tự byte mạng (big-endian) của StatusNotifierItem (IconPixmap).
    pub fn from_argb_be(w: i32, h: i32, data: &[u8]) -> Option<Self> {
        let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
        if w == 0 || h == 0 || data.len() < (w * h * 4) as usize {
            return None;
        }
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for px in data.as_chunks::<4>().0.iter().take((w * h) as usize) {
            let (a, r, g, b) = (px[0] as u32, px[1] as u32, px[2] as u32, px[3] as u32);
            rgba.extend_from_slice(&[(r * a / 255) as u8, (g * a / 255) as u8, (b * a / 255) as u8, a as u8]);
        }
        Some(Self { w, h, rgba })
    }

    /// Từ ảnh RGBA thường (chưa nhân độ trong suốt), ví dụ PNG.
    pub fn from_straight_rgba(w: u32, h: u32, mut rgba: Vec<u8>) -> Option<Self> {
        if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
            return None;
        }
        rgba.truncate((w * h * 4) as usize);
        for px in rgba.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            for c in &mut px[..3] {
                *c = (*c as u32 * a / 255) as u8;
            }
        }
        Some(Self { w, h, rgba })
    }

    /// Thu nhỏ trước còn vừa ô `size` pixel (không phóng to): giữ lâu trong bộ nhớ mà vẽ ra ô đó vẫn y như ảnh gốc.
    pub fn shrink_to(self, size: u32) -> Self {
        if size == 0 || self.w.max(self.h) <= size {
            return self;
        }
        let (w, h) = self.fitted(size);
        let rgba = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| self.average(x, y, w, h).map(|c| c as u8)).collect();
        Self { w, h, rgba }
    }

    /// Cỡ của ảnh khi vẽ vừa ô vuông `size` pixel, giữ tỉ lệ khung hình.
    fn fitted(&self, size: u32) -> (u32, u32) {
        let k = (size as f32 / self.w as f32).min(size as f32 / self.h as f32);
        (((self.w as f32 * k).round() as u32).max(1), ((self.h as f32 * k).round() as u32).max(1))
    }

    /// Màu trung bình (RGBA, đã nhân alpha) của vùng ảnh ứng với điểm (dx, dy) khi vẽ ở cỡ `dw` × `dh`.
    fn average(&self, dx: u32, dy: u32, dw: u32, dh: u32) -> [u32; 4] {
        let (sx, sy) = (self.w as f32 / dw as f32, self.h as f32 / dh as f32);
        let (y0, y1) = ((dy as f32 * sy) as u32, (((dy + 1) as f32 * sy).ceil() as u32).min(self.h).max(1));
        let (x0, x1) = ((dx as f32 * sx) as u32, (((dx + 1) as f32 * sx).ceil() as u32).min(self.w).max(1));
        let mut acc = [0u32; 4];
        let mut n = 0u32;
        for yy in y0..y1.max(y0 + 1) {
            for xx in x0..x1.max(x0 + 1) {
                let i = ((yy.min(self.h - 1) * self.w + xx.min(self.w - 1)) * 4) as usize;
                for c in 0..4 {
                    acc[c] += self.rgba[i + c] as u32;
                }
                n += 1;
            }
        }
        acc.map(|c| c / n)
    }
}

/// Vẽ biểu tượng vào ô vuông `size` pixel tại (x, y) của `canvas`, thu nhỏ bằng cách lấy trung bình
/// vùng (mịn hơn lấy điểm gần nhất), trộn theo độ trong suốt.
pub fn draw_icon(canvas: &mut Canvas, icon: &Icon, x: i32, y: i32, size: u32) {
    draw_icon_faded(canvas, icon, x, y, size, 1.0);
}

/// Như `draw_icon`, với độ đậm `opacity` (0 = trong suốt, 1 = như ảnh gốc).
pub fn draw_icon_faded(canvas: &mut Canvas, icon: &Icon, x: i32, y: i32, size: u32, opacity: f32) {
    if size == 0 || opacity <= 0.0 {
        return;
    }
    let fade = (opacity.min(1.0) * 256.0) as u32;
    // Giữ tỉ lệ khung hình, căn giữa trong ô.
    let (dw, dh) = icon.fitted(size);
    let (ox, oy) = (x + (size - dw) as i32 / 2, y + (size - dh) as i32 / 2);
    for dy in 0..dh {
        let py = oy + dy as i32;
        if py < 0 || py >= canvas.height as i32 {
            continue;
        }
        for dx in 0..dw {
            let px = ox + dx as i32;
            if px < 0 || px >= canvas.width as i32 {
                continue;
            }
            let average = icon.average(dx, dy, dw, dh);
            let a = average[3] * fade / 256;
            if a == 0 {
                continue;
            }
            let o = ((py as u32 * canvas.width + px as u32) * 3) as usize;
            for c in 0..3 {
                let src = average[c] * fade / 256;
                let dst = canvas.pixels[o + c] as u32;
                canvas.pixels[o + c] = (src + dst * (255 - a) / 255).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argb_pixmap_is_premultiplied() {
        // Một điểm đỏ nửa trong suốt: A=128, R=255.
        let icon = Icon::from_argb_be(1, 1, &[128, 255, 0, 0]).unwrap();
        assert_eq!(icon.rgba, vec![128, 0, 0, 128]);
        assert!(Icon::from_argb_be(2, 2, &[0; 4]).is_none(), "thiếu dữ liệu");
        let png = Icon::from_straight_rgba(1, 1, vec![255, 255, 255, 51]).unwrap();
        assert_eq!(png.rgba, vec![51, 51, 51, 51]);
    }

    #[test]
    fn an_icon_shrunk_ahead_draws_the_same_pixels() {
        // Ảnh không vuông, màu và độ trong suốt đổi theo từng điểm.
        let (w, h) = (97u32, 61u32);
        let rgba = (0..w * h).flat_map(|i| [i * 7 % 256, i * 13 % 256, i * 29 % 256, i * 31 % 256].map(|c| c as u8)).collect();
        let icon = Icon::from_straight_rgba(w, h, rgba).unwrap();
        for size in [16, 32, 72, 96] {
            let small = icon.clone().shrink_to(size);
            assert_eq!(small.w, size);
            assert!(small.rgba.len() == (small.w * small.h * 4) as usize && small.rgba.len() < icon.rgba.len());
            let draw = |icon: &Icon| {
                let mut canvas = Canvas::new(100, 100, [40, 90, 200]);
                draw_icon_faded(&mut canvas, icon, 1, 2, size, 0.8);
                canvas.pixels
            };
            assert!(draw(&small) == draw(&icon), "{size}");
        }
        assert_eq!(icon.clone().shrink_to(200).w, w, "không phóng to");
    }

    #[test]
    fn icons_are_scaled_into_the_canvas() {
        // Ảnh 4×4 trắng đục, vẽ vào ô 2×2 trên nền đen.
        let icon = Icon { w: 4, h: 4, rgba: vec![255; 64] };
        let mut c = Canvas::new(4, 4, [0, 0, 0]);
        draw_icon(&mut c, &icon, 1, 1, 2);
        assert_eq!(&c.pixels[((c.width + 1) * 3) as usize..][..3], &[255, 255, 255]);
        assert_eq!(&c.pixels[0..3], &[0, 0, 0]);
        draw_icon_faded(&mut c, &icon, 0, 0, 1, 0.0);
        assert_eq!(&c.pixels[0..3], &[0, 0, 0], "trong suốt hẳn thì không vẽ");
    }
}
