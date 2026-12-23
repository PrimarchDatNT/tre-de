#![cfg(target_os = "linux")]
//! Hình học của `Comp`: vùng màn hình (cả màn hình, phần còn trống sau thanh bar), bề mặt và cửa sổ
//! dưới một điểm, giữ con trỏ trong màn hình.


use layout::WinId;
use smithay::desktop::{LayerSurface, WindowSurfaceType, layer_map_for_output};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle};
use smithay::wayland::shell::wlr_layer::{Anchor, ExclusiveZone, Layer, LayerSurfaceCachedState};

use layout::Geo;
use smithay::output::Output;

use crate::state::Comp;
use crate::state::desks::{Rectangle32, float_area};

/// Vùng dùng được của màn hình `output` (đang ở `out`): trừ chỗ các bề mặt layer-shell trên nó giữ
/// riêng (thanh bar). `no_bar` (chế độ không thanh bar): lấy lại chỗ của thanh bar.
fn usable_of(output: &Output, out: Rectangle32, no_bar: bool) -> Rectangle32 {
    let map = layer_map_for_output(output);
    let mut zone = map.non_exclusive_zone();
    if zone.size.w <= 0 || zone.size.h <= 0 {
        return out;
    }
    if no_bar && let Some(bar) = map.layers().find(|l| crate::render::elements::is_bar(l)) {
        zone = with_top_strip(zone, bar_strip(&bar.cached_state()));
    }
    zone.loc += out.loc;
    zone
}

/// Dải trên cùng màn hình mà thanh bar xin giữ riêng, cao chừng này.
fn bar_strip(bar: &LayerSurfaceCachedState) -> i32 {
    match bar.exclusive_zone {
        ExclusiveZone::Exclusive(h) if bar.anchor.contains(Anchor::TOP) => h as i32 + bar.margin.top,
        _ => 0,
    }
}

/// Vùng `zone` thêm lại dải cao `h` ngay trên nó.
fn with_top_strip(mut zone: Rectangle32, h: i32) -> Rectangle32 {
    zone.loc.y -= h;
    zone.size.h += h;
    zone
}

/// Giữ điểm `pos` trong phạm vi các màn hình `geos`. Dùng chung cho luồng chính và luồng input
/// (`backend::udev::input_thread`, dời con trỏ lúc luồng chính kẹt): cùng công thức thì cùng chỗ.
pub fn clamp_to_rects(pos: Point<f64, Logical>, geos: &[Rectangle32]) -> Point<f64, Logical> {
    if geos.is_empty() {
        return pos;
    }
    let min_x = geos.iter().map(|g| g.loc.x).min().unwrap_or(0) as f64;
    let max_x = geos.iter().map(|g| g.loc.x + g.size.w).max().unwrap_or(0) as f64;
    let x = pos.x.clamp(min_x, (max_x - 1.0).max(min_x));
    let max_y = geos
        .iter()
        .find(|g| (g.loc.x as f64..(g.loc.x + g.size.w) as f64).contains(&x))
        .map_or(geos[0].size.h, |g| g.loc.y + g.size.h) as f64;
    (x, pos.y.clamp(0.0, (max_y - 1.0).max(0.0))).into()
}

/// Một bề mặt và gốc của nó trên bàn làm việc: thứ Smithay cần để gửi chuột cho app.
pub type SurfaceAt = (WlSurface, Point<f64, Logical>);

impl Comp {
    /// Vùng của màn hình chính (thanh bar, menu ứng dụng nằm trên đó).
    pub fn output_rect(&self) -> Rectangle32 {
        self.main_output()
            .and_then(|o| self.space.output_geometry(&o))
            .unwrap_or_else(|| Rectangle::from_size((1280, 800).into()))
    }

    /// Vùng còn lại cho cửa sổ trên màn hình chính: màn hình trừ chỗ thanh bar (và bề mặt
    /// layer-shell khác) giữ riêng. Desktop 1, 2 xếp trong vùng này, nên nhiều màn hình thì cửa sổ
    /// không vắt qua ranh giới hai màn hình, không lọt xuống khe dưới màn hình thấp hơn. Cửa sổ tự do
    /// dùng vùng của từng màn hình (`float_areas`).
    pub fn usable_rect(&self) -> Rectangle32 {
        let out = self.output_rect();
        match self.main_output() {
            Some(output) => usable_of(&output, out, self.config.bar_hidden),
            None => out,
        }
    }

