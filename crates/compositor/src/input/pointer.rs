#![cfg(target_os = "linux")]
//! Chuột: di chuyển (kéo khe giữa các ô, hình con trỏ), bấm khe, kéo cửa sổ tự do bằng phím chính
//! + chuột, kéo một ô ở Desktop 2 sang chỗ khác bằng phím chính + chuột trái.

use std::time::{Duration, Instant};

use layout::{Dir, WinId};
use smithay::backend::input::ButtonState;
use smithay::input::pointer::{CursorImageStatus, MotionEvent};
use smithay::utils::{Clock, Logical, Monotonic, Point, SERIAL_COUNTER};

use platform::input::{BTN_LEFT, BTN_RIGHT};

use crate::domain::input::Mod;
use crate::input::grabs::Edges;
use crate::state::desks::tile_area;
use crate::state::decor::DecoHit;
use crate::state::geometry::SurfaceAt;
use crate::state::{Comp, DividerRef};

/// Hai lần bấm khe cách nhau dưới chừng này thì tính là bấm đúp.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Mốc thời gian cho sự kiện chuột, phím do TRE tự gửi: cùng đồng hồ với chuột thật (mili giây từ lúc máy khởi
/// động). Lệch đồng hồ thì app đo tốc độ, bấm đúp thấy thời gian nhảy lùi.
pub(crate) fn event_time() -> u32 {
    Clock::<Monotonic>::new().now().as_millis()
}

/// Khe, phần trang trí, bề mặt của app và gốc của nó (xem [`Comp::under_pointer`]).
type Under = (Option<DividerRef>, Option<(WinId, DecoHit)>, Option<SurfaceAt>);

impl Comp {
    /// Con trỏ di chuyển tới `pos`. Đang kéo khe thì đổi tỉ lệ ngay; con trỏ trên khe thì app
    /// bên dưới không nhận chuột (để con trỏ hiện hình co giãn).
    pub(super) fn pointer_moved(&mut self, pos: Point<f64, Logical>, time: u32) {
        let under = if let Some(drag) = self.drag {
            let along = match drag.dir {
                Dir::Row => pos.x,
                Dir::Col => pos.y,
            } as f32;
            let area = tile_area(self.usable_rect(), self.desks.tree.params.gap as i32);
            self.desks.tree.drag_divider(drag.split, drag.index, along, area);
            self.arrange();
            None
        } else {
            let (divider, deco, surface) = self.under_pointer(pos);
            (self.hover_divider, self.decor.hover) = (divider, deco);
            surface
        };
        self.pointer_on = under.clone();
        // Chuột không nằm trên app nào (nền, khe, thanh tiêu đề, đang kéo): dùng hình con trỏ của
        // compositor, không giữ hình app đặt lần trước (ví dụ con trỏ chữ I).
        if under.is_none() || self.grab_cursor.is_some() {
            self.cursor_status = CursorImageStatus::default_named();
        }
        self.update_cursor();
        let serial = SERIAL_COUNTER.next_serial();
        let pointer = self.seat.get_pointer().expect("chuột");
        pointer.motion(self, under, &MotionEvent { location: pos, serial, time });
        pointer.frame(self);
    }

    /// Thứ nhận chuột ở `pos`: khe giữa hai ô, phần trang trí của cửa sổ, hay bề mặt của app.
    fn under_pointer(&self, pos: Point<f64, Logical>) -> Under {
        // Menu đang mở (giữ chuột) thì khe và thanh tiêu đề không nhận chuột: bấm ra ngoài là để đóng menu.
        if self.lock.active() || self.seat.get_pointer().is_some_and(|p| p.is_grabbed()) {
            return (None, None, self.surface_under(pos));
        }
        let deco = self.deco_at(pos);
        // Hộp thoại (cả thanh tiêu đề, mép của nó) hay cửa sổ toàn màn hình nằm trên khe thì nhận chuột trước.
        let covered = || deco.is_some() || self.window_id_under(pos).is_some_and(|id| self.desks.above_tiles(id));
        let divider = self.divider_at(pos).filter(|_| !covered());
        let surface = if divider.is_some() || deco.is_some() { None } else { self.surface_under(pos) };
        (divider, deco, surface)
    }

