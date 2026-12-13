//! Vùng đặt cửa sổ nổi (popup) khi mở lần đầu.
//!
//! Cửa sổ nổi như hộp thoại, trình quản lý tiến trình, JetBrains Toolbox mở trên màn hình
//! người dùng đang làm việc (màn hình chứa con trỏ), không phải giữa toàn bộ vùng desktop
//! ghép nhiều màn hình. Phần thuần: chỉ số nguyên, không phụ thuộc Smithay, có test.

/// Hình chữ nhật trong toạ độ màn hình (logical, gốc ở góc trên trái vùng desktop).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// Phần chung với hình chữ nhật khác (rỗng thì `None`).
    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let right = (self.x + self.w).min(o.x + o.w);
        let bottom = (self.y + self.h).min(o.y + o.h);
        (right > x && bottom > y).then_some(Rect { x, y, w: right - x, h: bottom - y })
    }
}

/// Màn hình chứa điểm (`x`, `y`). Màn hình chồng nhau (chế độ mirror) thì lấy cái liệt kê trước.
pub fn output_under(rects: &[Rect], x: i32, y: i32) -> Option<Rect> {
    rects.iter().copied().find(|r| r.contains(x, y))
}

/// Vùng cho cửa sổ nổi mở lần đầu: màn hình chứa con trỏ (cắt theo vùng dùng được — mép trên
/// chừa thanh bar), con trỏ không có hoặc nằm ngoài mọi màn hình thì cả vùng dùng được.
pub fn popup_area(usable: Rect, outputs: &[Rect], pointer: Option<(i32, i32)>) -> Rect {
    match pointer.and_then(|(x, y)| output_under(outputs, x, y)) {
        Some(screen) => screen.intersect(&usable).unwrap_or(usable),
        None => usable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hai màn hình kề nhau: HDMI 1920×1080 bên trái (0..1920), LVDS 1366×768 bên phải (1920..3286).
    // Vùng dùng được chừa thanh bar 32 px trên toàn bộ chiều ngang.
    fn setup() -> (Rect, Vec<Rect>) {
        let usable = Rect { x: 0, y: 32, w: 3286, h: 1080 - 32 };
        let screens = vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }, Rect { x: 1920, y: 0, w: 1366, h: 768 }];
        (usable, screens)
    }

    #[test]
    fn pointer_on_second_screen_opens_there() {
        let (usable, screens) = setup();
        // Con trỏ giữa màn hình phụ (LVDS): vùng là màn hình phụ, cắt theo thanh bar như mọi nơi.
        let got = popup_area(usable, &screens, Some((1920 + 683, 400)));
        assert_eq!(got, Rect { x: 1920, y: 32, w: 1366, h: 768 - 32 }, "mở trên màn hình phụ");
    }

    #[test]
    fn pointer_on_primary_opens_there_clipped_by_bar() {
        let (usable, screens) = setup();
        let got = popup_area(usable, &screens, Some((960, 540)));
        assert_eq!(got, Rect { x: 0, y: 32, w: 1920, h: 1080 - 32 }, "màn hình chính cắt mép trên chừa thanh bar");
    }

    #[test]
    fn no_pointer_falls_back_to_whole_usable_area() {
        let (usable, screens) = setup();
        assert_eq!(popup_area(usable, &screens, None), usable);
    }

    #[test]
    fn pointer_outside_every_screen_falls_back_to_usable() {
        let (usable, screens) = setup();
        // Lệch hẳn ra ngoài cả hai màn hình.
        assert_eq!(popup_area(usable, &screens, Some((4000, 3000))), usable);
        assert_eq!(popup_area(usable, &screens, Some((-50, 100))), usable);
    }

    #[test]
    fn no_screens_falls_back_to_usable() {
        let (usable, _) = setup();
        assert_eq!(popup_area(usable, &[], Some((960, 540))), usable);
    }

    #[test]
    fn mirrored_screens_pick_the_first_listed() {
        let usable = Rect { x: 0, y: 32, w: 1920, h: 1080 - 32 };
        // Mirror: hai màn hình cùng chỗ, liệt kê HDMI trước.
        let screens = vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }, Rect { x: 0, y: 0, w: 1920, h: 1080 }];
        let got = popup_area(usable, &screens, Some((100, 100)));
        assert_eq!(got, usable, "màn hình đầu tiên chứa điểm, cắt theo vùng dùng được");
    }

    #[test]
    fn secondary_screen_is_clipped_by_the_bar_strip_too() {
        // Vùng dùng được chừa thanh bar 32 px trên toàn bộ chiều ngang, kể cả màn hình phụ
        // (màn hình phụ mất dải đó): giao của màn hình phụ với usable bắt đầu ở y=32.
        let usable = Rect { x: 0, y: 32, w: 3286, h: 1080 - 32 };
        let screens = vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }, Rect { x: 1920, y: 0, w: 1366, h: 768 }];
        let got = popup_area(usable, &screens, Some((2500, 700)));
        assert_eq!(got, Rect { x: 1920, y: 32, w: 1366, h: 768 - 32 });
    }
}
