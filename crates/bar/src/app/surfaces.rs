//! Các bề mặt của thanh bar: bar, trung tâm điều khiển (hay bảng gộp), menu ứng dụng, bảng mức (OSD). Mở, đóng,
//! vẽ rồi gắn ảnh vào bề mặt (wl_shm, tỉ lệ lẻ qua viewport).

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::Region as WlRegionObj;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::client::protocol::wl_shm;
use smithay_client_toolkit::reexports::client::QueueHandle;
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::wp_viewport::WpViewport;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerSurface,
};
use smithay_client_toolkit::shm::slot::SlotPool;

use platform::secret::wipe_string;
use ui_kit::wl::{self, NoEvents};

use crate::model::apps;
use crate::services::apps as app_files;
use crate::ui::bar::{self as bar_ui, Frame, HEIGHT};
use crate::services::icons::{self, IconFinder};
use crate::ui::osd::{self, Osd};
use ui_kit::retained::Damage;
use crate::ui::picker;

use super::*;

/// Mức ưu tiên đọc đĩa: lớp "idle" chỉ được phục vụ khi không ai khác cần đĩa; lớp thường, mức giữa
/// như mọi chương trình. BFQ (bộ lập lịch CachyOS đặt cho ổ quay) và mq-deadline đều theo các lớp này.
const IO_IDLE: libc::c_long = 3 << 13;
const IO_NORMAL: libc::c_long = 2 << 13 | 4;

/// Đặt mức ưu tiên đọc đĩa cho luồng `tid` (0: luồng đang chạy).
fn set_io_priority(tid: libc::pid_t, prio: libc::c_long) {
    const IOPRIO_WHO_PROCESS: libc::c_long = 1;
    // An toàn: lời gọi hệ thống chỉ đổi mức ưu tiên đọc đĩa của một luồng, không đụng tới bộ nhớ nào.
    unsafe {
        libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, tid as libc::c_long, prio);
    }
}

/// Vẽ bề mặt trong suốt (bấm ra ngoài bảng/menu là đóng): một điểm ảnh trong suốt giãn ra cả màn
/// hình nếu có viewport, không thì ảnh trong suốt đúng cỡ.
pub(super) fn fill_transparent(pool: &mut SlotPool, layer: &LayerSurface, viewport: Option<&WpViewport>, size: (u32, u32)) {
    let (w, h) = (size.0.max(1) as i32, size.1.max(1) as i32);
    let (bw, bh) = if viewport.is_some() { (1, 1) } else { (w, h) };
    if let Ok((buffer, data)) = pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888) {
        data.fill(0);
        let surface = layer.wl_surface();
        if let Some(vp) = viewport {
            vp.set_destination(w, h);
        }
        surface.damage_buffer(0, 0, bw, bh);
        if buffer.attach_to(surface).is_ok() {
            layer.commit();
        }
    }
}

impl Bar {
    /// Xin biểu tượng cho các app chưa có trên tab (mỗi app_id một lần mỗi lượt, ở cỡ đúng tỉ lệ màn hình).
    /// Chỉ gửi việc cho luồng đĩa (`services::disk`), không tìm ở đây: tìm cho app mới là hỏi cả trăm thư
    /// mục theme, trên ổ cứng quay đang bận (app vừa mở đang đọc ổ) mất nhiều giây, và trong lúc đó luồng
    /// chính không nhận được lần bấm Super nào. Tab vẽ không biểu tượng tới khi có kết quả (`tab_icon_found`);
    /// lượt mới (đọc lại danh sách app) thì giữ hình cũ tới khi có hình mới. App chỉ ra biểu tượng chung
    /// (vừa cài, danh sách app đọc lúc bar mở chưa có nó, hoặc biểu tượng cài sau khi cửa sổ đã mở) được tìm
    /// lại mỗi khi nó mở cửa sổ mới: đọc lại danh sách app ở luồng nền.
    pub(super) fn load_tab_icons(&mut self) {
        let px = (bar_ui::TAB_ICON * self.scale).round() as u32;
        if px != self.tab_icon_px {
            self.tab_icons.clear();
            self.tab_icon_px = px;
            self.tab_icon_gen = self.disk.next_generation();
        }
        let mut retry = false;
        for win in &self.state.windows {
            let new_window = self.tab_icon_seen.insert(win.id);
            if self.tab_icon_asked.get(&win.app_id) != Some(&self.tab_icon_gen) {
                self.tab_icon_asked.insert(win.app_id.clone(), self.tab_icon_gen);
                let names = IconFinder::app_icon_names(&win.app_id, &self.app_icon_names);
                self.disk.send(disk::Job::TabIcon { app_id: win.app_id.clone(), names, px, generation: self.tab_icon_gen });
            } else if new_window && self.tab_icon_misses.contains(&win.app_id) {
                retry = true;
            }
        }
        let open: HashSet<u64> = self.state.windows.iter().map(|w| w.id).collect();
        self.tab_icon_seen.retain(|id| open.contains(id));
        // App không còn cửa sổ nào: quên nó (kết quả tới sau cho nó bị bỏ), mở lại thì tìm lại.
        let apps: HashSet<&str> = self.state.windows.iter().map(|w| w.app_id.as_str()).collect();
        self.tab_icon_asked.retain(|id, _| apps.contains(id.as_str()));
        self.tab_icons.retain(|id, _| apps.contains(id.as_str()));
        self.tab_icon_misses.retain(|id| apps.contains(id.as_str()));
        // lúc bar vừa mở, danh sách app đầu tiên còn đang đọc: xong nó tự tìm lại biểu tượng
        if retry && !self.app_icon_names.is_empty() {
            self.reload_apps();
        }
    }

