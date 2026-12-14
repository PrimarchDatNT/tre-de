#![cfg(target_os = "linux")]
//! Kéo thả cửa sổ tự do ở Desktop 3: di chuyển (có mép dính, kéo chạm mép màn hình để xếp nửa /
//! một phần tư / phóng to) và đổi cỡ. Kéo một ô ở Desktop 2 sang chỗ khác (`TileMoveGrab`): thả vào
//! giữa ô khác để đổi chỗ, sát mép ô để chia ô đó. Bắt đầu theo các đường:
//!
//! - Giữ phím chính rồi kéo chuột trái (di chuyển) hoặc chuột phải (đổi cỡ từ góc/mép gần nhất),
//!   ở bất kỳ đâu trong cửa sổ.
//! - App tự xin khi người dùng kéo thanh tiêu đề hay mép cửa sổ do app vẽ (GTK, Firefox…).
//! - Kéo thanh tiêu đề hay mép do compositor vẽ (`state::decor`).
//!
//! Trong lúc kéo, chuột không đi vào app nào; vị trí và cỡ ghi vào `layout::Floating`, rồi
//! `Comp::arrange` (hẹn ở cuối vòng sự kiện) đặt cửa sổ và báo cỡ cho app. Làm theo khuôn của
//! smallvil (Smithay).

use layout::{Anchor, Geo, Snap, WinId};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, Focus, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
    GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
    GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab, PointerInnerHandle, RelativeMotionEvent,
};
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Serial};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::{SurfaceCachedState, ToplevelSurface};

use crate::domain::input::CursorShape;
use crate::state::Comp;

/// Cửa sổ không nhỏ hơn chừng này khi kéo đổi cỡ (trừ khi app cho phép nhỏ hơn nữa thì vẫn giữ).
const MIN_W: i32 = 160;
const MIN_H: i32 = 100;

/// Các mép đang kéo khi đổi cỡ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl Edges {
    /// Mép theo yêu cầu của app (xdg_toplevel.resize).
    pub fn from_xdg(edge: xdg_toplevel::ResizeEdge) -> Self {
        let bits = edge as u32;
        Self { top: bits & 1 != 0, bottom: bits & 2 != 0, left: bits & 4 != 0, right: bits & 8 != 0 }
    }

    /// Mép gần con trỏ nhất khi đổi cỡ bằng phím chính + chuột phải: chia cửa sổ làm 3×3, ô giữa
    /// tính là góc dưới phải.
    pub fn nearest(geo: Geo, pos: Point<f64, Logical>) -> Self {
        let fx = (pos.x - geo.x as f64) / geo.w.max(1) as f64;
        let fy = (pos.y - geo.y as f64) / geo.h.max(1) as f64;
        let mut e = Self { left: fx < 1.0 / 3.0, right: fx > 2.0 / 3.0, top: fy < 1.0 / 3.0, bottom: fy > 2.0 / 3.0 };
        if e == Self::default() {
            e.right = true;
            e.bottom = true;
        }
        e
    }

    pub fn cursor(self) -> CursorShape {
        match (self.left || self.right, self.top || self.bottom) {
            (true, true) if self.left == self.top => CursorShape::ResizeNwse,
            (true, true) => CursorShape::ResizeNesw,
            (true, false) => CursorShape::ResizeH,
            _ => CursorShape::ResizeV,
        }
    }
}

pub struct MoveGrab {
    start: GrabStartData<Comp>,
    id: WinId,
    /// Vị trí con trỏ ứng với góc `initial` của khung.
    origin: Point<f64, Logical>,
    initial: (i32, i32),
    /// Cửa sổ đang xếp ô (phóng to, nửa màn hình…): chỉ thôi xếp khi con trỏ thật sự kéo đi, để
    /// bấm (bấm đúp) thanh tiêu đề không làm nó giật.
    snapped: bool,
}

/// Kéo xa chừng này pixel thì cửa sổ đang xếp ô mới thôi xếp.
const UNSNAP_DRAG: f64 = 8.0;
/// Mép cửa sổ dính vào mép màn hình hay mép cửa sổ khác khi kéo tới gần trong chừng này pixel.
const MAGNET: i32 = 10;

