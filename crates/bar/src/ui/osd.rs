//! Phím âm lượng / độ sáng: tính mức mới, và vẽ bảng mức (OSD) hiện một lúc ở giữa phía dưới màn
//! hình mỗi lần bấm. Viên ghi desktop vừa chuyển tới (Super+1 / 2 / 3) cũng là một bảng như vậy.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use textrender::Rgb;
use ui_kit::retained::{Damage, Node, NodePainter, Rect};
use ui_kit::palette::{accent, FG, MUTED, RED, SURFACE, TRACK, YELLOW};

use crate::ui::bar::Fonts;
use crate::ui::desktop_tabs::{self, DeskTab, PILL_TALL, PILL_W};
use crate::ui::glyphs::{I_MIC, I_MIC_OFF, I_MUSIC, I_MUTED, I_SUN, volume_icon};

/// Cỡ bảng (pixel logic) và bo góc.
pub const WIDTH: f32 = 300.0;
pub const HEIGHT: f32 = 56.0;
pub const RADIUS: f32 = 16.0;
/// Cách mép dưới màn hình, khi không biết chiều cao màn hình.
pub const MARGIN_BOTTOM: i32 = 300;

/// Âm lượng: bước mỗi lần bấm, theo phần trăm (KDE plasma-pa: VolumeStep mặc định 5, Shift 1).
pub const VOLUME_STEP: i32 = 5;
/// Độ sáng chia 20 nấc (KDE PowerDevil); đèn nền chỉ có ít mức thật (≤ 20) thì mỗi mức một nấc.
pub const BRIGHTNESS_STEPS: u64 = 20;

/// Bảng mức đang hiện.
#[derive(Clone, Debug, PartialEq)]
pub enum Osd {
    /// Âm lượng 0…1 (có thể quá 1 nếu đã khuếch đại ở chỗ khác).
    Volume { level: f32, muted: bool },
    Mic { muted: bool },
    Brightness { level: f32 },
    /// Phím phát nhạc: biểu tượng việc vừa làm (hoặc trạng thái phát/dừng), tên bài, ca sĩ · app.
    Media { icon: &'static str, title: String, subtitle: String },
    /// Máy không có thứ để chỉnh (không có loa, màn hình không chỉnh được độ sáng).
    Unavailable { icon: &'static str, text: &'static str },
    /// Vừa chuyển sang desktop này (1, 2, 3).
    Desk(u8),
}

impl Osd {
    pub fn no_audio() -> Self {
        Osd::Unavailable { icon: I_MUTED, text: "No audio device" }
    }

    pub fn no_mic() -> Self {
        Osd::Unavailable { icon: I_MIC_OFF, text: "No microphone" }
    }

    pub fn no_backlight() -> Self {
        Osd::Unavailable { icon: I_SUN, text: "Brightness not adjustable" }
    }

