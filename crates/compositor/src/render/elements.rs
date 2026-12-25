#![cfg(target_os = "linux")]
//! Những gì vẽ lên một màn hình, dùng chung cho hai backend (winit và phần cứng).
//!
//! Tự ghép cảnh thay vì dùng `space_render_elements` của Smithay, để chen thanh tiêu đề và viền
//! của cửa sổ tự do vào đúng chỗ trong thứ tự chồng: ngay dưới cửa sổ của nó, trên các cửa sổ
//! nằm dưới. Thứ tự (trên cùng trước): lớp layer-shell Overlay/Top (thanh bar), các cửa sổ kèm
//! thanh tiêu đề (vạch trên khe của Desktop 2: trên mọi ô, dưới cửa sổ nổi), lớp Bottom/Background.

use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree};
use smithay::backend::renderer::element::utils::CropRenderElement;
use smithay::backend::renderer::element::{AsRenderElements, Element, Id, Kind};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::desktop::space::Space;
use smithay::desktop::{LayerSurface, Window, layer_map_for_output};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as ToplevelState;
use smithay::utils::{Logical, Physical, Point, Rectangle, Scale};
use smithay::wayland::shell::wlr_layer::Layer;

use crate::render::decorations::{DecoCache, DecoFrame, SnapPreview, TileRing};
use crate::ui::titlebar::TITLE_H;
use crate::state::lock::Lock;

smithay::backend::renderer::element::render_elements! {
    /// Mọi thứ vẽ lên một màn hình: bề mặt của app (cửa sổ, thanh bar, màn khoá, con trỏ của app),
    /// ảnh trong bộ nhớ (con trỏ theo theme, thanh tiêu đề), khối màu (vạch trên khe, viền).
    pub OutputElement<=GlesRenderer>;
    Memory = MemoryRenderBufferRenderElement<GlesRenderer>,
    Surface = WaylandSurfaceRenderElement<GlesRenderer>,
    /// Bề mặt cửa sổ đã cắt phần app chừa cho bóng đổ (`flush`).
    Cropped = CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Solid = SolidColorRenderElement,
}

/// Màu nền giống hình nền của distro (#1b1c1b). Lúc khoá mà chương trình khoá chưa kịp vẽ (hoặc đã
/// chết) thì màn hình chỉ có màu này.
pub const CLEAR: [f32; 4] = [0.106, 0.110, 0.106, 1.0];

/// Cảnh để vẽ: những gì của `Comp` cần cho một khung hình (cửa sổ, màn khoá, thanh tiêu đề).
pub struct Scene<'a> {
    pub space: &'a Space<Window>,
    pub lock: &'a Lock,
    pub decor: &'a DecoCache,
    /// Đang có cửa sổ toàn màn hình: ẩn thanh bar.
    pub hide_bar: bool,
    /// Đang soi gương: màn hình chính. Các màn hình khác vẽ thêm bề mặt layer-shell của nó (thanh bar,
    /// hình nền), vì mỗi bề mặt layer-shell chỉ thuộc một màn hình.
    pub mirror_of: Option<Output>,
    /// Bề mặt layer-shell chưa vẽ ở khung này: ảnh của nó còn đang chờ chép lên GPU (`backend::udev`).
    pub held: &'a [WlSurface],
}

impl Scene<'_> {
    /// Phần cảnh của màn hình `output` (chưa có con trỏ). Đang khoá thì chỉ có bề mặt của chương trình khoá.
    pub fn elements(&self, renderer: &mut GlesRenderer, output: &Output) -> Result<Vec<OutputElement>, String> {
        let mirror_of = self.mirror_of.as_ref().filter(|m| *m != output);
        scene_elements(renderer, output, mirror_of, self.space, self.lock, self.decor, self.hide_bar, self.held)
    }
}

