#![cfg(target_os = "linux")]
//! Phần của `Comp` quanh mỗi khung hình, dùng chung cho mọi backend: hẹn vẽ lại, báo app vẽ khung
//! tiếp theo, chụp một màn hình.

use std::time::Duration;

use smithay::desktop::{Window, layer_map_for_output};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::backend::renderer::element::{RenderElementStates, default_primary_scanout_output_compare};
use smithay::desktop::utils::{send_frames_surface_tree, surface_primary_scanout_output, update_surface_primary_scanout_output};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::compositor::{SurfaceData, with_states};
use smithay::wayland::seat::WaylandFocus;

use crate::domain::stall;
use crate::render::cursor::PointerLook;
use crate::render::elements::Scene;
use crate::state::Comp;
use crate::state::desks::Rectangle32;

/// Bề mặt không hiện trên màn hình nào (bị che kín, ở desktop đang ẩn mà vẫn trong space…) vẫn được
/// báo vẽ, nhưng thưa: mỗi chừng này một lần (như anvil, niri), để app không đứng chờ mãi.
const FRAME_THROTTLE: Duration = Duration::from_millis(995);

/// Lúc thiếu RAM, cửa sổ không được chọn mà bị cửa sổ khác che quá nửa chỉ được báo vẽ mỗi chừng
/// này một lần (5 khung/giây, `send_covered_frames`): app bớt vẽ nên bớt đụng tới buffer GPU đã bị
/// đẩy ra swap. Nạp lại chúng là lúc app giữ khoá buffer, compositor vẽ cửa sổ đó phải đứng chờ
/// (tools/stress-desktop-2026-12-15.md).
const COVERED_EVERY: Duration = Duration::from_millis(200);

/// Theo thứ tự chồng (dưới trước): khung nào bị các khung nằm trên đè lên quá nửa diện tích. Đè ít hơn
/// (cửa sổ nhỏ ở một góc, hộp thoại giữa cửa sổ cha) thì chưa tính: phần lớn khung vẫn đang được xem.
fn covered(geos: &[Rectangle32]) -> Vec<bool> {
    let area = |r: &Rectangle32| i64::from(r.size.w) * i64::from(r.size.h);
    geos.iter()
        .enumerate()
        .map(|(i, g)| {
            let visible: i64 = g.subtract_rects(geos[i + 1..].iter().copied()).iter().map(area).sum();
            visible * 2 < area(g)
        })
        .collect()
}

impl Comp {
    /// Màn hình `output` vừa vẽ: báo các app có hình trên nó được vẽ khung tiếp theo. Đang khoá thì
    /// chỉ báo cho chương trình khoá.
    ///
    /// Mỗi bề mặt chỉ theo nhịp của màn hình chính của nó (màn hình nó hiện nhiều nhất, tần số cao
    /// hơn khi ngang nhau; Smithay ghi lại sau mỗi lần vẽ ở `presentation_feedback`). Trước đây mọi
    /// cửa sổ được báo sau lần vẽ của *mọi* màn hình: cắm màn ngoài 75 Hz cạnh màn laptop 60 Hz thì
    /// video trên màn ngoài nhận ~135 lần báo mỗi giây không đều nhau, Chromium vẽ theo nhịp lộn xộn
    /// đó và video giật.
    pub fn send_frames(&self, output: &Output) {
        let now = self.start_time.elapsed();
        let this = |_: &_, _: &_| Some(output.clone());
        if self.lock.active() {
            if let Some(surface) = self.lock.surface_on(output) {
                send_frames_surface_tree(surface.wl_surface(), output, now, Some(Duration::ZERO), this);
            }
            return;
        }
        let covered = if self.low_memory.is_some() { self.covered_windows() } else { Vec::new() };
        for window in self.space.elements() {
            // Cửa sổ đã có màn hình chính khác: màn hình đó báo, ở đây bỏ qua hẳn (kể cả lần báo
            // thưa mỗi giây, vốn chen một khung lệch nhịp vào video).
            // Màn hình đó đã rút hay đã tắt thì không tính (để Smithay báo thưa như cửa sổ chưa có màn hình).
            let elsewhere = window.wl_surface().is_some_and(|s| {
                with_states(&s, |d| surface_primary_scanout_output(&s, d)).is_some_and(|o| {
                    o != *output && !self.outputs_off.contains(&o.name()) && self.space.outputs().any(|x| *x == o)
                })
            });
            // Thiếu RAM mà bị che: timer của `check_memory` báo, thưa hơn.
            if !elsewhere && !covered.contains(window) {
                window.send_frame(output, now, Some(FRAME_THROTTLE), surface_primary_scanout_output);
            }
        }
        if let Some(icon) = &self.dnd_icon {
            send_frames_surface_tree(&icon.surface, output, now, Some(Duration::ZERO), this);
        }
        // Bề mặt layer-shell (thanh bar…) chỉ nằm trên một màn hình: theo nhịp màn hình đó.
        for layer in layer_map_for_output(output).layers() {
            layer.send_frame(output, now, Some(Duration::ZERO), this);
        }
    }

