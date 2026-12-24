#![cfg(target_os = "linux")]
//! Vẽ từng màn hình theo nhịp làm mới: hẹn vẽ khi có thay đổi, vẽ, đưa khung lên (DRM), và khi màn
//! hình hiện xong (vblank) thì báo app (presentation-time) và hẹn khung sau.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use smithay::backend::drm::compositor::{FrameFlags, PrimaryPlaneElement};
use smithay::backend::drm::output::DrmOutput;
use smithay::backend::drm::{DrmDeviceFd, DrmEventMetadata, DrmEventTime};
use smithay::backend::session::Session;
use smithay::backend::allocator::format::FormatSet;
use smithay::backend::renderer::element::utils::select_dmabuf_feedback;
use smithay::backend::renderer::element::{Element, Id, RenderElementStates, default_primary_scanout_output_compare};
use smithay::backend::renderer::sync::SyncPoint;
use smithay::backend::renderer::utils::{CommitCounter, RendererSurfaceStateUserData};
use smithay::desktop::utils::{
    OutputPresentationFeedback, surface_presentation_feedback_flags_from_states, surface_primary_scanout_output,
    update_surface_primary_scanout_output,
};
use smithay::desktop::{Space, Window, layer_map_for_output};
use smithay::output::Output;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode as LoopMode, PostAction, RegistrationToken};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::drm::control::{Mode as DrmMode, crtc};
use smithay::reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags;
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Buffer as BufferCoords, Clock, Logical, Monotonic, Physical, Rectangle, Scale, Size, Transform};
use smithay::wayland::compositor::SurfaceData;
use smithay::wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder};
use smithay::wayland::presentation::Refresh;

use super::input_thread::Plane;
use super::{Allocator, Exporter, Feedback, Udev, udev_of, upload};
use crate::domain::pacing::{Rest, steady, until_vblank};
use crate::domain::stats::Pending;
use crate::render::cursor::{PointerLook, cursor_elements};
use crate::render::elements::{CLEAR, OutputElement, Scene};
use crate::state::Comp;

/// Một màn hình đang chạy.
pub(super) struct Screen {
    pub(super) output: Output,
    pub(super) global: GlobalId,
    pub(super) drm: DrmOutput<Allocator, Exporter, Feedback, DrmDeviceFd>,
    /// Các chế độ màn hình nhận, theo thứ tự màn hình báo (để đổi chế độ lúc đang chạy).
    pub(super) modes: Vec<DrmMode>,
    /// Đã đưa một khung hình lên, đang chờ màn hình làm mới (vblank).
    pub(super) frame_pending: bool,
    /// Khung hình đang chờ vblank là khung đã che kín (lúc đang khoá): hiện xong thì báo cho khoá.
    lock_frame_pending: bool,
    /// Có thay đổi chưa vẽ (xem `Comp::queue_redraw`).
    dirty: bool,
    /// Vừa chép trước ảnh của một bảng hay cửa sổ mới mở (`Udev::import_ahead`): vẽ ngay sau vblank tới, không đợi.
    /// Khung có nó nặng hơn các khung vừa đo (GPU ghép lại cả màn hình).
    hurry: bool,
    /// Người dùng tắt màn hình này (`set_output_enabled`): không vẽ gì lên nó, cắm lại hay đổi chế
    /// độ vẫn giữ tắt cho tới khi bật lại.
    pub(super) off: bool,
    /// Lần vẽ đã hẹn: ngay, sau vblank, hoặc sau một chu kỳ làm mới khi lần vẽ trước lỗi.
    scheduled: Option<RegistrationToken>,
    /// Lần vẽ trước không đổi gì: nghỉ tới vblank ước tính kế tiếp (hẹn giờ của `rest_over`).
    rest: Option<(RegistrationToken, Rest)>,
    /// Lần màn hình hiện khung gần nhất, và khung đang chờ hiện (số liệu, `domain::stats`).
    last_vblank: Option<Instant>,
    pending_stat: Option<crate::domain::stats::Pending>,
    /// Thời gian dựng cảnh gần đây: quyết định đợi bao lâu sau vblank rồi mới vẽ khung kế tiếp.
    pacing: crate::domain::pacing::Pacing,
    /// Cảnh của khung đang hiện (hay sắp hiện): cảnh mới y hệt thì không vẽ lại (`render_screen`).
    shown: Option<Vec<ElementKey>>,
    /// Định dạng ảnh báo cho app trên màn hình này (linux-dmabuf feedback), `None` nếu không dựng được.
    pub(super) feedback: Option<ScreenFeedback>,
    /// Cổng vừa báo rút: hẹn giờ bỏ màn hình, trừ khi nó cắm lại kịp (`connectors::UNPLUG_GRACE`).
    pub(super) unplugged: Option<RegistrationToken>,
}

