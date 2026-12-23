//! Bảng gộp ở giữa màn hình khi không có thanh bar (`ui::hub`): mở bằng Super, chuột và bàn phím trên ba
//! khung của nó. Bên trong là chính menu ứng dụng và trung tâm điều khiển: cùng state (`menu`, `ui`), cùng
//! việc khi bấm; ở đây chỉ lo sự kiện nào vào khung nào.
//!
//! Bàn phím ở một trong ba khung ([`Zone`]). Gõ chữ ở đâu cũng là tìm app, trừ khi trang bên phải đang có
//! ô chữ. Tab đi vòng: danh sách app → từng khối bên phải → hàng desktop → ngày giờ → danh sách app; mũi
//! tên đi qua lại giữa các khung khi tới mép.

use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym};
use smithay_client_toolkit::seat::pointer::PointerEventKind;

use platform::input::BTN_LEFT;
use ui_kit::nav::Dir;
use ui_kit::retained::{Damage, Pointer};
use ui_kit::wl;

use crate::model::scroll::axis_amount;
use crate::ui::focus;
use crate::ui::hub::{HeadHit, Hub, Layout, Spot, View};
use crate::ui::launcher::Launcher;
use crate::ui::panel::{self, Page};

use super::nav::{Step, arrow_of, is_enter, tab_of, typed};
use super::surfaces::damage_rects;
use super::*;

/// Thanh bar vừa ẩn thì đợi chừng này rồi mới vẽ sẵn bảng gộp: để máy vẽ xong cửa sổ vừa giãn ra đã.
const PREPARE_AFTER: Duration = Duration::from_millis(400);
/// Một nấc bánh xe cuộn trang bên phải chừng này (pixel logic).
const WHEEL: f32 = 60.0;

impl Bar {
    /// Bảng gộp đang mở.
    pub(super) fn hub_open(&self) -> bool {
        self.panel.as_ref().is_some_and(|v| v.hub)
    }

    /// Bố cục của bảng gộp trên màn hình đang có thanh bar.
    pub(super) fn hub_layout(&self) -> Layout {
        Layout::fit(self.screen().map(|(w, h)| (w as f32, h as f32)))
    }

    /// Danh sách app và khung vẽ cho lần mở mới. Khung cũ còn đúng cỡ thì giữ, lần vẽ sau chỉ vẽ phần đổi.
    pub(super) fn reset_hub(&mut self, layout: Layout) {
        if self.hub.as_ref().is_none_or(|h| h.layout != layout) {
            self.hub = Some(Hub::new(layout));
        }
        self.menu = Launcher { rows: layout.rows, ..Default::default() };
        self.menu.refresh(&self.apps, &self.app_counts);
        self.menu_scroll = 0.0;
        self.zone = Zone::Apps;
        self.head_hover = None;
        self.hub_shown = None;
    }

    /// Compositor vừa báo thanh bar ẩn / hiện. Ẩn: hẹn vẽ sẵn bảng gộp, lần bấm Super đầu tiên chỉ còn vẽ
    /// phần đổi. Hiện lại: bỏ các ảnh đã vẽ (vài MB).
    pub(super) fn bar_hidden_changed(&mut self) {
        if !self.state.bar_hidden {
            if !self.hub_open() {
                self.hub = None;
            }
            return;
        }
        let _ = self.loop_handle.insert_source(Timer::from_duration(PREPARE_AFTER), |_, _, bar| {
            bar.prepare_hub();
            TimeoutAction::Drop
        });
    }

    /// Vẽ sẵn bảng gộp khi nó chưa mở lần nào từ lúc thanh bar ẩn.
    pub(super) fn prepare_hub(&mut self) {
        if !self.state.bar_hidden || self.hub.is_some() || self.panel.is_some() || self.launcher.is_some() || self.apps.is_empty() {
            return;
        }
        let layout = self.hub_layout();
        self.reset_hub(layout);
        self.draw_hub(ui_kit::scale::buffer_scale(self.scale, self.viewport.is_some()));
    }

