//! Ảnh chụp màn hình (cho Spectacle, hay TRE tự chụp khi máy không có Spectacle): thứ cần chụp, ảnh đã
//! chụp, cắt một vùng, ghép nhiều màn hình. Không dính Smithay hay D-Bus (xem `services::screenshot`),
//! test chạy được trên mọi máy.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// Thứ cần chụp.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Mọi màn hình.
    Workspace,
    /// Một màn hình, theo tên (`HDMI-A-1`, giống `QScreen::name()`).
    Screen(String),
    /// Màn hình đang có con trỏ.
    ActiveScreen,
    /// Cửa sổ đang chọn.
    ActiveWindow,
    /// Vùng chữ nhật, toạ độ logic.
    Area { x: i32, y: i32, w: u32, h: u32 },
    /// `0`: cửa sổ dưới con trỏ, `1`: màn hình dưới con trỏ (KWin bắt bấm chọn; ở đây lấy ngay).
    Interactive(u32),
}

/// Ảnh đã chụp: điểm ảnh 4 byte (R, G, B, bỏ qua), dòng trên cùng trước, mỗi dòng `width * 4`.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub width: u32,
    pub height: u32,
    /// Tỉ lệ màn hình (pixel thật trên pixel logic).
    pub scale: f64,
    pub pixels: Vec<u8>,
    /// Tên màn hình, khi chụp một màn hình.
    pub screen: Option<String>,
}

impl Shot {
    /// Cắt một vùng (pixel thật), tự thu lại cho nằm trong ảnh. `None` nếu vùng rỗng.
    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Option<Shot> {
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(self.width as i32), (y + h).min(self.height as i32));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (cw, ch) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let stride = self.width as usize * 4;
        let mut pixels = Vec::with_capacity(cw * ch * 4);
        for row in y0 as usize..y1 as usize {
            let start = row * stride + x0 as usize * 4;
            pixels.extend_from_slice(&self.pixels[start..start + cw * 4]);
        }
        Some(Shot { width: cw as u32, height: ch as u32, scale: self.scale, pixels, screen: None })
    }
}

impl Shot {
    /// Điểm ảnh R, G, B liền nhau (bỏ byte thứ tư), để ghi PNG.
    pub fn rgb(&self) -> Vec<u8> {
        self.pixels.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
    }
}

/// Thứ TRE tự chụp khi máy không có Spectacle, theo tham số của phím tắt (tham số dành cho Spectacle,
/// `input::keys`): `-f` mọi màn hình, `-a` cửa sổ đang chọn, `-r` vùng `area` đã chọn (bằng slurp; không
/// có thì cả màn hình có con trỏ), không có gì thì màn hình có con trỏ.
pub fn target_for(args: &[&str], area: Option<Target>) -> Target {
    match args {
        ["-f", ..] => Target::Workspace,
        ["-a", ..] => Target::ActiveWindow,
        ["-r", ..] => area.unwrap_or(Target::ActiveScreen),
        _ => Target::ActiveScreen,
    }
}

/// Vùng slurp in ra: `x,y wxh` (toạ độ logic). `None` nếu không đọc được hay vùng rỗng.
pub fn parse_slurp(out: &str) -> Option<Target> {
    let (pos, size) = out.trim().split_once(' ')?;
    let (x, y) = pos.split_once(',')?;
    let (w, h) = size.split_once('x')?;
    let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some(Target::Area { x: x.parse().ok()?, y: y.parse().ok()?, w, h })
}