/// Những gì quyết định hình của một phần tử trong cảnh: cùng hết (và cùng thứ tự) với khung đang hiện
/// thì vẽ lại cũng ra y hệt. Như cách Smithay tính vùng thay đổi: app gửi khung mới thì `commit` tăng.
#[derive(Debug, PartialEq)]
struct ElementKey {
    id: Id,
    commit: CommitCounter,
    geometry: Rectangle<i32, Physical>,
    src: Rectangle<f64, BufferCoords>,
    transform: Transform,
    alpha: u32,
}

fn scene_keys(elements: &[OutputElement], scale: Scale<f64>) -> Vec<ElementKey> {
    elements
        .iter()
        .map(|e| ElementKey {
            id: e.id().clone(),
            commit: e.current_commit(),
            geometry: e.geometry(scale),
            src: e.src(),
            transform: e.transform(),
            alpha: e.alpha().to_bits(),
        })
        .collect()
}

/// Định dạng ảnh báo cho app có hình trên một màn hình (linux-dmabuf v4, theo từng bề mặt): thường
/// thì chỉ cần GPU đọc được (`render`); khi phần tử của app được đưa thẳng lên màn hình, hay đã thử mà
/// định dạng không hợp (`select_dmabuf_feedback`), thì báo thêm các định dạng màn hình hiện thẳng được
/// (`scanout`, ưu tiên trước). App như mpv, trình duyệt khi toàn màn hình đổi sang định dạng đó, và
/// khung hình của nó lên thẳng màn hình, compositor không phải dựng cảnh (direct scanout).
pub(super) struct ScreenFeedback {
    render: DmabufFeedback,
    scanout: DmabufFeedback,
}

impl ScreenFeedback {
    /// `render_node`: GPU dựng cảnh; `render_formats`: định dạng nó đọc được.
    pub(super) fn new(
        drm: &DrmOutput<Allocator, Exporter, Feedback, DrmDeviceFd>,
        render_node: libc::dev_t,
        render_formats: &FormatSet,
    ) -> Option<Self> {
        let (card, planes) = drm.with_compositor(|c| (c.surface().device_fd().dev_id().ok(), c.surface().planes().clone()));
        // Chỉ các định dạng vừa hiện thẳng được (mặt phẳng chính, mặt phẳng phủ), vừa dựng cảnh được
        // (lỡ không đưa thẳng lên được thì compositor vẫn vẽ được ảnh đó).
        let scanout: FormatSet = planes
            .primary
            .iter()
            .chain(planes.overlay.iter())
            .flat_map(|p| p.formats.iter().copied())
            .filter(|f| render_formats.contains(f))
            .collect();
        let base = DmabufFeedbackBuilder::new(render_node, render_formats.iter().copied());
        let render = base.clone().build().ok()?;
        let scanout = base.add_preference_tranche(card?, Some(TrancheFlags::Scanout), scanout).build().ok()?;
        Some(Self { render, scanout })
    }
}

/// Thôi được đưa thẳng quá chừng này thì app về định dạng thường: thứ đè lên nó không phải bảng mở một lúc.
const SCANOUT_HOLD: Duration = Duration::from_secs(30);

/// Tỉ lệ, cỡ ảnh và cỡ trên màn hình (viewport) của một bề mặt.
type Shape = (i32, Size<i32, Logical>, Size<i32, Logical>);

/// Bề mặt đang được báo định dạng `scanout`: hình dạng lúc khung cần nó gần nhất, và lúc bắt đầu thôi cần.
#[derive(Default)]
struct Scanout(Mutex<Option<(Shape, Option<Instant>)>>);

/// Có báo định dạng `scanout` cho một bề mặt không. `wanted`: khung vừa vẽ cần nó. Khung không cần mà ảnh vẫn nguyên hình
/// dạng (bảng hay thông báo mở đè lên) thì giữ `scanout` thêm [`SCANOUT_HOLD`]: mỗi lần được báo định dạng khác, Mesa
/// (EGL) bỏ mọi bộ đệm của app rồi cấp phát lại, nên mở rồi đóng một bảng từng làm app khựng hai lần. Đếm từ khung đầu
/// tiên không cần, không từ khung cần cuối cùng: màn hình có thể đã đứng yên lâu trước đó.
fn keep_scanout(wanted: bool, shape: Option<Shape>, now: Instant, last: &mut Option<(Shape, Option<Instant>)>) -> bool {
    *last = match *last {
        _ if wanted => shape.map(|s| (s, None)),
        Some((s, lost)) if Some(s) == shape && lost.is_none_or(|at| now - at < SCANOUT_HOLD) => Some((s, lost.or(Some(now)))),
        _ => None,
    };
    wanted || last.is_some()
}

