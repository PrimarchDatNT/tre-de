//! Bàn phím trong trung tâm điều khiển (bảng riêng ở góc phải, hay cột bên phải của bảng gộp): Tab đi từng
//! khối, mũi tên đi từng nút, Enter bấm, phím cách bật / tắt tại chỗ, ← → trên thanh trượt đổi mức, Esc
//! lùi. Đường đi do `ui::focus` tính từ các vùng bấm của lần vẽ gần nhất.
//!
//! Trang vừa mở bằng bàn phím chưa vẽ thì chưa biết có nút nào: handler chỉ ghi [`Goal`], lần vẽ kế tiếp
//! chọn chỗ dừng (`settle_focus`).

use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym};

use platform::secret::wipe_string;
use ui_kit::nav::Dir;

use crate::ui::focus;
use crate::ui::panel::{self, ClipView, PRegion, Page, PanelHit};

use super::*;

/// Chỗ bàn phím sẽ dừng ở lần vẽ kế tiếp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Goal {
    /// Nút đầu tiên của nội dung trang.
    First,
    /// Nút này; không còn trên trang thì như `First`.
    Hit(PanelHit),
}

/// Kết quả một phím trên trung tâm điều khiển.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Used,
    /// Phím không dùng ở đây (Esc: đang ở trang ngoài cùng, nơi gọi đóng bảng).
    Ignored,
    /// Mũi tên tới mép bảng.
    Edge(Dir),
    /// Tab (`true`: Shift+Tab) đi hết các khối.
    TabOut(bool),
}

pub(super) fn arrow_of(k: Keysym) -> Option<Dir> {
    Some(match k {
        Keysym::Left | Keysym::KP_Left => Dir::Left,
        Keysym::Right | Keysym::KP_Right => Dir::Right,
        Keysym::Up | Keysym::KP_Up => Dir::Up,
        Keysym::Down | Keysym::KP_Down => Dir::Down,
        _ => return None,
    })
}

/// Tab → `Some(false)`, Shift+Tab → `Some(true)`.
pub(super) fn tab_of(k: Keysym) -> Option<bool> {
    match k {
        Keysym::Tab | Keysym::KP_Tab => Some(false),
        Keysym::ISO_Left_Tab => Some(true),
        _ => None,
    }
}

pub(super) fn is_enter(k: Keysym) -> bool {
    matches!(k, Keysym::Return | Keysym::KP_Enter)
}

/// Phím ra chữ (kể cả dấu cách), không phải phím điều khiển.
pub(super) fn typed(event: &KeyEvent) -> Option<&str> {
    event.utf8.as_deref().filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
}

impl Bar {
    fn regions(&self) -> &[PRegion] {
        self.panel.as_ref().map_or(&[], |v| &v.regions)
    }

    /// Bàn phím dừng ở `hit` (`None`: ở chính trang, như danh sách clipboard, ô đang gõ).
    pub(super) fn focus_on(&mut self, hit: Option<PanelHit>) {
        self.ui.focus = hit;
        // Chuột đang đứng yên thôi tính là rê: tên nút nguồn phải là nút mà Enter sẽ bấm.
        self.ui.hover = None;
        (self.win_list.hover, self.hub_at) = (None, None);
        self.goal = None;
        self.keyboard_nav = true;
    }

    /// Bàn phím vào trang đang mở: nút đầu tiên, hay ngay danh sách / ô chữ của trang Clipboard.
    pub(super) fn focus_page(&mut self) {
        self.focus_on(None);
        if !self.page_has_own_keys() {
            self.goal = Some(Goal::First);
        }
    }

    /// Trang tự dùng phím mũi tên khi không nút nào được chọn: danh sách clipboard, ô sửa chữ.
    pub(super) fn page_has_own_keys(&self) -> bool {
        self.ui.page == Page::Clipboard && !matches!(self.ui.clip_view, ClipView::Qr(_))
    }

    fn clip_list(&self) -> bool {
        self.ui.page == Page::Clipboard && self.ui.clip_view == ClipView::List
    }

    /// Hàng của mạng đang hỏi mật khẩu.
    fn password_row(&self) -> Option<PanelHit> {
        let (ssid, _) = self.ui.password.as_ref()?;
        self.system.wifi.as_ref()?.networks.iter().position(|n| n.ssid == *ssid).map(PanelHit::Network)
    }