    /// Cửa sổ đang hiện, không được chọn, mà các cửa sổ nằm trên che quá nửa (`covered`). Cửa sổ ẩn (tab
    /// khác, desktop khác, thu nhỏ) không nằm trong space, đã chỉ được báo vẽ mỗi giây (`send_idle_frames`).
    fn covered_windows(&self) -> Vec<Window> {
        let focused = self.desks.focused().and_then(|id| self.desks.window(id));
        let shown: Vec<(&Window, Rectangle32)> =
            self.space.elements().filter_map(|w| Some((w, self.space.element_geometry(w)?))).collect();
        let geos: Vec<Rectangle32> = shown.iter().map(|(_, g)| *g).collect();
        covered(&geos).into_iter().zip(shown).filter(|(c, (w, _))| *c && Some(*w) != focused).map(|(_, (w, _))| w.clone()).collect()
    }

    /// Mỗi giây: đọc áp lực RAM (`/proc/pressure/memory`). Bắt đầu thiếu RAM thì bật timer
    /// `send_covered_frames`, hết thì tắt; ghi một dòng mỗi lần đổi.
    pub fn check_memory(&mut self) {
        let psi = std::fs::read_to_string("/proc/pressure/memory").ok();
        let Some(avg10) = psi.as_deref().and_then(stall::memory_pressure) else { return };
        let was = self.low_memory.is_some();
        if stall::memory_low(was, avg10) == was {
            return;
        }
        if let Some(timer) = self.low_memory.take() {
            self.loop_handle.remove(timer);
            // Cửa sổ bị che có thể đang chờ báo vẽ: vẽ lại để `send_frames` báo, chậm nhất ở vblank kế tiếp.
            self.queue_redraw();
            eprintln!("Hết thiếu RAM (áp lực {avg10:.0}%): báo vẽ như thường");
            return;
        }
        let timer = self.loop_handle.insert_source(Timer::from_duration(COVERED_EVERY), |_, _, data| {
            data.state.send_covered_frames();
            TimeoutAction::ToDuration(COVERED_EVERY)
        });
        match timer {
            Ok(token) => {
                self.low_memory = Some(token);
                eprintln!("Thiếu RAM (áp lực {avg10:.0}%): cửa sổ bị che chỉ được báo vẽ 5 lần/giây");
            }
            Err(e) => eprintln!("Thiếu RAM (áp lực {avg10:.0}%) mà không bật được timer báo vẽ: {e}"),
        }
    }

    /// Lúc thiếu RAM, mỗi `COVERED_EVERY`: báo vẽ cho cửa sổ bị che còn hiện trên màn hình. Theo timer
    /// chứ không theo lần vẽ của màn hình: app bị che vẽ xong lúc chưa tới lượt được báo thì có thể
    /// không còn gì làm màn hình vẽ lại, nó chờ mãi. Cửa sổ bị che kín vẫn theo `send_idle_frames`
    /// (thưa hơn nữa).
    fn send_covered_frames(&self) {
        if self.lock.active() {
            return;
        }
        let Some(main) = self.main_output() else { return };
        let now = self.start_time.elapsed();
        for window in self.covered_windows() {
            if self.on_shown_screen(&window) {
                window.send_frame(&main, now, Some(Duration::ZERO), |_, _| None);
            }
        }
    }

    /// Cửa sổ có màn hình chính (Smithay ghi sau mỗi lần vẽ) và màn hình đó còn cắm, còn bật.
    fn on_shown_screen(&self, window: &Window) -> bool {
        let shown = |o: &Output| !self.outputs_off.contains(&o.name()) && self.space.outputs().any(|x| x == o);
        window.wl_surface().is_some_and(|s| with_states(&s, |d| surface_primary_scanout_output(&s, d)).is_some_and(|o| shown(&o)))
    }

    /// Mỗi giây (`every_second`): báo vẽ, thưa như `FRAME_THROTTLE` (cả bề mặt con), cho cửa sổ không
    /// hiện trên màn hình nào đang bật:
    /// - cửa sổ ẩn (tab khác ở Desktop 1, desktop khác, thu nhỏ): `arrange` gỡ chúng khỏi space nên
    ///   `send_frames` không bao giờ báo. App vẽ mọi cửa sổ trên một luồng mà chờ báo vẽ thì treo cả
    ///   app: Telegram ép Vulkan fifo (Mesa chờ frame callback không hạn) mở media viewer toàn màn hình,
    ///   cửa sổ chính thành tab ẩn, lần vẽ sau của nó chặn luồng giao diện, media viewer không đóng được;
    /// - cửa sổ trong space mà bị che kín hay màn hình của nó vừa tắt: chỉ được báo ở `send_frames`,
    ///   tức lúc có màn hình vẽ lại. Màn hình đứng yên thì app chờ báo vẽ mãi (app GL có vsync đứng
    ///   hẳn vòng lặp tới khi rê chuột).
    ///
    /// Cửa sổ đang hiện thì để màn hình của nó báo, không chen lần báo lệch nhịp.
    pub fn send_idle_frames(&self) {
        if self.lock.active() {
            return;
        }
        let Some(main) = self.main_output() else { return };
        let now = self.start_time.elapsed();
        for (_, window) in self.desks.windows() {
            let mapped = self.space.element_location(window).is_some();
            if !mapped || !self.on_shown_screen(window) {
                window.send_frame(&main, now, Some(FRAME_THROTTLE), |_, _| None);
            }
        }
    }