/// Ghép ảnh của nhiều màn hình thành một, mỗi ảnh đặt ở góc `(x, y)` (pixel thật).
pub fn stitch(parts: &[((i32, i32), Shot)]) -> Option<Shot> {
    let left = parts.iter().map(|((x, _), _)| *x).min()?;
    let top = parts.iter().map(|((_, y), _)| *y).min()?;
    let right = parts.iter().map(|((x, _), s)| x + s.width as i32).max()?;
    let bottom = parts.iter().map(|((_, y), s)| y + s.height as i32).max()?;
    let (w, h) = ((right - left) as usize, (bottom - top) as usize);
    let mut pixels = vec![0u8; w * h * 4];
    for ((x, y), s) in parts {
        let (ox, oy) = ((x - left) as usize, (y - top) as usize);
        let row_len = s.width as usize * 4;
        for row in 0..s.height as usize {
            let dst = (oy + row) * w * 4 + ox * 4;
            pixels[dst..dst + row_len].copy_from_slice(&s.pixels[row * row_len..(row + 1) * row_len]);
        }
    }
    let scale = parts.first().map_or(1.0, |(_, s)| s.scale);
    Some(Shot { width: w as u32, height: h as u32, scale, pixels, screen: None })
}

#[cfg(test)]
mod tests {
    #[test]
    fn own_screenshots_follow_the_shortcut() {
        let area = Target::Area { x: 10, y: -20, w: 300, h: 200 };
        assert_eq!(parse_slurp("10,-20 300x200\n"), Some(area.clone()));
        assert_eq!(parse_slurp("10,20 0x5"), None, "vùng rỗng");
        assert_eq!(parse_slurp("selection cancelled"), None);
        assert_eq!(target_for(&["-r"], Some(area.clone())), area);
        assert_eq!(target_for(&["-r"], None), Target::ActiveScreen, "không có slurp: cả màn hình");
        assert_eq!(target_for(&["-f"], None), Target::Workspace);
        assert_eq!(target_for(&["-a"], None), Target::ActiveWindow);
        assert_eq!(target_for(&[], None), Target::ActiveScreen);
        let shot = Shot { width: 2, height: 1, scale: 1.0, pixels: vec![1, 2, 3, 0, 4, 5, 6, 0], screen: None };
        assert_eq!(shot.rgb(), [1, 2, 3, 4, 5, 6]);
    }

    use super::*;

    /// Ảnh `w×h`, mỗi điểm ảnh ghi toạ độ của nó (x, y, số hiệu ảnh, 255).
    fn image(w: u32, h: u32, tag: u8) -> Shot {
        let mut pixels = Vec::new();
        for y in 0..h {
            for x in 0..w {
                pixels.extend_from_slice(&[x as u8, y as u8, tag, 255]);
            }
        }
        Shot { width: w, height: h, scale: 1.0, pixels, screen: None }
    }

    fn at(s: &Shot, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * s.width + x) * 4) as usize;
        s.pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn crop_keeps_rows_and_clamps() {
        let s = image(10, 8, 1);
        let c = s.crop(2, 3, 4, 2).unwrap();
        assert_eq!((c.width, c.height), (4, 2));
        assert_eq!(at(&c, 0, 0), [2, 3, 1, 255]);
        assert_eq!(at(&c, 3, 1), [5, 4, 1, 255]);
        // Lọt ra ngoài thì thu lại.
        let c = s.crop(-3, 6, 100, 100).unwrap();
        assert_eq!((c.width, c.height), (10, 2));
        assert_eq!(at(&c, 0, 0), [0, 6, 1, 255]);
        assert!(s.crop(20, 0, 5, 5).is_none());
        assert!(s.crop(0, 0, 0, 5).is_none());
    }

    #[test]
    fn stitch_places_screens_side_by_side() {
        let a = image(4, 3, 1);
        let b = image(2, 5, 2);
        let s = stitch(&[((0, 0), a), ((4, 0), b)]).unwrap();
        assert_eq!((s.width, s.height), (6, 5));
        assert_eq!(at(&s, 3, 2), [3, 2, 1, 255]);
        assert_eq!(at(&s, 4, 4), [0, 4, 2, 255]);
        assert_eq!(at(&s, 0, 4), [0, 0, 0, 0], "chỗ không có màn hình để trống");
        assert!(stitch(&[]).is_none());
    }
}
