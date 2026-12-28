//! Bảng gộp ở giữa màn hình khi không có thanh bar (`ui::hub`): mở bằng Super, chuột và bàn phím trên ba
//! khung của nó. Bên trong là chính menu ứng dụng và trung tâm điều khiển: cùng state (`menu`, `ui`), cùng
//! việc khi bấm; ở đây chỉ lo sự kiện nào vào khung nào.
//!
//! Bàn phím ở một trong bốn khung ([`Zone`]). Gõ chữ ở đâu cũng là tìm app và cửa sổ, trừ khi trang bên
//! phải đang có ô chữ. Tab đi vòng: danh sách app → từng khối bên phải → hàng desktop → ngày giờ → khung cửa
//! sổ → danh sách app; mũi tên đi qua lại giữa các khung khi tới mép. Màn hình hẹp hay không có cửa sổ nào
//! thì vòng đó bỏ khung cửa sổ.

use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym};
use smithay_client_toolkit::seat::pointer::{AxisScroll, PointerEventKind};

use platform::input::BTN_LEFT;
use ui_kit::nav::Dir;
use ui_kit::retained::{Damage, Pointer};
use ui_kit::wl;

use crate::model::scroll::axis_amount;
use crate::ui::focus;
use crate::ui::hub::{HeadHit, Hub, Layout, Spot, View};
use crate::ui::hub_windows::{self, Item, List, WinHit};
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
        self.menu = Launcher { rows: layout.rows, windows: layout.wins > 0.0, ..Default::default() };
        (self.win_list, self.win_scroll) = (List::default(), 0.0);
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
        let windows = self.win_items_for(hub.layout);
        self.win_list.sync(&windows, hub.layout.wins_h(), self.zone == Zone::Windows);
        // Khung cửa sổ vừa trống (đóng cửa sổ cuối, màn hình hẹp lại): bàn phím về danh sách app.
        if self.zone == Zone::Windows && windows.is_empty() {
            self.zone = Zone::Apps;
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
            icons: &self.menu_icons.icons,
            apps_active: self.zone == Zone::Apps,
            windows: &windows,
            list: &self.win_list,
            tab_icons: &self.tab_icons,
            windows_active: self.zone == Zone::Windows,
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
        if self.panel.is_none() {
            return;
        }
        self.hub = Some(Hub::new(layout));
        self.hub_shown = None;
        self.menu.set_rows(layout.rows);
        self.menu.windows = layout.wins > 0.0;
        let windows = self.win_items_for(layout);
        self.win_list.sync(&windows, layout.wins_h(), false);
        self.win_list.reveal(&windows, layout.wins_h());
        let Some(view) = self.panel.as_mut() else { return };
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
                (self.head_hover, self.menu.hover, self.ui.hover, self.win_list.hover) = (None, None, None, None);
                self.hub_at = None;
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
                    Spot::Windows(hit) => match hit {
                        Some(WinHit::Row(id)) => {
                            self.activate_window(id);
                            return;
                        }
                        Some(WinHit::Close(id)) => {
                            self.link.send(ipc::Command::Close { id });
                            // Dòng này vừa chọn bằng phím thì con trỏ chưa tính là đang rê ở đây.
                            self.hub_hover(x, y);
                        }
                        // Bảng ở lại để dọn tiếp cửa sổ khác; danh sách mới tới thì `hub_windows_changed` tô lại.
                        Some(WinHit::Move(id, desk)) => {
                            self.link.send(ipc::Command::MoveWindow { id, desk });
                            self.hub_hover(x, y);
                        }
                        None => {}
                    },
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
                Spot::Windows(_) => {
                    if self.win_wheel(&vertical) {
                        // Vẽ ngay để biết dòng nào giờ nằm dưới con trỏ.
                        self.render_panel();
                        self.hub_hover(x, y);
                    }
                }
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
        let (head, windows, menu, column) = match hub.spot(x, y) {
            Spot::Head(hit) => (hit, None, None, None),
            Spot::Windows(hit) => (None, hit, None, None),
            Spot::Apps(y) => (None, None, self.menu.row_at(y), None),
            Spot::Column(x, y) => (None, None, None, panel::hit_test(&view.regions, x, y)),
        };
        (self.head_hover, self.win_list.hover, self.menu.hover, self.ui.hover) = (head, windows, menu, column);
        self.hub_at = Some((x, y));
    }

    /// Khung cửa sổ vừa đổi (mở, đóng, sang desktop khác, đổi tiêu đề lúc đang tìm): vẽ ngay rồi tô dòng giờ nằm dưới con trỏ. Không thì bấm × lần nữa ở nguyên
    /// chỗ đó là chuyển tới cửa sổ vừa dồn lên, chứ không đóng nó.
    pub(super) fn hub_windows_changed(&mut self) {
        let Some((x, y)) = self.hub_at else { return };
        self.render_panel();
        self.hub_hover(x, y);
    }

    /// Phím trên bảng gộp. `repeat`: phím đang giữ.
    pub(super) fn hub_key(&mut self, event: &KeyEvent, repeat: bool) {
        let before = self.menu.query.clone();
        self.zone_key(event, repeat);
        if self.menu.query != before {
            self.query_changed();
        }
    }

    fn zone_key(&mut self, event: &KeyEvent, repeat: bool) {
        let k = event.keysym;
        let used = match self.zone {
            Zone::Apps => self.apps_key(event, repeat),
            Zone::Windows => self.windows_key(event, repeat),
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

    /// Cửa sổ trong khung bên trái của bảng bố cục `layout`, theo chữ đang tìm; không có khung thì rỗng.
    fn win_items_for(&self, layout: Layout) -> Vec<Item> {
        if layout.wins == 0.0 {
            return Vec::new();
        }
        hub_windows::items(&self.state, &self.app_names, &self.menu.query)
    }

    /// Cửa sổ trong khung của bảng đang mở và chiều cao khung.
    pub(super) fn win_items(&self) -> (Vec<Item>, f32) {
        self.hub.as_ref().map_or((Vec::new(), 0.0), |h| (self.win_items_for(h.layout), h.layout.wins_h()))
    }

    /// Danh sách app vừa đọc xong lần đầu: chữ gõ trong lúc chờ chưa chọn được khung cho bàn phím.
    pub(super) fn hub_apps_ready(&mut self) {
        if self.panel.as_ref().is_some_and(|v| v.hub) && self.zone == Zone::Apps && !self.menu.query.is_empty() {
            self.query_changed();
        }
    }

    /// Chữ tìm vừa đổi: khung cửa sổ về đầu. Không app nào có tên khớp ([`Launcher::named`]) mà có cửa sổ khớp
    /// thì bàn phím sang cửa sổ đầu tiên, để Enter mở nó.
    fn query_changed(&mut self) {
        (self.win_list, self.win_scroll) = (List::default(), 0.0);
        self.zone = Zone::Apps;
        if !self.apps.is_empty() && !self.menu.named(&self.apps) {
            self.go_to_window(0);
        }
    }

    /// Bàn phím sang cửa sổ thứ `pos` của khung; khung trống thì đứng yên, trả về `false`.
    fn go_to_window(&mut self, pos: usize) -> bool {
        let (items, h) = self.win_items();
        if items.is_empty() {
            return false;
        }
        self.go_to(Zone::Windows);
        self.win_list.select(&items, pos, h);
        true
    }

    /// Chuyển tới cửa sổ `id`, đóng bảng.
    fn activate_window(&mut self, id: u64) {
        self.link.send(ipc::Command::Activate { id });
        self.close_panel();
    }

    /// Lăn chuột trên khung cửa sổ, một nấc một mục. `true`: khung vừa cuộn.
    fn win_wheel(&mut self, vertical: &AxisScroll) -> bool {
        self.win_scroll += axis_amount(vertical.value120, vertical.discrete, vertical.absolute) / 120.0;
        let rows = self.win_scroll.trunc();
        if rows == 0.0 {
            return false;
        }
        self.win_scroll -= rows;
        let (items, h) = self.win_items();
        self.win_list.scroll_by(&items, rows as i32, h);
        true
    }

    fn windows_key(&mut self, event: &KeyEvent, repeat: bool) -> bool {
        let k = event.keysym;
        let (items, h) = self.win_items();
        self.win_list.sync(&items, h, true);
        self.win_list.hover = None;
        let Some((id, pos)) = self.win_list.selected else { return false };
        let delete = matches!(k, Keysym::Delete | Keysym::KP_Delete);
        if is_enter(k) || delete {
            // Giữ phím không bấm tiếp: giữ Delete không đóng hết cửa sổ này tới cửa sổ khác.
            if !repeat {
                self.key_spent = Some(event.raw_code);
                if delete {
                    self.link.send(ipc::Command::Close { id });
                } else {
                    self.activate_window(id);
                }
            }
            return true;
        }
        // Ctrl+1 / 2 / 3: dòng đang chọn sang desktop đó, chỗ chọn đi theo nó. Không dùng Shift: gõ tìm "user@…" mà
        // không app nào khớp thì bàn phím đã tự sang đây, `@` phải là chữ.
        if let Some(desk) = desk_key(event.raw_code).filter(|_| self.mods.ctrl && !self.mods.alt) {
            // Nhả Ctrl trước phím số thì lặp của nó không thành chữ ở ô tìm.
            if !repeat {
                self.key_spent = Some(event.raw_code);
                self.link.send(ipc::Command::MoveWindow { id, desk });
            }
            return true;
        }
        match (tab_of(k), arrow_of(k)) {
            (Some(false), _) | (None, Some(Dir::Right)) => self.go_to(Zone::Apps),
            (Some(true), _) => self.go_to(Zone::Head(HeadHit::Date)),
            (None, Some(Dir::Up)) if pos == 0 => {
                if !repeat {
                    self.go_to(Zone::Head(HeadHit::Desk(self.state.desk)));
                }
            }
            (None, Some(Dir::Up)) => self.win_list.select(&items, pos - 1, h),
            (None, Some(Dir::Down)) => self.win_list.select(&items, pos + 1, h),
            (None, Some(Dir::Left)) => {}
            (None, None) => return false,
        }
        true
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
            Some(true) => {
                if !self.go_to_window(0) {
                    self.go_to(Zone::Head(HeadHit::Date));
                }
            }
            None => match arrow_of(k) {
                Some(Dir::Right) => self.go_to_column(self.menu.selected_y().or(Some(0.0))),
                Some(Dir::Left) => {
                    let (items, h) = self.win_items();
                    // Danh sách app bắt đầu cao hơn khung cửa sổ 1 px.
                    let y = self.menu.selected_y().map_or(0.0, |y| y + 1.0);
                    if let Some(pos) = self.win_list.nearest(&items, y, h) {
                        self.go_to_window(pos);
                    }
                }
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
            (Some(false), _) if date => {
                if !self.go_to_window(0) {
                    self.go_to(Zone::Apps);
                }
            }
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
            (None, Some(Dir::Down)) => {
                if !self.go_to_window(0) {
                    self.go_to(Zone::Apps);
                }
            }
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

/// Phím số 1 / 2 / 3 ở hàng trên (mã phím evdev, không theo bố cục bàn phím): số desktop.
fn desk_key(raw_code: u32) -> Option<u8> {
    (2..=4).contains(&raw_code).then(|| raw_code as u8 - 1)
}
