#![cfg(target_os = "linux")]
//! Ba desktop: Desktop 1 dùng `layout::Tabs` (mỗi cửa sổ toàn màn hình, chỉ hiện một),
//! Desktop 2 dùng `layout::TileTree` (tự chia ô), Desktop 3 dùng `layout::Floating` (cửa sổ tự
//! do, chồng lên nhau). Thêm một lớp nổi (`popups`, cũng là `layout::Floating`) cho hộp thoại và
//! cửa sổ cỡ cố định (như JetBrains Toolbox): hiện trên cả ba desktop, luôn ở trên cửa sổ của
//! desktop. File này chỉ giữ mô hình; việc đặt cửa sổ lên màn hình và báo kích thước cho app nằm ở
//! `Comp::arrange`.
//!
//! Mọi hàm nhận `usable`: vùng màn hình còn lại sau khi trừ chỗ thanh bar (và các bề mặt
//! layer-shell khác) giữ riêng.
//!
//! `Desks<W>` giữ cửa sổ kiểu `W` (cửa sổ thật của Smithay khi chạy); test dùng một kiểu đơn giản
//! nên chạy được mà không cần app Wayland nào.
//!
//! Nhiều màn hình: ba desktop nằm trên màn hình chính. Mỗi màn hình phụ là một vùng cửa sổ tự do
//! riêng (`sides`, luật Desktop 3), luôn hiện, không theo desktop đang xem của màn hình chính. Kéo
//! cửa sổ sang màn hình khác thì nó đổi chỗ ở lúc thả (`drop_to_side`, `drop_to_main`);
//! `Super+Shift+4` chuyển bằng phím (`move_to_side`, `move_to`). Màn hình phụ rút ra, tắt đi hay
//! thành màn hình chính thì cửa sổ của nó dồn về Desktop 3, màn hình đó lại là màn hình phụ thì về
//! chỗ cũ (`set_screens`).

use std::collections::{BTreeMap, HashMap, HashSet};

use layout::{Direction, DropTarget, Floating, Geo, Policy, Rect, Switcher, Tabs, TileTree, WinId};
use smithay::desktop::Window;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Rectangle};

pub type Rectangle32 = Rectangle<i32, Logical>;

/// Mỗi lần đổi cỡ ô bằng phím (`Super+Ctrl+mũi tên`) dời khe chừng này phần chiều rộng / cao của
/// vùng Desktop 2.
const RESIZE_STEP: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desk {
    One,
    Two,
    Three,
}

impl Desk {
    pub fn number(self) -> u8 {
        match self {
            Desk::One => 1,
            Desk::Two => 2,
            Desk::Three => 3,
        }
    }

    pub fn from_number(n: u8) -> Option<Self> {
        match n {
            1 => Some(Desk::One),
            2 => Some(Desk::Two),
            3 => Some(Desk::Three),
            _ => None,
        }
    }

    /// Desktop kế tiếp, xoay vòng 1 → 2 → 3 → 1.
    pub fn next(self) -> Self {
        match self {
            Desk::One => Desk::Two,
            Desk::Two => Desk::Three,
            Desk::Three => Desk::One,
        }
    }
}

pub struct Desks<W = Window> {
    pub desk: Desk,
    pub tabs: Tabs,
    pub tree: TileTree,
    pub floating: Floating,
    /// Lớp nổi: hộp thoại, cửa sổ cỡ cố định, tre-perf. Hiện trên mọi desktop, trên cùng.
    pub popups: Floating,
    /// Bàn phím đang ở lớp nổi (cửa sổ nổi trên cùng) chứ không ở cửa sổ của desktop.
    popup_focus: bool,
    /// Cửa sổ người dùng đã đưa từ lớp nổi vào hẳn một desktop: không tự cho nổi lại.
    pinned_down: HashSet<WinId>,
    /// Cửa sổ app xin toàn màn hình (xdg-shell fullscreen).
    fullscreen: HashSet<WinId>,
    /// Cửa sổ xin phóng to trước khi được xếp (app nhớ lần trước đang phóng to: Android Studio,
    /// Kate…). Xếp vào Desktop 3 thì mở phóng to sẵn; Desktop 1, 2 cửa sổ đã phủ chỗ của nó.
    maximize_on_place: HashSet<WinId>,
    /// Desktop 2 đang phóng to tạm (`Super+F`): chỉ hiện ô đang chọn, chiếm cả vùng; các ô khác ẩn
    /// mà không đổi cỡ. Chuyển sang cửa sổ khác (Alt+Tab, mũi tên, tab trên thanh bar) thì cửa sổ
    /// đó được phóng to.
    zoom: bool,
    pub policy: Policy,
    /// Thứ tự cửa sổ dùng gần nhất, cho Alt+Tab.
    switcher: Switcher,
    windows: HashMap<WinId, W>,
    /// Vị trí đã giao cho từng cửa sổ đang hiện, để đặt lại khi app đổi viền của nó.
    targets: HashMap<WinId, Rectangle32>,
    /// Cửa sổ bị ẩn vì cửa sổ toàn màn hình nào che, ở lần xếp gần nhất.
    covers: HashMap<WinId, WinId>,
    next: WinId,
    /// Cửa sổ trên từng màn hình phụ (theo tên cổng), luật Desktop 3.
    sides: BTreeMap<String, Floating>,
    /// Vùng cho cửa sổ tự do của màn hình chính và của các màn hình phụ đang bật
    /// ([`Desks::set_screens`]).
    main_area: Geo,
    side_areas: Vec<(String, Geo)>,
    /// Bàn phím đang ở cửa sổ của màn hình phụ này, không ở desktop của màn hình chính.
    side_focus: Option<String>,
    /// Cửa sổ đã dồn về Desktop 3 vì màn hình phụ của nó không còn: tên màn hình đó và góc trên trái
    /// lúc đó (tính từ góc màn hình đó), để đưa về đúng chỗ khi màn hình đó lại là màn hình phụ.
    exiled: HashMap<WinId, (String, Option<(i32, i32)>)>,
}

impl<W> Desks<W> {
    pub fn new() -> Self {
        Self {
            desk: Desk::Two,
            tabs: Tabs::new(),
            tree: TileTree::default(),
            floating: Floating::new(),
            popups: Floating::new(),
            popup_focus: false,
            pinned_down: HashSet::new(),
            fullscreen: HashSet::new(),
            maximize_on_place: HashSet::new(),
            zoom: false,
            policy: Policy::Smart,
            switcher: Switcher::new(),
            windows: HashMap::new(),
            targets: HashMap::new(),
            covers: HashMap::new(),
            next: 1,
            sides: BTreeMap::new(),
            main_area: Geo::new(0, 0, 1280, 800),
            side_areas: Vec::new(),
            side_focus: None,
            exiled: HashMap::new(),
        }
    }

    /// Vùng cho cửa sổ tự do của màn hình chính `main` và của từng màn hình phụ đang bật `sides`
    /// (tên cổng, theo thứ tự xếp). Gọi trước mỗi lần xếp cửa sổ. Màn hình phụ không còn (rút, tắt,
    /// soi gương, thành màn hình chính): cửa sổ của nó dồn về Desktop 3, giữ vị trí tương đối. Màn
    /// hình phụ có lại: cửa sổ đã dồn đi mà vẫn còn ở Desktop 3 về lại chỗ cũ.
    pub fn set_screens(&mut self, main: Geo, sides: Vec<(String, Geo)>) {
        let old: HashMap<String, Geo> = self.side_areas.drain(..).collect();
        self.main_area = main;
        self.side_areas = sides;
        let gone: Vec<String> = self.sides.keys().filter(|n| self.side_area(n).is_none()).cloned().collect();
        for name in gone {
            let Some(mut set) = self.sides.remove(&name) else { continue };
            let from = old.get(&name).copied().unwrap_or(main);
            for id in set.stacked() {
                let Some(mut t) = set.take(id) else { continue };
                let pos = t.geo().map(|g| (g.x - from.x, g.y - from.y));
                t.translate(main.x - from.x, main.y - from.y);
                self.floating.put(t);
                self.exiled.insert(id, (name.clone(), pos));
            }
            if self.side_focus.as_deref() == Some(name.as_str()) {
                self.side_focus = None;
            }
        }
        for (name, area) in self.side_areas.clone() {
            // Màn hình phụ đổi chỗ (đổi màn hình chính, đổi độ phân giải màn hình bên trái): cửa sổ
            // của nó dời theo.
            if let (Some(from), Some(set)) = (old.get(&name), self.sides.get_mut(&name)) {
                if (from.x, from.y) != (area.x, area.y) {
                    set.translate_all(area.x - from.x, area.y - from.y);
                }
            }
            let back: Vec<WinId> = self.exiled.iter().filter(|(_, (s, _))| *s == name).map(|(id, _)| *id).collect();
            for id in back {
                let Some((_, pos)) = self.exiled.remove(&id) else { continue };
                let Some(mut t) = self.floating.take(id) else { continue };
                if let (Some(g), Some((x, y))) = (t.geo(), pos) {
                    t.translate(area.x + x - g.x, area.y + y - g.y);
                }
                self.sides.entry(name.clone()).or_default().put(t);
            }
        }
    }

