//! Menu ứng dụng: mở / đóng, gõ để tìm, mở app (nhờ compositor chạy).


use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym};
use smithay_client_toolkit::seat::pointer::{AxisScroll, PointerEventKind};

use platform::input::BTN_LEFT;


use crate::model::apps;
use crate::model::scroll::axis_amount;
use crate::services::disk;

use super::nav::{is_enter, tab_of, typed};
use super::*;

impl Bar {
    /// Phím Super, nút `+`: menu ứng dụng, hay bảng gộp khi thanh bar đang ẩn.
    /// Lệnh mở / đóng của compositor (Super, Super+V, Super+P, Super+1/2/3) chờ tới cuối loạt sự kiện.
    /// Cùng một lệnh nhận nhiều lần trong một loạt chỉ tính một: người bấm nhanh nhất cũng cách nhau cả
    /// trăm ms, nên nhiều lần trong một loạt nghĩa là luồng chính vừa bận và các lần bấm nằm chờ trong kênh.
    /// Người dùng bấm lại vì chưa thấy gì, không phải để mở rồi đóng; chạy từng lần thì bảng mở, đóng,
    /// mở… và có hiện hay không tuỳ số lần bấm chẵn hay lẻ.
    pub(super) fn queue_toggle(&mut self, surface: ipc::BarSurface) {
        if !self.pending_toggles.contains(&surface) {
            self.pending_toggles.push(surface);
        }
    }

    /// Chạy các lệnh `queue_toggle` đã gom, theo thứ tự nhận lần đầu (sau `dispatch`, trước khi dựng).
    pub(super) fn apply_toggles(&mut self) {
        for surface in std::mem::take(&mut self.pending_toggles) {
            match surface {
                ipc::BarSurface::Launcher => self.toggle_launcher(),
                ipc::BarSurface::Clipboard => self.toggle_clipboard(),
                // Super+P: mở (hoặc làm mới) cửa sổ chọn chế độ, không đóng như hai cái trên.
                ipc::BarSurface::DisplayPicker => self.show_picker(),
                ipc::BarSurface::Desktops => self.show_desk_pill(),
            }
        }
    }

    pub(super) fn toggle_launcher(&mut self) {
        if self.launcher.is_some() {
            self.close_launcher();
        } else if self.hub_open() {
            self.close_panel();
        } else if self.state.bar_hidden {
            self.open_hub();
        } else {
            self.open_launcher();
        }
    }

    /// Chạy một lệnh (qua `sh -c`): nhờ compositor chạy, không có compositor thì tự chạy.
    pub(super) fn run_command(&mut self, command: String, app_ids: Vec<String>) {
        self.link.launch(command, false, app_ids);
    }

    /// Mở app ở vị trí `pos` của danh sách đang hiện: compositor chạy nó, menu đóng lại.
    pub(super) fn launch(&mut self, pos: usize) {
        let Some(&i) = self.menu.results.get(pos) else { return };
        let app = &self.apps[i];
        *self.app_counts.entry(app.id.clone()).or_insert(0) += 1;
        // Ghi ở luồng đĩa: ngay lúc này app vừa mở đang đọc ổ, ghi ở đây thì luồng chính có thể chờ.
        self.disk.send(disk::Job::SaveCounts(self.app_counts.clone()));
        let (command, terminal) = (platform::desktop_entry::strip_field_codes(&app.exec), app.terminal);
        let app_ids = apps::app_ids(app);
        if self.hub_open() {
            self.close_panel();
        } else {
            self.close_launcher();
        }
        self.link.launch(command, terminal, app_ids);
    }

    /// Chuột trên menu ứng dụng: rê (tô dòng dưới con trỏ), bấm một dòng (mở app), lăn. Trả về `true`
    /// khi đã bấm một dòng: menu đóng, các sự kiện chuột còn lại của khung bỏ qua.
    pub(super) fn launcher_pointer(&mut self, kind: &PointerEventKind, y: f32) -> bool {
        match *kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => self.menu.hover = self.menu.row_at(y),
            PointerEventKind::Leave { .. } => self.menu.hover = None,
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                if let Some(pos) = self.menu.row_at(y) {
                    self.launch(pos);
                    return true;
                }
            }
            PointerEventKind::Axis { vertical, .. } => {
                let scrolled = self.menu_wheel(&vertical);
                if scrolled {
                    self.menu.hover = self.menu.row_at(y);
                }
            }
            _ => {}
        }
        false
    }

    /// Lăn chuột trên danh sách app: một nấc bánh xe (hoặc khoảng 15 đơn vị bàn di chuột) là một dòng.
    /// `true`: danh sách vừa cuộn.
    pub(super) fn menu_wheel(&mut self, vertical: &AxisScroll) -> bool {
        self.menu_scroll += axis_amount(vertical.value120, vertical.discrete, vertical.absolute) / 120.0;
        let rows = self.menu_scroll.trunc();
        if rows == 0.0 {
            return false;
        }
        self.menu_scroll -= rows;
        self.menu.scroll_by(rows as i32);
        true
    }

    /// Phím khi menu ứng dụng đang mở: Esc đóng, Tab / Shift+Tab như ↓ ↑, còn lại như `menu_key`.
    pub(super) fn launcher_key(&mut self, event: &KeyEvent) {
        match tab_of(event.keysym) {
            Some(back) => self.menu.move_by(if back { -1 } else { 1 }),
            None if event.keysym == Keysym::Escape => self.close_launcher(),
            None => {
                self.menu_key(event);
            }
        }
    }

    /// Phím trên danh sách app (menu ứng dụng, bảng gộp): gõ để tìm, mũi tên chọn, Enter mở. `false`: phím
    /// không dùng ở đây.
    pub(super) fn menu_key(&mut self, event: &KeyEvent) -> bool {
        let page = self.menu.rows as i32;
        match event.keysym {
            k if is_enter(k) => self.launch(self.menu.selected),
            Keysym::Up | Keysym::KP_Up => self.menu.move_by(-1),
            Keysym::Down | Keysym::KP_Down => self.menu.move_by(1),
            Keysym::Page_Up => self.menu.move_by(-page),
            Keysym::Page_Down => self.menu.move_by(page),
            Keysym::Home => self.menu.move_by(i32::MIN),
            Keysym::End => self.menu.move_by(i32::MAX),
            Keysym::BackSpace => {
                if self.menu.query.pop().is_some() {
                    self.menu.refresh(&self.apps, &self.app_counts);
                }
            }
            _ => {
                let Some(text) = typed(event) else { return false };
                self.menu.query.push_str(text);
                self.menu.refresh(&self.apps, &self.app_counts);
            }
        }
        true
    }
}