    /// Luồng đĩa tìm xong biểu tượng tab của một app. Kết quả của lượt cũ vẫn được vẽ (tốt hơn hình cũ hơn
    /// nữa; kết quả của lượt mới tới sau sẽ thay), trừ khi cỡ đã đổi.
    pub(super) fn tab_icon_found(&mut self, found: disk::TabIcon) {
        if found.px != self.tab_icon_px || !self.tab_icon_asked.contains_key(&found.app_id) {
            return;
        }
        if !found.own
            && found.generation == self.tab_icon_gen
            && self.tab_icon_misses.insert(found.app_id.clone())
            && !self.app_icon_names.is_empty()
        {
            self.reload_apps();
        }
        self.tab_icons.insert(found.app_id, found.icon);
    }

    /// Một phần bar đọc lúc mở đã xong (spinner trên bar; bộ hẹn giờ của nó vẽ lại).
    pub(super) fn startup_done(&mut self, part: Part) {
        self.startup.mark(part);
    }

    /// Đọc lại danh sách app ở luồng nền (xong thì `apps_loaded`), nhiều nhất 10 giây một lần.
    fn reload_apps(&mut self) {
        let now = Instant::now();
        if self.apps_reload_at.is_some_and(|t| now.duration_since(t) < Duration::from_secs(10)) {
            return;
        }
        self.apps_reload_at = Some(now);
        let tx = self.loaded_tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Loaded::Apps(app_files::load_all()));
        });
    }

    /// Tìm lại biểu tượng tab của mọi app (lượt mới), quên cả danh sách thư mục của các theme (thư mục biểu
    /// tượng mới tạo cũng có): luồng đĩa tìm lại theo tên biểu tượng mới nhất, hình cũ vẫn vẽ tới lúc đó.
    fn reset_tab_icons(&mut self) {
        self.tab_icon_misses.clear();
        self.tab_icon_gen = self.disk.forget_themes();
    }

    /// Compositor báo tỉ lệ lẻ mới cho thanh bar: lần dựng sau vẽ lại cả theo tỉ lệ mới.
    pub(super) fn scale_changed(&mut self, _: &WpFractionalScaleV1, scale: f32) {
        self.scale = scale;
    }

    /// Cỡ logic của màn hình đang có thanh bar (màn hình rộng đúng bằng nó), không rõ thì màn hình đầu tiên.
    pub(super) fn screen(&self) -> Option<(i32, i32)> {
        let sizes: Vec<(i32, i32)> = self.output_state.outputs().filter_map(|o| self.output_state.info(&o)?.logical_size).collect();
        sizes.iter().find(|(w, _)| *w == self.width as i32).or(sizes.first()).copied()
    }

    /// Dựng lại thanh bar từ state hiện tại và chỉ vẽ lại phần đổi (như `render_panel`): gọi sau mỗi
    /// loạt sự kiện, handler không cần báo gì.
    pub(super) fn render_bar(&mut self) {
        // Thanh bar đang ẩn: chữ chạy trên tiêu đề cửa sổ không đáng vẽ. Hiện lại thì vẽ ngay phần đã đổi.
        // Khung đầu vẫn gửi: compositor chờ nó mới mở app tự khởi động.
        if !self.configured || self.width == 0 || (self.state.bar_hidden && self.drawn.is_some()) {
            return;
        }
        let now = self.started.elapsed();
        let startup = self.startup.visible(now).then(|| crate::model::startup::Startup::dots(now));
        let frame = Frame {
            state: &self.state,
            clock: &self.clock,
            hover: self.hover,
            system: &self.system,
            panel_open: self.panel.is_some(),
            tray: &self.tray_items,
            // Nút clipboard tô nền khi trang Clipboard đang mở.
            clipboard: self.clip.available().then_some(self.panel.is_some() && self.ui.page == panel::Page::Clipboard),
            tab_scroll: self.tab_scroll,
            reveal_focused: self.reveal_focused,
            names: &self.app_names,
            tab_icons: &self.tab_icons,
            startup,
        };
        let (drawn, damage, layout) = match self.drawn.take() {
            Some(mut drawn) => {
                let (damage, layout) = bar_ui::update(&mut self.fonts, &mut drawn, &frame, self.width, self.scale);
                (drawn, damage, layout)
            }
            None => {
                let (drawn, layout) = bar_ui::draw(&mut self.fonts, &frame, self.width, self.scale);
                (drawn, Damage::Full, layout)
            }
        };
        // Nhớ chỗ đang cuộn của dải tab (đã giới hạn, đã đưa cửa sổ vừa chọn vào tầm nhìn).
        (self.tab_scroll, self.tab_page) = match layout {
            bar_ui::TabLayout::Scroll { first, count } => (first, count),
            _ => (0, 0),
        };
        self.reveal_focused = false;
        let drawn = &*self.drawn.insert(drawn);
        if damage == Damage::None {
            return;
        }
        self.regions = drawn.regions();
        let (w, h) = (drawn.canvas.width as i32, drawn.canvas.height as i32);
        let Some(buffer) = wl::opaque_buffer(&mut self.pool, &drawn.canvas) else {
            // Phần vừa vẽ chưa tới được compositor: lần sau vẽ và gửi cả.
            self.drawn = None;
            return;
        };
        let surface = self.layer.wl_surface();
        if damage == Damage::Full {
            wl::set_scale(surface, self.viewport.as_ref(), (self.width as i32, HEIGHT as i32), self.scale);
        }
        damage_rects(surface, &damage, w, h);
        if buffer.attach_to(surface).is_ok() {
            self.layer.commit();
        }
    }

    /// Dựng lại trung tâm điều khiển từ state hiện tại lên lần vẽ trước `frame` và chỉ vẽ lại phần đổi, như
    /// recomposition. `body`: chiều cao cột bên phải khi nó nằm trong bảng gộp. Trả về ảnh, phần đã vẽ lại,
    /// cỡ của bảng (pixel logic).
    pub(super) fn draw_column(&mut self, frame: Option<panel::Frame>, body: Option<f32>, scale: f32) -> (panel::Frame, Damage, (u32, u32)) {
        let (mut frame, damage, size) = self.draw_column_once(frame, body, scale);
        // Bàn phím vào trang mới, hay nút đang chọn vừa biến mất: biết các nút rồi mới chọn được chỗ dừng.
        if (self.goal.is_some() || self.ui.focus.is_some() || self.focus_at.is_some()) && self.settle_focus(&frame.regions()) {
            let (again, more, size) = self.draw_column_once(Some(frame), body, scale);
            frame = again;
            return (frame, damage.and(more), size);
        }
        (frame, damage, size)
    }

    fn draw_column_once(&mut self, frame: Option<panel::Frame>, body: Option<f32>, scale: f32) -> (panel::Frame, Damage, (u32, u32)) {
        let today = chrono::Local::now().date_naive();
        let menu = self
            .tray_menu
            .as_ref()
            .filter(|(key, _)| self.ui.tray_key.as_ref() == Some(key))
            .map(|(_, items)| items.as_slice());
        let extra = panel::Extra {
            body,
            clip: &self.clip.history,
            clip_available: self.clip.available(),
            night: &self.state.night_light,
            outputs: &self.outputs,
            state: &self.state,
            names: &self.app_names,
            icons: &self.tab_icons,
        };
        let composed = panel::compose(&mut self.fonts, &self.system, &self.tray_items, menu, self.player.as_ref(), &extra, &self.ui, today, scale);
        let size = (composed.width as u32, composed.height as u32);
        let pointer = self.ui.pointer();
        match frame {
            Some(mut frame) => {
                let damage = panel::update_frame(&mut self.fonts, &mut frame, composed, scale, pointer);
                (frame, damage, size)
            }
            None => (panel::draw_frame(&mut self.fonts, composed, scale, pointer), Damage::Full, size),
        }
    }

    /// Đưa trung tâm điều khiển (nếu đang mở) về state hiện tại: gọi sau mỗi loạt sự kiện, handler không
    /// cần báo gì. Không có gì đổi thì không gửi gì cho compositor. Bảng đổi cỡ thì xin compositor cỡ mới.
    pub(super) fn render_panel(&mut self) {
        let scale = ui_kit::scale::buffer_scale(self.scale, self.viewport.is_some());
        let Some(view) = self.panel.as_mut().filter(|v| v.configured) else { return };
        if view.hub {
            self.render_hub(scale);
            return;
        }
        let (frame, mut argb) = view.frame.take().map_or((None, Vec::new()), |(frame, argb)| (Some(frame), argb));
        let (frame, damage, (width, height)) = self.draw_column(frame, None, scale);
        let Some(view) = self.panel.as_mut() else { return };
        if damage == Damage::None {
            view.frame = Some((frame, argb));
            return;
        }
        crate::ui::refresh_popup_argb(&frame.canvas, &damage, scale, panel::RADIUS, &mut argb);
        view.regions = frame.regions();
        let surface = view.layer.wl_surface();
        if damage == Damage::Full {
            if height != view.height || width != view.width {
                (view.width, view.height) = (width, height);
                view.layer.set_size(width, height);
            }
            wl::set_scale(surface, view.viewport.as_ref(), (width as i32, height as i32), scale);
        }
        let (w, h) = (frame.canvas.width as i32, frame.canvas.height as i32);
        let Some(buffer) = wl::argb_buffer(&mut self.pool, &argb, w, h) else {
            // Phần vừa vẽ chưa tới được compositor: lần sau vẽ và gửi cả.
            return;
        };
        view.frame = Some((frame, argb));
        damage_rects(surface, &damage, w, h);
        if buffer.attach_to(surface).is_ok() {
            view.layer.commit();
        }
    }

    /// Mở trung tâm điều khiển ở góc phải; thanh bar đang ẩn thì nó nằm trong bảng gộp.
    pub(super) fn open_panel(&mut self, qh: &QueueHandle<Self>) {
        self.open_panel_at(qh, None);
    }

    /// Mở bảng: ở góc phải (trung tâm điều khiển), hay bung xuống từ điểm `left` (pixel logic, tính
    /// từ mép trái màn hình) với bề rộng của menu tab.
    pub(super) fn open_panel_at(&mut self, qh: &QueueHandle<Self>, left: Option<i32>) {
        if self.panel.is_some() {
            return;
        }
        if self.state.bar_hidden {
            self.open_hub();
            return;
        }
        let (margin, width, anchor) = match left {
            Some(x) => ((PANEL_GAP, 0, 0, x), panel::MENU_WIDTH, Anchor::TOP | Anchor::LEFT),
            None => ((PANEL_GAP, PANEL_RIGHT, 0, 0), panel::WIDTH, Anchor::TOP | Anchor::RIGHT),
        };
        // Chiều cao đúng biết sau lần vẽ đầu; xin tạm, vẽ xong sẽ xin lại.
        self.open_panel_surface(qh, "bar-panel", (width as u32, 400), |layer| {
            layer.set_anchor(anchor);
            layer.set_margin(margin.0, margin.1, margin.2, margin.3);
        });
    }

    /// Mở bảng gộp ở giữa màn hình, đóng menu hay bảng đang mở.
    pub(super) fn open_hub(&mut self) {
        self.close_panel();
        let layout = self.hub_layout();
        self.reload_menu();
        self.reset_hub(layout);
        let qh = self.qh.clone();
        // Không neo mép nào: giao thức đặt vào giữa màn hình (cả màn hình, không chừa thanh bar đang ẩn).
        self.open_panel_surface(&qh, "bar-hub", (layout.width as u32, layout.height as u32), |layer| {
            layer.set_anchor(Anchor::empty());
            layer.set_exclusive_zone(-1);
        });
        if let Some(view) = self.panel.as_mut() {
            view.hub = true;
        }
        // Viên ghi desktop còn đang hiện thì thừa: đầu bảng đã có.
        if self.osd.as_ref().is_some_and(|v| matches!(v.shown, Osd::Desk(_))) {
            self.close_osd();
        }
    }

    /// Tạo bề mặt của bảng (`place` đặt chỗ cho nó) và bề mặt trong suốt phủ màn hình bên dưới, state giao
    /// diện về ban đầu.
    fn open_panel_surface(&mut self, qh: &QueueHandle<Self>, name: &str, (width, height): (u32, u32), place: impl FnOnce(&LayerSurface)) {
        self.close_launcher();
        // Ô Display ở trang chính ghi chế độ màn hình đang dùng.
        self.request_outputs();
        let catcher_surface = self.compositor.create_surface(qh);
        let catcher_viewport = self.viewporter.as_ref().map(|vp| vp.get_viewport(&catcher_surface, qh, NoEvents));
        let catcher = self.layer_shell.create_layer_surface(qh, catcher_surface, Layer::Top, Some("bar-catcher"), None);
        catcher.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        catcher.set_exclusive_zone(-1);
        catcher.set_keyboard_interactivity(KeyboardInteractivity::None);
        catcher.commit();

        let surface = self.compositor.create_surface(qh);
        let viewport = self.viewporter.as_ref().map(|vp| vp.get_viewport(&surface, qh, NoEvents));
        let layer = self.layer_shell.create_layer_surface(qh, surface, Layer::Overlay, Some(name.to_string()), None);
        place(&layer);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.set_size(width, height);
        layer.commit();

        self.ui = panel::Ui::default();
        // Vừa đổi chế độ màn hình, còn đang chờ giữ: mở thẳng trang Display để còn bấm Keep.
        if let Some(deadline) = self.display_deadline {
            self.ui.page = panel::Page::Display;
            self.ui.display_confirm = Some(deadline.saturating_duration_since(Instant::now()).as_secs_f64().round() as u32);
        }
        self.panel = Some(PanelView {
            layer,
            viewport,
            configured: false,
            hub: false,
            drawn: false,
            width,
            height,
            regions: Vec::new(),
            catcher,
            catcher_viewport,
            catcher_size: None,
            slider: None,
            frame: None,
        });
    }

    /// Gắn ảnh cho lớp trong suốt quanh menu hay bảng vừa mở. Gọi sau khi menu, bảng đã vẽ, để hai ảnh tới compositor
    /// cùng một lượt: gắn ngay lúc nhận cỡ thì nó được gửi đi trước, compositor đưa lên một khung chỉ có lớp trong
    /// suốt rồi bảng phải chờ thêm 1–2 vblank (kernel Intel chờ một vblank khi thôi đưa thẳng ảnh của app lên).
    pub(super) fn fill_catchers(&mut self) {
        if let Some(view) = self.launcher.as_mut().filter(|v| v.configured)
            && let Some(size) = view.catcher_size.take()
        {
            fill_transparent(&mut self.pool, &view.catcher, view.catcher_viewport.as_ref(), size);
        }
        if let Some(view) = self.panel.as_mut().filter(|v| v.configured)
            && let Some(size) = view.catcher_size.take()
        {
            fill_transparent(&mut self.pool, &view.catcher, view.catcher_viewport.as_ref(), size);
        }
    }

    pub(super) fn close_panel(&mut self) {
        if let Some(view) = self.panel.take() {
            if let Some(vp) = view.viewport {
                vp.destroy();
            }
            if let Some(vp) = view.catcher_viewport {
                vp.destroy();
            }
        }
        wipe_string(&mut self.password);
        self.ui = panel::Ui::default();
        (self.goal, self.focus_at, self.keyboard_nav) = (None, None, false);
        (self.zone, self.head_hover, self.win_list.hover, self.hub_at) = (Zone::Apps, None, None, None);
        if !self.state.bar_hidden {
            self.hub = None;
        }
    }

    /// Danh sách app đọc xong ở luồng nền (lúc bar mở, lúc mở menu ứng dụng, lúc tìm lại biểu tượng
    /// tab): tên và biểu tượng cho tab, danh sách cho menu. Tab đã vẽ trước đó thì tìm lại biểu tượng
    /// (app vừa cài hiện đúng hình); menu đang mở thì lọc lại, giữ dòng đang chọn.
    pub(super) fn apps_loaded(&mut self, all: Vec<App>) {
        self.startup_done(Part::Apps);
        self.app_names = apps::name_map(&all);
        self.app_icon_names = apps::icon_map(&all);
        if !self.menu_icons_warming {
            self.menu_icons_warming = true;
            self.warm_menu_icons(&all);
        }
        let selected = self.menu.results.get(self.menu.selected).and_then(|&i| self.apps.get(i)).map(|a| a.id.clone());
        let first = self.apps.is_empty();
        self.apps = all;
        // `results` trỏ vào danh sách app: đổi danh sách là lọc lại, kể cả khi menu đang đóng
        self.menu.refresh(&self.apps, &self.app_counts);
        if let Some(pos) = selected.and_then(|id| self.menu.results.iter().position(|&i| self.apps[i].id == id)) {
            self.menu.move_by(pos as i32);
        }
        if first {
            self.hub_apps_ready();
        }
        self.reset_tab_icons();
        // Thanh bar ẩn từ lúc bar mở: có danh sách app rồi thì vẽ sẵn bảng gộp được.
        self.prepare_hub();
    }

    /// Tìm trước biểu tượng menu của mọi app ở luồng nền, theo thứ tự menu hiện lúc mở, và đọc luôn
    /// file ảnh vào bộ nhớ đệm của hệ thống: lần bấm Super đầu tiên sau khi vào phiên không phải duyệt
    /// theme biểu tượng trên đĩa còn nguội (vài giây trên ổ cứng quay). Kết quả gửi về từng đợt, trang
    /// đầu của menu trước. Luồng này chỉ đọc đĩa khi đĩa rảnh, không làm chậm app người dùng đang mở;
    /// menu mở lúc nó chưa xong thì được đọc như thường (`open_launcher`). Ảnh chỉ được vẽ khi dòng đó
    /// hiện trên menu.
    fn warm_menu_icons(&self, all: &[App]) {
        let mut seen = HashSet::new();
        let names: Vec<String> = apps::search(all, "", &self.app_counts)
            .into_iter()
            .map(|i| all[i].icon.clone())
            .filter(|n| !n.is_empty() && seen.insert(n.clone()))
            .collect();
        let want = (launcher::ICON * ui_kit::scale::buffer_scale(self.scale, self.viewport.is_some())).round() as u32;
        let (tx, tid) = (self.loaded_tx.clone(), self.menu_icons_tid.clone());
        std::thread::spawn(move || {
            // An toàn: gettid chỉ trả về mã của luồng này.
            tid.store(unsafe { libc::gettid() }, Ordering::Relaxed);
            set_io_priority(0, IO_IDLE);
            let mut finder = IconFinder::for_menu();
            let mut found = Vec::new();
            for (n, name) in names.into_iter().enumerate() {
                let path = finder.find(&name, None, want);
                if let Some(path) = &path {
                    let _ = std::fs::read(path);
                }
                found.push((name, path));
                if n + 1 == launcher::ROWS || found.len() == 32 {
                    let _ = tx.send(Loaded::MenuIcons(std::mem::take(&mut found), None));
                }
            }
            tid.store(0, Ordering::Relaxed);
            let _ = tx.send(Loaded::MenuIcons(found, Some(finder)));
        });
    }

    /// Một đợt biểu tượng menu luồng nền tìm ra (đợt cuối kèm bộ tìm).
    pub(super) fn menu_icons_found(&mut self, found: Vec<(String, Option<PathBuf>)>, finder: Option<IconFinder>) {
        self.menu_icon_paths.extend(found);
        if finder.is_some() {
            self.icon_finder = finder;
            self.startup_done(Part::AppIcons);
        }
    }

    /// Mở menu ứng dụng ngay với danh sách app đã có, đóng trung tâm điều khiển. Danh sách được đọc
    /// lại ở luồng nền (app vừa cài cũng có, xong thì menu tự cập nhật): đọc lại ngay lúc bấm thì lần
    /// bấm đầu sau khi vào phiên phải đợi vài giây trên ổ cứng quay.
    pub(super) fn open_launcher(&mut self) {
        if self.launcher.is_some() {
            return;
        }
        self.close_panel();
        self.reload_menu();
        self.menu = Launcher::default();
        self.menu.refresh(&self.apps, &self.app_counts);
        let qh = self.qh.clone();
        let catcher_surface = self.compositor.create_surface(&qh);
        let catcher_viewport = self.viewporter.as_ref().map(|vp| vp.get_viewport(&catcher_surface, &qh, NoEvents));
        let catcher = self.layer_shell.create_layer_surface(&qh, catcher_surface, Layer::Top, Some("bar-launcher-catcher"), None);
        catcher.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        catcher.set_exclusive_zone(-1);
        catcher.set_keyboard_interactivity(KeyboardInteractivity::None);
        catcher.commit();
        let surface = self.compositor.create_surface(&qh);
        let viewport = self.viewporter.as_ref().map(|vp| vp.get_viewport(&surface, &qh, NoEvents));
        let layer = self.layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("bar-launcher"), None);
        layer.set_anchor(Anchor::TOP);
        layer.set_margin(self.launcher_margin(), 0, 0, 0);
        layer.set_size(launcher::WIDTH as u32, launcher::HEIGHT as u32);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();
        self.launcher = Some(LauncherView { layer, viewport, configured: false, catcher, catcher_viewport, catcher_size: None, frame: None });
    }

    /// Việc trước khi hiện danh sách app: đọc lại nó ở luồng nền, và cho luồng tìm biểu tượng đi nhanh.
    fn reload_menu(&mut self) {
        // Chưa có danh sách: lần đọc đầu tiên lúc bar mở còn đang chạy, menu báo đang tải. Nó gửi số
        // lần mở trước danh sách app, nên lúc mở được app thì đã có số lần mở (không ghi đè file).
        if !self.apps.is_empty() {
            self.reload_apps();
        }
        // Luồng nền còn đang tìm biểu tượng (chỉ đọc đĩa khi đĩa rảnh): giờ người dùng đang đợi nó.
        let tid = self.menu_icons_tid.load(Ordering::Relaxed);
        if tid > 0 {
            set_io_priority(tid, IO_NORMAL);
        }
    }

    /// Khoảng cách từ mép trên màn hình tới menu: ở khoảng một phần sáu chiều cao (như KRunner,
    /// Spotlight: ô tìm kiếm ngang tầm mắt, danh sách thả xuống dưới).
    pub(super) fn launcher_margin(&self) -> i32 {
        match self.screen() {
            Some((_, h)) if h > 0 => (h / 6).max(HEIGHT as i32 + 8).min((h - launcher::HEIGHT as i32).max(0)),
            _ => 120,
        }
    }

    pub(super) fn close_launcher(&mut self) {
        if let Some(view) = self.launcher.take() {
            if let Some(vp) = view.viewport {
                vp.destroy();
            }
            if let Some(vp) = view.catcher_viewport {
                vp.destroy();
            }
        }
    }

    /// Đọc biểu tượng của các dòng app đang thấy, nhớ lại theo tên. File ảnh do luồng nền tìm trước (đã nằm
    /// trong bộ nhớ đệm); tên nó chưa tìm tới thì tạm vẽ chữ cái đầu, không duyệt theme trên luồng này (menu
    /// đứng hình vài giây khi đĩa còn nguội), nó tìm ra thì lần dựng sau có hình. App có sau lần tìm đó thì
    /// dùng bộ tìm nó gửi về lúc xong (đã nhớ thư mục các theme).
    pub(super) fn load_menu_icons(&mut self, scale: f32) {
        let want = (launcher::ICON * scale).round() as u32;
        for i in self.menu.visible() {
            let app = &self.apps[self.menu.results[i]];
            if self.app_icons.contains_key(&app.icon) {
                continue;
            }
            let icon = if app.icon.is_empty() {
                None
            } else if let Some(path) = self.menu_icon_paths.get(&app.icon) {
                path.as_deref().and_then(|p| icons::load_path(p, want))
            } else if let Some(finder) = self.icon_finder.as_mut() {
                finder.load(&app.icon, None, want)
            } else {
                continue;
            };
            self.app_icons.insert(app.icon.clone(), icon.map(Arc::new));
        }
    }

    /// Đưa menu ứng dụng (nếu đang mở) về state hiện tại, chỉ vẽ lại phần đổi (như `render_panel`): đi một
    /// dòng bằng mũi tên là vẽ hai dòng.
    pub(super) fn render_launcher(&mut self) {
        let scale = ui_kit::scale::buffer_scale(self.scale, self.viewport.is_some());
        if !self.launcher.as_ref().is_some_and(|v| v.configured) {
            return;
        }
        self.load_menu_icons(scale);
        let Some(view) = self.launcher.as_mut() else { return };
        let (drawn, argb, damage) = match view.frame.take() {
            Some((mut drawn, argb)) => {
                let damage = launcher::update(&mut self.fonts, &mut drawn, &self.apps, &self.menu, &self.app_icons, launcher::WIDTH, true, scale);
                (drawn, argb, damage)
            }
            None => (
                launcher::draw(&mut self.fonts, &self.apps, &self.menu, &self.app_icons, launcher::WIDTH, true, scale),
                Vec::new(),
                Damage::Full,
            ),
        };
        let (drawn, argb) = &mut *view.frame.insert((drawn, argb));
        if damage == Damage::None {
            return;
        }
        crate::ui::refresh_popup_argb(&drawn.canvas, &damage, scale, launcher::RADIUS, argb);
        let (w, h) = (drawn.canvas.width as i32, drawn.canvas.height as i32);
        let Some(buffer) = wl::argb_buffer(&mut self.pool, argb, w, h) else {
            view.frame = None;
            return;
        };
        let surface = view.layer.wl_surface();
        if damage == Damage::Full {
            wl::set_scale(surface, view.viewport.as_ref(), (launcher::WIDTH as i32, launcher::HEIGHT as i32), scale);
        }
        damage_rects(surface, &damage, w, h);
        if buffer.attach_to(surface).is_ok() {
            view.layer.commit();
        }
    }

    /// Super+1 / 2 / 3: hiện viên nhỏ ghi desktop đang xem một giây (bấm nữa thì tính lại từ đầu). Bảng gộp
    /// đang mở thì đầu bảng đã đổi theo.
    pub(super) fn show_desk_pill(&mut self) {
        if !self.hub_open() {
            self.show_osd_for(Osd::Desk(self.state.desk), DESK_PILL_TIMEOUT);
        }
    }

    /// Hiện (hoặc cập nhật) bảng mức, hẹn giờ ẩn.
    pub(super) fn show_osd(&mut self, shown: Osd) {
        self.show_osd_for(shown, OSD_TIMEOUT);
    }

    fn show_osd_for(&mut self, shown: Osd, timeout: Duration) {
        match self.osd.as_mut() {
            Some(view) => view.shown = shown,
            None => {
                let qh = self.qh.clone();
                let surface = self.compositor.create_surface(&qh);
                let viewport = self.viewporter.as_ref().map(|vp| vp.get_viewport(&surface, &qh, NoEvents));
                // Không nhận chuột: bấm xuyên qua bảng xuống cửa sổ bên dưới.
                if let Ok(region) = WlRegionObj::new(&self.compositor) {
                    surface.set_input_region(Some(region.wl_region()));
                }
                let layer = self.layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("bar-osd"), None);
                layer.set_anchor(Anchor::BOTTOM);
                layer.set_margin(0, 0, self.osd_margin(), 0);
                layer.set_size(osd::WIDTH as u32, osd::HEIGHT as u32);
                layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                layer.commit();
                self.osd = Some(OsdView { layer, viewport, configured: false, shown, frame: None });
            }
        }
        // Hẹn lại từ đầu: viên ghi desktop ẩn sớm hơn bảng mức vừa hiện trước nó.
        if let Some(timer) = self.osd_timer.take() {
            self.loop_handle.remove(timer);
        }
        let timer = Timer::from_duration(timeout);
        self.osd_timer = self
            .loop_handle
            .insert_source(timer, |_, _, bar| {
                bar.osd_timer = None;
                bar.close_osd();
                TimeoutAction::Drop
            })
            .ok();
    }

    /// Khoảng cách từ mép dưới màn hình tới bảng mức: tâm bảng ở 2/3 chiều cao màn hình (như KDE).
    pub(super) fn osd_margin(&self) -> i32 {
        match self.screen() {
            Some((_, h)) if h > 0 => (h / 3 - osd::HEIGHT as i32 / 2).max(0),
            _ => osd::MARGIN_BOTTOM,
        }
    }

    pub(super) fn close_osd(&mut self) {
        if let Some(view) = self.osd.take()
            && let Some(vp) = view.viewport
        {
            vp.destroy();
        }
    }

    /// Dựng lại bảng mức (nếu đang hiện) và chỉ vẽ lại phần đổi (như `render_panel`).
    pub(super) fn render_osd(&mut self) {
        let scale = ui_kit::scale::buffer_scale(self.scale, self.viewport.is_some());
        let Some(view) = self.osd.as_mut() else { return };
        if !view.configured {
            return;
        }
        let (frame, argb, damage) = match view.frame.take() {
            Some((mut frame, argb)) => {
                let damage = osd::update(&mut self.fonts, &mut frame, &view.shown, scale);
                (frame, argb, damage)
            }
            None => (osd::draw(&mut self.fonts, &view.shown, scale), Vec::new(), Damage::Full),
        };
        let (frame, argb) = &mut *view.frame.insert((frame, argb));
        if damage == Damage::None {
            return;
        }
        crate::ui::refresh_popup_argb(&frame.canvas, &damage, scale, osd::RADIUS, argb);
        let (w, h) = (frame.canvas.width as i32, frame.canvas.height as i32);
        let Some(buffer) = wl::argb_buffer(&mut self.pool, argb, w, h) else {
            view.frame = None;
            return;
        };
        let surface = view.layer.wl_surface();
        if damage == Damage::Full {
            wl::set_scale(surface, view.viewport.as_ref(), (osd::WIDTH as i32, osd::HEIGHT as i32), scale);
        }
        damage_rects(surface, &damage, w, h);
        if buffer.attach_to(surface).is_ok() {
            view.layer.commit();
        }
    }

    /// Super+P: mở cửa sổ chọn chế độ hiển thị, hẹn giờ ẩn. Cửa sổ đang mở mà bấm Super+P nữa thì
    /// bảo compositor đổi sang chế độ kế tiếp (như KDE). Dưới hai màn hình thì không mở.
    pub(super) fn show_picker(&mut self) {
        if self.outputs.len() < 2 {
            // Danh sách màn hình chỉ được hỏi khi mở trang Display hay cửa sổ này, nên có thể chưa có
            // (vừa đăng nhập) hay đã cũ (vừa cắm màn hình): hỏi lại, đủ hai màn hình thì mở ở
            // `outputs_received`.
            self.picker_wanted = true;
            self.request_outputs();
            return;
        }
        // Đang mở: đổi vòng chế độ (compositor báo lại danh sách màn hình qua `outputs_received`,
        // ở đó cửa sổ vẽ lại), kéo dài thời gian hiện.
        if self.picker.is_some() {
            self.link.send(ipc::Command::CycleMode);
            let until = Instant::now() + PICKER_TIMEOUT;
            if let Some(view) = self.picker.as_mut() {
                view.until = until;
            }
            self.request_outputs();
            return;
        }
        let until = Instant::now() + PICKER_TIMEOUT;
        {
            let qh = self.qh.clone();
            let catcher_surface = self.compositor.create_surface(&qh);
            let catcher_viewport = self.viewporter.as_ref().map(|vp| vp.get_viewport(&catcher_surface, &qh, NoEvents));
            let catcher = self.layer_shell.create_layer_surface(&qh, catcher_surface, Layer::Top, Some("bar-catcher"), None);
            catcher.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            catcher.set_exclusive_zone(-1);
            catcher.set_keyboard_interactivity(KeyboardInteractivity::None);
            catcher.commit();

            let surface = self.compositor.create_surface(&qh);
            let viewport = self.viewporter.as_ref().map(|vp| vp.get_viewport(&surface, &qh, NoEvents));
            let layer = self.layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("bar-picker"), None);
            // Không neo mép nào: giao thức đặt bề mặt vào giữa màn hình.
            layer.set_anchor(Anchor::empty());
            let height = picker::layout(self.outputs.len()).height;
            layer.set_size(picker::WIDTH as u32, height.round() as u32);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.commit();
            self.picker = Some(PickerView { layer, viewport, configured: false, catcher, catcher_viewport, until });
        }
        // Hỏi lại danh sách màn hình để cửa sổ vẽ đúng chế độ đang dùng (trả lời tới qua
        // `outputs_received`, ở đó gọi `draw_picker`).
        self.request_outputs();
        if !self.picker_timer {
            self.picker_timer = true;
            let inserted = self.loop_handle.insert_source(Timer::from_deadline(until), |_, _, bar| {
                let Some(until) = bar.picker.as_ref().map(|v| v.until) else {
                    bar.picker_timer = false;
                    return TimeoutAction::Drop;
                };
                if Instant::now() < until {
                    return TimeoutAction::ToInstant(until);
                }
                bar.close_picker();
                bar.picker_timer = false;
                TimeoutAction::Drop
            });
            if inserted.is_err() {
                self.picker_timer = false;
            }
        }
    }

    pub(super) fn close_picker(&mut self) {
        if let Some(view) = self.picker.take() {
            if let Some(vp) = view.viewport {
                vp.destroy();
            }
            if let Some(vp) = view.catcher_viewport {
                vp.destroy();
            }
        }
    }

    pub(super) fn draw_picker(&mut self) {
        let scale = ui_kit::scale::buffer_scale(self.scale, self.viewport.is_some());
        let Some(view) = self.picker.as_ref() else { return };
        if !view.configured {
            return;
        }
        let canvas = picker::draw(&mut self.fonts, &self.outputs, scale);
        let argb = crate::ui::popup_argb(&canvas, scale, picker::RADIUS);
        let (w, h) = (canvas.width as i32, canvas.height as i32);
        let Some(buffer) = wl::argb_buffer(&mut self.pool, &argb, w, h) else { return };
        let surface = view.layer.wl_surface();
        let height = picker::layout(self.outputs.len()).height.round() as i32;
        wl::set_scale(surface, view.viewport.as_ref(), (picker::WIDTH as i32, height), scale);
        surface.damage_buffer(0, 0, w, h);
        if buffer.attach_to(surface).is_ok() {
            view.layer.commit();
        }
    }
}

/// Báo compositor phần ảnh `w` × `h` vừa đổi.
pub(super) fn damage_rects(surface: &smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface, damage: &Damage, w: i32, h: i32) {
    match damage {
        Damage::Rects(rects) => {
            for r in rects {
                surface.damage_buffer(r.x, r.y, r.w as i32, r.h as i32);
            }
        }
        _ => surface.damage_buffer(0, 0, w, h),
    }
}