#[allow(clippy::too_many_arguments)]
fn scene_elements(
    renderer: &mut GlesRenderer,
    output: &Output,
    mirror_of: Option<&Output>,
    space: &Space<Window>,
    lock: &Lock,
    decor: &DecoCache,
    hide_bar: bool,
    held: &[WlSurface],
) -> Result<Vec<OutputElement>, String> {
    let scale = output.current_scale().fractional_scale();
    let mut elements = Vec::new();
    if lock.active() {
        if let Some(surface) = lock.surface_on(output) {
            let surface_elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = render_elements_from_surface_tree(
                renderer,
                surface.wl_surface(),
                Point::from((0, 0)),
                Scale::from(scale),
                1.0,
                Kind::Unspecified,
            );
            elements.extend(surface_elements.into_iter().map(OutputElement::Surface));
        }
        return Ok(elements);
    }
    let out = space
        .output_geometry(output)
        .ok_or_else(|| format!("màn hình {} chưa có chế độ hiển thị", output.name()))?;

    // Bề mặt layer-shell của màn hình này, rồi (soi gương) của màn hình chính: cùng toạ độ vì mọi màn
    // hình nằm ở (0, 0).
    let maps: Vec<_> = std::iter::once(output).chain(mirror_of).map(layer_map_for_output).collect();
    let (mut lower, mut upper): (Vec<(&LayerSurface, Rectangle<i32, Logical>)>, Vec<(&LayerSurface, Rectangle<i32, Logical>)>) =
        (Vec::new(), Vec::new());
    for map in &maps {
        for layer in map.layers().rev() {
            let Some(geo) = map.layer_geometry(layer) else { continue };
            if matches!(layer.layer(), Layer::Background | Layer::Bottom) {
                lower.push((layer, geo));
            } else {
                upper.push((layer, geo));
            }
        }
    }
    let layer_elements = |renderer: &mut GlesRenderer, list: Vec<(&LayerSurface, Rectangle<i32, Logical>)>, elements: &mut Vec<OutputElement>| {
        for (layer, geo) in list.into_iter().filter(|(l, _)| !hidden_layer(l, hide_bar) && !held.contains(l.wl_surface())) {
            let els: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                layer.render_elements(renderer, geo.loc.to_physical_precise_round(scale), Scale::from(scale), 1.0);
            elements.extend(els.into_iter().map(OutputElement::Surface));
        }
    };
    layer_elements(renderer, upper, &mut elements);

    // Chỗ thả khi kéo một ô ở Desktop 2: trên mọi cửa sổ (cửa sổ đang kéo đứng yên trong ô của nó).
    elements.extend(preview_elements(&decor.drop, out.loc, scale));
    for (i, window) in space.elements().rev().enumerate() {
        // Khung xem trước khi kéo chạm mép: ngay dưới cửa sổ trên cùng (cửa sổ đang kéo).
        if i == 1 {
            elements.extend(preview_elements(&decor.preview, out.loc, scale));
        }
        let (Some(loc), Some(bbox)) = (space.element_location(window), space.element_bbox(window)) else { continue };
        let deco = decor.frame_for(window);
        let reach = deco.map_or(bbox, |d| bbox.merge(d.frame));
        if !reach.overlaps(out) {
            continue;
        }
        let origin = loc - window.geometry().loc - out.loc;
        if let Some(line) = decor.divider_for(window) {
            let at = (line.loc - out.loc.to_f64()).to_physical_precise_round(scale);
            elements.push(OutputElement::Solid(SolidColorRenderElement::from_buffer(&line.buffer, at, scale, 1.0, Kind::Unspecified)));
        }
        // Viền ô đang chọn (Desktop 2): đè lên mép trong của cửa sổ, dưới các cửa sổ nổi phía trên.
        if let Some(ring) = decor.ring_for(window) {
            elements.extend(ring_elements(ring, out.loc, scale));
        }
        let els: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            window.render_elements(renderer, origin.to_physical_precise_round(scale), Scale::from(scale), 1.0);
        // Cửa sổ sát cạnh mà app vẫn chừa chỗ cho bóng đổ (Brave, Telegram: ~10 px trong suốt mỗi bên): cắt phần thừa. Để
        // nguyên thì nó đè lên thanh bar, và Smithay không đưa ảnh của app lên mặt phẳng phủ được: khung nào cũng phải ghép
        // bằng GPU, chờ lệnh vẽ của app và lỡ nhịp. Chỉ cắt bề mặt gốc: menu, bề mặt con được thò ra ngoài cửa sổ.
        let inner = flush(window).map(|root| (root, physical(Rectangle::new(loc - out.loc, window.geometry().size), scale)));
        for el in els {
            match &inner {
                Some((root, inner)) if el.id() == root && !inner.contains_rect(el.geometry(scale.into())) => {
                    elements.extend(CropRenderElement::from_element(el, scale, *inner).map(OutputElement::Cropped));
                }
                _ => elements.push(OutputElement::Surface(el)),
            }
        }
        if let Some(d) = deco {
            elements.extend(deco_elements(renderer, d, out.loc, scale));
        }
    }

    if space.elements().len() < 2 {
        elements.extend(preview_elements(&decor.preview, out.loc, scale));
    }
    layer_elements(renderer, lower, &mut elements);
    Ok(elements)
}

/// Bề mặt gốc của cửa sổ đang sát cạnh (ô ở Desktop 1 và 2, xếp mép, phóng to, toàn màn hình: app đã được báo để bỏ bóng đổ);
/// `None` là cửa sổ tự do, bóng đổ app tự vẽ phải hiện.
fn flush(window: &Window) -> Option<Id> {
    let toplevel = window.toplevel()?;
    let states = toplevel.current_state().states;
    [ToplevelState::TiledLeft, ToplevelState::Maximized, ToplevelState::Fullscreen]
        .into_iter()
        .any(|s| states.contains(s))
        .then(|| Id::from_wayland_resource(toplevel.wl_surface()))
}

/// Pixel thật mà `rect` chiếm: làm tròn từng mép (không làm tròn cỡ), nên hai hình sát nhau không đè lên nhau.
fn physical(rect: Rectangle<i32, Logical>, scale: f64) -> Rectangle<i32, Physical> {
    Rectangle::from_extremities(
        rect.loc.to_physical_precise_round::<f64, i32>(scale),
        (rect.loc + rect.size).to_physical_precise_round::<f64, i32>(scale),
    )
}