    fn side_area(&self, name: &str) -> Option<Geo> {
        self.side_areas.iter().find(|(n, _)| n == name).map(|(_, a)| *a)
    }

    /// Màn hình phụ đang chứa cửa sổ (`None`: cửa sổ của màn hình chính, hay lớp nổi).
    pub fn side_of(&self, id: WinId) -> Option<&str> {
        self.sides.iter().find(|(_, f)| f.contains(id)).map(|(n, _)| n.as_str())
    }

    /// Cửa sổ trên các màn hình phụ đang bật, theo thứ tự màn hình rồi thứ tự tab: (cửa sổ, màn hình).
    pub fn side_windows(&self) -> Vec<(WinId, String)> {
        self.side_areas
            .iter()
            .filter_map(|(n, _)| self.sides.get(n).map(|f| (n, f)))
            .flat_map(|(n, f)| f.list().into_iter().map(move |id| (id, n.clone())))
            .collect()
    }

    /// Xem desktop `d` của màn hình chính; bàn phím về cửa sổ đang chọn của desktop đó.
    pub fn set_desk(&mut self, d: Desk) {
        self.desk = d;
        self.side_focus = None;
    }

    /// Xếp cửa sổ mới lên màn hình phụ `name` (con trỏ đang ở đó) và chọn nó.
    pub fn place_side(&mut self, id: WinId, name: &str) {
        if self.is_placed(id) || !self.windows.contains_key(&id) {
            return;
        }
        let Some(area) = self.side_area(name) else { return };
        let maximized = self.maximize_on_place.remove(&id);
        let set = self.sides.entry(name.to_string()).or_default();
        if maximized {
            set.add_new_maximized(id, area);
        } else {
            set.add_new(id);
        }
        self.side_focus = Some(name.to_string());
        self.popup_focus = false;
    }

    /// `Super+Shift+4`: chuyển cửa sổ sang màn hình phụ `name`. Cửa sổ tự do giữ trạng thái (phóng
    /// to, xếp nửa) và vị trí tương đối; tab, ô thành cửa sổ tự do cỡ vừa phải ở chỗ trống (hay chỗ
    /// cũ nếu từng ở màn hình đó). Trả về `false` nếu không chuyển (đã ở đó, không có màn hình đó,
    /// hay là cửa sổ ở lớp nổi).
    pub fn move_to_side(&mut self, id: WinId, name: &str) -> bool {
        let Some(to) = self.side_area(name) else { return false };
        if self.side_of(id) == Some(name) || self.popups.contains(id) || !self.windows.contains_key(&id) {
            return false;
        }
        let taken = match self.side_of(id).map(str::to_string) {
            Some(from) => {
                let area = self.side_area(&from).unwrap_or(self.main_area);
                self.sides.get_mut(&from).and_then(|f| f.take(id)).map(|t| (t, area))
            }
            None => self.floating.take(id).map(|t| (t, self.main_area)),
        };
        match taken {
            Some((mut t, from)) => {
                t.translate(to.x - from.x, to.y - from.y);
                self.sides.entry(name.to_string()).or_default().put(t);
            }
            None => {
                if self.take(id).is_none() {
                    return false;
                }
                self.sides.entry(name.to_string()).or_default().add_moved(id, to);
            }
        }
        self.exiled.remove(&id);
        self.side_focus = Some(name.to_string());
        self.popup_focus = false;
        true
    }

    /// Thả cửa sổ đang kéo lên màn hình phụ `name`: cửa sổ tự do giữ nguyên chỗ đang hiện (đã nằm
    /// trên màn hình đó), ô của Desktop 2 thành cửa sổ tự do ở `geo`. Trả về `false` nếu không đổi.
    pub fn drop_to_side(&mut self, id: WinId, name: &str, geo: Geo) -> bool {
        let Some(area) = self.side_area(name) else { return false };
        if self.side_of(id) == Some(name) || self.popups.contains(id) || !self.windows.contains_key(&id) {
            return false;
        }
        let taken = match self.side_of(id).map(str::to_string) {
            Some(from) => self.sides.get_mut(&from).and_then(|f| f.take(id)),
            None => self.floating.take(id),
        };
        match taken {
            Some(t) => self.sides.entry(name.to_string()).or_default().put(t),
            None => {
                if self.take(id).is_none() {
                    return false;
                }
                self.sides.entry(name.to_string()).or_default().add_at(id, geo, area);
            }
        }
        self.exiled.remove(&id);
        self.side_focus = Some(name.to_string());
        self.popup_focus = false;
        true
    }

    /// Thả cửa sổ của màn hình phụ lên màn hình chính: vào desktop đang xem (Desktop 3: giữ nguyên
    /// chỗ đang hiện; Desktop 1, 2: thành tab, ô) và được chọn.
    pub fn drop_to_main(&mut self, id: WinId, usable: Rectangle32) -> bool {
        let Some(name) = self.side_of(id).map(str::to_string) else { return false };
        if self.desk == Desk::Three {
            let Some(t) = self.sides.get_mut(&name).and_then(|f| f.take(id)) else { return false };
            self.floating.put(t);
        } else {
            if let Some(f) = self.sides.get_mut(&name) {
                f.remove(id);
            }
            self.insert(id, self.desk, usable, false);
        }
        self.exiled.remove(&id);
        self.focus(id);
        true
    }

    pub fn window(&self, id: WinId) -> Option<&W> {
        self.windows.get(&id)
    }

    pub fn windows(&self) -> impl Iterator<Item = (&WinId, &W)> {
        self.windows.iter()
    }

    /// Ghi nhận cửa sổ app vừa tạo. Chưa xếp vào đâu (`place` / `make_popup`): lúc này chưa biết
    /// nó là hộp thoại, cửa sổ cỡ cố định hay xin toàn màn hình; xếp vội thì các ô khác ở Desktop 2
    /// co lại rồi giãn ra.
    pub fn add(&mut self, window: W) -> WinId {
        let id = self.next;
        self.next += 1;
        self.windows.insert(id, window);
        id
    }

    /// Xếp cửa sổ mới vào desktop đang xem và chọn nó (phóng to sẵn ở Desktop 3 nếu app đã xin,
    /// [`Desks::maximize_on_place`]).
    pub fn place(&mut self, id: WinId, usable: Rectangle32) {
        if self.is_placed(id) || !self.windows.contains_key(&id) {
            return;
        }
        if self.maximize_on_place.remove(&id) && self.desk == Desk::Three {
            self.floating.add_new_maximized(id, float_area(usable));
        } else {
            self.insert(id, self.desk, usable, true);
        }
        self.popup_focus = false;
        self.side_focus = None;
    }

    /// App xin (hay thôi xin) phóng to cửa sổ chưa được xếp: nhớ lại cho lần xếp đầu ([`Desks::place`]).
    pub fn maximize_on_place(&mut self, id: WinId, on: bool) {
        if on && self.windows.contains_key(&id) && !self.is_placed(id) {
            self.maximize_on_place.insert(id);
        } else {
            self.maximize_on_place.remove(&id);
        }
    }

    /// Như [`Desks::place`], ở Desktop 3 thì mở phóng to sẵn (Desktop 1, 2 cửa sổ đã phủ chỗ của nó).
    pub fn place_maximized(&mut self, id: WinId, usable: Rectangle32) {
        if self.desk != Desk::Three || self.is_placed(id) || !self.windows.contains_key(&id) {
            self.place(id, usable);
            return;
        }
        self.floating.add_new_maximized(id, float_area(usable));
        self.popup_focus = false;
        self.side_focus = None;
    }

    /// Cửa sổ đã được xếp (vào một desktop, một màn hình phụ hoặc lớp nổi).
    pub fn is_placed(&self, id: WinId) -> bool {
        self.desk_of(id).is_some() || self.popups.contains(id) || self.side_of(id).is_some()
    }

    /// App xin (`on`) hoặc thôi toàn màn hình. Trả về `true` nếu có đổi.
    pub fn set_fullscreen(&mut self, id: WinId, on: bool) -> bool {
        if on && self.windows.contains_key(&id) { self.fullscreen.insert(id) } else { self.fullscreen.remove(&id) }
    }

    pub fn is_fullscreen(&self, id: WinId) -> bool {
        self.fullscreen.contains(&id)
    }