    /// Vẽ bảng gộp theo state hiện tại (chưa gửi đi). Trả về phần đã đổi.
    fn draw_hub(&mut self, scale: f32) -> Damage {
        let Some(mut hub) = self.hub.take() else { return Damage::None };
        self.load_menu_icons(scale);
        let body = hub.layout.body();
        let (column, damage, _) = self.draw_column(hub.column.take(), Some(body), scale);
        // Sang trang khác thì về đầu trang; bàn phím vừa tới nút nào thì cuộn tới nút đó.
        let shown = (self.ui.page, self.ui.clip_view, self.ui.menu_path.len(), self.ui.focus);
        hub.column = Some(column);
        if self.hub_shown != Some(shown) {
            if self.hub_shown.is_none_or(|(page, view, depth, _)| (page, view, depth) != (shown.0, shown.1, shown.2)) {
                hub.scroll_home();
            }
            if let Some(at) = &self.focus_at {
                hub.reveal(at);
            }
            self.hub_shown = Some(shown);
        }
        let head = Pointer {
            hover: self.head_hover,
            focus: match self.zone {
                Zone::Head(hit) => Some(hit),
                _ => None,
            },
        };
        let view = View {
            desk: self.state.desk,
            clock: &self.clock,
            today: chrono::Local::now().date_naive(),
            battery: self.system.battery,
            calendar: self.ui.page == Page::Calendar,
            head,
            apps: &self.apps,
            menu: &self.menu,
            icons: &self.app_icons,
            apps_active: self.zone == Zone::Apps,
        };
        let damage = hub.render(&mut self.fonts, &view, damage, scale);
        self.hub = Some(hub);
        damage
    }

    /// Màn hình đổi tỉ lệ, độ phân giải lúc bảng đang mở: theo cỡ mới, giữ trang, chữ đang tìm, chỗ chọn.
    fn refit_hub(&mut self) {
        let layout = self.hub_layout();
        if self.hub.as_ref().is_none_or(|h| h.layout == layout) {
            return;
        }
        let Some(view) = self.panel.as_mut() else { return };
        self.hub = Some(Hub::new(layout));
        self.hub_shown = None;
        self.menu.set_rows(layout.rows);
        (view.width, view.height) = (layout.width as u32, layout.height as u32);
        view.layer.set_size(view.width, view.height);
        view.drawn = false;
    }

    /// Đưa bảng gộp đang mở về state hiện tại, gửi compositor phần đổi.
    pub(super) fn render_hub(&mut self, scale: f32) {
        self.refit_hub();
        let mut damage = self.draw_hub(scale);
        let (Some(hub), Some(view)) = (self.hub.as_ref(), self.panel.as_mut()) else { return };
        if let Some(column) = &hub.column
            && (damage != Damage::None || view.regions.is_empty())
        {
            view.regions = column.regions();
        }
        // Bề mặt vừa mở chưa có ảnh nào, dù ảnh đã vẽ sẵn từ trước.
        if !view.drawn {
            damage = Damage::Full;
        }
        if damage == Damage::None {
            return;
        }
        let (w, h) = (hub.size().0 as i32, hub.size().1 as i32);
        let Some(buffer) = wl::argb_buffer(&mut self.pool, &hub.argb, w, h) else {
            view.drawn = false;
            return;
        };
        let surface = view.layer.wl_surface();
        if damage == Damage::Full {
            wl::set_scale(surface, view.viewport.as_ref(), (view.width as i32, view.height as i32), scale);
        }
        damage_rects(surface, &damage, w, h);
        if buffer.attach_to(surface).is_ok() {
            view.layer.commit();
            view.drawn = true;
        }
    }

    /// Mở / đóng lịch ở cột bên phải.
    fn toggle_calendar(&mut self) {
        let open = self.ui.page == Page::Calendar;
        self.leave_page();
        self.ui.month = 0;
        self.ui.page = if open { Page::Main } else { Page::Calendar };
    }