/// Báo định dạng ảnh cho các app có hình trên màn hình `output` sau một lần vẽ (`states`: phần tử nào
/// đã được đưa thẳng lên màn hình, phần tử nào thử mà không được). Smithay chỉ gửi khi khác lần trước.
fn send_dmabuf_feedback(space: &Space<Window>, output: &Output, states: &RenderElementStates, feedback: &ScreenFeedback) {
    let now = Instant::now();
    let select = |surface: &WlSurface, data: &SurfaceData| {
        let wanted = std::ptr::eq(select_dmabuf_feedback(surface, states, &feedback.render, &feedback.scanout), &feedback.scanout);
        let shape = data.data_map.get::<RendererSurfaceStateUserData>().and_then(|s| {
            let s = s.lock().unwrap();
            Some((s.buffer_scale(), s.buffer_size()?, s.surface_size()?))
        });
        let last = data.data_map.get_or_insert_threadsafe(Scanout::default);
        if keep_scanout(wanted, shape, now, &mut last.0.lock().unwrap()) { &feedback.scanout } else { &feedback.render }
    };
    for window in space.elements() {
        if space.outputs_for_element(window).contains(output) {
            window.send_dmabuf_feedback(output, surface_primary_scanout_output, select);
        }
    }
    for layer in layer_map_for_output(output).layers() {
        layer.send_dmabuf_feedback(output, surface_primary_scanout_output, select);
    }
}

impl Screen {
    /// Khung đang hiện có thể không còn như đã nhớ (đổi chế độ, quay lại từ TTY khác): lần tới vẽ lại.
    pub(super) fn forget_shown(&mut self) {
        self.shown = None;
    }

    pub(super) fn new(output: Output, global: GlobalId, drm: DrmOutput<Allocator, Exporter, Feedback, DrmDeviceFd>, modes: Vec<DrmMode>) -> Self {
        Self {
            output,
            global,
            drm,
            modes,
            frame_pending: false,
            lock_frame_pending: false,
            dirty: true,
            hurry: false,
            off: false,
            scheduled: None,
            rest: None,
            last_vblank: None,
            pending_stat: None,
            pacing: Default::default(),
            shown: None,
            feedback: None,
            unplugged: None,
        }
    }

    /// Huỷ lần vẽ đã hẹn và nhịp nghỉ (màn hình tắt).
    fn cancel_timers(&mut self, handle: &LoopHandle<'static, crate::state::LoopData>) {
        for token in self.scheduled.take().into_iter().chain(self.rest.take().map(|(t, _)| t)) {
            handle.remove(token);
        }
    }

    /// Một chu kỳ làm mới của màn hình.
    fn frame_time(&self) -> Duration {
        let refresh = self.output.current_mode().map_or(60_000, |m| m.refresh.max(1));
        Duration::from_secs_f64(1000.0 / refresh as f64)
    }
}

/// Thời điểm hiện tại theo đồng hồ monotonic (khi DRM không báo mốc thời gian phần cứng).
fn monotonic_now() -> Duration {
    Clock::<Monotonic>::new().now().into()
}

/// Gom yêu cầu presentation-time của các cửa sổ và bề mặt layer-shell có hình trong khung sắp
/// đưa lên `output` (ghi lại màn hình chính của từng bề mặt trước, theo kết quả vẽ `states`).
fn presentation_feedback(space: &Space<Window>, output: &Output, states: &RenderElementStates) -> OutputPresentationFeedback {
    let mut feedback = OutputPresentationFeedback::new(output);
    let flags = |surface: &WlSurface, _: &SurfaceData| surface_presentation_feedback_flags_from_states(surface, states);
    let update = |surface: &WlSurface, data: &SurfaceData| {
        update_surface_primary_scanout_output(surface, output, data, states, default_primary_scanout_output_compare);
    };
    for window in space.elements() {
        window.with_surfaces(update);
        window.take_presentation_feedback(&mut feedback, surface_primary_scanout_output, flags);
    }
    let layers = layer_map_for_output(output);
    for layer in layers.layers() {
        layer.with_surfaces(update);
        layer.take_presentation_feedback(&mut feedback, surface_primary_scanout_output, flags);
    }
    feedback
}

impl Udev {
    /// Có gì đó có thể đã đổi: đánh dấu mọi màn hình cần vẽ lại. Màn hình đang rảnh thì vẽ ngay ở
    /// cuối vòng sự kiện này; đang chờ khung trước hiện xong thì vẽ sau vblank. Đang nghỉ sau lần vẽ không
    /// đổi gì thì chỉ thay đổi thật (`sure`) được vẽ ngay (`Rest::wake`).
    pub(super) fn mark_all_dirty(&mut self, sure: bool) {
        let mut idle = Vec::new();
        for (crtc, screen) in self.screens.iter_mut() {
            if screen.off {
                continue;
            }
            screen.dirty = true;
            if !screen.frame_pending && screen.scheduled.is_none() && screen.rest.as_ref().is_none_or(|(_, r)| r.wake(sure)) {
                idle.push(*crtc);
            }
        }
        for crtc in idle {
            self.schedule_render(crtc, Duration::ZERO);
        }
    }
}