    /// Sau khi vẽ xong trang, `regions` là các nút vừa ghi: chọn chỗ dừng theo [`Goal`], hay chỗ thay cho
    /// nút vừa biến mất (cửa sổ vừa đóng, mục vừa xoá). `true`: chỗ dừng vừa đổi, phải vẽ thêm lần nữa.
    pub(super) fn settle_focus(&mut self, regions: &[PRegion]) -> bool {
        let before = self.ui.focus;
        let here = |hit: PanelHit| focus::region(regions, hit).is_some();
        self.ui.focus = match (self.goal.take(), before) {
            (Some(Goal::Hit(hit)), _) if here(hit) => Some(hit),
            (Some(_), _) => focus::first(regions),
            (None, Some(hit)) if !here(hit) => match self.focus_at {
                Some(at) if focus::is_row_button(hit) || !self.page_has_own_keys() => focus::replacement(regions, &at),
                _ => None,
            },
            (None, same) => same,
        };
        self.focus_at = self.ui.focus.and_then(|hit| focus::region(regions, hit));
        self.ui.focus != before
    }

    /// Phím trên trung tâm điều khiển. `repeat`: phím đang giữ.
    pub(super) fn column_key(&mut self, event: &KeyEvent, repeat: bool) -> Step {
        let k = event.keysym;
        if k == Keysym::Escape {
            return self.column_escape(event);
        }
        if let Some(back) = tab_of(k) {
            return self.column_tab(back);
        }
        if let Some(dir) = arrow_of(k) {
            return self.column_arrow(event, dir, repeat);
        }
        let typing_accent = self.ui.focus == Some(PanelHit::AccentField) && self.ui.accent_input.is_some();
        if let Some(hit) = self.ui.focus.filter(|_| !typing_accent) {
            let space = k == Keysym::space;
            if is_enter(k) || space {
                // Giữ phím không bấm tiếp: nút tắt máy bấm hai lần mới làm, giữ Enter thì không tính.
                if let Some(target) = focus::press(hit, space).filter(|_| !repeat) {
                    self.activate(target, event.raw_code);
                }
                return Step::Used;
            }
            if let Some(close) = focus::delete(hit).filter(|_| k == Keysym::Delete || k == Keysym::KP_Delete) {
                self.activate(close, event.raw_code);
                return Step::Used;
            }
        }
        // Trang có lịch: PageUp / PageDown đổi tháng.
        if matches!(k, Keysym::Page_Up | Keysym::Page_Down) && self.regions().iter().any(|r| r.hit == PanelHit::MonthNext) {
            self.ui.month += if k == Keysym::Page_Down { 1 } else { -1 };
            return Step::Used;
        }
        self.page_key(event)
    }

    /// Phím riêng của trang: gõ tìm clipboard, sửa chữ, mã màu, mật khẩu Wi-Fi.
    fn page_key(&mut self, event: &KeyEvent) -> Step {
        let k = event.keysym;
        if self.ui.page == Page::Clipboard {
            if !self.clip_key(event) {
                return Step::Ignored;
            }
            // Đang ở một nút mà gõ chữ, xoá, nhảy trang: về lại danh sách / ô chữ.
            if self.ui.focus.is_some() && self.page_has_own_keys() {
                self.focus_on(None);
            }
            return Step::Used;
        }
        if self.ui.page == Page::Accent {
            let typing = self.ui.accent_input.is_some();
            let used = self.accent_key(event) || (typing && typed(event).is_some());
            if used && self.ui.focus.is_some() && self.ui.accent_input.is_some() {
                self.focus_on(Some(PanelHit::AccentField));
            }
            return if used { Step::Used } else { Step::Ignored };
        }
        if self.ui.password.is_none() {
            return Step::Ignored;
        }
        if is_enter(k) {
            let row = self.password_row();
            self.submit_password();
            if self.keyboard_nav {
                self.goal = row.map(Goal::Hit);
            }
            return Step::Used;
        }
        if k == Keysym::BackSpace {
            self.password.pop();
        } else if let Some(text) = typed(event) {
            self.password.push_str(text);
        } else {
            return Step::Ignored;
        }
        if self.ui.focus.is_some() {
            self.focus_on(None);
        }
        let n = self.password.chars().count();
        if let Some((_, count)) = self.ui.password.as_mut() {
            *count = n;
        }
        Step::Used
    }