    /// Từng màn hình đang bật, màn hình chính trước. Soi gương thì chỉ màn hình chính: các màn hình
    /// khác trùng chỗ và đã được chỉnh tỉ lệ để hiện trọn nó (`Comp::outputs_changed`).
    pub fn screen_rects(&self) -> Vec<Rectangle32> {
        self.screens().into_iter().map(|(_, g)| g).collect()
    }

    /// Như `screen_rects`, kèm màn hình.
    fn screens(&self) -> Vec<(Output, Rectangle32)> {
        let main = self.main_output();
        let mut list: Vec<(Output, Rectangle32)> = Vec::new();
        if let Some(m) = &main {
            if let Some(g) = self.space.output_geometry(m) {
                list.push((m.clone(), g));
            }
        }
        if self.mirror && !list.is_empty() {
            return list;
        }
        for o in self.enabled_outputs() {
            if Some(&o) == main.as_ref() {
                continue;
            }
            if let Some(g) = self.space.output_geometry(&o) {
                list.push((o, g));
            }
        }
        list
    }

    /// Vùng cho cửa sổ tự do (Desktop 3, lớp nổi) trên từng màn hình đang bật, màn hình chính trước:
    /// màn hình trừ chỗ layer-shell giữ (thanh bar trên màn hình chính).
    pub fn float_areas(&self) -> Vec<Geo> {
        let list: Vec<Geo> = self.screens().iter().map(|(o, g)| float_area(usable_of(o, *g, self.config.bar_hidden))).collect();
        if list.is_empty() { vec![float_area(self.usable_rect())] } else { list }
    }

    /// Màn hình đang hiện cửa sổ `id` (app vẽ theo tỉ lệ của màn hình này): cửa sổ của màn hình phụ
    /// thì màn hình đó, cửa sổ tự do khác (Desktop 3, lớp nổi) thì màn hình chứa tâm của nó, còn lại
    /// (Desktop 1, 2) màn hình chính.
    pub(crate) fn window_output(&self, id: WinId) -> Option<Output> {
        let screens = self.screens();
        if let Some(name) = self.desks.side_of(id)
            && let Some((o, _)) = screens.iter().find(|(o, _)| o.name() == name)
        {
            return Some(o.clone());
        }
        let areas: Vec<Geo> = screens.iter().map(|(o, g)| float_area(usable_of(o, *g, self.config.bar_hidden))).collect();
        let index = self
            .desks
            .float_of(id)
            .and_then(|f| f.geo(id))
            .and_then(|g| layout::area_for(g, &areas))
            .and_then(|a| areas.iter().position(|x| *x == a));
        index.and_then(|i| screens.get(i)).map(|(o, _)| o.clone()).or_else(|| self.main_output())
    }

    /// Các màn hình phụ đang bật (mọi màn hình trừ màn hình chính; soi gương thì không có): tên cổng
    /// và vùng cho cửa sổ tự do của nó, theo thứ tự xếp.
    pub fn side_screens(&self) -> Vec<(String, Geo)> {
        self.screens().into_iter().skip(1).map(|(o, g)| (o.name(), float_area(usable_of(&o, g, self.config.bar_hidden)))).collect()
    }

    /// Màn hình phụ ứng với vùng `area` (một vùng của `float_areas`, ví dụ màn hình dưới con trỏ lúc
    /// kéo); `None`: màn hình chính.
    pub fn side_by_area(&self, area: Geo) -> Option<String> {
        self.side_screens().into_iter().find(|(_, a)| *a == area).map(|(n, _)| n)
    }

    /// Màn hình phụ chứa điểm `pos` (con trỏ); `None`: điểm đó ở màn hình chính.
    pub fn side_at(&self, pos: Point<f64, Logical>) -> Option<String> {
        self.side_by_area(self.float_area_at(pos))
    }