/// Tắt (`on: false`) hay bật lại (`on: true`) riêng màn hình `output` (`Backend::set_output_enabled`):
/// tắt CRTC (DPMS off), huỷ lần vẽ đã hẹn, quên cảnh đang hiện. Bật lại thì khung đầu tiên bật
/// CRTC lên như bình thường.
pub(super) fn power_output(udev: &mut Udev, output: &Output, on: bool) {
    let Some(crtc) = udev.screens.iter().find(|(_, s)| &s.output == output).map(|(c, _)| *c) else { return };
    let needs_change = udev.screens.get(&crtc).is_some_and(|s| crate::domain::display_modes::power_needs_change(s.off, on));
    if !needs_change {
        return;
    }
    if on {
        {
            let screen = udev.screens.get_mut(&crtc).expect("màn hình vừa tìm thấy");
            screen.off = false;
            screen.dirty = true;
        }
        udev.schedule_render(crtc, Duration::ZERO);
        eprintln!("Bật lại màn hình {}.", output.name());
        return;
    }
    let screen = udev.screens.get_mut(&crtc).expect("màn hình vừa tìm thấy");
    screen.cancel_timers(&udev.loop_handle);
    if let Err(e) = screen.drm.with_compositor(|c| c.clear()) {
        eprintln!("Không tắt được màn hình {}: {e}", output.name());
    }
    screen.frame_pending = false;
    screen.lock_frame_pending = false;
    screen.off = true;
    screen.forget_shown();
    eprintln!("Tắt màn hình {}.", output.name());
}

impl Udev {

    /// Tắt mọi màn hình (`Backend::set_screens_power`): tắt CRTC (DPMS off; Smithay bỏ khung đang
    /// chờ), huỷ lần vẽ đã hẹn, quên cảnh đang hiện để lúc bật lại vẽ khung mới.
    pub(super) fn power_off_screens(&mut self) {
        for screen in self.screens.values_mut() {
            screen.cancel_timers(&self.loop_handle);
            if let Err(e) = screen.drm.with_compositor(|c| c.clear()) {
                eprintln!("Không tắt được màn hình {}: {e}", screen.output.name());
            }
            screen.frame_pending = false;
            screen.lock_frame_pending = false;
            screen.forget_shown();
        }
    }

    /// Hẹn vẽ màn hình `crtc` sau `after` (thay lần hẹn cũ nếu có). Tới giờ mà không còn gì đổi thì
    /// không vẽ.
    pub(super) fn schedule_render(&mut self, crtc: crtc::Handle, after: Duration) {
        let res = self.loop_handle.insert_source(Timer::from_duration(after), move |_, _, data| {
            if let Some(screen) = udev_of(&mut data.state.backend).and_then(|u| u.screens.get_mut(&crtc)) {
                screen.scheduled = None;
            }
            render_screen(&mut data.state, crtc);
            TimeoutAction::Drop
        });
        let Ok(token) = res else {
            eprintln!("Không hẹn được lần vẽ tiếp theo");
            return;
        };
        match self.screens.get_mut(&crtc) {
            Some(screen) => {
                if let Some(old) = screen.scheduled.replace(token) {
                    self.loop_handle.remove(old);
                }
            }
            None => self.loop_handle.remove(token),
        }
    }

    /// Chép ngay ảnh đầu tiên của các bề mặt mới mở, ngoài lần vẽ. Màn hình đang chờ vblank thì vẽ chúng ngay sau đó.
    pub(super) fn import_ahead(&mut self, surfaces: &[WlSurface]) {
        let started = Instant::now();
        let bytes: u64 = surfaces.iter().map(|s| upload::import_tree(&mut self.renderer, s)).sum();
        // Phần chép của GPU chạy luôn, không chờ lệnh vẽ của khung sau.
        // SAFETY: context của renderer đang được chọn.
        if let Err(e) = self.renderer.with_context(|gl| unsafe { gl.Flush() }) {
            eprintln!("Không chọn được context GPU: {e}");
        }
        self.ahead.0 += started.elapsed();
        self.ahead.1 += bytes;
        for screen in self.screens.values_mut().filter(|s| s.frame_pending) {
            screen.hurry = true;
        }
    }