    fn column_tab(&mut self, back: bool) -> Step {
        let next = if self.ui.password.is_some() && self.ui.focus.is_none() && !back {
            Some(PanelHit::PasswordConnect)
        } else {
            focus::tab(self.regions(), self.ui.focus, back)
        };
        if next.is_some() {
            self.focus_on(next);
            return Step::Used;
        }
        Step::TabOut(back)
    }

    fn column_arrow(&mut self, event: &KeyEvent, dir: Dir, repeat: bool) -> Step {
        let fine = self.mods.shift;
        let from = match self.ui.focus {
            Some(hit) => hit,
            None if self.clip_list() => return self.clip_list_arrow(event, dir, repeat),
            None if self.page_has_own_keys() => {
                self.clip_key(event);
                return Step::Used;
            }
            None => match self.password_row() {
                Some(row) => row,
                None if self.ui.accent_input.is_some() => PanelHit::AccentField,
                None if dir == Dir::Left => return Step::Edge(dir),
                None => {
                    self.focus_page();
                    return Step::Used;
                }
            },
        };
        if focus::is_slider(from) && matches!(dir, Dir::Left | Dir::Right) {
            self.adjust(from, dir == Dir::Right, fine);
            return Step::Used;
        }
        if self.clip_list()
            && let Some(item) = self.clip_selected_item()
            && focus::is_row_button(from)
        {
            match dir {
                Dir::Left | Dir::Right => {
                    let next = focus::row_button(self.regions(), Some(from), item, dir);
                    self.focus_on(next);
                }
                Dir::Up | Dir::Down => {
                    self.focus_on(None);
                    self.clip_key(event);
                }
            }
            return Step::Used;
        }
        if let Some(next) = focus::arrow(self.regions(), from, dir) {
            self.focus_on(Some(next));
            return Step::Used;
        }
        // Từ nút lọc xuống danh sách, từ nút Save lên ô chữ.
        let own = if self.clip_list() { Dir::Down } else { Dir::Up };
        if self.page_has_own_keys() && dir == own {
            self.focus_on(None);
            return Step::Used;
        }
        Step::Edge(dir)
    }

    /// Mũi tên trên danh sách clipboard: ↑ ↓ đi dòng, → vào các nút của dòng, ↑ ở dòng đầu lên nút lọc.
    fn clip_list_arrow(&mut self, event: &KeyEvent, dir: Dir, repeat: bool) -> Step {
        self.keyboard_nav = true;
        match dir {
            Dir::Left => return Step::Edge(dir),
            Dir::Right => {
                if let Some(item) = self.clip_selected_item() {
                    let next = focus::row_button(self.regions(), None, item, dir);
                    self.focus_on(next);
                }
            }
            Dir::Up if self.ui.clip_selected == 0 => {
                if !repeat {
                    let filter = if self.ui.clip_starred { PanelHit::ClipShowStarred } else { PanelHit::ClipShowAll };
                    match focus::region(self.regions(), filter) {
                        Some(_) => self.focus_on(Some(filter)),
                        None => return Step::Edge(dir),
                    }
                }
            }
            Dir::Up | Dir::Down => {
                self.clip_key(event);
            }
        }
        Step::Used
    }

    /// Mục của dòng đang chọn trên trang Clipboard (vị trí trong lịch sử).
    fn clip_selected_item(&self) -> Option<usize> {
        self.clip_results().get(self.ui.clip_selected).copied()
    }

    /// Bấm `hit` bằng phím `key` (mã phím). Trang vừa đổi thì bàn phím vào trang mới.
    fn activate(&mut self, hit: PanelHit, key: u32) {
        self.keyboard_nav = true;
        self.key_spent = Some(key);
        if hit == PanelHit::Back {
            self.back_by_key();
            return;
        }
        let place = |ui: &panel::Ui| (ui.page, ui.clip_view, ui.menu_path.len());
        let before = (place(&self.ui), self.ui.password.is_some());
        self.panel_click(hit, 0.0);
        if self.panel.is_none() {
            return;
        }
        if place(&self.ui) != before.0 {
            self.focus_page();
        } else if self.ui.password.is_some() && !before.1 {
            // Vừa mở ô mật khẩu: gõ là vào đó.
            self.focus_on(None);
        }
    }

