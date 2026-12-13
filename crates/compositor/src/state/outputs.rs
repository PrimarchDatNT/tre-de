#![cfg(target_os = "linux")]
//! Màn hình và tỉ lệ hiển thị (HiDPI).
//!
//! Bố cục luôn tính bằng pixel logic; tỉ lệ của màn hình đổi pixel logic ra pixel thật. Tỉ lệ lấy
//! từ cấu hình (`scale`, `scale.<tên màn hình>`), không có thì tự đoán theo cỡ và độ phân giải màn
//! hình (xem [`crate::domain::config::guess_scale`]). Đổi lúc đang chạy bằng Mod+Ctrl+= / - / 0.
//!
//! App được báo tỉ lệ theo hai đường: tỉ lệ lẻ qua wp_fractional_scale (GTK4, Qt6, Firefox,
//! Chromium, foot… vẽ sắc nét đúng tỉ lệ) và tỉ lệ nguyên qua wl_surface.preferred_buffer_scale
//! (app cũ vẽ ở tỉ lệ nguyên lớn hơn rồi compositor thu nhỏ lại).

use smithay::desktop::{LayerSurface, layer_map_for_output};
use smithay::utils::IsAlive;
use smithay::output::{Mode, Output, Scale};
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::Transform;
use smithay::wayland::compositor::{
    SurfaceData, TraversalAction, send_surface_state, with_surface_tree_downward,
};
use smithay::wayland::fractional_scale::with_fractional_scale;

use crate::domain::config::{normalize_scale, step_scale};
use crate::state::desks::Rectangle32;
use crate::state::Comp;

/// Phím tắt đổi tỉ lệ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleStep {
    Up,
    Down,
    /// Về tỉ lệ trong cấu hình, hoặc tỉ lệ tự đoán.
    Reset,
}

fn apply(surface: &WlSurface, data: &SurfaceData, scale: Scale) {
    // Không báo phép xoay cho app: màn hình luôn đặt thẳng (Flipped180 của backend winit chỉ là
    // chuyện nội bộ của bộ vẽ).
    send_surface_state(surface, data, scale.integer_scale(), Transform::Normal);
    with_fractional_scale(data, |fs| fs.set_preferred_scale(scale.fractional_scale()));
}

/// Báo tỉ lệ của `output` cho bề mặt `surface` và các bề mặt con của nó.
pub fn send_scale(surface: &WlSurface, output: &Output) {
    let scale = output.current_scale();
    with_surface_tree_downward(
        surface,
        (),
        |_, _, _| TraversalAction::DoChildren(()),
        |s, data, _| apply(s, data, scale),
        |_, _, _| true,
    );
}

impl Comp {
    /// Các màn hình đang bật (không nằm trong `outputs_off`).
    pub fn enabled_outputs(&self) -> Vec<Output> {
        self.space.outputs().filter(|o| !self.outputs_off.contains(&o.name())).cloned().collect()
    }

    /// Màn hình chứa desktop: màn hình người dùng chọn làm màn hình chính; chưa chọn (hay màn hình
    /// chính bị tắt) thì màn hình đầu tiên đang bật.
    pub fn main_output(&self) -> Option<Output> {
        let primary = self.primary.clone();
        self.enabled_outputs()
            .into_iter()
            .find(|o| Some(o.name().as_str()) == primary.as_deref())
            .or_else(|| self.enabled_outputs().into_iter().next())
    }

    /// Màn hình chính: màn hình người dùng chọn trong phiên này (còn cắm), không thì màn hình đã nhớ
    /// là màn hình chính (`outputs.json`, theo EDID), không thì màn hình laptop, không thì màn hình
    /// đang bật đầu tiên (`main_output`).
    fn refresh_primary(&mut self) {
        use crate::domain::displays::{Identity, load_saved, pick_primary};
        let connected: Vec<(String, Option<String>)> = self
            .space
            .outputs()
            .map(|o| (o.name(), o.user_data().get::<Identity>().and_then(|i| i.identifier.clone())))
            .collect();
        if self.primary_choice.as_ref().is_some_and(|c| !connected.iter().any(|(n, _)| n == c)) {
            self.primary_choice = None;
        }
        let primary = self.primary_choice.clone().or_else(|| pick_primary(&connected, &load_saved()));
        if primary != self.primary {
            eprintln!("Màn hình chính: {}.", primary.as_deref().unwrap_or("màn hình đầu tiên"));
            self.primary = primary;
        }
    }