    /// Cửa sổ toàn màn hình đang hiện (che cả thanh bar, các cửa sổ khác của desktop tạm ẩn): ở lớp
    /// nổi, hoặc của desktop đang xem (Desktop 1: tab đang mở; Desktop 2, 3: ưu tiên cửa sổ đang
    /// chọn).
    pub fn shown_fullscreen(&self) -> Option<WinId> {
        if self.fullscreen.is_empty() {
            return None;
        }
        let fs = |id: &WinId| self.fullscreen.contains(id);
        if let Some(id) = self.popups.focused().filter(fs) {
            return Some(id);
        }
        match self.desk {
            Desk::One => self.tabs.active().filter(fs),
            Desk::Two => self.tree.focused_window().filter(fs).or_else(|| self.tree.windows().into_iter().find(fs)),
            Desk::Three => self
                .floating
                .focused()
                .filter(fs)
                .or_else(|| self.floating.list().into_iter().find(|id| fs(id) && !self.floating.is_minimized(*id))),
        }
    }

    /// Đưa cửa sổ vào một desktop. `new`: cửa sổ vừa mở (ở Desktop 3 thì để app tự chọn cỡ).
    fn insert(&mut self, id: WinId, desk: Desk, usable: Rectangle32, new: bool) {
        match desk {
            Desk::One => self.tabs.add(id),
            Desk::Two => {
                self.tree.insert(id, self.policy, tile_area(usable, self.tree.params.gap as i32));
            }
            Desk::Three if new => self.floating.add_new(id),
            Desk::Three => self.floating.add_moved(id, float_area(usable)),
        }
    }

    /// Bỏ cửa sổ khỏi desktop (hay màn hình phụ) đang chứa nó; trả về desktop đó (`None` cả khi nó
    /// ở màn hình phụ: màn hình đó nhớ chỗ của nó).
    fn take(&mut self, id: WinId) -> Option<Desk> {
        if self.tabs.remove(id) {
            Some(Desk::One)
        } else if self.tree.remove(id) {
            // Hết cửa sổ thì thôi phóng to: cửa sổ mở sau được chia ô như thường.
            self.zoom &= !self.tree.is_empty();
            Some(Desk::Two)
        } else if self.floating.remove(id) {
            Some(Desk::Three)
        } else {
            for f in self.sides.values_mut() {
                f.remove(id);
            }
            None
        }
    }

    /// Bỏ cửa sổ `id` (app đóng nó). Đang chọn cửa sổ nổi này thì bàn phím về cửa sổ cha `parent`
    /// (đóng hộp thoại thì về app của nó), không có cửa sổ cha thì về cửa sổ của desktop.
    pub fn remove_with_parent(&mut self, id: WinId, parent: Option<WinId>) -> Option<W> {
        let was_focused = self.popup_focus && self.popups.focused() == Some(id);
        let parent = parent.filter(|&p| p != id);
        self.take(id);
        self.floating.forget(id);
        for f in self.sides.values_mut() {
            f.forget(id);
        }
        self.exiled.remove(&id);
        self.popups.remove(id);
        self.popups.forget(id);
        self.pinned_down.remove(&id);
        self.fullscreen.remove(&id);
        self.maximize_on_place.remove(&id);
        self.switcher.forget(id);
        self.targets.remove(&id);
        self.covers.remove(&id);
        let window = self.windows.remove(&id);
        if was_focused {
            match parent {
                Some(p) => self.focus(p),
                None => self.popup_focus = false,
            }
        }
        window
    }

    /// Đưa cửa sổ lên lớp nổi (hiện trên mọi desktop) và chọn nó. Trả về `false` nếu nó đã ở đó.
    pub fn make_popup(&mut self, id: WinId) -> bool {
        if self.popups.contains(id) || self.pinned_down.contains(&id) || !self.windows.contains_key(&id) {
            return false;
        }
        self.take(id);
        self.floating.forget(id);
        self.targets.remove(&id);
        self.maximize_on_place.remove(&id);
        self.popups.add_new(id);
        self.popup_focus = true;
        true
    }

    /// App xin thu nhỏ cửa sổ `id`. Cửa sổ tự do (Desktop 3, lớp nổi): ẩn đi, bấm tab trên thanh bar
    /// để hiện lại. Tab đang mở ở Desktop 1: chuyển sang tab dùng gần nhất trong các tab còn lại
    /// (tab vẫn ở trên thanh bar). Trả về `false` nếu không thu nhỏ được: một ô ở Desktop 2, hay tab
    /// duy nhất ở Desktop 1 (cửa sổ vẫn hiện).
    pub fn minimize(&mut self, id: WinId) -> bool {
        if let Some(f) = self.float_of_mut(id) {
            f.minimize(id);
            return true;
        }
        if self.tabs.active() != Some(id) {
            return false;
        }
        let others: Vec<WinId> = self.tabs.list().iter().copied().filter(|&w| w != id).collect();
        let Some(next) = self.switcher.most_recent(&others) else { return false };
        self.tabs.activate(next);
        true
    }

    /// Cửa sổ nằm ở lớp nổi.
    pub fn is_popup(&self, id: WinId) -> bool {
        self.popups.contains(id)
    }

    /// Bộ xếp cửa sổ tự do chứa cửa sổ: lớp nổi, Desktop 3 (kể cả khi đang xem desktop khác), hay
    /// một màn hình phụ.
    pub fn float_of(&self, id: WinId) -> Option<&Floating> {
        if self.popups.contains(id) {
            Some(&self.popups)
        } else if self.floating.contains(id) {
            Some(&self.floating)
        } else {
            self.sides.values().find(|f| f.contains(id))
        }
    }

    pub fn float_of_mut(&mut self, id: WinId) -> Option<&mut Floating> {
        if self.popups.contains(id) {
            Some(&mut self.popups)
        } else if self.floating.contains(id) {
            Some(&mut self.floating)
        } else {
            self.sides.values_mut().find(|f| f.contains(id))
        }
    }

    /// Desktop đang chứa cửa sổ (`None` với cửa sổ ở lớp nổi).
    pub fn desk_of(&self, id: WinId) -> Option<Desk> {
        if self.tabs.contains(id) {
            Some(Desk::One)
        } else if self.tree.contains(id) {
            Some(Desk::Two)
        } else if self.floating.contains(id) {
            Some(Desk::Three)
        } else {
            None
        }
    }

    /// Cửa sổ tự do đang hiện: ở lớp nổi, ở một màn hình phụ, hoặc ở Desktop 3 khi đang xem
    /// Desktop 3.
    pub fn is_floating(&self, id: WinId) -> bool {
        self.popups.contains(id) || (self.desk == Desk::Three && self.floating.contains(id)) || self.side_of(id).is_some()
    }

    /// Cửa sổ nằm trên các ô của Desktop 2: cửa sổ tự do (hộp thoại), hay cửa sổ toàn màn hình đang hiện. Khe ở
    /// dưới nó không nhận chuột, và vạch trên khe vẽ dưới nó.
    pub fn above_tiles(&self, id: WinId) -> bool {
        self.is_floating(id) || self.shown_fullscreen() == Some(id)
    }

    /// Cửa sổ toàn màn hình đang hiện trên màn hình phụ `name` (ưu tiên cửa sổ đang chọn).
    fn side_fullscreen(&self, name: &str) -> Option<WinId> {
        let f = self.sides.get(name)?;
        let fs = |id: &WinId| self.fullscreen.contains(id) && !f.is_minimized(*id);
        f.focused().filter(fs).or_else(|| f.list().into_iter().find(fs))
    }

    /// Cửa sổ đang chọn khi bàn phím đang ở màn hình phụ (lớp nổi vẫn ưu tiên nếu đang giữ bàn
    /// phím). `None`: bàn phím ở desktop của màn hình chính, hay màn hình phụ đó không còn cửa sổ
    /// nào đang hiện.
    fn side_focused(&self) -> Option<WinId> {
        let name = self.side_focus.as_deref()?;
        let f = self.sides.get(name)?;
        if self.popup_focus {
            if let Some(id) = self.popups.focused() {
                return Some(id);
            }
        }
        self.side_fullscreen(name).or_else(|| f.focused())
    }

    /// Cửa sổ đang chọn: ở màn hình phụ nếu bàn phím đang ở đó; không thì cửa sổ nổi trên cùng nếu
    /// bàn phím đang ở lớp nổi; không thì cửa sổ đang chọn của desktop đang xem.
    pub fn focused(&self) -> Option<WinId> {
        if let Some(id) = self.side_focused() {
            return Some(id);
        }
        // Cửa sổ toàn màn hình đang hiện giữ bàn phím (các cửa sổ khác đang bị che).
        if let Some(id) = self.shown_fullscreen() {
            return Some(id);
        }
        if self.popup_focus {
            if let Some(id) = self.popups.focused() {
                return Some(id);
            }
        }
        self.desk_focused()
    }

    fn desk_focused(&self) -> Option<WinId> {
        match self.desk {
            Desk::One => self.tabs.active(),
            Desk::Two => self.tree.focused_window(),
            Desk::Three => self.floating.focused(),
        }
    }