    /// Báo cho mô hình desktop vùng của màn hình chính và các màn hình phụ (cửa sổ của màn hình phụ
    /// không còn thì dồn về Desktop 3, xem `Desks::set_screens`).
    pub fn sync_screens(&mut self) {
        let main = float_area(self.usable_rect());
        let sides = self.side_screens();
        self.desks.set_screens(main, sides);
    }

    /// Vùng cho cửa sổ tự do ở điểm `pos` (đang kéo, vừa thả, mở lần đầu dưới con trỏ): vùng của màn
    /// hình chứa điểm đó, không có thì màn hình gần nhất.
    pub fn float_area_at(&self, pos: Point<f64, Logical>) -> Geo {
        let areas = self.float_areas();
        layout::area_for(Geo::new(pos.x.floor() as i32, pos.y.floor() as i32, 1, 1), &areas).unwrap_or(areas[0])
    }

    /// Vùng của màn hình đang chứa cửa sổ tự do `id` (theo tâm của nó); chưa có chỗ thì màn hình chính.
    pub fn float_area_of(&self, id: WinId) -> Geo {
        let areas = self.float_areas();
        self.desks
            .float_of(id)
            .and_then(|f| f.geo(id))
            .and_then(|g| layout::area_for(g, &areas))
            .unwrap_or(areas[0])
    }

    /// Vùng giữ cửa sổ tự do trong lúc kéo: hình chữ nhật bao các vùng của mọi màn hình (kéo qua lại
    /// được giữa hai màn hình). Thả ra thì `Floating::visible_in` kéo nó vào trong màn hình của nó.
    pub fn float_drag_area(&self) -> Geo {
        let areas = self.float_areas();
        let x = areas.iter().map(|a| a.x).min().unwrap_or(0);
        let y = areas.iter().map(|a| a.y).min().unwrap_or(0);
        let r = areas.iter().map(|a| a.right()).max().unwrap_or(1);
        let b = areas.iter().map(|a| a.bottom()).max().unwrap_or(1);
        Geo::new(x, y, (r - x).max(1), (b - y).max(1))
    }

    /// Giữ con trỏ trong phạm vi các màn hình đang bật (khi chuột di chuyển tương đối, trên phần cứng).
    pub fn clamp_to_outputs(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        clamp_to_rects(pos, &self.enabled_output_rects())
    }

    /// Vùng của các màn hình đang bật.
    pub fn enabled_output_rects(&self) -> Vec<Rectangle32> {
        self.enabled_outputs().into_iter().filter_map(|o| self.space.output_geometry(&o)).collect()
    }

    /// Bề mặt layer-shell lớp `kind` nhận chuột ở `pos`: bề mặt đó, bề mặt con dưới con trỏ và gốc của nó. Cái
    /// không nhận chuột ở đó (bảng mức) thì bỏ qua, xét cái nằm dưới.
    fn layer_hit(&self, kind: Layer, pos: Point<f64, Logical>) -> Option<(LayerSurface, SurfaceAt)> {
        let output = self.main_output()?;
        let out_loc = self.space.output_geometry(&output).map_or_else(|| (0, 0).into(), |g| g.loc);
        let layers = layer_map_for_output(&output);
        let hide_bar = self.bar_hidden();
        layers.layers_on(kind).rev().filter(|l| !crate::render::elements::hidden_layer(l, hide_bar)).find_map(|layer| {
            let loc = layers.layer_geometry(layer)?.loc + out_loc;
            let (surface, p) = layer.surface_under(pos - loc.to_f64(), WindowSurfaceType::ALL)?;
            Some((layer.clone(), (surface, (p + loc).to_f64())))
        })
    }

    /// Bề mặt layer-shell nằm trên các cửa sổ (thanh bar, bảng của nó, thông báo) nhận chuột ở `pos`.
    fn top_layer_hit(&self, pos: Point<f64, Logical>) -> Option<(LayerSurface, SurfaceAt)> {
        self.layer_hit(Layer::Overlay, pos).or_else(|| self.layer_hit(Layer::Top, pos))
    }

