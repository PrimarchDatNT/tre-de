//! Vẽ màn khoá lên một ảnh bằng CPU. Dùng chung cho bản chạy thật và bản xem trước PNG. Toạ độ
//! trong file này tính bằng pixel logic, nhân `scale` khi vẽ.
//!
//! Bố cục: đồng hồ lớn và ngày ở giữa, bên dưới là tên người dùng, ô mật khẩu (mỗi ký tự một
//! chấm, không bao giờ vẽ chữ thật), dòng trạng thái. Màu theo bảng Materia Manjaro như thanh bar.

use textrender::{Canvas, Renderer, Rgb};
use ui_kit::Painter;
use ui_kit::fonts;
use ui_kit::palette::{accent, DIM, FG, MUTED, PAGE, RAISE, RED, YELLOW};

const ICON_LOCK: &str = ui_kit::lucide::LOCK;
const ICON_USER: &str = ui_kit::lucide::USER;

const FIELD_W: f32 = 300.0;
const FIELD_H: f32 = 44.0;
const DOT: f32 = 8.0;
const DOT_PITCH: f32 = 14.0;

/// Trạng thái ô mật khẩu.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    /// Chưa gõ gì.
    #[default]
    Idle,
    Typing,
    /// Đang kiểm tra (khi sai, PAM cố ý chờ vài giây).
    Checking,
    /// Không mở được, lần thứ `attempts`, kèm lý do.
    Wrong { attempts: u32, message: String },
}

/// Những gì cần để vẽ một khung hình.
pub struct View<'a> {
    pub time: &'a str,
    pub date: &'a str,
    pub user: &'a str,
    /// Số ký tự đã gõ. Bản thân mật khẩu không bao giờ đi vào phần vẽ.
    pub typed: usize,
    pub status: &'a Status,
    pub caps_lock: bool,
}

pub struct Fonts {
    light: Renderer,
    regular: Renderer,
    /// Font đơn cách (chữ số và dấu ":" rộng bằng nhau): đồng hồ cần khép dấu ":" lại.
    mono: bool,
}

impl Fonts {
    /// Font chung đã chọn trong KDE, không thì Google Sans (biểu tượng lấy từ font Lucide; đồng hồ
    /// lớn dùng luôn độ đậm của chữ thường); chưa có thì RobotoMono Nerd Font Propo, không có nữa thì
    /// một font đơn cách thường gặp.
    pub fn load() -> Option<Self> {
        let pair = fonts::load_pair((400.0, 400.0), fonts::NERD_LIGHT)?;
        Some(Self { light: pair.second, regular: pair.first, mono: pair.source.monospaced() })
    }
}

const HINT: &str = "Enter to unlock · Esc to clear";

/// Mép trên của khối giữa (cao chừng 270 px, đặt lệch lên trên một chút cho cân mắt).
fn block_top(height: f32) -> f32 {
    (height / 2.0 - 165.0).max(24.0)
}

/// Dòng trạng thái dưới ô mật khẩu.
fn status_line(status: &Status) -> Option<(String, Rgb)> {
    match status {
        Status::Checking => Some(("Checking…".to_string(), MUTED)),
        Status::Wrong { attempts, message } if *attempts > 1 => Some((format!("{message} · attempt {attempts}"), RED)),
        Status::Wrong { message, .. } => Some((message.clone(), RED)),
        _ => None,
    }
}

/// Một mảnh chữ nhật của màn khoá, tính bằng pixel logic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Bội số nhỏ nhất của pixel logic ra số nguyên pixel thật ở tỉ lệ `scale` (đơn vị 1/120 của
/// fractional-scale): 1.25 là 4, 1.5 là 2.
fn step(scale: f32) -> u32 {
    let (mut a, mut b) = ((scale * 120.0).round().max(1.0) as u32, 120);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    120 / a
}

/// Mảnh phủ đoạn x0..x1 × y0..y1, nới ra tới bội số của `step`.
fn part_around(x0: f32, x1: f32, y0: f32, y1: f32, step: u32) -> Part {
    let s = step as f32;
    let down = |v: f32| (v.max(0.0) / s).floor() as u32 * step;
    let up = |v: f32| (v.max(0.0) / s).ceil() as u32 * step;
    let (x, y) = (down(x0), down(y0));
    Part { x, y, w: up(x1) - x, h: up(y1) - y }
}