    fn output_under_pointer(&self) -> Option<Output> {
        let pos = self.seat.get_pointer()?.current_location();
        self.enabled_outputs()
            .into_iter()
            .find(|o| self.space.output_geometry(o).is_some_and(|g| g.to_f64().contains(pos)))
    }

    /// Tỉ lệ nên dùng cho `output`: trong cấu hình, không có thì tỉ lệ tự đoán lúc cắm màn hình.
    /// Màn hình mới (backend vừa dựng): tạo global cho app thấy, ghi tỉ lệ tự đoán `auto_scale`,
    /// đặt chế độ `mode` (chế độ màn hình đề nghị: `preferred`), hướng, tỉ lệ, và đặt bên phải các
    /// màn hình đã có (`outputs_changed` xếp lại theo cỡ logic). Trả về global và tỉ lệ đã chọn.
    pub fn add_output(&mut self, output: &Output, mode: Mode, preferred: Mode, transform: Transform, auto_scale: f64) -> (GlobalId, f64) {
        let global = output.create_global::<Comp>(&self.display_handle);
        self.auto_scale.insert(output.name(), auto_scale);
        let scale = normalize_scale(self.preferred_scale(output));
        let x = self.space.outputs().fold(0, |acc, o| acc + self.space.output_geometry(o).map_or(0, |g| g.size.w));
        output.set_preferred(preferred);
        output.change_current_state(Some(mode), Some(transform), Some(Scale::Fractional(scale)), Some((x, 0).into()));
        self.space.map_output(output, (x, 0));
        (global, scale)
    }

    pub fn preferred_scale(&self, output: &Output) -> f64 {
        let name = output.name();
        self.config.scale_for(&name).unwrap_or_else(|| self.auto_scale.get(&name).copied().unwrap_or(1.0))
    }

    pub fn set_output_scale(&mut self, output: &Output, scale: f64) {
        let scale = normalize_scale(scale);
        if (output.current_scale().fractional_scale() - scale).abs() < 1e-9 {
            return;
        }
        output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        let size = self.space.output_geometry(output).map(|g| g.size).unwrap_or_default();
        eprintln!("Màn hình {}: tỉ lệ {scale} ({}×{} pixel logic)", output.name(), size.w, size.h);
        self.outputs_changed();
    }

    /// Mod+Ctrl+= / - / 0: đổi tỉ lệ của màn hình đang có con trỏ.
    pub fn change_scale(&mut self, step: ScaleStep) {
        let Some(output) = self.output_under_pointer().or_else(|| self.main_output()) else { return };
        let current = output.current_scale().fractional_scale();
        let next = match step {
            ScaleStep::Up => step_scale(current, true),
            ScaleStep::Down => step_scale(current, false),
            ScaleStep::Reset => self.preferred_scale(&output),
        };
        self.set_output_scale(&output, next);
    }

    /// Sau khi cắm/rút màn hình hoặc đổi tỉ lệ: xếp các màn hình thành một hàng ngang theo cỡ
    /// logic, xếp lại thanh bar và cửa sổ, báo cỡ và tỉ lệ mới cho mọi app, rồi vẽ lại.
    /// Màn hình `output` sắp bị bỏ: gỡ các bề mặt layer-shell trên nó, chờ đặt lại.
    pub fn orphan_layers_of(&mut self, output: &Output) {
        let mut map = layer_map_for_output(output);
        let layers: Vec<LayerSurface> = map.layers().cloned().collect();
        for layer in &layers {
            map.unmap_layer(layer);
        }
        self.orphan_layers.extend(layers);
    }