    /// Cuối mỗi vòng sự kiện: cảnh vừa đổi (bảng mở hay đóng, cửa sổ mở, đóng, dời, sang desktop khác) mà chuột
    /// đứng yên thì báo app nào giờ nằm dưới con trỏ. Không thì cú bấm kế tiếp vẫn gửi cho app nằm đó lúc trước.
    pub fn sync_pointer(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else { return };
        // Đang giữ nút hay đang kéo: chuột thuộc về thao tác đó tới khi thả.
        if pointer.is_grabbed() || self.drag.is_some() {
            return;
        }
        let (divider, deco, surface) = self.under_pointer(pointer.current_location());
        if divider != self.hover_divider || deco != self.decor.hover || surface != self.pointer_on {
            self.refresh_pointer_focus();
            self.queue_redraw();
        }
    }

    /// Gửi lại vị trí con trỏ hiện tại, để bề mặt dưới con trỏ (và hình con trỏ) được cập nhật
    /// sau khi cảnh thay đổi mà chuột không động đậy (khoá, mở khoá).
    pub fn refresh_pointer_focus(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else { return };
        self.pointer_moved(pointer.current_location(), event_time());
    }

    /// Nút trái được bấm hoặc thả. Trả về `true` nếu compositor dùng cú bấm này cho khe:
    /// bấm để bắt đầu kéo, bấm đúp để chia đều hai ô, thả để kết thúc kéo.
    pub(super) fn divider_button(&mut self, state: ButtonState) -> bool {
        if self.lock.active() {
            return false;
        }
        match state {
            ButtonState::Pressed => {
                let Some(divider) = self.hover_divider else { return false };
                let now = Instant::now();
                let double = self
                    .last_divider_click
                    .is_some_and(|(d, at)| d == divider && now.duration_since(at) < DOUBLE_CLICK);
                if double {
                    self.desks.tree.equalize_pair(divider.split, divider.index);
                    self.last_divider_click = None;
                    self.arrange();
                } else {
                    self.drag = Some(divider);
                    self.last_divider_click = Some((divider, now));
                }
                self.swallow_release = true;
                self.update_cursor();
                true
            }
            ButtonState::Released => {
                if !self.swallow_release {
                    return false;
                }
                self.swallow_release = false;
                self.drag = None;
                self.update_cursor();
                true
            }
        }
    }

    /// Đang giữ phím chính (Alt hoặc Super).
    fn mod_held(&self) -> bool {
        let Some(keyboard) = self.seat.get_keyboard() else { return false };
        let mods = keyboard.modifier_state();
        match self.mod_key {
            Mod::Alt => mods.alt,
            Mod::Super => mods.logo,
        }
    }

    /// Cửa sổ tự do (Desktop 3, lớp nổi): phím chính + chuột trái để di chuyển, + chuột phải để
    /// đổi cỡ từ góc/mép gần nhất. Ô ở Desktop 2: phím chính + chuột trái để kéo sang ô khác. Trả
    /// về `true` nếu đã bắt đầu kéo.
    pub(super) fn start_mod_drag(&mut self, button: u32, serial: smithay::utils::Serial) -> bool {
        if !(button == BTN_LEFT || button == BTN_RIGHT) || !self.mod_held() {
            return false;
        }
        let Some(pointer) = self.seat.get_pointer() else { return false };
        let Some(id) = self.window_id_under(pointer.current_location()) else { return false };
        if button == BTN_LEFT && self.desks.can_drag_tile(id) {
            let Some(start) = self.own_grab_start(button) else { return false };
            self.start_tile_move(id, start, serial);
            return pointer.is_grabbed();
        }
        if !self.desks.is_floating(id) {
            return false;
        }
        let Some(start) = self.own_grab_start(button) else { return false };
        if button == BTN_LEFT {
            self.start_move(id, start, serial);
        } else {
            let Some(f) = self.desks.float_of(id) else { return false };
            let Some(geo) = f.geo(id) else { return false };
            if f.is_maximized(id) {
                return false;
            }
            let edges = Edges::nearest(geo, start.location);
            self.start_resize(id, edges, start, serial);
        }
        pointer.is_grabbed()
    }
}