    /// Ghi lại màn hình chính của từng cửa sổ theo kết quả lần vẽ `states` trên `output` (cho
    /// `send_frames`). Backend phần cứng làm việc này lúc gom presentation-time (`frames.rs`).
    pub fn update_primary_outputs(&self, output: &Output, states: &RenderElementStates) {
        for window in self.space.elements() {
            window.with_surfaces(|surface, data| {
                update_surface_primary_scanout_output(surface, output, data, states, default_primary_scanout_output_compare);
            });
        }
    }

    /// Màn hình `output` thôi hiện gì (bị tắt): bề mặt đang lấy nó làm màn hình chính thì quên đi,
    /// để màn hình còn bật nhận chúng ngay ở lần vẽ tới. Không có bước này thì cửa sổ từng nằm trên
    /// màn hình tần số cao hơn (75 Hz) chuyển sang màn hình 60 Hz vẫn bị coi là của màn hình đã tắt
    /// và chỉ được báo vẽ mỗi giây một lần.
    pub fn forget_primary_output(&self, output: &Output) {
        let empty = RenderElementStates::default();
        let forget = |surface: &WlSurface, data: &SurfaceData| {
            update_surface_primary_scanout_output(surface, output, data, &empty, default_primary_scanout_output_compare);
        };
        for (_, window) in self.desks.windows() {
            window.with_surfaces(forget);
        }
        for o in self.space.outputs() {
            for layer in layer_map_for_output(o).layers() {
                layer.with_surfaces(forget);
            }
        }
    }
}

impl Comp {
    /// Có gì đó trên màn hình có thể đã đổi: hẹn vẽ lại mọi màn hình (xem `Backend::queue_redraw`).
    pub fn queue_redraw(&mut self) {
        self.backend.queue_redraw();
    }

    /// Đang soi gương (và có từ hai màn hình đang bật): màn hình chính, nguồn của thanh bar, hình nền
    /// cho các màn hình còn lại.
    pub fn mirror_source(&self) -> Option<Output> {
        (self.mirror && self.enabled_outputs().len() > 1).then(|| self.main_output()).flatten()
    }

    /// Cảnh hiện tại để vẽ.
    pub fn scene(&self) -> Scene<'_> {
        Scene { space: &self.space, lock: &self.lock, decor: &self.deco_cache, hide_bar: self.bar_hidden(), mirror_of: self.mirror_source(), held: &[] }
    }

    /// Vẽ màn hình `output` vào một ảnh ẩn rồi đọc điểm ảnh ra (để chụp màn hình): rộng × cao
    /// pixel thật, mỗi điểm ảnh 4 byte R, G, B, A, dòng trên cùng trước. Giống hệt khung đang hiện,
    /// trừ vạch xanh trên khe; có con trỏ nếu `include_cursor`.
    pub fn render_output_pixels(&mut self, output: &Output, include_cursor: bool) -> Result<(i32, i32, Vec<u8>), String> {
        let pos = self.seat.get_pointer().map(|p| p.current_location()).unwrap_or_default();
        self.prepare_decorations();
        self.deco_cache.hide_divider();
        let pointer = PointerLook { status: &self.cursor_status, shape: self.cursor, pos, dnd_icon: self.dnd_icon.as_ref() };
        let (hide_bar, mirror_of) = (self.bar_hidden(), self.mirror_source());
        let scene = Scene { space: &self.space, lock: &self.lock, decor: &self.deco_cache, hide_bar, mirror_of, held: &[] };
        self.backend.capture(output, &scene, include_cursor.then_some(&pointer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::utils::Rectangle;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle32 {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    #[test]
    fn windows_more_than_half_under_others_are_covered() {
        // Hai ô cạnh nhau (chạm cạnh); hai cửa sổ nổi, mỗi cái che 30% ô trái, cùng nhau 60%.
        let geos = [rect(0, 0, 500, 800), rect(500, 0, 500, 800), rect(0, 0, 500, 240), rect(0, 240, 500, 240)];
        assert_eq!(covered(&geos), [true, false, false, false]);
    }

    #[test]
    fn a_small_window_over_a_corner_does_not_cover() {
        let geos = [rect(0, 0, 1000, 800), rect(900, 700, 200, 200)];
        assert_eq!(covered(&geos), [false, false]);
    }

    #[test]
    fn a_dialog_in_the_middle_of_its_parent_does_not_cover_it() {
        // Hộp thoại Lưu (600×400) giữa cửa sổ cha 1200×800: che 25%.
        let geos = [rect(0, 0, 1200, 800), rect(300, 200, 600, 400)];
        assert_eq!(covered(&geos), [false, false]);
    }
}