    /// Lần vẽ vừa rồi của `crtc` (mất `busy`) không đổi gì trên màn hình: nghỉ tới vblank ước tính kế tiếp. Đang nghỉ (lần vẽ
    /// sớm cũng không đổi gì) thì giữ nguyên giờ hết nghỉ, không thì app commit liên tục đẩy lùi nó mãi.
    fn start_rest(&mut self, crtc: crtc::Handle, busy: Duration) {
        let Some(screen) = self.screens.get_mut(&crtc) else { return };
        if let Some((_, rest)) = &mut screen.rest {
            rest.spend(busy);
            return;
        }
        let after = until_vblank(screen.last_vblank.map(|t| t.elapsed()), screen.frame_time());
        let res = self.loop_handle.insert_source(Timer::from_duration(after), move |_, _, data| {
            rest_over(&mut data.state, crtc);
            TimeoutAction::Drop
        });
        match res {
            Ok(token) => {
                let mut rest = Rest::default();
                rest.spend(busy);
                screen.rest = Some((token, rest));
            }
            Err(e) => eprintln!("Không hẹn được nhịp nghỉ: {e}"),
        }
    }
}

/// Hết nhịp nghỉ: báo vẽ cho app (lần vẽ không đổi gì chưa báo, để app không vẽ dồn hơn một lần mỗi vblank), rồi
/// xét những gì đổi trong lúc nghỉ. Báo trước khi vẽ: lần vẽ này có thể lại không đổi gì.
fn rest_over(state: &mut Comp, crtc: crtc::Handle) {
    let Some(screen) = udev_of(&mut state.backend).and_then(|u| u.screens.get_mut(&crtc)) else { return };
    screen.rest = None;
    let output = screen.output.clone();
    state.send_frames(&output);
    render_screen(state, crtc);
}

/// Màn hình đã hiện khung hình vừa đưa lên. Còn thay đổi chưa vẽ thì hẹn vẽ sau một lúc, để app
/// kịp vẽ xong mà vẫn chừa đủ thời gian dựng cảnh trước vblank kế tiếp (`domain::pacing`: 60 Hz đợi
/// 10 ms, 100 Hz đợi 4 ms, ít hơn nếu gần đây dựng cảnh lâu); không thì nghỉ tới khi có thay đổi.
///
/// Báo các app có hình trong khung vừa hiện: hiện lúc nào (theo đồng hồ của màn hình), chu kỳ làm
/// mới bao nhiêu (presentation-time). Chromium, Electron (Brave, Slack…) dựa vào đó để vẽ đúng
/// nhịp màn hình; thiếu thì chúng vẽ 60 hình/giây cả trên màn 100 Hz, chuyển động bị giật.
pub(super) fn frame_finish(state: &mut Comp, crtc: crtc::Handle, metadata: Option<DrmEventMetadata>) {
    let Some(screen) = udev_of(&mut state.backend).and_then(|u| u.screens.get_mut(&crtc)) else { return };
    screen.frame_pending = false;
    let now = Instant::now();
    let prev_vblank = screen.last_vblank.replace(now);
    if let Some(p) = screen.pending_stat.take() {
        state.stats.presented(p, now, prev_vblank);
    }
    match screen.drm.frame_submitted() {
        Ok(Some(Some(mut feedback))) => {
            let refresh = Refresh::fixed(screen.frame_time());
            let (time, seq, hw) = match metadata {
                Some(DrmEventMetadata { time: DrmEventTime::Monotonic(t), sequence }) => (t, sequence as u64, true),
                Some(DrmEventMetadata { sequence, .. }) => (monotonic_now(), sequence as u64, false),
                None => (monotonic_now(), 0, false),
            };
            let mut flags = wp_presentation_feedback::Kind::Vsync | wp_presentation_feedback::Kind::HwCompletion;
            if hw {
                flags |= wp_presentation_feedback::Kind::HwClock;
            }
            feedback.presented::<_, Monotonic>(time, refresh, seq, flags);
        }
        Ok(_) => {}
        Err(e) => eprintln!("Lỗi sau khi hiện khung hình: {e:?}"),
    }
    let hurry = std::mem::take(&mut screen.hurry);
    let next = screen.dirty.then(|| if hurry { Duration::ZERO } else { screen.pacing.delay(screen.frame_time(), now) });
    let shown_locked = std::mem::take(&mut screen.lock_frame_pending).then(|| screen.output.clone());
    if let Some(output) = shown_locked {
        state.lock_frame_shown(&output);
    }
    if let (Some(after), Some(udev)) = (next, udev_of(&mut state.backend)) {
        udev.schedule_render(crtc, after);
    }
}

