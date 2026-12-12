//! Cửa sổ chọn chế độ hiển thị (Super+P), như KDE: bốn nút chế độ và hàng chọn màn hình chính.
//! Phần thuần: bố cục (để test bấm trúng nút nào) và vẽ. Bấm nút nào gửi lệnh nào thì ở
//! `app::picker`; việc mở / đóng bề mặt nằm ở `app::surfaces`.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use textrender::Canvas;
use ui_kit::Painter;
use ui_kit::lucide;
use ui_kit::palette::{accent, FG, MUTED, SURFACE, TRACK, on_accent};

use crate::model::display::{self, Mode};
use crate::ui::bar::Fonts;

/// Bề rộng cửa sổ (pixel logic) và bo góc.
pub const WIDTH: f32 = 360.0;
pub const RADIUS: f32 = 16.0;

const PAD: f32 = 14.0;
const GAP: f32 = 8.0;
const TITLE_H: f32 = 26.0;
const BUTTON_W: f32 = (WIDTH - 2.0 * PAD - GAP) / 2.0;
const BUTTON_H: f32 = 44.0;
const SECTION_H: f32 = 26.0;
const ROW_H: f32 = 34.0;

/// Bốn nút chế độ, theo thứ tự trong lưới 2×2: Extend, Mirror, Only primary, Only external.
pub const MODES: [Mode; 4] = [Mode::Extend, Mode::Mirror, Mode::OnlyPrimary, Mode::OnlyExternal];

/// Hình chữ nhật ở toạ độ logic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Bố cục cửa sổ: chỗ bốn nút chế độ và chỗ từng hàng màn hình.
pub struct Layout {
    pub height: f32,
    pub buttons: [Rect; 4],
    pub rows: Vec<Rect>,
}

/// Bố cục cho `outputs` màn hình (một hàng mỗi màn hình).
pub fn layout(outputs: usize) -> Layout {
    let mut y = PAD + TITLE_H;
    let buttons = [0usize, 1, 2, 3].map(|i| {
        let (c, r) = (i % 2, i / 2);
        Rect {
            x: PAD + c as f32 * (BUTTON_W + GAP),
            y: y + r as f32 * (BUTTON_H + GAP),
            w: BUTTON_W,
            h: BUTTON_H,
        }
    });
    y += 2.0 * BUTTON_H + GAP + SECTION_H;
    let rows = (0..outputs).map(|i| Rect { x: PAD, y: y + i as f32 * ROW_H, w: WIDTH - 2.0 * PAD, h: ROW_H }).collect();
    Layout { height: y + outputs as f32 * ROW_H + PAD, buttons, rows }
}

/// Chỗ bấm trong cửa sổ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickHit {
    Mode(Mode),
    Primary(usize),
}

/// Bấm ở (x, y) trúng gì (không trúng: `None`; bấm ra ngoài cửa sổ là việc của catcher).
pub fn hit(l: &Layout, x: f32, y: f32) -> Option<PickHit> {
    for (i, b) in l.buttons.iter().enumerate() {
        if b.contains(x, y) {
            return Some(PickHit::Mode(MODES[i]));
        }
    }
    for (i, r) in l.rows.iter().enumerate() {
        if r.contains(x, y) {
            return Some(PickHit::Primary(i));
        }
    }
    None
}

/// Vẽ cửa sổ: bốn nút chế độ (tô nút đang dùng), hàng chọn màn hình chính (ngôi sao tô màu
/// nhấn cho màn hình chính, màn hình đang tắt thì mờ đi).
pub fn draw(fonts: &mut Fonts, outputs: &[ipc::OutputInfo], k: f32) -> Canvas {
    let current = display::mode(outputs);
    let l = layout(outputs.len());
    let mut c = Canvas::new((WIDTH * k).round() as u32, (l.height * k).round() as u32, SURFACE);
    let mut p = Painter::new(&mut c, k);
    let r = &mut fonts.regular;
    let b = &mut fonts.bold;
    p.text_mid(r, "Display mode", 12.0, PAD + 2.0, PAD + 8.0, MUTED);
    for (i, button) in l.buttons.iter().enumerate() {
        let mode = MODES[i];
        let active = mode == current;
        let cy = button.y + button.h / 2.0;
        p.round_rect(button.x, button.y, button.w, button.h, 12.0, if active { accent() } else { TRACK });
        p.centered(b, mode.label(), 13.0, button.x + button.w / 2.0, cy, if active { on_accent() } else { FG });
    }
    let y = PAD + TITLE_H + 2.0 * BUTTON_H + GAP;
    p.text_mid(r, "Primary screen", 12.0, PAD + 2.0, y + 10.0, MUTED);
    for (i, o) in outputs.iter().enumerate() {
        let row = l.rows[i];
        let cy = row.y + row.h / 2.0;
        let color = if o.enabled { FG } else { MUTED };
        p.centered(r, lucide::STAR, 16.0, PAD + 14.0, cy, if o.primary { accent() } else { MUTED });
        let name_w = row.w - 60.0;
        let name = p.fit(b, display::title(o), 13.0, name_w);
        p.text_mid(b, &name, 13.0, PAD + 34.0, cy, color);
        p.right(r, &o.name, 11.0, PAD + row.w, cy, MUTED);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_cover_the_four_modes_in_order() {
        let l = layout(2);
        assert_eq!(hit(&l, PAD + 1.0, PAD + TITLE_H + 1.0), Some(PickHit::Mode(Mode::Extend)));
        assert_eq!(hit(&l, PAD + BUTTON_W + GAP + 1.0, PAD + TITLE_H + 1.0), Some(PickHit::Mode(Mode::Mirror)));
        assert_eq!(hit(&l, PAD + 1.0, PAD + TITLE_H + BUTTON_H + GAP + 1.0), Some(PickHit::Mode(Mode::OnlyPrimary)));
        assert_eq!(hit(&l, PAD + BUTTON_W + GAP + 1.0, PAD + TITLE_H + BUTTON_H + GAP + 1.0), Some(PickHit::Mode(Mode::OnlyExternal)));
    }

    #[test]
    fn rows_pick_the_primary_screen() {
        let l = layout(2);
        let first = l.rows[0];
        assert_eq!(hit(&l, first.x + 5.0, first.y + 5.0), Some(PickHit::Primary(0)));
        assert_eq!(hit(&l, l.rows[1].x + 5.0, l.rows[1].y + 5.0), Some(PickHit::Primary(1)));
        // Khe giữa hai nút hàng trên và hàng dưới không trúng nút nào.
        let gap_y = l.buttons[0].y + l.buttons[0].h + 1.0;
        assert_eq!(hit(&l, l.buttons[0].x + 1.0, gap_y), None);
        // Chỗ tiêu đề / nhãn phần cũng không trúng.
        assert_eq!(hit(&l, PAD + 2.0, PAD + 8.0), None);
    }

    #[test]
    fn height_grows_with_the_number_of_screens() {
        let one = layout(1).height;
        let two = layout(2).height;
        let three = layout(3).height;
        assert_eq!(two - one, ROW_H);
        assert_eq!(three - two, ROW_H);
    }

    #[test]
    fn mode_wire_names_match_the_compositor() {
        // Compositor (domain::display_modes::Mode::parse) đọc đúng các chuỗi này.
        assert_eq!(crate::model::display::Mode::Extend.wire(), "extend");
        assert_eq!(crate::model::display::Mode::Mirror.wire(), "mirror");
        assert_eq!(crate::model::display::Mode::OnlyPrimary.wire(), "only_primary");
        assert_eq!(crate::model::display::Mode::OnlyExternal.wire(), "only_external");
    }
}