    /// Chọn cửa sổ. Ở Desktop 3, màn hình phụ và lớp nổi: đưa lên trên cùng, hiện lại nếu đang thu
    /// nhỏ.
    pub fn focus(&mut self, id: WinId) {
        if self.popups.contains(id) {
            self.popups.raise(id);
            self.popup_focus = true;
            return;
        }
        self.popup_focus = false;
        if let Some(name) = self.side_of(id).map(str::to_string) {
            if let Some(f) = self.sides.get_mut(&name) {
                f.raise(id);
            }
            self.side_focus = Some(name);
            return;
        }
        self.side_focus = None;
        match self.desk_of(id) {
            Some(Desk::One) => {
                self.tabs.activate(id);
            }
            Some(Desk::Two) => {
                self.tree.focus_window(id);
            }
            Some(Desk::Three) => {
                self.floating.raise(id);
            }
            None => {}
        }
    }

    /// Chuyển cửa sổ sang desktop `to` của màn hình chính (cửa sổ ở lớp nổi thì thôi nổi, vào hẳn
    /// desktop đó; cửa sổ của màn hình phụ sang Desktop 3 thì giữ trạng thái và vị trí tương đối).
    /// Trả về `false` nếu nó đã ở đó.
    pub fn move_to(&mut self, id: WinId, to: Desk, usable: Rectangle32) -> bool {
        if let Some(name) = self.side_of(id).map(str::to_string) {
            let from = self.side_area(&name).unwrap_or(self.main_area);
            if to == Desk::Three {
                let Some(mut t) = self.sides.get_mut(&name).and_then(|f| f.take(id)) else { return false };
                t.translate(self.main_area.x - from.x, self.main_area.y - from.y);
                self.floating.put(t);
            } else {
                if let Some(f) = self.sides.get_mut(&name) {
                    f.remove(id);
                }
                self.insert(id, to, usable, false);
            }
            self.exiled.remove(&id);
            if self.side_focus.as_deref() == Some(name.as_str()) {
                self.side_focus = None;
            }
            return true;
        }
        if self.popups.remove(id) {
            self.popups.forget(id);
            self.pinned_down.insert(id);
            self.insert(id, to, usable, false);
            self.popup_focus = false;
            return true;
        }
        match self.desk_of(id) {
            Some(from) if from != to => {
                self.take(id);
                self.insert(id, to, usable, false);
                true
            }
            _ => false,
        }
    }

    /// Phím mũi tên: Desktop 1 chuyển tab, Desktop 2 chuyển ô, Desktop 3 chọn cửa sổ trước/sau.
    pub fn arrow(&mut self, dir: Direction, usable: Rectangle32) {
        // Đi giữa các cửa sổ của desktop: bàn phím rời lớp nổi.
        self.popup_focus = false;
        // Bàn phím ở màn hình phụ: chọn cửa sổ trước/sau trên màn hình đó.
        if let Some(f) = self.side_focus.clone().and_then(|n| self.sides.get_mut(&n)).filter(|f| f.focused().is_some()) {
            f.cycle(if matches!(dir, Direction::Left | Direction::Up) { -1 } else { 1 });
            return;
        }
        match (self.desk, dir) {
            (Desk::One, Direction::Left) => self.tabs.cycle(-1),
            (Desk::One, Direction::Right) => self.tabs.cycle(1),
            (Desk::One, _) => {}
            (Desk::Two, _) => {
                self.tree.focus_dir(dir, tile_area(usable, self.tree.params.gap as i32));
            }
            (Desk::Three, Direction::Left | Direction::Up) => self.floating.cycle(-1),
            (Desk::Three, Direction::Right | Direction::Down) => self.floating.cycle(1),
        }
    }

    /// Cửa sổ đang phóng to tạm ở Desktop 2, khi đang xem Desktop 2.
    pub fn zoomed(&self) -> Option<WinId> {
        if self.zoom && self.desk == Desk::Two { self.tree.focused_window() } else { None }
    }

    /// Bật / tắt phóng to tạm ở Desktop 2 (không có ô nào thì không bật). Trả về `true` nếu có đổi.
    pub fn set_zoom(&mut self, on: bool) -> bool {
        let on = on && !self.tree.is_empty();
        std::mem::replace(&mut self.zoom, on) != on
    }

    /// Cửa sổ `id` là một ô kéo sang chỗ khác được: ở Desktop 2 đang xem, không phóng to tạm, không
    /// có cửa sổ toàn màn hình che.
    pub fn can_drag_tile(&self, id: WinId) -> bool {
        self.desk == Desk::Two && self.tree.contains(id) && !self.zoom && self.shown_fullscreen().is_none()
    }

    /// `Super+Shift+mũi tên` ở Desktop 2: đổi chỗ cửa sổ đang chọn với ô bên cạnh.
    pub fn swap_dir(&mut self, dir: Direction, usable: Rectangle32) -> bool {
        if self.desk != Desk::Two || self.side_focused().is_some() {
            return false;
        }
        self.popup_focus = false;
        self.tree.swap_dir(dir, tile_area(usable, self.tree.params.gap as i32))
    }

    /// `Super+Ctrl+mũi tên` ở Desktop 2: dời khe của ô đang chọn theo mũi tên, mỗi lần
    /// [`RESIZE_STEP`] vùng Desktop 2.
    pub fn resize_dir(&mut self, dir: Direction, usable: Rectangle32) -> bool {
        if self.desk != Desk::Two || self.zoom || self.side_focused().is_some() {
            return false;
        }
        let area = tile_area(usable, self.tree.params.gap as i32);
        let step = match dir {
            Direction::Left | Direction::Right => area.w,
            Direction::Up | Direction::Down => area.h,
        } * RESIZE_STEP;
        self.tree.resize_dir(dir, step, area)
    }

    /// Chỗ thả khi đang kéo cửa sổ `id` của Desktop 2 tới điểm `pos` (xem `TileTree::drop_target`).
    pub fn drop_target(&self, id: WinId, pos: (f64, f64), usable: Rectangle32) -> Option<DropTarget> {
        if !self.can_drag_tile(id) {
            return None;
        }
        self.tree.drop_target(id, pos.0 as f32, pos.1 as f32, tile_area(usable, self.tree.params.gap as i32))
    }

    /// Thả cửa sổ `id` đang kéo vào chỗ `drop`; cửa sổ được chọn.
    pub fn apply_drop(&mut self, id: WinId, drop: DropTarget) -> bool {
        if !self.can_drag_tile(id) {
            return false;
        }
        self.popup_focus = false;
        self.tree.apply_drop(id, drop)
    }

    /// Alt+Tab (`step = 1`) / Alt+Shift+Tab (`-1`): chọn cửa sổ dùng gần nhất trên desktop đang
    /// xem (kể cả cửa sổ ở lớp nổi). Giữ Alt bấm tiếp thì lùi về cửa sổ dùng lâu hơn (xem
    /// `layout::Switcher`).
    pub fn switch(&mut self, step: isize) {
        let mut wins = match self.desk {
            Desk::One => self.tabs.list().to_vec(),
            Desk::Two => self.tree.windows(),
            Desk::Three => self.floating.list(),
        };
        // Cửa sổ trên các màn hình phụ cũng luôn đang hiện.
        wins.extend(self.side_windows().into_iter().map(|(id, _)| id));
        wins.extend(self.popups.list());
        if let Some(id) = self.switcher.step(&wins, self.focused(), step) {
            self.focus(id);
        }
    }

    /// Đang giữ Alt sau khi bấm Alt+Tab.
    pub fn switching(&self) -> bool {
        self.switcher.is_running()
    }

    /// Thả Alt sau Alt+Tab: cửa sổ đang chọn thành cửa sổ dùng gần nhất.
    pub fn finish_switch(&mut self) {
        let focused = self.focused();
        self.switcher.finish(focused);
    }

    /// Ghi lại cửa sổ đang chọn là cửa sổ dùng gần nhất (gọi mỗi lần xếp lại cửa sổ).
    pub fn note_focus(&mut self) {
        if let Some(id) = self.focused() {
            self.switcher.focused(id);
        }
    }