    /// Esc: thoát ô đang gõ, lùi một trang; ở trang ngoài cùng thì `Ignored`.
    fn column_escape(&mut self, event: &KeyEvent) -> Step {
        if self.ui.page == Page::Clipboard && self.clip_key(event) {
            self.ui.focus = None;
            return Step::Used;
        }
        // Bảng mở thẳng vào trang con (Super+V): Esc đóng luôn.
        if (self.ui.page == Page::Main || self.ui.direct) && self.ui.password.is_none() {
            return Step::Ignored;
        }
        self.back_by_key();
        Step::Used
    }

    /// Lùi một bước, bàn phím về đúng ô đã mở trang đó.
    fn back_by_key(&mut self) {
        let page = self.ui.page;
        let origin = focus::origin(&self.ui, &self.tray_items);
        let (row, menu) = (self.password_row(), self.ui.menu_path.last().copied());
        let typing_accent = self.ui.accent_input.is_some();
        self.back();
        self.ui.focus = None;
        if !self.keyboard_nav {
            // Đang dùng chuột: không hiện khung chọn. Trong bảng gộp, về trang chính thì gõ lại là tìm app.
            if self.ui.page == Page::Main {
                self.zone = Zone::Apps;
            }
            return;
        }
        self.goal = if self.ui.page != page {
            if page == Page::Calendar && self.hub_open() {
                self.zone = Zone::Head(crate::ui::hub::HeadHit::Date);
                return;
            }
            Some(origin.map_or(Goal::First, Goal::Hit))
        } else if typing_accent {
            Some(Goal::Hit(PanelHit::AccentField))
        } else {
            row.or(menu.map(PanelHit::MenuItem)).map(Goal::Hit)
        };
    }

    /// ← → trên thanh trượt: như phím âm lượng / độ sáng (Shift: bước nhỏ), nhưng không hiện bảng mức.
    fn adjust(&mut self, hit: PanelHit, up: bool, fine: bool) {
        use ipc::MediaKey;
        let key = match (hit, up) {
            (PanelHit::Volume, true) => MediaKey::VolumeUp,
            (PanelHit::Volume, false) => MediaKey::VolumeDown,
            (PanelHit::Brightness, true) => MediaKey::BrightnessUp,
            (PanelHit::Brightness, false) => MediaKey::BrightnessDown,
            _ => {
                let step: i64 = if fine { 100 } else { 200 };
                let now = self.state.night_light.temperature as i64;
                let kelvin = (now + if up { step } else { -step }).clamp(panel::NIGHT_MIN as i64, panel::NIGHT_MAX as i64);
                self.set_night_temperature(kelvin as u32);
                return;
            }
        };
        self.level_key(ipc::KeyPress { key, fine });
    }

    /// Phím khi trung tâm điều khiển đứng riêng (không trong bảng gộp).
    pub(super) fn panel_key(&mut self, event: &KeyEvent, repeat: bool) {
        if self.panel.is_none() {
            return;
        }
        match self.column_key(event, repeat) {
            Step::Used | Step::Edge(_) => {}
            // Hết các khối: vòng lại đầu (cuối) bảng.
            Step::TabOut(back) => {
                if self.page_has_own_keys() && self.ui.focus.is_some() {
                    self.focus_on(None);
                } else {
                    let next = focus::tab(self.regions(), None, back);
                    self.focus_on(next);
                }
            }
            Step::Ignored if event.keysym == Keysym::Escape => self.close_panel(),
            Step::Ignored => {}
        }
    }

    /// Bỏ thứ đang gõ dở trên trang sắp rời (mật khẩu Wi-Fi, mã màu).
    pub(super) fn leave_page(&mut self) {
        self.ui.password = None;
        wipe_string(&mut self.password);
        self.ui.accent_input = None;
        self.ui.tray_key = None;
        self.ui.menu_path.clear();
        self.tray_menu = None;
        self.ui.focus = None;
        self.goal = None;
    }
}