/// Kéo một cửa sổ ở Desktop 2 sang ô khác. Cửa sổ đứng yên trong ô của nó; khung xem trước chỉ chỗ
/// nó sẽ vào (`Comp::tile_drop`), thả chuột thì chuyển.
pub struct TileMoveGrab {
    start: GrabStartData<Comp>,
    id: WinId,
    /// Đã kéo đủ xa (`UNSNAP_DRAG`): bấm thanh tiêu đề của app rồi thả tại chỗ không làm gì.
    moved: bool,
}

pub struct ResizeGrab {
    start: GrabStartData<Comp>,
    id: WinId,
    edges: Edges,
    initial: Geo,
    min: (i32, i32),
    max: (i32, i32),
}

impl Comp {
    /// Dữ liệu bắt đầu kéo khi app xin: chỉ hợp lệ nếu người dùng đang giữ chuột trên chính app đó.
    pub fn client_grab_start(&self, surface: &ToplevelSurface, serial: Serial) -> Option<GrabStartData<Comp>> {
        let pointer = self.seat.get_pointer()?;
        if !pointer.has_grab(serial) {
            return None;
        }
        let start = pointer.grab_start_data()?;
        let (focus, _) = start.focus.as_ref()?;
        focus.id().same_client_as(&surface.wl_surface().id()).then_some(start)
    }

    /// Dữ liệu bắt đầu kéo khi compositor tự bắt đầu (phím chính + chuột).
    pub fn own_grab_start(&self, button: u32) -> Option<GrabStartData<Comp>> {
        let pointer = self.seat.get_pointer()?;
        Some(GrabStartData { focus: None, button, location: pointer.current_location() })
    }