    /// Các cửa sổ đang hiện và vị trí của chúng trên màn hình, dưới cùng trước: cửa sổ của desktop
    /// đang xem, rồi tới lớp nổi.
    ///
    /// Nhiều màn hình: `usable` là vùng của màn hình chính (Desktop 1, 2 xếp trên đó); `screens` là
    /// cả từng màn hình đang bật, màn hình chính trước; `floats` là vùng dùng được của từng màn hình
    /// cho cửa sổ tự do (Desktop 3, lớp nổi), mỗi cửa sổ ở trên màn hình chứa tâm của nó. `screens`,
    /// `floats` rỗng thì chỉ có `usable`.
    ///
    /// Có cửa sổ toàn màn hình thì nó phủ màn hình của nó ([`Desks::fullscreen_screen`]); các cửa sổ
    /// khác trên màn hình đó ẩn, màn hình khác vẫn hiện như thường.
    pub fn visible(&mut self, usable: Rectangle32, screens: &[Rectangle32], floats: &[Geo]) -> Vec<(WinId, Rectangle32)> {
        let floats: Vec<Geo> = if floats.is_empty() { vec![float_area(usable)] } else { floats.to_vec() };
        let mut list = match self.desk {
            Desk::One => self.tabs.active().map(|id| vec![(id, usable)]).unwrap_or_default(),
            // Phóng to tạm: như Desktop 1, cửa sổ đang chọn chiếm cả vùng, không chừa lề.
            Desk::Two if self.zoom => self.tree.focused_window().map(|id| vec![(id, usable)]).unwrap_or_default(),
            Desk::Two => {
                let lay = self.tree.layout(tile_area(usable, self.tree.params.gap as i32));
                let leaves = self.tree.leaves();
                lay.tiles
                    .iter()
                    .filter_map(|t| {
                        let leaf = leaves.iter().find(|l| l.id == t.leaf)?;
                        Some((leaf.active, to_rect(t.rect)))
                    })
                    .collect()
            }
            Desk::Three => {
                self.floating.visible_in(&floats).into_iter().map(|p| (p.id, from_geo(p.geo))).collect()
            }
        };
        // Màn hình phụ: luôn hiện, không theo desktop đang xem. Vẫn cho mọi vùng, để cửa sổ đang kéo
        // sang màn hình khác hiện đúng chỗ con trỏ (thả ra thì nó đổi chỗ, xem `drop_to_side`).
        let names: Vec<String> = self.side_areas.iter().map(|(n, _)| n.clone()).collect();
        for name in &names {
            if let Some(f) = self.sides.get_mut(name) {
                list.extend(f.visible_in(&floats).into_iter().map(|p| (p.id, from_geo(p.geo))));
            }
        }
        list.extend(self.popups.visible_in(&floats).into_iter().map(|p| (p.id, from_geo(p.geo))));
        // Cửa sổ toàn màn hình (của desktop đang xem hay lớp nổi, và của từng màn hình phụ) phủ màn
        // hình của nó; cửa sổ khác trên màn hình đó ẩn.
        let mut full: Vec<WinId> = self.shown_fullscreen().into_iter().collect();
        full.extend(names.iter().filter_map(|n| self.side_fullscreen(n)));
        self.covers.clear();
        for id in full {
            let screen = self.fullscreen_screen(id, usable, screens);
            let covered = |r: &Rectangle32| {
                let c = (r.loc.x + r.size.w / 2, r.loc.y + r.size.h / 2);
                screen.contains(c)
            };
            self.covers.extend(list.iter().filter(|(w, r)| *w != id && covered(r)).map(|(w, _)| (*w, id)));
            list.retain(|(w, r)| *w != id && !covered(r));
            list.push((id, screen));
        }
        self.targets = list.iter().copied().collect();
        list
    }

    /// Màn hình mà cửa sổ toàn màn hình `id` phủ: cửa sổ tự do (Desktop 3, lớp nổi) trên màn hình
    /// đang chứa nó, cửa sổ Desktop 1, 2 trên màn hình chính (`screens[0]`, không có thì `usable`).
    /// Cửa sổ của màn hình phụ chưa có chỗ (xin toàn màn hình ngay lúc mở, chưa qua lần commit đầu):
    /// màn hình phụ đó, không phải màn hình chính.
    pub fn fullscreen_screen(&self, id: WinId, usable: Rectangle32, screens: &[Rectangle32]) -> Rectangle32 {
        let main = screens.first().copied().unwrap_or(usable);
        let geo = self.float_of(id).and_then(|f| f.geo(id)).or_else(|| self.side_of(id).and_then(|n| self.side_area(n)));
        let Some(g) = geo else { return main };
        let geos: Vec<Geo> = screens.iter().map(|r| float_area(*r)).collect();
        layout::area_for(g, &geos).map_or(main, from_geo)
    }

    /// Cửa sổ toàn màn hình đang hiện phủ màn hình `screen` (để ẩn thanh bar trên màn hình đó).
    pub fn fullscreen_covers(&self, screen: Rectangle32) -> bool {
        self.shown_fullscreen().and_then(|id| self.targets.get(&id)).is_some_and(|r| *r == screen)
    }

    /// Cửa sổ toàn màn hình đang che `id`.
    pub fn covered_by(&self, id: WinId) -> Option<WinId> {
        self.covers.get(&id).copied()
    }

    pub fn target(&self, id: WinId) -> Option<Rectangle32> {
        self.targets.get(&id).copied()
    }
}

impl<W: PartialEq> Desks<W> {
    pub fn id_of_window(&self, window: &W) -> Option<WinId> {
        self.windows.iter().find(|(_, w)| *w == window).map(|(id, _)| *id)
    }
}

/// Phần cần cửa sổ thật của Smithay: tìm theo bề mặt Wayland, cửa sổ cha.
impl Desks<Window> {
    pub fn id_of(&self, surface: &WlSurface) -> Option<WinId> {
        self.windows
            .iter()
            .find(|(_, w)| w.toplevel().is_some_and(|t| t.wl_surface() == surface))
            .map(|(id, _)| *id)
    }

    /// Bỏ cửa sổ `id` (xem `remove_with_parent`; cửa sổ cha lấy theo xdg-shell).
    pub fn remove(&mut self, id: WinId) -> Option<Window> {
        let parent = self.windows.get(&id).and_then(|w| w.toplevel()?.parent()).and_then(|p| self.id_of(&p));
        self.remove_with_parent(id, parent)
    }
}

/// Vùng chia ô của Desktop 2: vùng còn trống trừ lề `out` mỗi bên.
pub fn tile_area(usable: Rectangle32, out: i32) -> Rect {
    Rect::new(
        (usable.loc.x + out) as f32,
        (usable.loc.y + out) as f32,
        (usable.size.w - 2 * out).max(1) as f32,
        (usable.size.h - 2 * out).max(1) as f32,
    )
}

/// Vùng cho cửa sổ tự do ở Desktop 3: cả vùng còn trống, không chừa lề.
pub fn float_area(usable: Rectangle32) -> Geo {
    Geo::new(usable.loc.x, usable.loc.y, usable.size.w.max(1), usable.size.h.max(1))
}

fn from_geo(g: Geo) -> Rectangle32 {
    Rectangle::new((g.x, g.y).into(), (g.w.max(1), g.h.max(1)).into())
}