/// Chép lên GPU ảnh của các app đã gửi khung mới từ lần vẽ trước (`upload`), một lần cho mọi commit
/// trong khoảng đó. Chỉ app đang hiện trên một màn hình; app đang ẩn (desk khác) giữ lại, hiện lên thì
/// chép (lúc đó vẫn được tính vào số liệu). Trả thời gian và số byte đã chép, và các bảng để lại khung sau.
///
/// `steady`: màn hình đang vẽ liên tục. Lúc đó lần vẽ bắt đầu sát vblank, không đủ chỗ chép ảnh đầu tiên của một
/// bảng lớn vừa mở: khung này ra đúng nhịp mà chưa có bảng, `render_screen` chép nó ngay sau đó. Cửa sổ thì không để
/// lại được: chỗ của nó đã xếp, thiếu ảnh là hở một ô trống.
fn import_pending(state: &mut Comp, steady: bool) -> (Duration, u64, Vec<WlSurface>) {
    let nothing = (Duration::ZERO, 0, Vec::new());
    let Some(udev) = udev_of(&mut state.backend) else { return nothing };
    if udev.imports.is_empty() {
        return nothing;
    }
    let pending = std::mem::take(&mut udev.imports);
    let (shown, hidden): (Vec<WlSurface>, Vec<WlSurface>) =
        pending.into_iter().filter(|s| s.is_alive()).partition(|s| state.shown_on_screen(s));
    let (held, shown): (Vec<WlSurface>, Vec<WlSurface>) =
        shown.into_iter().partition(|s| steady && upload::first_big(s) && state.layer_on_screen(s));
    let Some(udev) = udev_of(&mut state.backend) else { return nothing };
    udev.imports.extend(hidden);
    let started = Instant::now();
    let bytes = shown.iter().map(|s| upload::import_tree(&mut udev.renderer, s)).sum();
    (started.elapsed(), bytes, held)
}

/// Chờ fence của khung vừa đưa lên (không chặn): xong thì ghi GPU xong sau CPU bao lâu vào số liệu và
/// vào nhịp vẽ của màn hình. GPU không xuất được fence thì nhịp vẽ giữ khoản chừa cố định.
fn watch_gpu(handle: &LoopHandle<'static, crate::state::LoopData>, crtc: crtc::Handle, pending: Pending, done: Instant, sync: &SyncPoint) {
    let Some(fd) = sync.export() else { return };
    let source = Generic::new(fd, Interest::READ, LoopMode::OneShot);
    let res = handle.insert_source(source, move |_, fd, data| {
        let at = upload::signaled_at(std::os::fd::AsFd::as_fd(fd.as_ref())).unwrap_or_else(Instant::now);
        let tail = at.saturating_duration_since(done);
        data.state.stats.gpu_done(pending, tail);
        if let Some(screen) = udev_of(&mut data.state.backend).and_then(|u| u.screens.get_mut(&crtc)) {
            screen.pacing.record_gpu(tail, Instant::now());
        }
        Ok(PostAction::Remove)
    });
    if let Err(e) = res {
        eprintln!("Không theo dõi được fence của khung: {e}");
    }
}