/// Hai mảnh của màn khoá có chữ: khối giữa và dòng gợi ý dưới cùng; mọi chỗ khác chỉ có màu nền. Màn thấp
/// tới mức hai mảnh đè lên nhau thì `None` (vẽ cả màn một ảnh).
pub fn parts(fonts: &mut Fonts, v: &View, width: u32, height: u32, scale: f32) -> Option<[Part; 2]> {
    let (w, h, step) = (width as f32, height as f32, step(scale));
    let top = block_top(h);
    let Fonts { light, regular, .. } = fonts;
    let wide = |r: &mut Renderer, s: &str, size: f32| ui_kit::text::measure(r, s, size, scale);
    let user = wide(regular, ICON_USER, 13.0) + 8.0 + wide(regular, v.user, 14.0);
    let status = status_line(v.status).map_or(0.0, |(text, _)| wide(regular, &text, 13.0));
    let text = [wide(light, v.time, 88.0), wide(regular, v.date, 15.0), user, status].into_iter().fold(0.0, f32::max);
    // Lề 16 px mỗi bên cho nét chữ thò ra ngoài bề rộng đo được.
    let centre = (text + 32.0).max(FIELD_W + 40.0).min(w);
    let block = part_around((w - centre) / 2.0, (w + centre) / 2.0, top - 16.0, top + 296.0, step);
    let hint_w = (wide(regular, HINT, 12.0) + 32.0).min(w);
    let hint = part_around((w - hint_w) / 2.0, (w + hint_w) / 2.0, h - 52.0, h - 22.0, step);
    (hint.y >= block.y + block.h).then_some([block, hint])
}

/// Vẽ màn khoá rộng `width` × cao `height` pixel logic ở tỉ lệ `scale`.
pub fn draw(fonts: &mut Fonts, v: &View, width: u32, height: u32, scale: f32) -> Canvas {
    draw_part(fonts, v, width, height, scale, Part { x: 0, y: 0, w: width, h: height })
}