    /// Bấm một chỗ ở đầu bảng (chuột hay Enter).
    fn head_click(&mut self, hit: HeadHit) {
        match hit {
            HeadHit::Desk(desk) => {
                self.link.send(ipc::Command::Desk { desk });
                self.close_panel();
            }
            HeadHit::Date => self.toggle_calendar(),
        }
    }

    /// Chuột trên bảng gộp.
    pub(super) fn hub_pointer(&mut self, kind: &PointerEventKind, x: f32, y: f32) {
        let (Some(hub), Some(view)) = (self.hub.as_mut(), self.panel.as_mut()) else { return };
        match *kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                if let Some(region) = view.slider {
                    let x = x - hub.column_x();
                    self.slide(region, x);
                    return;
                }
                self.hub_hover(x, y);
            }
            PointerEventKind::Leave { .. } => {
                view.slider = None;
                (self.head_hover, self.menu.hover, self.ui.hover) = (None, None, None);
            }
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                let spot = hub.spot(x, y);
                self.keyboard_nav = false;
                (self.ui.focus, self.goal) = (None, None);
                match spot {
                    Spot::Head(hit) => {
                        if let Some(hit) = hit {
                            self.head_click(hit);
                        }
                    }
                    Spot::Apps(y) => {
                        self.zone = Zone::Apps;
                        if let Some(pos) = self.menu.row_at(y) {
                            self.launch(pos);
                        }
                        return;
                    }
                    Spot::Column(x, y) => {
                        if let Some(hit) = self.panel.as_ref().and_then(|v| panel::hit_test(&v.regions, x, y)) {
                            self.panel_click(hit, x);
                        }
                    }
                }
                // Trang con vừa mở có ô chữ, có thứ để đi bằng phím: bàn phím sang đó (Esc lùi). Trang
                // chính thì gõ vẫn là tìm app.
                self.zone = if self.ui.page == Page::Main { Zone::Apps } else { Zone::Column };
            }
            PointerEventKind::Release { button: BTN_LEFT, .. } => view.slider = None,
            PointerEventKind::Axis { vertical, .. } => match hub.spot(x, y) {
                Spot::Head(_) => {}
                Spot::Apps(_) => {
                    if self.menu_wheel(&vertical) {
                        self.hub_hover(x, y);
                    }
                }
                Spot::Column(..) if self.ui.page == Page::Clipboard && self.ui.clip_view == panel::ClipView::List => {
                    if self.clip_wheel(&vertical) {
                        // Vẽ ngay để biết dòng nào giờ nằm dưới con trỏ.
                        self.render_panel();
                        self.hub_hover(x, y);
                    }
                }
                Spot::Column(..) => {
                    hub.scroll_by(axis_amount(vertical.value120, vertical.discrete, vertical.absolute) as f32 / 120.0 * WHEEL);
                    self.hub_hover(x, y);
                }
            },
            _ => {}
        }
    }

    /// Tô chỗ dưới con trỏ, ở khung nào thì chỉ khung đó.
    fn hub_hover(&mut self, x: f32, y: f32) {
        let (Some(hub), Some(view)) = (self.hub.as_ref(), self.panel.as_ref()) else { return };
        let (head, menu, column) = match hub.spot(x, y) {
            Spot::Head(hit) => (hit, None, None),
            Spot::Apps(y) => (None, self.menu.row_at(y), None),
            Spot::Column(x, y) => (None, None, panel::hit_test(&view.regions, x, y)),
        };
        (self.head_hover, self.menu.hover, self.ui.hover) = (head, menu, column);
    }

    /// Phím trên bảng gộp. `repeat`: phím đang giữ.
    pub(super) fn hub_key(&mut self, event: &KeyEvent, repeat: bool) {
        let k = event.keysym;
        let used = match self.zone {
            Zone::Apps => self.apps_key(event, repeat),
            Zone::Head(at) => self.head_key(event, at, repeat),
            Zone::Column => match self.column_key(event, repeat) {
                Step::Used => true,
                Step::Ignored => false,
                Step::TabOut(true) | Step::Edge(Dir::Left) => {
                    self.go_to(Zone::Apps);
                    true
                }
                Step::TabOut(false) => {
                    self.go_to(Zone::Head(HeadHit::Desk(self.state.desk)));
                    true
                }
                Step::Edge(Dir::Up) if !repeat => {
                    self.go_to(Zone::Head(HeadHit::Date));
                    true
                }
                Step::Edge(_) => true,
            },
        };
        if used || self.panel.is_none() {
            return;
        }
        if k == Keysym::Escape {
            if self.ui.page == Page::Main || self.ui.direct {
                self.close_panel();
            } else {
                // Bàn phím đang ở danh sách app hay hàng đầu mà cột phải mở trang con: lùi trang đó đã.
                self.back();
            }
        } else if self.zone != Zone::Apps && (k == Keysym::BackSpace || typed(event).is_some()) {
            // Gõ chữ ở đâu cũng là tìm app.
            self.go_to(Zone::Apps);
            self.menu_key(event);
        }
    }

    fn go_to(&mut self, zone: Zone) {
        self.zone = zone;
        self.focus_on(None);
    }

    /// Bàn phím sang cột bên phải: ngang tầm `y` của danh sách app, hay nút đầu tiên của trang.
    fn go_to_column(&mut self, y: Option<f32>) {
        self.go_to(Zone::Column);
        self.focus_page();
        let (Some(y), Some(hub), Some(view)) = (y, self.hub.as_ref(), self.panel.as_ref()) else { return };
        if self.goal.is_some()
            && let Some(hit) = focus::enter(&view.regions, hub.column_y(y))
        {
            self.focus_on(Some(hit));
        }
    }

    fn apps_key(&mut self, event: &KeyEvent, repeat: bool) -> bool {
        let k = event.keysym;
        match tab_of(k) {
            Some(false) => self.go_to_column(None),
            Some(true) => self.go_to(Zone::Head(HeadHit::Date)),
            None => match arrow_of(k) {
                Some(Dir::Right) => self.go_to_column(self.menu.selected_y().or(Some(0.0))),
                Some(Dir::Left) => {}
                Some(Dir::Up) if self.menu.selected == 0 => {
                    if !repeat {
                        self.go_to(Zone::Head(HeadHit::Desk(self.state.desk)));
                    }
                }
                _ => return self.menu_key(event),
            },
        }
        true
    }

    fn head_key(&mut self, event: &KeyEvent, at: HeadHit, repeat: bool) -> bool {
        let k = event.keysym;
        let date = at == HeadHit::Date;
        if is_enter(k) || k == Keysym::space {
            if !repeat {
                self.head_click(at);
            }
            return true;
        }
        if matches!(k, Keysym::Page_Up | Keysym::Page_Down) && self.ui.page == Page::Calendar {
            self.ui.month += if k == Keysym::Page_Down { 1 } else { -1 };
            return true;
        }
        match (tab_of(k), arrow_of(k)) {
            (Some(false), _) if date => self.go_to(Zone::Apps),
            (Some(false), _) => self.go_to(Zone::Head(HeadHit::Date)),
            (Some(true), _) if date => self.go_to(Zone::Head(HeadHit::Desk(self.state.desk))),
            (Some(true), _) => {
                self.go_to(Zone::Column);
                let last = self.panel.as_ref().and_then(|v| focus::tab(&v.regions, None, true));
                if !self.page_has_own_keys() {
                    self.focus_on(last);
                }
            }
            (None, Some(Dir::Down)) if date => self.go_to_column(None),
            (None, Some(Dir::Down)) => self.go_to(Zone::Apps),
            (None, Some(dir @ (Dir::Left | Dir::Right))) => {
                if let Some(next) = at.next(dir == Dir::Left) {
                    self.zone = Zone::Head(next);
                }
            }
            (None, Some(Dir::Up)) => {}
            (None, None) => return false,
        }
        true
    }
}