/// Vẽ một màn hình nếu có thay đổi chưa vẽ. Vẽ xong mà khung hình không khác gì khung đang
/// hiện thì nghỉ tới vblank kế tiếp (`start_rest`), để app vẽ liên tục mà không đổi gì trên màn hình (cửa sổ
/// bị che…) không kéo compositor chạy vòng vẽ không nghỉ; khung thật tới trong lúc đó vẫn được vẽ ngay. Lỗi
/// thì chờ một chu kỳ làm mới rồi vẽ lại.
pub(super) fn render_screen(state: &mut Comp, crtc: crtc::Handle) {
    // Màn hình đang tắt: bật lại thì `set_screens_power` vẽ lại cả.
    if state.screens_off {
        return;
    }
    let Some(udev) = udev_of(&mut state.backend) else { return };
    // Đang chờ vblank (frame_finish sẽ hẹn lần vẽ sau), không có gì đổi, đang ở TTY khác (quay về thì
    // queue_redraw vẽ lại cả), hoặc cổng vừa báo rút (card vẫn phát khung cuối; cắm lại kịp thì vẽ tiếp,
    // `connectors::replugged`). Màn hình bị tắt (`set_output_enabled`) thì không vẽ gì.
    if !udev.session.is_active() || !udev.screens.get(&crtc).is_some_and(|s| s.dirty && !s.frame_pending && s.unplugged.is_none() && !s.off) {
        return;
    }
    let started = Instant::now();
    // Bỏ `watch` (thoát sớm) cũng là báo lần vẽ đã xong.
    let watch = udev.watchdog.as_ref().map(|w| w.begin());
    let steady = udev.screens.get(&crtc).is_some_and(|s| steady(s.last_vblank.map(|t| t.elapsed()), s.frame_time()));
    // Báo luồng input chỗ con trỏ và các màn hình trước phần có thể kẹt (chép ảnh, vẽ): kẹt thì nó
    // tự dời con trỏ từ đây.
    let share = udev.cursor_share.clone();
    let pointer_pos = state.seat.get_pointer().map(|p| p.current_location()).unwrap_or_default();
    share.frame_start(pointer_pos, state.enabled_output_rects(), state.output_rect());
    let (import, uploaded, held) = import_pending(state, steady);
    let overlay = state.overlay_elements();
    state.prepare_decorations();
    let shape = state.cursor;
    let (hide_bar, mirror_of) = (state.bar_hidden(), state.mirror_source());
    let Some(udev) = udev_of(&mut state.backend) else { return };
    let Udev { renderer, screens, cursor, cursor_buffers, loop_handle, ahead, .. } = udev;
    let Some(screen) = screens.get_mut(&crtc) else { return };
    screen.dirty = false;
    let output = screen.output.clone();
    let Some(out_geo) = state.space.output_geometry(&output) else { return };
    let frame_time = screen.frame_time();

    let mut elements: Vec<OutputElement> = Vec::new();
    // Con trỏ (vẽ trên cùng).
    let pointer = PointerLook { status: &state.cursor_status, shape, pos: pointer_pos, dnd_icon: state.dnd_icon.as_ref() };
    elements.extend(cursor_elements(renderer, cursor, cursor_buffers, &pointer, &output, out_geo));
    // Vạch xanh trên khe đang kéo: desktop nằm trên màn hình đầu tiên (toạ độ 0, 0).
    let overlay = if out_geo.loc == (0, 0).into() { overlay } else { Vec::new() };
    // Cửa sổ và thanh bar, hoặc màn khoá.
    let scene = Scene { space: &state.space, lock: &state.lock, decor: &state.deco_cache, hide_bar, mirror_of, held: &held };
    match scene.elements(renderer, &output, overlay) {
        Ok(scene) => elements.extend(scene),
        Err(e) => {
            eprintln!("Không vẽ được: {e}");
            screen.dirty = true;
            udev.schedule_render(crtc, frame_time);
            return;
        }
    }

    let locking = state.lock.awaiting(&output);
    let mut shown_locked = false;
    let (mut queued, mut planes) = (false, (false, false));
    // Chỗ con trỏ trên mặt phẳng con trỏ của khung vừa đưa lên (pixel thật của màn hình).
    let mut cursor_at = None;
    let scale = Scale::from(output.current_scale().fractional_scale());
    // Fence của khung vừa vẽ vào bộ đệm màn hình (không có khi đưa thẳng ảnh của app lên).
    let mut gpu_sync = None;
    let element_count = elements.len();
    // Cảnh y hệt khung đang hiện (app chỉ gửi tin không đổi gì trên màn hình, như trả lời frame
    // callback): không vẽ. Smithay thì vẫn vẽ lại vào bộ đệm còn lại của màn hình (khung trước nữa) và
    // đưa lên, nên mỗi khung video từng bị đưa lên hai lần.
    let keys = scene_keys(&elements, output.current_scale().fractional_scale().into());
    let unchanged = screen.shown.as_ref() == Some(&keys);
    // Đưa thẳng ảnh của app lên mặt phẳng chính kể cả khi định dạng khác bộ đệm của màn hình (như niri).
    let flags = FrameFlags::DEFAULT | FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY;
    let mut failed = false;
    if unchanged {
        shown_locked = locking;
    } else {
        match screen.drm.render_frame(renderer, &elements, CLEAR, flags) {
            Ok(result) if !result.is_empty => {
                planes = (matches!(result.primary_element, PrimaryPlaneElement::Element(_)), result.cursor_element.is_some());
                cursor_at = result.cursor_element.map(|e| e.location(scale));
                let sync = match &result.primary_element {
                    PrimaryPlaneElement::Swapchain(e) => Some(e.sync.clone()),
                    PrimaryPlaneElement::Element(_) => None,
                };
                if let Some(fb) = &screen.feedback {
                    send_dmabuf_feedback(&state.space, &output, &result.states, fb);
                }
                let feedback = presentation_feedback(&state.space, &output, &result.states);
                match screen.drm.queue_frame(Some(feedback)) {
                    Ok(()) => {
                        queued = true;
                        gpu_sync = sync;
                        screen.frame_pending = true;
                        screen.shown = Some(keys);
                        // Khung che kín chỉ tính là đã hiện khi màn hình làm mới xong (frame_finish).
                        screen.lock_frame_pending = locking;
                        if let Some((token, _)) = screen.rest.take() {
                            loop_handle.remove(token);
                        }
                    }
                    Err(e) => {
                        eprintln!("Không đưa được khung hình lên màn hình: {e:?}");
                        screen.dirty = true;
                        screen.shown = None;
                        failed = true;
                    }
                }
            }
            Ok(_) => {
                // Không có gì đổi so với khung đang hiện: nếu đang khoá thì màn hình đã che kín.
                shown_locked = locking;
                screen.shown = Some(keys);
            }
            Err(e) => {
                eprintln!("Lỗi khi vẽ: {e:?}");
                screen.dirty = true;
                screen.shown = None;
                failed = true;
            }
        }
    }

    if queued {
        // Màn hình xoay thì vị trí mặt phẳng còn phải đổi theo chiều xoay: để luồng chính tự lo.
        let plane = cursor_at.filter(|_| output.current_transform() == Transform::Normal).map(|at| Plane {
            rect: out_geo,
            scale: scale.x,
            offset: at.to_f64() - (pointer_pos - out_geo.loc.to_f64()).to_physical(scale),
        });
        share.frame_done(crtc, plane);
    }

    // Số liệu: chỉ vài mốc thời gian vào bộ đệm vòng có sẵn (`domain::stats`).
    // Phần chép trước lần vẽ thuộc về khung đầu tiên đưa lên sau đó.
    let (ahead_time, ahead_bytes) = if queued { std::mem::take(ahead) } else { Default::default() };
    let rendered = crate::domain::stats::Rendered {
        started,
        done: Instant::now(),
        stall: watch.and_then(|w| w.finish()),
        import: import + ahead_time,
        uploaded: uploaded + ahead_bytes,
        refresh: frame_time,
        queued,
        direct: planes.0,
        cursor_plane: planes.1,
        elements: element_count,
    };
    let done = rendered.done;
    if queued {
        // Gồm cả phần chép ảnh đầu lần vẽ.
        screen.pacing.record(done.saturating_duration_since(started), done);
    }
    screen.pending_stat = state.stats.rendered(&output.name(), rendered, screen.last_vblank);
    if let (Some(sync), Some(pending)) = (gpu_sync, screen.pending_stat) {
        if sync.is_reached() {
            // GPU đã xong trước cả CPU.
            screen.pacing.record_gpu(Duration::ZERO, done);
            state.stats.gpu_done(pending, Duration::ZERO);
        } else {
            watch_gpu(loop_handle, crtc, pending, done, &sync);
        }
    }

    // Lần vẽ không đổi gì thì để hết nhịp nghỉ mới báo (`rest_over`).
    if queued || failed {
        state.send_frames(&output);
    }
    if shown_locked {
        state.lock_frame_shown(&output);
    }
    let Some(udev) = udev_of(&mut state.backend) else { return };
    if !held.is_empty() {
        udev.import_ahead(&held);
        if let Some(screen) = udev.screens.get_mut(&crtc) {
            screen.dirty = true;
        }
    }
    if failed {
        udev.schedule_render(crtc, frame_time);
    } else if !queued && !held.is_empty() {
        udev.schedule_render(crtc, Duration::ZERO);
    } else if !queued {
        udev.start_rest(crtc, done.saturating_duration_since(started));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_over_an_app_does_not_make_it_reallocate() {
        let (full, t0) = (Some((1, Size::from((3840, 2400)), Size::from((1707, 1067)))), Instant::now());
        let at = |secs| t0 + Duration::from_secs(secs);
        let mut last = None;
        assert!(!keep_scanout(false, full, t0, &mut last), "chưa lần nào được đưa thẳng");
        assert!(keep_scanout(true, full, t0, &mut last), "đang được đưa thẳng");
        assert!(keep_scanout(false, full, at(600), &mut last), "bảng mở sau khi màn hình đứng yên 10 phút");
        assert!(keep_scanout(false, full, at(629), &mut last), "bảng còn mở");
        assert!(keep_scanout(true, full, at(630), &mut last), "bảng đóng");
        assert!(keep_scanout(false, full, at(700), &mut last), "lần mở sau đếm lại từ đầu");
        assert!(keep_scanout(false, full, at(715), &mut last), "vẫn bị đè, màn hình vẽ liên tục");
        assert!(!keep_scanout(false, full, at(730), &mut last), "bị đè lâu: về định dạng thường");
        assert!(!keep_scanout(false, full, at(731), &mut last));
    }

    #[test]
    fn a_new_shape_ends_the_hold() {
        let (buffer, on_screen, t0) = (Size::from((1920, 1200)), Size::from((1707, 1067)), Instant::now());
        for (name, shape) in [
            ("đổi cỡ ảnh", Some((1, Size::from((960, 600)), on_screen))),
            ("video thu nhỏ bằng viewport, ảnh nguyên cỡ", Some((1, buffer, Size::from((640, 400))))),
            ("sang màn hình tỉ lệ khác, cỡ logic như cũ", Some((2, buffer, on_screen))),
            ("bề mặt đã gỡ ảnh", None),
        ] {
            let mut last = None;
            assert!(keep_scanout(true, Some((1, buffer, on_screen)), t0, &mut last));
            assert!(!keep_scanout(false, shape, t0, &mut last), "{name}");
            assert!(!keep_scanout(false, Some((1, buffer, on_screen)), t0, &mut last), "{name}: về hình cũ mà chưa được đưa thẳng lại");
        }
    }
}