    /// Bề mặt layer-shell đi theo màn hình chính (`follow_main`: thanh bar, bảng của nó…) đang nằm trên
    /// màn hình khác (vừa đổi màn hình chính bằng ngôi sao, Super+P, hay màn hình chính vừa bật lại):
    /// gỡ ra để `place_orphan_layers` đặt lên màn hình chính. Không thì thanh bar ở lại màn hình cũ mà
    /// chuột chỉ dò bề mặt của màn hình chính (`surface_under`): thanh bar không bấm được.
    fn rehome_main_layers(&mut self) {
        self.follow_main.retain(|l| l.alive());
        let Some(main) = self.main_output() else { return };
        let others: Vec<Output> = self.space.outputs().filter(|o| **o != main).cloned().collect();
        for o in others {
            let mut map = layer_map_for_output(&o);
            let moving: Vec<LayerSurface> = map.layers().filter(|l| self.follow_main.contains(l)).cloned().collect();
            for layer in &moving {
                map.unmap_layer(layer);
            }
            drop(map);
            self.orphan_layers.extend(moving);
        }
    }

    /// Đặt các bề mặt layer-shell đang chờ lên màn hình chính (nếu đã có màn hình).
    pub fn place_orphan_layers(&mut self) {
        if self.orphan_layers.is_empty() {
            return;
        }
        let Some(output) = self.main_output() else { return };
        let mut map = layer_map_for_output(&output);
        for layer in std::mem::take(&mut self.orphan_layers).into_iter().filter(|l| l.alive()) {
            eprintln!("Đặt lại bề mặt layer-shell \"{}\" lên màn hình {}.", layer.namespace(), output.name());
            if let Err(e) = map.map_layer(&layer) {
                eprintln!("Không đặt lại được bề mặt layer-shell: {e}");
            }
        }
    }

    /// Xếp các màn hình sau khi cắm/rút, đổi tỉ lệ, đổi màn hình chính, soi gương / mở rộng, tắt /
    /// bật một màn hình. Mở rộng: màn hình chính nằm bên trái, các màn hình còn lại xếp cạnh theo
    /// tên cổng. Soi gương: mọi màn hình trùng nhau ở (0, 0), màn hình phụ đổi tỉ lệ cho hiện trọn
    /// màn hình chính (`apply_mirror_scales`). Màn hình đang tắt xếp tiếp bên phải các màn hình đang
    /// bật, không chồng lên chúng (app không bị báo là đang nằm trên màn hình tắt).
    pub fn outputs_changed(&mut self) {
        self.rehome_main_layers();
        self.place_orphan_layers();
        // Màn hình đã rút: quên việc nó từng bị tắt (cắm lại thì bật như thường).
        self.outputs_off.retain(|name| self.space.outputs().any(|o| &o.name() == name));
        self.refresh_primary();
        // Nắp đang gập: tắt màn hình laptop khi có màn hình ngoài, bật lại khi rút màn hình ngoài.
        self.apply_lid();
        let mut outputs = self.enabled_outputs();
        let primary = self.primary.clone();
        outputs.sort_by(|a, b| {
            let a_primary = Some(a.name().as_str()) == primary.as_deref();
            let b_primary = Some(b.name().as_str()) == primary.as_deref();
            b_primary.cmp(&a_primary).then_with(|| a.name().cmp(&b.name()))
        });
        let mirror = self.mirror && outputs.len() > 1;
        self.apply_mirror_scales(&outputs, mirror);
        let off: Vec<Output> = self.space.outputs().filter(|o| !outputs.contains(o)).cloned().collect();
        let mut x = 0;
        for (i, o) in outputs.iter().chain(off.iter()).enumerate() {
            let enabled = i < outputs.len();
            let loc = if mirror && enabled { (0, 0) } else { (x, 0) };
            if o.current_location() != loc.into() {
                o.change_current_state(None, None, None, Some(loc.into()));
            }
            if self.space.output_geometry(o).is_none_or(|g| g.loc != loc.into()) {
                self.space.map_output(o, loc);
            }
            let w = self.space.output_geometry(o).map_or(0, |g: Rectangle32| g.size.w);
            x = if mirror && enabled { x.max(w) } else { x + w };
            layer_map_for_output(o).arrange();
        }
        self.resize_lock_surfaces();
        self.check_lock_confirmed();
        self.arrange();
        self.queue_redraw();
    }