/// Vẽ mảnh `part` của màn khoá `width` × `height`: đúng từng pixel như cắt ra từ [`draw`].
pub fn draw_part(fonts: &mut Fonts, v: &View, width: u32, height: u32, scale: f32, part: Part) -> Canvas {
    let px = |v: u32| (v as f32 * scale).round();
    let mut canvas = Canvas::new(px(part.w) as u32, px(part.h) as u32, PAGE);
    let mut p = Painter::part(&mut canvas, scale, (px(part.x), px(part.y)));
    let Fonts { light, regular, mono } = fonts;
    let (w, h) = (width as f32, height as f32);
    let cx = w / 2.0;

    let top = block_top(h);
    let clock_base = top + 64.0;
    p.clock(light, v.time, 88.0, cx, clock_base, *mono, FG);
    let date_base = clock_base + 36.0;
    p.centered_at(regular, v.date, 15.0, cx, date_base, MUTED);

    // Tên người dùng.
    let user_base = date_base + 66.0;
    let icon_w = p.measure(regular, ICON_USER, 13.0);
    let name_w = p.measure(regular, v.user, 14.0);
    let ux = cx - (icon_w + 8.0 + name_w) / 2.0;
    p.text(regular, ICON_USER, 13.0, ux, user_base, DIM);
    p.text(regular, v.user, 14.0, ux + icon_w + 8.0, user_base, FG);

    // Ô mật khẩu.
    let fx = cx - FIELD_W / 2.0;
    let fy = user_base + 16.0;
    p.round_rect(fx, fy, FIELD_W, FIELD_H, 10.0, RAISE);
    let icon_base = p.mid(regular, 14.0, fy + FIELD_H / 2.0);
    p.text(regular, ICON_LOCK, 14.0, fx + 16.0, icon_base, DIM);
    let checking = matches!(v.status, Status::Checking);
    if v.typed == 0 && !checking {
        let base = p.mid(regular, 13.0, fy + FIELD_H / 2.0);
        p.centered_at(regular, "Password", 13.0, cx, base, DIM);
    } else {
        let room = ((FIELD_W - 2.0 * 44.0 + (DOT_PITCH - DOT)) / DOT_PITCH).floor() as usize;
        let n = v.typed.min(room).max(1);
        let total = n as f32 * DOT_PITCH - (DOT_PITCH - DOT);
        let color = if checking { DIM } else { FG };
        let dy = fy + (FIELD_H - DOT) / 2.0;
        for i in 0..n {
            p.round_rect(cx - total / 2.0 + i as f32 * DOT_PITCH, dy, DOT, DOT, DOT / 2.0, color);
        }
    }
    // Vạch dưới ô: xanh khi đang gõ, đỏ khi sai, xám khi đang kiểm tra.
    let line = match v.status {
        Status::Idle => None,
        Status::Typing => Some(accent()),
        Status::Checking => Some(DIM),
        Status::Wrong { .. } => Some(RED),
    };
    if let Some(color) = line {
        p.round_rect(fx + 10.0, fy + FIELD_H - 2.0, FIELD_W - 20.0, 2.0, 1.0, color);
    }

    // Dòng trạng thái.
    let mut base = fy + FIELD_H + 28.0;
    if let Some((text, color)) = status_line(v.status) {
        p.centered_at(regular, &text, 13.0, cx, base, color);
        base += 22.0;
    }
    if v.caps_lock {
        p.centered_at(regular, "Caps Lock is on", 13.0, cx, base, YELLOW);
    }

    p.centered_at(regular, HINT, 12.0, cx, h - 32.0, DIM);
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_keeps_positions_on_whole_pixels() {
        for (scale, want) in [(1.0, 1), (1.25, 4), (1.5, 2), (2.0, 1), (1.75, 4), (160.0 / 120.0, 3), (141.0 / 120.0, 40)] {
            assert_eq!(step(scale), want, "tỉ lệ {scale}");
            assert!((want as f32 * scale).fract().abs() < 1e-4);
        }
    }

    /// Dán hai mảnh lên nền một màu (đúng như compositor ghép ba bề mặt).
    fn compose(fonts: &mut Fonts, v: &View, width: u32, height: u32, scale: f32, parts: [Part; 2]) -> Canvas {
        let px = |v: u32| (v as f32 * scale).round() as usize;
        let mut out = Canvas::new(px(width) as u32, px(height) as u32, PAGE);
        let (ow, oh) = (out.width as usize, out.height as usize);
        for part in parts {
            let step = step(scale);
            assert_eq!([part.x % step, part.y % step, part.w % step, part.h % step], [0; 4], "{part:?}, tỉ lệ {scale}");
            let piece = draw_part(fonts, v, width, height, scale, part);
            let (x, y, pw) = (px(part.x), px(part.y), piece.width as usize);
            for row in 0..(piece.height as usize).min(oh.saturating_sub(y)) {
                let n = pw.min(ow.saturating_sub(x)) * 3;
                let at = ((y + row) * ow + x) * 3;
                out.pixels[at..at + n].copy_from_slice(&piece.pixels[row * pw * 3..row * pw * 3 + n]);
            }
        }
        out
    }

    /// Bề mặt nhỏ (hai mảnh trên nền một màu) phải ra đúng từng pixel của bản vẽ cả màn.
    #[test]
    fn parts_put_together_match_the_full_screen() {
        let Some(mut fonts) = Fonts::load() else { return };
        let long = "The account is locked due to 3 failed logins (10 minutes left to unlock), please wait and try again";
        let wrong = |attempts, message: &str| Status::Wrong { attempts, message: message.into() };
        let states = [
            (Status::Idle, 0, false),
            (Status::Typing, 1, false),
            (Status::Typing, 80, true),
            (Status::Checking, 9, false),
            (wrong(1, "Wrong password"), 0, false),
            (wrong(3, "Wrong password"), 0, true),
            (wrong(2, long), 0, true),
        ];
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for (width, height) in [(1280, 800), (1367, 769), (640, 500)] {
                for (status, typed, caps_lock) in &states {
                    let v = View { time: "23:47", date: "Wednesday, September 30", user: "Nguyễn Thị Quỳnh Anh", typed: *typed, status, caps_lock: *caps_lock };
                    let parts = parts(&mut fonts, &v, width, height, scale).expect("màn đủ cao thì có hai mảnh");
                    let full = draw(&mut fonts, &v, width, height, scale);
                    let put = compose(&mut fonts, &v, width, height, scale, parts);
                    assert!(put.pixels == full.pixels, "{width}×{height}, tỉ lệ {scale}, {status:?}, {typed}");
                }
            }
        }
    }

    #[test]
    fn parts_stay_small_and_short_screens_are_drawn_whole() {
        let Some(mut fonts) = Fonts::load() else { return };
        let v = View { time: "09:00", date: "Monday, May 5", user: "an", typed: 0, status: &Status::Idle, caps_lock: false };
        let [block, hint] = parts(&mut fonts, &v, 1920, 1080, 2.0).unwrap();
        assert!(block.w <= 360 && block.h <= 320 && hint.w <= 260 && hint.h <= 40, "{block:?} {hint:?}");
        assert_eq!(parts(&mut fonts, &v, 640, 360, 1.0), None);
    }
}