    pub fn no_player() -> Self {
        Osd::Unavailable { icon: I_MUSIC, text: "No media player" }
    }
}

/// Âm lượng mới, như KDE: lấy mức hiện tại làm tròn tới 1%, cộng/trừ 5% (Shift: 1%), không
/// vượt 100%. Khác KDE một chỗ: đang khuếch đại quá 100% (đặt ở app khác) thì phím tăng giữ nguyên
/// và phím giảm giảm dần từ đó, thay vì kéo ngay về 100%.
pub fn next_volume(cur: f32, up: bool, fine: bool) -> f32 {
    if up && cur >= 1.0 {
        return cur;
    }
    let step = if fine { 1 } else { VOLUME_STEP };
    let now = (cur * 100.0).round() as i32;
    let pct = now + if up { step } else { -step };
    pct.clamp(0, now.max(100)) as f32 / 100.0
}

/// Độ sáng mới, như KDE PowerDevil. `max` là mức thật lớn nhất của đèn nền (0 nếu không biết).
///
/// - Bước thường: một nấc trong `BRIGHTNESS_STEPS` nấc, làm tròn về nấc (37% → 40% hoặc 35%).
/// - Shift: thêm/bớt 1% (ít nhất một mức thật), không làm tròn.
/// - Bước nào không đổi được mức thật (đèn nền ít mức) thì đi thêm một mức.
/// - Thấp nhất 0%: phần đặt độ sáng vẫn giữ ít nhất một mức thật, đèn nền không tắt hẳn.
pub fn next_brightness(cur: f32, max: u64, up: bool, fine: bool) -> f32 {
    let max = if max == 0 { 100 } else { max };
    let raw = (cur * max as f32).round() as i64;
    let mut new = if fine {
        let step = (max as f32 / 100.0).round().max(1.0) as i64;
        raw + if up { step } else { -step }
    } else {
        let steps = BRIGHTNESS_STEPS.min(max) as f32;
        // Sai số dấu phẩy động: 0.3 * 20 có thể ra 5.9999.
        let k = cur * steps;
        let k = if up { (k + 1e-3).floor() + 1.0 } else { (k - 1e-3).ceil() - 1.0 };
        (k.clamp(0.0, steps) / steps * max as f32).round() as i64
    };
    if new == raw {
        new += if up { 1 } else { -1 };
    }
    new.clamp(0, max as i64) as f32 / max as f32
}

/// Một phần của bảng mức (như `panel::Part`): mang mọi thứ hàm vẽ của nó đọc, vẽ trong vùng của nó.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Biểu tượng bên trái, giữa (30, giữa bảng).
    Icon { icon: &'static str, size: f32, color: Rgb },
    /// Thanh mức 0…1 (quá 1 thì đầy).
    Level(f32),
    /// Phần trăm bên phải thanh mức.
    Percent { text: String, color: Rgb },
    /// Một dòng chữ bắt đầu sau biểu tượng, giữa `cy` (dài thì cắt bớt).
    Line { text: String, size: f32, color: Rgb, cy: f32 },
    /// Một trong ba tab desktop.
    Desk { tab: DeskTab, active: bool },
    /// "Desktop N" sau ba tab.
    DeskName(u8),
}

/// Bảng mức đã vẽ: ảnh (chưa bo góc; xem [`crate::ui::popup_argb`]) và các phần trên nó.
pub type Drawn = ui_kit::retained::Frame<Part, ()>;

/// Thanh mức từ `LEVEL_X0` tới `LEVEL_X1`; chữ từ `TEXT_X`, cắt bớt ở `TEXT_END`.
const LEVEL_X0: f32 = 54.0;
const LEVEL_X1: f32 = WIDTH - 64.0;
const TEXT_X: f32 = 54.0;
const TEXT_END: f32 = WIDTH - 20.0;
const CY: f32 = HEIGHT / 2.0;
/// Ba tab desktop, và chữ sau chúng.
const DESK_AT: (f32, f32) = (13.0, (HEIGHT - PILL_TALL) / 2.0);
const DESK_NAME_X: f32 = DESK_AT.0 + PILL_W + 19.0;

fn put(c: &mut Vec<Node<Part>>, rect: Rect, part: Part) {
    c.push(Node { rect, props: part });
}

/// Dựng bảng `osd` thành danh sách phần (chưa vẽ gì).
pub fn compose(osd: &Osd) -> Vec<Node<Part>> {
    let mut c = Vec::new();
    let icon_rect = Rect::new(4.0, 0.0, TEXT_X - 6.0, HEIGHT);
    let text_rect = Rect::new(TEXT_X, 0.0, WIDTH - TEXT_X, HEIGHT);
    if let Osd::Desk(desk) = *osd {
        for tab in desktop_tabs::pill() {
            let (x0, x1) = tab.pill_span(DESK_AT.0);
            put(&mut c, Rect::new(x0, DESK_AT.1, x1 - x0, PILL_TALL), Part::Desk { tab, active: tab.d == desk });
        }
        put(&mut c, Rect::new(DESK_NAME_X, 0.0, WIDTH - DESK_NAME_X, HEIGHT), Part::DeskName(desk));
        return c;
    }
    if let Osd::Media { icon, title, subtitle } = osd {
        put(&mut c, icon_rect, Part::Icon { icon, size: 18.0, color: FG });
        let lines = [(title, 14.0, FG), (subtitle, 12.0, MUTED)];
        let lines: Vec<_> = lines.into_iter().filter(|(t, ..)| !t.is_empty()).collect();
        let centers: &[f32] = if lines.len() == 2 { &[CY - 8.5, CY + 9.5] } else { &[CY] };
        for ((text, size, color), cy) in lines.into_iter().zip(centers) {
            put(&mut c, text_rect, Part::Line { text: text.clone(), size, color, cy: *cy });
        }
        return c;
    }
    let (icon, level, muted, text): (&'static str, Option<f32>, bool, Option<String>) = match osd {
        // Tắt tiếng: chỉ chữ, không có thanh mức (như KDE).
        Osd::Volume { level, muted: true } => (volume_icon(*level, true), None, true, Some("Muted".into())),
        Osd::Volume { level, muted: false } => (volume_icon(*level, false), Some(*level), false, None),
        Osd::Brightness { level } => (I_SUN, Some(*level), false, None),
        Osd::Mic { muted: true } => (I_MIC_OFF, None, true, Some("Microphone muted".into())),
        Osd::Mic { muted: false } => (I_MIC, None, false, Some("Microphone on".into())),
        Osd::Unavailable { icon, text } => (icon, None, true, Some((*text).into())),
        Osd::Media { .. } | Osd::Desk(_) => unreachable!("dựng ở trên"),
    };
    put(&mut c, icon_rect, Part::Icon { icon, size: 20.0, color: if muted { MUTED } else { FG } });
    match (level, text) {
        (Some(level), _) => {
            put(&mut c, Rect::new(LEVEL_X0, CY - 3.0, LEVEL_X1 - LEVEL_X0, 6.0), Part::Level(level.clamp(0.0, 1.0)));
            // Quá 100% (khuếch đại): chữ cam, quá 125% chữ đỏ (như KDE).
            let color = if level > 1.25 + 1e-3 {
                RED
            } else if level > 1.0 + 1e-3 {
                YELLOW
            } else {
                FG
            };
            let text = format!("{}%", (level * 100.0).round() as i32);
            put(&mut c, Rect::new(LEVEL_X1 + 2.0, 0.0, WIDTH - LEVEL_X1 - 2.0, HEIGHT), Part::Percent { text, color });
        }
        (None, Some(text)) => put(&mut c, text_rect, Part::Line { text, size: 14.0, color: FG, cy: CY }),
        (None, None) => {}
    }
    c
}

fn size(k: f32) -> (u32, u32) {
    ((WIDTH * k).round() as u32, (HEIGHT * k).round() as u32)
}

/// Vẽ cả bảng ở tỉ lệ `k`.
pub fn draw(fonts: &mut Fonts, osd: &Osd, k: f32) -> Drawn {
    Drawn::new(compose(osd), size(k), k, SURFACE, None, |p, part| draw_part(fonts, p, part))
}

/// Đưa bảng đang hiện `drawn` về `osd`: chỉ vẽ lại phần đổi.
pub fn update(fonts: &mut Fonts, drawn: &mut Drawn, osd: &Osd, k: f32) -> Damage {
    drawn.update(compose(osd), size(k), k, None, |p, part| draw_part(fonts, p, part))
}

fn draw_part(fonts: &mut Fonts, p: &mut NodePainter<()>, part: &Part) {
    let r = &mut fonts.regular;
    match part {
        Part::Icon { icon, size, color } => p.centered(r, icon, *size, 30.0, CY, *color),
        Part::Level(v) => {
            p.round_rect(LEVEL_X0, CY - 3.0, LEVEL_X1 - LEVEL_X0, 6.0, 3.0, TRACK);
            if *v > 0.0 {
                let w = ((LEVEL_X1 - LEVEL_X0) * v).max(6.0);
                p.round_rect(LEVEL_X0, CY - 3.0, w, 6.0, 3.0, accent());
            }
        }
        Part::Percent { text, color } => p.right(r, text, 14.0, TEXT_END, CY, *color),
        Part::Line { text, size, color, cy } => {
            let text = p.fit_trimmed(r, text, *size, TEXT_END - TEXT_X);
            p.text_mid(r, &text, *size, TEXT_X, *cy, *color);
        }
        Part::Desk { tab, active } => tab.draw_pill(p, r, DESK_AT, *active, false),
        Part::DeskName(desk) => {
            p.text_mid(r, &format!("Desktop {desk}"), 18.0, DESK_NAME_X, CY, FG);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn volume_steps_like_kde_and_stop_at_the_ends() {
        // Không làm tròn về bội số: 47% → 52% / 42% (KDE cộng 5 vào mức đã làm tròn tới 1%).
        assert!(close(next_volume(0.47, true, false), 0.52));
        assert!(close(next_volume(0.47, false, false), 0.42));
        assert!(close(next_volume(0.474, true, false), 0.52), "làm tròn mức hiện tại tới 1% trước");
        assert!(close(next_volume(0.47, true, true), 0.48));
        assert!(close(next_volume(0.98, true, false), 1.0));
        assert!(close(next_volume(1.0, true, false), 1.0));
        assert!(close(next_volume(0.03, false, false), 0.0));
        assert!(close(next_volume(0.0, false, false), 0.0));
        // Đã khuếch đại 130% ở app khác: phím tăng giữ nguyên, phím giảm giảm dần.
        assert!(close(next_volume(1.3, true, false), 1.3));
        assert!(close(next_volume(1.3, false, false), 1.25));
    }

    #[test]
    fn brightness_steps_like_powerdevil() {
        // Đèn nền nhiều mức: 20 nấc 5%, làm tròn về nấc.
        assert!(close(next_brightness(0.37, 255, true, false), 102.0 / 255.0), "8 nấc của 255 = 102");
        assert!(close(next_brightness(0.37, 1000, true, false), 0.40));
        assert!(close(next_brightness(0.37, 1000, false, false), 0.35));
        assert!(close(next_brightness(0.40, 1000, true, false), 0.45));
        assert!(close(next_brightness(0.30, 1000, false, false), 0.25), "0.3·20 không bị làm tròn sai");
        assert!(close(next_brightness(0.99, 1000, true, false), 1.0));
        assert!(close(next_brightness(1.0, 1000, true, false), 1.0));
        assert!(close(next_brightness(0.05, 1000, false, false), 0.0), "thấp nhất 0%, đèn nền vẫn sáng một mức");
        assert!(close(next_brightness(0.0, 1000, false, false), 0.0));
        // Shift: 1%, không làm tròn.
        assert!(close(next_brightness(0.37, 1000, true, true), 0.38));
        // Đèn nền chỉ có 7 mức: mỗi lần bấm đổi đúng một mức thật, không đứng yên.
        let mut v = 3.0 / 7.0;
        v = next_brightness(v, 7, true, false);
        assert!(close(v, 4.0 / 7.0));
        v = next_brightness(v, 7, false, false);
        assert!(close(v, 3.0 / 7.0));
        // Shift trên đèn nền ít mức vẫn đổi được một mức.
        assert!(close(next_brightness(3.0 / 7.0, 7, true, true), 4.0 / 7.0));
        // Không biết mức lớn nhất (chế độ thử): coi như 100.
        assert!(close(next_brightness(0.45, 0, true, false), 0.50));
    }

    /// Bấm phím liên tiếp: vẽ lại phần đổi ra đúng như vẽ cả, ở mọi tỉ lệ.
    #[test]
    fn update_matches_full_draw() {
        let Some(mut fonts) = Fonts::load() else { return };
        let media = |title: &str, subtitle: &str| Osd::Media { icon: crate::ui::glyphs::I_PLAY, title: title.into(), subtitle: subtitle.into() };
        let steps = [
            Osd::Volume { level: 0.45, muted: false },
            Osd::Volume { level: 0.5, muted: false },
            Osd::Volume { level: 0.0, muted: false },
            Osd::Volume { level: 1.3, muted: false },
            Osd::Volume { level: 1.3, muted: true },
            Osd::Brightness { level: 0.8 },
            Osd::Mic { muted: true },
            Osd::Mic { muted: false },
            media("A very long song title to test truncation (extended mix)", "Some Artist · Spotify"),
            media("mpv", ""),
            Osd::no_backlight(),
            Osd::Volume { level: 0.05, muted: false },
            Osd::Desk(1),
            Osd::Desk(2),
            Osd::Desk(3),
            Osd::Desk(1),
        ];
        for k in [1.0, 1.25, 1.5, 2.0] {
            let mut drawn = draw(&mut fonts, &steps[0], k);
            for osd in &steps[1..] {
                update(&mut fonts, &mut drawn, osd, k);
                assert!(drawn.canvas.pixels == draw(&mut fonts, osd, k).canvas.pixels, "{osd:?} ở tỉ lệ {k}");
            }
        }
    }

    /// Chuyển desktop liên tiếp: chỉ vẽ lại hai tab và tên desktop.
    #[test]
    fn desktop_pill_redraws_two_tabs_and_the_name() {
        let Some(mut fonts) = Fonts::load() else { return };
        let mut drawn = draw(&mut fonts, &Osd::Desk(1), 1.25);
        let damage = update(&mut fonts, &mut drawn, &Osd::Desk(3), 1.25);
        assert!(matches!(&damage, Damage::Rects(r) if r.len() == 3), "{damage:?}");
    }
}