    /// Soi gương (`mirror`, `outputs[0]` là màn hình chính): các màn hình còn lại đổi tỉ lệ để cỡ logic
    /// vừa đủ chứa màn hình chính (`domain::display_modes::mirror_scale`), nên desktop và thanh bar
    /// hiện trọn trên mọi màn hình dù độ phân giải khác nhau. Tỉ lệ cũ được nhớ và trả lại khi thôi soi
    /// gương (hay khi màn hình đó thành màn hình chính).
    fn apply_mirror_scales(&mut self, outputs: &[Output], mirror: bool) {
        use crate::domain::config::{MAX_SCALE, MIN_SCALE};
        use crate::domain::display_modes::mirror_scale;
        let set = |o: &Output, scale: f64| {
            if (o.current_scale().fractional_scale() - scale).abs() > 1e-9 {
                o.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
            }
        };
        let keep: Vec<String> = if mirror { outputs.iter().skip(1).map(|o| o.name()).collect() } else { Vec::new() };
        let restore: Vec<(String, f64)> = self.mirror_scales.iter().filter(|(n, _)| !keep.contains(n)).map(|(n, s)| (n.clone(), *s)).collect();
        for (name, scale) in restore {
            self.mirror_scales.remove(&name);
            if let Some(o) = self.space.outputs().find(|o| o.name() == name).cloned() {
                set(&o, scale);
                eprintln!("Màn hình {name}: thôi soi gương, về tỉ lệ {scale}.");
            }
        }
        if !mirror {
            return;
        }
        let Some(main) = outputs.first() else { return };
        let Some(main_size) = self.space.output_geometry(main).map(|g| g.size) else { return };
        for o in &outputs[1..] {
            let Some(mode) = o.current_mode() else { continue };
            let px = o.current_transform().transform_size(mode.size);
            let scale = mirror_scale((px.w, px.h), (main_size.w, main_size.h), (MIN_SCALE, MAX_SCALE));
            self.mirror_scales.entry(o.name()).or_insert_with(|| o.current_scale().fractional_scale());
            if (o.current_scale().fractional_scale() - scale).abs() > 1e-9 {
                eprintln!("Màn hình {}: soi gương màn hình {}, tỉ lệ {scale}.", o.name(), main.name());
            }
            set(o, scale);
        }
    }

    /// Báo tỉ lệ cho mọi bề mặt: cửa sổ (cả cửa sổ đang ẩn, để lúc hiện đã đúng tỉ lệ) kèm menu
    /// của chúng, thanh bar, bề mặt khoá. App chỉ nhận tin khi tỉ lệ thật sự đổi.
    pub fn refresh_scales(&self) {
        if let Some(main) = self.main_output() {
            let scale = main.current_scale();
            for (_, w) in self.desks.windows() {
                w.with_surfaces(|s, d| apply(s, d, scale));
            }
        }
        for o in self.space.outputs() {
            let scale = o.current_scale();
            for layer in layer_map_for_output(o).layers() {
                layer.with_surfaces(|s, d| apply(s, d, scale));
            }
        }
        for (o, s) in self.lock.surfaces() {
            send_scale(s.wl_surface(), o);
        }
    }

    /// Màn hình của một bề mặt gốc: bề mặt khoá và thanh bar nằm trên màn hình riêng của chúng,
    /// còn lại (cửa sổ, menu) nằm trên màn hình desktop.
    pub(crate) fn output_of(&self, root: &WlSurface) -> Option<Output> {
        if let Some((o, _)) = self.lock.surfaces().find(|(_, s)| s.wl_surface() == root) {
            return Some(o.clone());
        }
        self.space
            .outputs()
            .find(|o| {
                layer_map_for_output(o)
                    .layer_for_surface(root, smithay::desktop::WindowSurfaceType::TOPLEVEL)
                    .is_some()
            })
            .cloned()
            .or_else(|| self.main_output())
    }
}