    /// Có bề mặt layer-shell lớp Overlay/Top (thanh bar) dưới điểm `pos`.
    pub fn top_layer_under(&self, pos: Point<f64, Logical>) -> bool {
        self.top_layer_hit(pos).is_some()
    }

    /// Như [`Self::top_layer_under`], không kể lớp trong suốt để bấm ra ngoài: cú bấm ở đó đóng bảng và vẫn
    /// chọn cửa sổ bên dưới.
    pub fn panel_under(&self, pos: Point<f64, Logical>) -> bool {
        self.top_layer_hit(pos).is_some_and(|(layer, _)| !crate::render::elements::is_catcher(&layer))
    }

    /// Thanh bar không hiện (không vẽ, không nhận chuột): đang ở chế độ không thanh bar, hay cửa sổ
    /// toàn màn hình phủ màn hình chính che nó (cửa sổ đó ở màn hình khác thì thanh bar vẫn hiện).
    pub fn bar_hidden(&self) -> bool {
        self.config.bar_hidden || self.desks.fullscreen_covers(self.output_rect())
    }

    /// Bật / tắt chế độ không thanh bar (Super+Shift+F), nhớ vào cấu hình. Thanh bar vẫn chạy: nó lo menu,
    /// bảng gộp, bảng mức; compositor chỉ thôi vẽ nó và cho cửa sổ dùng chỗ của nó.
    pub fn toggle_bar(&mut self) {
        use crate::domain::config::{BAR_HIDDEN, BAR_SHOWN, save_value};
        self.config.bar_hidden = !self.config.bar_hidden;
        if let Err(e) = save_value("bar", if self.config.bar_hidden { BAR_HIDDEN } else { BAR_SHOWN }) {
            eprintln!("Không ghi được chế độ thanh bar vào cấu hình: {e}");
        }
        self.arrange();
    }

    /// Bề mặt dưới con trỏ: lớp Overlay/Top (thanh bar) trước, rồi cửa sổ, rồi lớp Bottom/Background.
    /// Đang khoá thì chỉ có bề mặt của chương trình khoá.
    pub fn surface_under(&self, pos: Point<f64, Logical>) -> Option<SurfaceAt> {
        if self.lock.active() {
            return self.lock_surface_under(pos);
        }
        self.main_output()?;
        let layer = |kind| self.layer_hit(kind, pos).map(|(_, hit)| hit);
        self.top_layer_hit(pos)
            .map(|(_, hit)| hit)
            .or_else(|| {
                self.space.element_under(pos).and_then(|(window, location)| {
                    window
                        .surface_under(pos - location.to_f64(), WindowSurfaceType::ALL)
                        .map(|(s, p)| (s, (p + location).to_f64()))
                })
            })
            .or_else(|| layer(Layer::Bottom))
            .or_else(|| layer(Layer::Background))
    }

    pub fn window_id_under(&self, pos: Point<f64, Logical>) -> Option<WinId> {
        if self.lock.active() {
            return None;
        }
        let (window, _) = self.space.element_under(pos)?;
        self.desks.id_of_window(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Không thanh bar: cửa sổ dùng đúng cả màn hình; bề mặt khác giữ chỗ (dock ở dưới) vẫn được chừa.
    #[test]
    fn hidden_bar_gives_its_strip_back() {
        let bar = LayerSurfaceCachedState {
            anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: ExclusiveZone::Exclusive(34),
            ..Default::default()
        };
        let zone = Rectangle::new((0, 34).into(), (1366, 734).into());
        assert_eq!(with_top_strip(zone, bar_strip(&bar)), Rectangle::from_size((1366, 768).into()));
        let above_dock = Rectangle::new((0, 34).into(), (1366, 686).into());
        assert_eq!(with_top_strip(above_dock, bar_strip(&bar)), Rectangle::from_size((1366, 720).into()));
        let floating = LayerSurfaceCachedState { exclusive_zone: ExclusiveZone::Neutral, ..bar };
        assert_eq!(bar_strip(&floating), 0, "thanh bar không giữ chỗ thì không có gì để lấy lại");
    }
}