/// Đổi vùng của `layout` (số thực) ra pixel nguyên, làm tròn từng mép.
pub fn to_rect(r: Rect) -> Rectangle32 {
    let (x, y) = (r.x.round() as i32, r.y.round() as i32);
    let (x2, y2) = ((r.x + r.w).round() as i32, (r.y + r.h).round() as i32);
    Rectangle::new((x, y).into(), ((x2 - x).max(1), (y2 - y).max(1)).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle32 {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    /// Màn hình 1000×700, thanh bar giữ 34 px trên cùng.
    const FULL: (i32, i32, i32, i32) = (0, 0, 1000, 700);
    const USABLE: (i32, i32, i32, i32) = (0, 34, 1000, 666);

    fn open(d: &mut Desks<&'static str>, name: &'static str) -> WinId {
        let id = d.add(name);
        let (x, y, w, h) = USABLE;
        d.place(id, rect(x, y, w, h));
        id
    }

    fn visible(d: &mut Desks<&'static str>) -> Vec<(WinId, Rectangle32)> {
        let ((x, y, w, h), (fx, fy, fw, fh)) = (USABLE, FULL);
        d.visible(rect(x, y, w, h), &[rect(fx, fy, fw, fh)], &[])
    }

    #[test]
    fn desk_numbers() {
        assert_eq!(Desk::from_number(3).map(Desk::number), Some(3));
        assert_eq!(Desk::from_number(4), None);
        assert_eq!(Desk::Three.next(), Desk::One);
    }

    #[test]
    fn desktop_two_splits_and_desktop_one_shows_one_window() {
        let mut d = Desks::new();
        assert_eq!(d.desk, Desk::Two, "mở máy ở Desktop 2");
        let a = open(&mut d, "a");
        let b = open(&mut d, "b");
        assert_eq!(d.focused(), Some(b), "cửa sổ mới được chọn");
        let shown = visible(&mut d);
        assert_eq!(shown.len(), 2, "Desktop 2 chia ô");
        assert!(shown.iter().all(|(_, r)| r.loc.y >= 34), "không đè lên thanh bar");
        assert_eq!(d.target(a), shown.iter().find(|(id, _)| *id == a).map(|(_, r)| *r));

        d.desk = Desk::One;
        let c = open(&mut d, "c");
        let e = open(&mut d, "e");
        let (x, y, w, h) = USABLE;
        assert_eq!(visible(&mut d), [(e, rect(x, y, w, h))], "Desktop 1: chỉ tab đang mở, phủ vùng trống");
        d.focus(c);
        assert_eq!(visible(&mut d), [(c, rect(x, y, w, h))]);
        assert_eq!(d.desk_of(c), Some(Desk::One));
        assert_eq!(d.desk_of(a), Some(Desk::Two));
    }

    #[test]
    fn windows_move_between_desktops() {
        let mut d = Desks::new();
        let a = open(&mut d, "a");
        let (x, y, w, h) = USABLE;
        assert!(d.move_to(a, Desk::Three, rect(x, y, w, h)));
        assert_eq!(d.desk_of(a), Some(Desk::Three));
        assert!(!d.move_to(a, Desk::Three, rect(x, y, w, h)), "đã ở đó");
        assert!(visible(&mut d).is_empty(), "Desktop 2 giờ trống");
        assert!(!d.is_floating(a), "chỉ tính là tự do khi đang xem Desktop 3");
        d.desk = Desk::Three;
        assert!(d.is_floating(a));
        let shown = visible(&mut d);
        assert_eq!(shown.len(), 1, "chuyển sang thì có sẵn một cỡ vừa phải");
        assert!(rect(x, y, w, h).contains_rect(shown[0].1));
    }

    #[test]
    fn maximize_asked_before_placing_opens_maximized_on_desktop_three_only() {
        let mut d = Desks::new();
        let (x, y, w, h) = USABLE;
        d.desk = Desk::Three;
        let studio = d.add("Android Studio");
        d.maximize_on_place(studio, true);
        d.place(studio, rect(x, y, w, h));
        assert!(d.floating.is_maximized(studio), "app nhớ lần trước đang phóng to");
        d.float_of_mut(studio).unwrap().set_maximized(studio, false, float_area(rect(x, y, w, h)));
        let shown = visible(&mut d);
        assert!(shown[0].1.size.w < w, "bỏ phóng to thì về một cỡ vừa phải");

        let kate = d.add("Kate");
        d.maximize_on_place(kate, true);
        d.maximize_on_place(kate, false);
        d.place(kate, rect(x, y, w, h));
        assert!(!d.floating.is_maximized(kate), "app thôi xin trước khi hiện");

        d.desk = Desk::Two;
        let tile = d.add("ô");
        d.maximize_on_place(tile, true);
        d.place(tile, rect(x, y, w, h));
        assert_eq!(d.desk_of(tile), Some(Desk::Two));
        d.maximize_on_place(tile, true);
        assert!(d.maximize_on_place.is_empty(), "chỉ nhớ cho cửa sổ chưa xếp");
    }

    /// Khe giữa hai ô chỉ nhận chuột khi không có hộp thoại hay cửa sổ toàn màn hình nằm trên nó.
    #[test]
    fn dialogs_and_fullscreen_windows_sit_above_the_tiles() {
        let mut d = Desks::new();
        let (a, b, dialog) = (open(&mut d, "a"), open(&mut d, "b"), open(&mut d, "dialog"));
        assert!(d.make_popup(dialog));
        assert!(!d.above_tiles(a) && !d.above_tiles(b));
        assert!(d.above_tiles(dialog));
        d.set_fullscreen(a, true);
        assert!(d.above_tiles(a) && !d.above_tiles(b));
        // Hộp thoại toàn màn hình ở màn hình khác được ưu tiên hiện: `a` còn cờ toàn màn hình mà vẫn nằm trong ô.
        d.set_fullscreen(dialog, true);
        assert!(d.above_tiles(dialog) && !d.above_tiles(a));
    }

    #[test]
    fn popups_float_over_every_desktop_and_return_focus_to_their_parent() {
        let mut d = Desks::new();
        let app = open(&mut d, "app");
        let dialog = d.add("hộp thoại");
        assert!(d.make_popup(dialog));
        assert!(!d.make_popup(dialog), "đã nổi");
        assert!(d.is_popup(dialog) && d.desk_of(dialog).is_none());
        assert_eq!(d.focused(), Some(dialog));
        assert!(visible(&mut d).iter().all(|(id, _)| *id != dialog), "chưa biết cỡ thì chưa hiện");
        // App vẽ khung đầu tiên: biết cỡ, hiện ra.
        let (x, y, w, h) = USABLE;
        d.float_of_mut(dialog).unwrap().committed(dialog, 400, 300, float_area(rect(x, y, w, h)));
        for desk in [Desk::One, Desk::Two, Desk::Three] {
            d.desk = desk;
            assert!(visible(&mut d).iter().any(|(id, _)| *id == dialog), "nổi trên {desk:?}");
        }
        d.desk = Desk::Two;
        assert_eq!(d.remove_with_parent(dialog, Some(app)), Some("hộp thoại"));
        assert_eq!(d.focused(), Some(app), "đóng hộp thoại thì về app của nó");
        assert!(d.window(dialog).is_none());
        // Kéo một cửa sổ nổi vào hẳn desktop thì nó không tự nổi lại.
        let tool = d.add("tool");
        d.make_popup(tool);
        assert!(d.move_to(tool, Desk::Two, rect(x, y, w, h)));
        assert!(!d.make_popup(tool));
    }

    #[test]
    fn minimize_hides_tabs_and_free_windows_but_not_tiles() {
        let mut d = Desks::new();
        let tile = open(&mut d, "ô");
        assert!(!d.minimize(tile), "Desktop 2 không thu nhỏ: cửa sổ vẫn hiện");
        d.desk = Desk::One;
        let a = open(&mut d, "a");
        assert!(!d.minimize(a), "tab duy nhất: không có gì để hiện thay");
        let b = open(&mut d, "b");
        let c = open(&mut d, "c");
        d.focus(a);
        d.note_focus();
        d.focus(c);
        d.note_focus();
        assert!(d.minimize(c));
        assert_eq!(d.focused(), Some(a), "về tab dùng gần nhất, không phải tab kế bên");
        assert_eq!(d.desk_of(c), Some(Desk::One), "tab vẫn còn trên thanh bar");
        assert!(!d.minimize(b), "tab đang ẩn thì thôi");
        d.focus(c);
        assert_eq!(visible(&mut d)[0].0, c, "bấm tab thì hiện lại");
    }

    #[test]
    fn fullscreen_covers_the_bar_and_takes_the_keyboard() {
        let mut d = Desks::new();
        let a = open(&mut d, "a");
        let b = open(&mut d, "b");
        assert!(d.set_fullscreen(a, true));
        assert_eq!(d.shown_fullscreen(), Some(a));
        assert_eq!(d.focused(), Some(a));
        let (fx, fy, fw, fh) = FULL;
        assert_eq!(visible(&mut d), [(a, rect(fx, fy, fw, fh))], "chỉ nó, che cả thanh bar");
        d.desk = Desk::One;
        assert_eq!(d.shown_fullscreen(), None, "desktop khác không bị che");
        d.desk = Desk::Two;
        assert!(d.set_fullscreen(a, false));
        assert_eq!(d.shown_fullscreen(), None);
        assert_eq!(d.remove_with_parent(b, None), Some("b"));
        assert!(!d.set_fullscreen(b, true), "cửa sổ không còn thì thôi");
    }

    /// Màn hình chính 1000×700 (thanh bar 34 px) bên trái, màn hình ngoài 1920×1080 bên phải.
    fn two_screens(d: &mut Desks<&'static str>) -> Vec<(WinId, Rectangle32)> {
        let (x, y, w, h) = USABLE;
        let screens = [rect(0, 0, 1000, 700), rect(1000, 0, 1920, 1080)];
        let floats = [Geo::new(x, y, w, h), Geo::new(1000, 0, 1920, 1080)];
        d.visible(rect(x, y, w, h), &screens, &floats)
    }

    #[test]
    fn two_screens_keep_tiles_on_the_main_screen_and_fullscreen_on_its_own_screen() {
        let mut d = Desks::new();
        let a = open(&mut d, "a");
        let b = open(&mut d, "b");
        // Desktop 2 xếp ô trên màn hình chính, không vắt sang màn hình ngoài.
        let main = rect(0, 0, 1000, 700);
        for (_, r) in two_screens(&mut d) {
            assert!(main.contains_rect(r), "{r:?}");
        }
        // Cửa sổ nổi (lớp nổi) kéo sang màn hình ngoài rồi xin toàn màn hình: phủ màn hình ngoài,
        // các ô trên màn hình chính vẫn hiện, thanh bar trên màn hình chính không bị che.
        let p = d.add("player");
        assert!(d.make_popup(p));
        d.popups.committed(p, 640, 360, Geo::new(0, 34, 1000, 666));
        d.popups.move_to(p, 1500, 300, Geo::new(0, 0, 2920, 1080));
        assert!(d.set_fullscreen(p, true));
        let shown = two_screens(&mut d);
        let external = rect(1000, 0, 1920, 1080);
        assert_eq!(shown.last(), Some(&(p, external)));
        assert!(shown.iter().any(|(id, _)| *id == a) && shown.iter().any(|(id, _)| *id == b));
        assert!(d.fullscreen_covers(external) && !d.fullscreen_covers(main));
        // Cửa sổ Desktop 2 xin toàn màn hình: phủ màn hình chính, che các ô ở đó.
        assert!(d.set_fullscreen(p, false));
        assert!(d.set_fullscreen(a, true));
        d.focus(a);
        let shown = two_screens(&mut d);
        assert_eq!(shown.last(), Some(&(a, main)));
        assert!(!shown.iter().any(|(id, _)| *id == b), "ô khác trên màn hình chính bị che");
        assert!(shown.iter().any(|(id, _)| *id == p), "cửa sổ nổi ở màn hình ngoài vẫn hiện");
        assert!(d.fullscreen_covers(main));
    }
    #[test]
    fn zoom_shows_the_focused_tile_over_the_whole_area() {
        let mut d = Desks::new();
        let a = open(&mut d, "a");
        let b = open(&mut d, "b");
        let tiles = visible(&mut d);
        assert!(d.set_zoom(true));
        assert!(!d.set_zoom(true), "đã bật");
        let (x, y, w, h) = USABLE;
        assert_eq!(visible(&mut d), [(b, rect(x, y, w, h))], "chỉ ô đang chọn, phủ cả vùng trống");
        assert_eq!(d.zoomed(), Some(b));
        // Chọn cửa sổ khác (Alt+Tab, tab trên thanh bar): cửa sổ đó được phóng to.
        d.focus(a);
        assert_eq!(visible(&mut d), [(a, rect(x, y, w, h))]);
        // Sang desktop khác rồi về: vẫn phóng to.
        d.desk = Desk::One;
        assert_eq!(d.zoomed(), None);
        d.desk = Desk::Two;
        assert_eq!(d.zoomed(), Some(a));
        assert!(!d.can_drag_tile(a), "đang phóng to thì không kéo đổi ô");
        assert!(d.set_zoom(false));
        assert_eq!(visible(&mut d), tiles, "về đúng các ô cũ");
        // Đóng hết cửa sổ: thôi phóng to, cửa sổ mới chia ô như thường.
        d.set_zoom(true);
        d.remove_with_parent(a, None);
        d.remove_with_parent(b, None);
        assert!(!d.set_zoom(false), "đã tự tắt");
        let c = open(&mut d, "c");
        assert_eq!(d.zoomed(), None);
        assert!(!d.set_zoom(false));
        assert_eq!(d.focused(), Some(c));
    }

    #[test]
    fn tiles_swap_resize_and_drop_only_on_desktop_two() {
        let mut d = Desks::new();
        let a = open(&mut d, "a");
        let b = open(&mut d, "b");
        let (x, y, w, h) = USABLE;
        let usable = rect(x, y, w, h);
        let before = visible(&mut d);
        let at = |list: &[(WinId, Rectangle32)], id| list.iter().find(|(i, _)| *i == id).map(|(_, r)| *r).unwrap();
        // b (bên phải) đổi chỗ với a.
        assert!(d.swap_dir(Direction::Left, usable));
        let after = visible(&mut d);
        assert_eq!(at(&after, b), at(&before, a));
        assert_eq!(d.focused(), Some(b));
        // Đổi cỡ: khe sang phải, b (giờ bên trái) rộng ra.
        assert!(d.resize_dir(Direction::Right, usable));
        assert!(at(&visible(&mut d), b).size.w > at(&after, b).size.w);
        // Kéo a thả vào giữa ô của b: đổi chỗ lại.
        let rb = at(&visible(&mut d), b);
        let center = ((rb.loc.x + rb.size.w / 2) as f64, (rb.loc.y + rb.size.h / 2) as f64);
        let drop = d.drop_target(a, center, usable).expect("thả được");
        assert!(d.apply_drop(a, drop));
        assert_eq!(d.focused(), Some(a));
        assert_eq!(at(&visible(&mut d), a).loc, rb.loc);
        // Desktop khác: không làm gì.
        d.desk = Desk::One;
        assert!(!d.swap_dir(Direction::Left, usable));
        assert!(!d.resize_dir(Direction::Left, usable));
        assert_eq!(d.drop_target(a, center, usable), None);
    }

    /// Màn hình chính 1000×700 bên trái (bar 34 px), màn hình phụ 1920×1080 bên phải.
    const SIDE: (i32, i32, i32, i32) = (1000, 0, 1920, 1080);

    fn geo((x, y, w, h): (i32, i32, i32, i32)) -> Geo {
        Geo::new(x, y, w, h)
    }

    fn with_side(d: &mut Desks<&'static str>) {
        d.set_screens(float_area(rect(USABLE.0, USABLE.1, USABLE.2, USABLE.3)), vec![("HDMI-A-1".into(), geo(SIDE))]);
    }

    fn visible2(d: &mut Desks<&'static str>) -> Vec<(WinId, Rectangle32)> {
        let (x, y, w, h) = USABLE;
        let usable = rect(x, y, w, h);
        let screens = [rect(FULL.0, FULL.1, FULL.2, FULL.3), rect(SIDE.0, SIDE.1, SIDE.2, SIDE.3)];
        let floats = [float_area(usable), geo(SIDE)];
        d.visible(usable, &screens, &floats)
    }

    fn on_side(list: &[(WinId, Rectangle32)], id: WinId) -> bool {
        list.iter().any(|(w, r)| *w == id && r.loc.x >= SIDE.0)
    }

    fn usable() -> Rectangle32 {
        rect(USABLE.0, USABLE.1, USABLE.2, USABLE.3)
    }

    /// App vẽ lần đầu ở cỡ nó chọn (cửa sổ tự do nhận chỗ ở lần commit đầu).
    fn commit(d: &mut Desks<&'static str>, id: WinId, w: i32, h: i32, area: Geo) {
        d.float_of_mut(id).expect("cửa sổ tự do").committed(id, w, h, area);
    }

    #[test]
    fn side_screen_windows_follow_desktop_three_rules_on_every_desk() {
        let mut d = Desks::new();
        with_side(&mut d);
        let main = open(&mut d, "main");
        let side = d.add("side");
        d.place_side(side, "HDMI-A-1");
        commit(&mut d, side, 800, 600, geo(SIDE));
        assert_eq!(d.side_of(side), Some("HDMI-A-1"));
        assert_eq!(d.desk_of(side), None, "không thuộc desktop nào");
        assert!(d.is_floating(side) && d.is_placed(side));
        assert_eq!(d.focused(), Some(side), "mở ở màn hình có con trỏ thì được chọn");
        // Luôn hiện, xem desktop nào cũng vậy.
        for desk in [Desk::One, Desk::Two, Desk::Three] {
            d.set_desk(desk);
            assert!(on_side(&visible2(&mut d), side), "{desk:?}");
        }
        // Đổi desktop: bàn phím về desktop đó. Bấm lại cửa sổ màn hình phụ: bàn phím sang đó.
        d.set_desk(Desk::Two);
        assert_eq!(d.focused(), Some(main));
        d.focus(side);
        assert_eq!(d.focused(), Some(side));
        // Mũi tên trái phải đi giữa các cửa sổ của màn hình phụ, không đụng Desktop 2.
        let side2 = d.add("side2");
        d.place_side(side2, "HDMI-A-1");
        commit(&mut d, side2, 600, 400, geo(SIDE));
        d.arrow(Direction::Left, usable());
        assert_eq!(d.focused(), Some(side));
        assert!(!d.swap_dir(Direction::Left, usable()));
        // Thu nhỏ hết cửa sổ màn hình phụ: bàn phím về desktop đang xem.
        d.minimize(side);
        d.minimize(side2);
        assert_eq!(d.focused(), Some(main));
        assert!(!on_side(&visible2(&mut d), side));
        // Alt+Tab đi qua cả cửa sổ màn hình phụ.
        d.focus(side);
        assert_eq!(d.side_windows(), vec![(side, "HDMI-A-1".into()), (side2, "HDMI-A-1".into())]);
    }

    #[test]
    fn super_shift_4_moves_between_desks_and_the_side_screen() {
        let mut d = Desks::new();
        with_side(&mut d);
        let tile = open(&mut d, "tile");
        let other = open(&mut d, "other");
        // Ô của Desktop 2 sang màn hình phụ: thành cửa sổ tự do, Desktop 2 còn một ô.
        assert!(d.move_to_side(tile, "HDMI-A-1"));
        assert_eq!(d.side_of(tile), Some("HDMI-A-1"));
        assert_eq!(d.tree.windows(), vec![other]);
        assert_eq!(d.focused(), Some(tile));
        assert!(!d.move_to_side(tile, "HDMI-A-1"), "đã ở đó");
        assert!(!d.move_to_side(other, "DP-9"), "không có màn hình đó");
        // Về lại: vào desktop đang xem (Desktop 2), thành ô.
        assert!(d.move_to(tile, Desk::Two, usable()));
        assert_eq!(d.side_of(tile), None);
        assert_eq!(d.desk_of(tile), Some(Desk::Two));
        // Cửa sổ Desktop 3 đang phóng to sang màn hình phụ: vẫn phóng to, kín màn hình phụ.
        d.set_desk(Desk::Three);
        let free = open(&mut d, "free");
        commit(&mut d, free, 400, 300, float_area(usable()));
        d.floating.set_maximized(free, true, float_area(usable()));
        assert!(d.move_to_side(free, "HDMI-A-1"));
        let shown = visible2(&mut d);
        assert!(shown.contains(&(free, from_geo(layout::Snap::Maximized.rect(geo(SIDE))))), "{shown:?}");
        // Về Desktop 3: vẫn phóng to, kín màn hình chính.
        assert!(d.move_to(free, Desk::Three, usable()));
        assert!(d.floating.is_maximized(free));
        let shown = visible2(&mut d);
        assert!(shown.contains(&(free, from_geo(layout::Snap::Maximized.rect(float_area(usable()))))), "{shown:?}");
    }

    #[test]
    fn dragging_across_screens_changes_where_a_window_lives() {
        let mut d = Desks::new();
        with_side(&mut d);
        let a = open(&mut d, "a");
        let b = open(&mut d, "b");
        // Kéo ô của Desktop 2 sang màn hình phụ và thả: cửa sổ tự do ở chỗ thả, cỡ của ô.
        assert!(d.drop_to_side(a, "HDMI-A-1", Geo::new(1200, 100, 500, 400)));
        assert_eq!(d.float_of(a).and_then(|f| f.geo(a)), Some(Geo::new(1200, 100, 500, 400)));
        assert_eq!(d.tree.windows(), vec![b]);
        // Kéo về màn hình chính đang xem Desktop 1: thành tab, được chọn.
        d.set_desk(Desk::One);
        assert!(d.drop_to_main(a, usable()));
        assert_eq!(d.desk_of(a), Some(Desk::One));
        assert_eq!(d.focused(), Some(a));
        assert!(!d.drop_to_main(a, usable()), "đã ở màn hình chính");
        // Desktop 3 sang màn hình phụ và về: giữ chỗ đang hiện (cửa sổ đã nằm ở đó lúc thả).
        d.set_desk(Desk::Three);
        let f = open(&mut d, "f");
        commit(&mut d, f, 400, 300, float_area(usable()));
        d.floating.move_to(f, 1300, 200, geo(SIDE));
        let at = d.floating.geo(f);
        assert!(d.drop_to_side(f, "HDMI-A-1", Geo::new(0, 0, 1, 1)));
        assert_eq!(d.float_of(f).and_then(|x| x.geo(f)), at);
        d.float_of_mut(f).unwrap().move_to(f, 100, 100, float_area(usable()));
        assert!(d.drop_to_main(f, usable()));
        assert_eq!(d.desk_of(f), Some(Desk::Three));
        assert_eq!(d.floating.geo(f).map(|g| (g.x, g.y)), Some((100, 100)));
    }

    #[test]
    fn unplugged_side_windows_wait_on_desktop_three_and_go_back() {
        let mut d = Desks::new();
        with_side(&mut d);
        let side = d.add("side");
        d.place_side(side, "HDMI-A-1");
        commit(&mut d, side, 800, 600, geo(SIDE));
        let at = d.float_of(side).and_then(|f| f.geo(side)).unwrap();
        // Rút màn hình phụ: cửa sổ dồn về Desktop 3, nằm trong màn hình chính.
        let main = float_area(usable());
        d.set_screens(main, vec![]);
        assert_eq!(d.desk_of(side), Some(Desk::Three));
        assert!(d.side_windows().is_empty());
        d.set_desk(Desk::Three);
        let shown = visible2(&mut d);
        let r = shown.iter().find(|(w, _)| *w == side).map(|(_, r)| *r).expect("đang hiện");
        assert!(r.loc.x + r.size.w <= FULL.2, "trong màn hình chính: {r:?}");
        // Cắm lại trong phiên: về đúng chỗ cũ trên màn hình phụ.
        with_side(&mut d);
        assert_eq!(d.side_of(side), Some("HDMI-A-1"));
        assert_eq!(d.float_of(side).and_then(|f| f.geo(side)), Some(at));
        // Cắm lại ở chỗ khác (màn hình chính đổi cỡ, màn hình phụ dời sang phải): đúng chỗ trên màn
        // hình phụ, và cửa sổ đang ở đó dời theo.
        let moved = Geo::new(SIDE.0 + 366, SIDE.1, SIDE.2, SIDE.3);
        d.set_screens(main, vec![]);
        d.set_screens(main, vec![("HDMI-A-1".into(), moved)]);
        assert_eq!(d.float_of(side).and_then(|f| f.geo(side)), Some(Geo::new(at.x + 366, at.y, at.w, at.h)));
        d.set_screens(main, vec![("HDMI-A-1".into(), geo(SIDE))]);
        assert_eq!(d.float_of(side).and_then(|f| f.geo(side)), Some(at));
        // Đã tự kéo nó sang desktop khác trong lúc rút: cắm lại thì để yên.
        d.set_screens(main, vec![]);
        d.move_to(side, Desk::Two, usable());
        with_side(&mut d);
        assert_eq!(d.desk_of(side), Some(Desk::Two));
        // Đóng cửa sổ: không còn ở đâu.
        d.remove_with_parent(side, None);
        assert!(!d.is_placed(side));
    }

    #[test]
    fn a_chosen_window_knows_which_fullscreen_ones_cover_it() {
        let mut d = Desks::new();
        let (a, b, c) = (open(&mut d, "a"), open(&mut d, "b"), open(&mut d, "c"));
        d.set_fullscreen(a, true);
        d.set_fullscreen(b, true);
        d.focus(c);
        for _ in 0..2 {
            visible(&mut d);
            let cover = d.covered_by(c).expect("c còn bị che");
            assert!(cover == a || cover == b);
            assert_eq!(d.covered_by(cover), None, "cửa sổ đang che thì không bị che");
            d.set_fullscreen(cover, false);
        }
        assert!(visible(&mut d).iter().any(|(w, _)| *w == c));
        assert_eq!(d.covered_by(c), None);
        // Cửa sổ vừa đóng không kéo cửa sổ nào ra khỏi toàn màn hình.
        d.set_fullscreen(a, true);
        visible(&mut d);
        assert_eq!(d.covered_by(c), Some(a));
        d.remove_with_parent(c, None);
        assert_eq!(d.covered_by(c), None);
    }

    #[test]
    fn fullscreen_on_the_side_screen_covers_only_that_screen() {
        let mut d = Desks::new();
        with_side(&mut d);
        let main = open(&mut d, "main");
        let side = d.add("video");
        d.place_side(side, "HDMI-A-1");
        commit(&mut d, side, 800, 600, geo(SIDE));
        let other = d.add("other");
        d.place_side(other, "HDMI-A-1");
        commit(&mut d, other, 400, 300, geo(SIDE));
        d.set_fullscreen(side, true);
        let shown = visible2(&mut d);
        assert!(shown.contains(&(side, rect(SIDE.0, SIDE.1, SIDE.2, SIDE.3))), "{shown:?}");
        assert!(!shown.iter().any(|(w, _)| *w == other), "cửa sổ khác của màn hình phụ bị che");
        assert!(shown.iter().any(|(w, _)| *w == main), "màn hình chính vẫn hiện");
        d.focus(other);
        visible2(&mut d);
        assert_eq!((d.covered_by(other), d.covered_by(main)), (Some(side), None));
        // Cửa sổ lớp nổi nằm trên màn hình phụ: cái đang che nó là của màn hình phụ, không phải màn chính.
        let float = d.add("float");
        assert!(d.make_popup(float));
        let area = geo(SIDE);
        d.popups.committed(float, 200, 100, area);
        d.popups.move_to(float, SIDE.0 + 50, SIDE.1 + 50, area);
        d.set_fullscreen(main, true);
        d.focus(float);
        visible2(&mut d);
        assert_eq!(d.covered_by(float), Some(side));
        d.set_fullscreen(main, false);
        visible2(&mut d);
        assert!(!d.fullscreen_covers(rect(FULL.0, FULL.1, FULL.2, FULL.3)), "thanh bar không ẩn");
    }

    #[test]
    fn fullscreen_from_the_start_on_the_side_screen_stays_there() {
        // `mpv --fs` mở khi con trỏ ở màn hình phụ: toàn màn hình trước lần commit đầu (chưa có chỗ).
        let mut d = Desks::new();
        with_side(&mut d);
        let main = open(&mut d, "main");
        let video = d.add("video");
        d.place_side(video, "HDMI-A-1");
        d.set_fullscreen(video, true);
        let shown = visible2(&mut d);
        assert!(shown.contains(&(video, rect(SIDE.0, SIDE.1, SIDE.2, SIDE.3))), "{shown:?}");
        assert!(shown.iter().any(|(w, _)| *w == main), "màn hình chính vẫn hiện");
    }
}