    /// Bắt đầu kéo di chuyển cửa sổ `id`. Cửa sổ đang xếp ô thì về cỡ cũ khi bắt đầu kéo đi
    /// (xem `MoveGrab::motion`).
    pub fn start_move(&mut self, id: WinId, start: GrabStartData<Comp>, serial: Serial) {
        self.desks.focus(id);
        let Some(floating) = self.desks.float_of_mut(id) else { return };
        let snapped = floating.snap(id).is_some();
        let Some(geo) = floating.geo(id) else { return };
        self.grab_cursor = Some(CursorShape::Move);
        self.update_cursor();
        self.arrange();
        let grab = MoveGrab { origin: start.location, start, id, initial: (geo.x, geo.y), snapped };
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    /// Bắt đầu kéo cửa sổ `id` của Desktop 2 sang ô khác.
    pub fn start_tile_move(&mut self, id: WinId, start: GrabStartData<Comp>, serial: Serial) {
        self.desks.focus(id);
        self.tile_drop = None;
        self.arrange();
        let grab = TileMoveGrab { start, id, moved: false };
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    /// Bắt đầu kéo đổi cỡ cửa sổ `id` theo các mép `edges`.
    pub fn start_resize(&mut self, id: WinId, edges: Edges, start: GrabStartData<Comp>, serial: Serial) {
        if self.desks.float_of(id).is_none_or(|f| f.is_maximized(id)) {
            return; // đang phóng to thì không kéo mép
        }
        self.desks.focus(id);
        let Some(floating) = self.desks.float_of_mut(id) else { return };
        // Đang nửa / một phần tư màn hình: thôi xếp, đổi cỡ từ đúng chỗ đang hiện.
        floating.unsnap_in_place(id);
        let Some(geo) = floating.geo(id) else { return };
        let (min, max) = self
            .desks
            .window(id)
            .and_then(|w| w.toplevel())
            .map(|t| {
                with_states(t.wl_surface(), |states| {
                    let mut guard = states.cached_state.get::<SurfaceCachedState>();
                    let data = guard.current();
                    (data.min_size, data.max_size)
                })
            })
            .unwrap_or_default();
        // `geo` là cả khung; cỡ tối thiểu/tối đa của app chỉ tính phần nội dung.
        let top = self.deco_top(id);
        let min = (min.w.max(MIN_W.min(geo.w)), (min.h + top).max(MIN_H.min(geo.h)));
        let max = (if max.w > 0 { max.w } else { i32::MAX }, if max.h > 0 { max.h + top } else { i32::MAX });
        // Neo các mép đối diện ngay từ lúc bấm: app có thể đổi cỡ trước cả khi chuột di (ví dụ foot
        // làm tròn cỡ theo ô chữ khi vừa thôi xếp nửa màn hình), mép đó vẫn phải đứng yên.
        if let Some(f) = self.desks.float_of_mut(id) {
            f.request_size(id, geo.w, geo.h, Anchor { right: edges.left, bottom: edges.top });
        }
        self.resizing = Some(id);
        self.grab_cursor = Some(edges.cursor());
        self.update_cursor();
        self.arrange();
        let grab = ResizeGrab { start, id, edges, initial: geo, min, max };
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    /// Khung xem trước khi thả cửa sổ tự do `id` đang kéo, con trỏ ở `pos`. Giữ Shift (Super+Shift+kéo,
    /// hay kéo thanh tiêu đề rồi nhấn Shift như KDE): nửa màn hình có con trỏ, cửa sổ dưới con trỏ sang
    /// nửa kia (xem `Floating::split_target`). Không thì chạm mép màn hình là xếp nửa, một phần tư,
    /// phóng to.
    /// Gọi khi chuột di, và khi nhấn / nhả Shift lúc đang kéo.
    pub fn drag_preview(&mut self, id: WinId, pos: Point<f64, Logical>) {
        // Màn hình dưới con trỏ: kéo sang màn hình ngoài rồi chạm mép là xếp trên màn hình đó.
        let area = self.float_area_at(pos);
        self.preview_area = Some(area);
        let shift = self.seat.get_keyboard().is_some_and(|k| k.modifier_state().shift);
        let split = if shift { self.desks.float_of(id).and_then(|f| f.split_target(id, pos.x, pos.y, area)) } else { None };
        self.split_preview = split.map(|d| (id, d));
        self.snap_preview = if split.is_some() { None } else { Snap::at_edge(pos.x, pos.y, area).map(|s| (id, s)) };
    }

    /// Kết thúc kéo (thả chuột, hoặc bị huỷ khi khoá màn hình). Chạy trong lúc Smithay giữ khoá
    /// của chuột, nên chỉ hẹn xếp lại.
    fn end_grab(&mut self) {
        if let Some(id) = self.resizing.take() {
            if let Some(f) = self.desks.float_of_mut(id) {
                f.end_resize(id);
            }
        }
        // Thả cửa sổ đang kéo ở Desktop 2 vào chỗ đang xem trước.
        if let Some((id, drop)) = self.tile_drop.take() {
            self.desks.apply_drop(id, drop);
        }
        // Thả ô của Desktop 2 trên màn hình phụ: thành cửa sổ tự do của màn hình đó.
        if let Some((id, name, geo)) = self.tile_to_side.take() {
            self.desks.drop_to_side(id, &name, geo);
        }
        let moved = self.moving.take();
        // Thả chuột khi đang giữ Shift: chia đôi màn hình (hay ô của cửa sổ dưới con trỏ).
        // Không hỏi vị trí chuột ở đây (Smithay đang giữ khoá của chuột): dùng vùng đã nhớ lúc xem trước.
        let preview_area = self.preview_area.take();
        if let Some((id, drop)) = self.split_preview.take() {
            let area = preview_area.unwrap_or_else(|| self.float_area_of(id));
            if let Some(f) = self.desks.float_of_mut(id) {
                f.apply_split(id, drop, area);
            }
        }
        // Thả chuột khi đang chạm mép màn hình: xếp cửa sổ vào ô đang xem trước.
        if let Some((id, snap)) = self.snap_preview.take() {
            let area = preview_area.unwrap_or_else(|| self.float_area_of(id));
            if let Some(f) = self.desks.float_of_mut(id) {
                f.set_snap(id, Some(snap), area);
            }
        }
        // Thả cửa sổ tự do sang màn hình khác: màn hình phụ thì thành cửa sổ của màn hình đó (giữ chỗ
        // đang hiện); về màn hình chính thì vào desktop đang xem (Desktop 1, 2: thành tab, ô).
        // Màn hình đích là màn hình chứa tâm cửa sổ, nơi nó đang hiện (`Floating::visible_in`), không
        // phải màn hình dưới con trỏ: cửa sổ rộng kéo bằng mép thanh tiêu đề thì con trỏ đã sang màn
        // hình kia mà cửa sổ còn hiện ở màn hình này.
        if let (Some(id), Some(pointer_area)) = (moved, preview_area) {
            let geo = self.desks.float_of(id).and_then(|f| f.geo(id));
            let area = geo.and_then(|g| layout::area_for(g, &self.float_areas())).unwrap_or(pointer_area);
            match self.side_by_area(area) {
                Some(name) => {
                    self.desks.drop_to_side(id, &name, geo.unwrap_or(area));
                }
                None if self.desks.side_of(id).is_some() => {
                    let usable = self.usable_rect();
                    self.desks.drop_to_main(id, usable);
                }
                None => {}
            }
        }
        self.grab_cursor = None;
        self.update_cursor();
        self.arrange_soon();
    }
}

/// Các thao tác chuột khác trong lúc kéo: chuyển tiếp như bình thường (không có app nào nhận).
macro_rules! forward_rest {
    () => {
        fn relative_motion(
            &mut self,
            data: &mut Comp,
            handle: &mut PointerInnerHandle<'_, Comp>,
            focus: Option<(WlSurface, Point<f64, Logical>)>,
            event: &RelativeMotionEvent,
        ) {
            handle.relative_motion(data, focus, event);
        }

        fn button(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &ButtonEvent) {
            handle.button(data, event);
            if handle.current_pressed().is_empty() {
                handle.unset_grab(self, data, event.serial, event.time, true);
            }
        }

        fn axis(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, details: AxisFrame) {
            handle.axis(data, details)
        }

        fn frame(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>) {
            handle.frame(data);
        }

        fn gesture_swipe_begin(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &GestureSwipeBeginEvent) {
            handle.gesture_swipe_begin(data, event)
        }

        fn gesture_swipe_update(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &GestureSwipeUpdateEvent) {
            handle.gesture_swipe_update(data, event)
        }

        fn gesture_swipe_end(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &GestureSwipeEndEvent) {
            handle.gesture_swipe_end(data, event)
        }

        fn gesture_pinch_begin(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &GesturePinchBeginEvent) {
            handle.gesture_pinch_begin(data, event)
        }

        fn gesture_pinch_update(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &GesturePinchUpdateEvent) {
            handle.gesture_pinch_update(data, event)
        }

        fn gesture_pinch_end(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &GesturePinchEndEvent) {
            handle.gesture_pinch_end(data, event)
        }

        fn gesture_hold_begin(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &GestureHoldBeginEvent) {
            handle.gesture_hold_begin(data, event)
        }

        fn gesture_hold_end(&mut self, data: &mut Comp, handle: &mut PointerInnerHandle<'_, Comp>, event: &GestureHoldEndEvent) {
            handle.gesture_hold_end(data, event)
        }

        fn start_data(&self) -> &GrabStartData<Comp> {
            &self.start
        }

        fn unset(&mut self, data: &mut Comp) {
            data.end_grab();
        }
    };
}

impl PointerGrab<Comp> for MoveGrab {
    fn motion(
        &mut self,
        data: &mut Comp,
        handle: &mut PointerInnerHandle<'_, Comp>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let pos = event.location;
        // Màn hình dưới con trỏ (mép dính, thôi xếp ô) và vùng bao mọi màn hình (kéo qua lại giữa
        // các màn hình; thả ra thì cửa sổ được kéo vào trong màn hình của nó).
        let area = data.float_area_at(pos);
        let drag = data.float_drag_area();
        if self.snapped {
            let d = pos - self.origin;
            if d.x.hypot(d.y) < UNSNAP_DRAG {
                return;
            }
            self.snapped = false;
            let Some(floating) = data.desks.float_of_mut(self.id) else { return };
            let before = floating.geo(self.id);
            floating.set_snap(self.id, None, area);
            let target = floating.visible(area).into_iter().find(|p| p.id == self.id).map(|p| p.geo);
            if let (Some(before), Some(target)) = (before, target) {
                // Giữ con trỏ ở cùng tỉ lệ ngang trên cửa sổ, thanh tiêu đề vẫn dưới con trỏ.
                let fx = (self.origin.x - before.x as f64) / before.w.max(1) as f64;
                let x = pos.x - fx * target.w as f64;
                let y = pos.y - (self.origin.y - before.y as f64).min(20.0);
                floating.move_to(self.id, x.round() as i32, y.round() as i32, drag);
            }
            if let Some(g) = floating.geo(self.id) {
                self.initial = (g.x, g.y);
            }
            self.origin = pos;
            data.arrange_soon();
            return;
        }
        let delta = pos - self.origin;
        let x = (self.initial.0 as f64 + delta.x).round() as i32;
        let y = (self.initial.1 as f64 + delta.y).round() as i32;
        let Some(floating) = data.desks.float_of_mut(self.id) else { return };
        let (x, y) = floating.magnet(self.id, x, y, area, MAGNET);
        floating.move_to(self.id, x, y, drag);
        data.moving = Some(self.id);
        data.drag_preview(self.id, pos);
        data.arrange_soon();
    }

    forward_rest!();
}

impl PointerGrab<Comp> for TileMoveGrab {
    fn motion(
        &mut self,
        data: &mut Comp,
        handle: &mut PointerInnerHandle<'_, Comp>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let pos = event.location;
        if !self.moved {
            let d = pos - self.start.location;
            if d.x.hypot(d.y) < UNSNAP_DRAG {
                return;
            }
            self.moved = true;
            data.grab_cursor = Some(CursorShape::Move);
            data.update_cursor();
        }
        let usable = data.usable_rect();
        // Con trỏ sang màn hình phụ: thả ra thì ô thành cửa sổ tự do ở đó, cỡ của ô, thanh tiêu đề
        // dưới con trỏ.
        let area = data.float_area_at(pos);
        if let Some(name) = data.side_by_area(area) {
            let (w, h) = data.desks.target(self.id).map_or((800, 600), |r| (r.size.w, r.size.h));
            let (w, h) = (w.min(area.w), h.min(area.h));
            let x = (pos.x.round() as i32 - w / 2).clamp(area.x, area.right() - w);
            let y = (pos.y.round() as i32 - 16).clamp(area.y, area.bottom() - h);
            data.tile_to_side = Some((self.id, name, Geo::new(x, y, w, h)));
            data.tile_drop = None;
            return;
        }
        data.tile_to_side = None;
        // Khung xem trước được vẽ ở khung hình tới (chuột di chuyển là đã hẹn vẽ lại).
        data.tile_drop = data.desks.drop_target(self.id, (pos.x, pos.y), usable).map(|d| (self.id, d));
    }

    forward_rest!();
}

impl PointerGrab<Comp> for ResizeGrab {
    fn motion(
        &mut self,
        data: &mut Comp,
        handle: &mut PointerInnerHandle<'_, Comp>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let delta = event.location - self.start.location;
        let (dx, dy) = (delta.x.round() as i32, delta.y.round() as i32);
        let mut w = self.initial.w;
        let mut h = self.initial.h;
        if self.edges.left {
            w -= dx;
        } else if self.edges.right {
            w += dx;
        }
        if self.edges.top {
            h -= dy;
        } else if self.edges.bottom {
            h += dy;
        }
        let w = w.clamp(self.min.0, self.max.0.max(self.min.0));
        let h = h.clamp(self.min.1, self.max.1.max(self.min.1));
        let anchor = Anchor { right: self.edges.left, bottom: self.edges.top };
        if let Some(f) = data.desks.float_of_mut(self.id) {
            f.request_size(self.id, w, h, anchor);
        }
        data.arrange_soon();
    }

    forward_rest!();
}
