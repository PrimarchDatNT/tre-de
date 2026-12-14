#![cfg(target_os = "linux")]
//! Phần của `Comp` quanh mỗi khung hình, dùng chung cho mọi backend: hẹn vẽ lại, báo app vẽ khung
//! tiếp theo, chụp một màn hình.

use std::time::Duration;

use smithay::desktop::layer_map_for_output;
use smithay::backend::renderer::element::{RenderElementStates, default_primary_scanout_output_compare};
use smithay::desktop::utils::{send_frames_surface_tree, surface_primary_scanout_output, update_surface_primary_scanout_output};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::compositor::{SurfaceData, with_states};
use smithay::wayland::seat::WaylandFocus;

use crate::render::cursor::PointerLook;
use crate::render::elements::Scene;
use crate::state::Comp;

/// Bề mặt không hiện trên màn hình nào (bị che kín, ở desktop đang ẩn mà vẫn trong space…) vẫn được
/// báo vẽ, nhưng thưa: mỗi chừng này một lần (như anvil, niri), để app không đứng chờ mãi.
const FRAME_THROTTLE: Duration = Duration::from_millis(995);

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
        for window in self.space.elements() {
            // Cửa sổ đã có màn hình chính khác: màn hình đó báo, ở đây bỏ qua hẳn (kể cả lần báo
            // thưa mỗi giây, vốn chen một khung lệch nhịp vào video).
            // Màn hình đó đã rút hay đã tắt thì không tính (để Smithay báo thưa như cửa sổ chưa có màn hình).
            let elsewhere = window.wl_surface().is_some_and(|s| {
                with_states(&s, |d| surface_primary_scanout_output(&s, d)).is_some_and(|o| {
                    o != *output && !self.outputs_off.contains(&o.name()) && self.space.outputs().any(|x| *x == o)
                })
            });
            if !elsewhere {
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

    /// Mỗi giây (`every_second`): cửa sổ không hiện trên màn hình nào đang bật (bị che kín, màn hình của
    /// nó vừa tắt) chỉ được báo vẽ ở `send_frames`, tức lúc có màn hình vẽ lại. Màn hình đứng yên thì
    /// không có lần vẽ nào, app chờ báo vẽ mãi (app GL có vsync đứng hẳn vòng lặp tới khi rê chuột).
    /// Ở đây báo cho chúng, vẫn thưa như `FRAME_THROTTLE` (cả bề mặt con). Cửa sổ đang hiện thì để
    /// màn hình của nó báo, không chen lần báo lệch nhịp.
    pub fn send_idle_frames(&self) {
        if self.lock.active() {
            return;
        }
        let Some(main) = self.main_output() else { return };
        let now = self.start_time.elapsed();
        let shown = |o: &Output| !self.outputs_off.contains(&o.name()) && self.space.outputs().any(|x| x == o);
        for window in self.space.elements() {
            let visible = window
                .wl_surface()
                .is_some_and(|s| with_states(&s, |d| surface_primary_scanout_output(&s, d)).is_some_and(|o| shown(&o)));
            if !visible {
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
        Scene { space: &self.space, lock: &self.lock, decor: &self.deco_cache, hide_bar: self.bar_hidden(), mirror_of: self.mirror_source() }
    }

    /// Vẽ màn hình `output` vào một ảnh ẩn rồi đọc điểm ảnh ra (để chụp màn hình): rộng × cao
    /// pixel thật, mỗi điểm ảnh 4 byte R, G, B, A, dòng trên cùng trước. Giống hệt khung đang hiện,
    /// trừ vạch xanh trên khe; có con trỏ nếu `include_cursor`.
    pub fn render_output_pixels(&mut self, output: &Output, include_cursor: bool) -> Result<(i32, i32, Vec<u8>), String> {
        let pos = self.seat.get_pointer().map(|p| p.current_location()).unwrap_or_default();
        self.prepare_decorations();
        let pointer = PointerLook { status: &self.cursor_status, shape: self.cursor, pos, dnd_icon: self.dnd_icon.as_ref() };
        let (hide_bar, mirror_of) = (self.bar_hidden(), self.mirror_source());
        let scene = Scene { space: &self.space, lock: &self.lock, decor: &self.deco_cache, hide_bar, mirror_of };
        self.backend.capture(output, &scene, include_cursor.then_some(&pointer))
    }
}