/// Bề mặt layer-shell bị ẩn: thanh bar khi `hide_bar` (`Comp::bar_hidden`). Menu ứng dụng, trung tâm
/// điều khiển, bảng âm lượng (lớp Overlay) vẫn hiện.
pub fn hidden_layer(layer: &LayerSurface, hide_bar: bool) -> bool {
    hide_bar && is_bar(layer)
}

/// Bề mặt của thanh bar (menu, bảng, bảng mức của nó là bề mặt riêng, tên khác).
pub fn is_bar(layer: &LayerSurface) -> bool {
    layer.namespace() == "bar"
}

/// Lớp trong suốt phủ màn hình dưới bảng đang mở của thanh bar: bấm ra ngoài bảng là đóng bảng.
pub fn is_catcher(layer: &LayerSurface) -> bool {
    layer.namespace().ends_with("-catcher")
}

/// Viền màu nhấn mảnh quanh ô đang chọn ở Desktop 2.
fn ring_elements(ring: &TileRing, out_loc: Point<i32, Logical>, scale: f64) -> Vec<OutputElement> {
    ring.ids
        .iter()
        .zip(ring.edges(out_loc, scale))
        .filter(|(_, rect)| !rect.is_empty())
        .map(|(id, rect)| {
            OutputElement::Solid(SolidColorRenderElement::new(id.clone(), rect, ring.commit, ring.color, Kind::Unspecified))
        })
        .collect()
}

/// Khung xem trước ô sẽ xếp vào: viền xanh, nền xanh mờ.
fn preview_elements(p: &SnapPreview, out_loc: Point<i32, Logical>, scale: f64) -> Vec<OutputElement> {
    let Some((fill, lines)) = p.rects() else { return Vec::new() };
    let solid = |buffer, rect: Rectangle<i32, Logical>| {
        let at = (rect.loc - out_loc).to_physical_precise_round(scale);
        OutputElement::Solid(SolidColorRenderElement::from_buffer(buffer, at, scale, 1.0, Kind::Unspecified))
    };
    let mut elements: Vec<OutputElement> = p.lines.iter().zip(lines).map(|(b, r)| solid(b, r)).collect();
    elements.push(solid(&p.fill, fill));
    elements
}

/// Thanh tiêu đề và viền của một cửa sổ, `out_loc` là góc màn hình.
fn deco_elements(renderer: &mut GlesRenderer, d: &DecoFrame, out_loc: Point<i32, Logical>, scale: f64) -> Vec<OutputElement> {
    let mut elements = Vec::new();
    if let Some((buffer, (w, h))) = &d.title {
        let at = (d.frame.loc - out_loc).to_physical_precise_round::<f64, i32>(scale).to_f64();
        // Ảnh đã vẽ đúng số pixel thật; giãn đúng bằng cỡ logic của thanh tiêu đề.
        let src = Rectangle::<f64, Logical>::from_size((*w as f64, *h as f64).into());
        let size = (d.frame.size.w, TITLE_H).into();
        match MemoryRenderBufferRenderElement::from_buffer(renderer, at, buffer, None, Some(src), Some(size), Kind::Unspecified) {
            Ok(el) => elements.push(OutputElement::Memory(el)),
            Err(e) => eprintln!("Không vẽ được thanh tiêu đề: {e:?}"),
        }
    }
    if !d.maximized {
        for (buffer, rect) in d.borders.iter().zip(d.border_rects()) {
            let at = (rect.loc - out_loc).to_physical_precise_round(scale);
            elements.push(OutputElement::Solid(SolidColorRenderElement::from_buffer(buffer, at, scale, 1.0, Kind::Unspecified)));
        }
    }
    elements
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Brave ở Desktop 1 trên màn 3840×2400, tỉ lệ 2,25 (22-12-2026): bề mặt thừa 10 px mỗi bên, thanh bar cao 34 px. Chưa
    /// cắt thì đè lên bar (không lên được mặt phẳng phủ); cắt rồi thì sát bar, phủ kín phần còn lại của màn hình.
    #[test]
    fn a_tiled_window_with_shadow_margins_does_not_overlap_the_bar() {
        let scale = 2.25;
        let bar = physical(Rectangle::new((0, 0).into(), (1707, 34).into()), scale);
        let window = Rectangle::new((0, 34).into(), (1707, 1033).into());
        let surface = physical(Rectangle::new((-10, 24).into(), (1727, 1053).into()), scale);
        let el = SolidColorRenderElement::new(Id::new(), surface, 0usize, CLEAR, Kind::Unspecified);
        assert!(el.geometry(scale.into()).overlaps(bar));
        let cut = CropRenderElement::from_element(el, scale, physical(window, scale)).unwrap().geometry(scale.into());
        assert!(!cut.overlaps(bar));
        assert_eq!(cut.loc, (0, bar.size.h).into());
        assert!(cut.size.w >= 3840 && cut.loc.y + cut.size.h >= 2400);
    }
}
