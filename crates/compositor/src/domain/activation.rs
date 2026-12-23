//! xdg-activation: khi nào cho app đưa cửa sổ của nó ra trước (sang desktop chứa nó, chọn nó). Phần
//! đọc trạng thái (bàn phím, serial của cú bấm) ở `state::launch`.
//!
//! Chỉ cho khi người dùng muốn, để app không tự giành bàn phím lúc người dùng đang làm việc khác:
//! - mã do compositor cấp lúc mở app từ menu ứng dụng (còn mới);
//! - người dùng vừa bấm biểu tượng của app ở khay hay một mục trong menu của nó (bar báo bằng
//!   `TrayClicked`): app hiện cửa sổ khi được báo, thường không kèm cú bấm nào (Slack). Chỉ app đó: tới
//!   0.64.11 mọi app đều được trong 3 giây, bấm Slack đúng lúc Telegram có tin mới thì màn hình nhảy
//!   sang Telegram. Không biết được app nào (`is_tray_app`) thì vẫn cho;
//! - mã mang một cú bấm / phím không cũ hơn lần bàn phím chuyển sang cửa sổ đang giữ nó (app xin
//!   trong lúc nó đang được dùng, hay app đang được dùng mở link bằng app khác);
//! - mã mang đúng cú bấm gần nhất vào thanh bar hay thông báo: bấm thông báo thì mako xin mã bằng
//!   chính cú bấm đó rồi đưa cho app, kể cả lúc không cửa sổ nào giữ bàn phím. Phải là đúng cú bấm
//!   đó, không phải "từ cú bấm đó trở đi": tới 0.64.6 mọi thao tác sau lần bấm thanh bar gần nhất
//!   đều qua luật này, nên app đã rời (Alt+Tab, đổi desktop) vẫn kéo được màn hình về nó bằng lần
//!   bấm hay gõ cũ của nó.
//!
//! Bấm vào thanh bar (đổi tab, đổi desktop) không cho app nào quyền gì trong mấy giây sau đó: chỉ mã
//! mang chính cú bấm đó mới được dùng, mà cú bấm chỉ đến bar. Trước 0.64.5 mọi cú bấm vào thanh bar
//! cho mọi app 3 giây: bấm tab Brave để rời Telegram, tin mới tới trong 3 giây đó, Telegram
//! (vừa mất bàn phím) gọi `QWindow::alert` (Qt xin mã không kèm cú bấm nào rồi xin kích hoạt) và
//! màn hình nhảy về Telegram.

use std::time::Duration;

/// Mã kích hoạt dùng được trong chừng này kể từ lúc cấp.
pub const TOKEN_TTL: Duration = Duration::from_secs(10);
/// Bấm biểu tượng ở khay (hay mục trong menu của nó) rồi trong chừng này app được đưa cửa sổ ra trước.
pub const TRAY_CLICK_GRACE: Duration = Duration::from_secs(3);

/// Những gì compositor biết về một lần app xin đưa cửa sổ ra trước.
#[derive(Clone, Copy, Debug, Default)]
pub struct Request {
    /// Tuổi của mã.
    pub token_age: Duration,
    /// Mã do compositor cấp (mở app từ menu ứng dụng), không phải app nào xin.
    pub from_compositor: bool,
    /// Bao lâu từ lần người dùng bấm biểu tượng ở khay hay mục trong menu của nó.
    pub since_tray_click: Option<Duration>,
    /// Lần xin này là của app có biểu tượng đó (`is_tray_app`).
    pub tray_app: Option<bool>,
    /// Mã mang một cú bấm / phím không cũ hơn lần bàn phím chuyển sang cửa sổ đang giữ nó.
    pub newer_than_keyboard_enter: bool,
    /// Serial của cú bấm / phím mã mang theo (app tự chọn).
    pub serial: Option<u32>,
    /// Serial của cú bấm gần nhất vào thanh bar hay thông báo.
    pub layer_press: Option<u32>,
}

/// Vì sao được cho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Allow {
    Launch,
    Tray,
    Keyboard,
    LayerClick,
}

impl Allow {
    pub fn why(self) -> &'static str {
        match self {
            Allow::Launch => "mở từ menu ứng dụng",
            Allow::Tray => "vừa bấm khay",
            Allow::Keyboard => "cú bấm / phím sau lần bàn phím chuyển tới cửa sổ đang dùng",
            Allow::LayerClick => "vừa bấm thông báo / thanh bar",
        }
    }
}

/// Lần xin ra trước có phải của app có biểu tượng vừa bấm ở khay, tiến trình `tray`, không. `asking`: tiến
/// trình của cửa sổ sẽ ra trước và của bên xin mã (bấm mục "mở trang web" trong menu của Slack: Slack xin
/// mã rồi đưa cho trình duyệt). `clients`: tiến trình của mọi app đang nối Wayland. `None`: không biết, vì
/// `tray` không tự nối Wayland (app X11 qua xwayland-satellite, Flatpak qua proxy D-Bus, biểu tượng do một
/// tiến trình phụ giữ). Cùng app khi một bên xin là `tray`; `tray` không có cửa sổ nào (`tray_has_window`) thì
/// cả tổ tiên hay con cháu của nó (`parent`: tiến trình cha): tiến trình phụ giữ biểu tượng mở chương trình
/// chính, hay ngược lại. Có cửa sổ riêng thì nó chính là app, cha con của nó là app khác (terminal đã mở nó,
/// trình duyệt nó mở). Chung tổ tiên thì không tính, mọi app đều là con của compositor.
pub fn is_tray_app(
    tray: u32,
    asking: [Option<u32>; 2],
    mut clients: impl Iterator<Item = u32>,
    tray_has_window: bool,
    parent: impl Fn(u32) -> Option<u32>,
) -> Option<bool> {
    // Đi lên tối đa 32 bậc, không tính init.
    let descends = |child: u32, from: u32| {
        std::iter::successors(Some(child), |&p| parent(p)).take(33).take_while(|&p| p > 1).any(|p| p == from)
    };
    let related = |pid| !tray_has_window && (descends(pid, tray) || descends(tray, pid));
    if asking.into_iter().flatten().any(|pid| pid == tray || related(pid)) {
        return Some(true);
    }
    clients.any(|pid| pid == tray).then_some(false)
}

/// Tiến trình cha, từ nội dung `/proc/PID/stat`. Tên tiến trình (trong ngoặc) có thể chứa dấu cách và ngoặc.
pub fn stat_ppid(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// Cho hay không (xem đầu file); `None`: không cho, cửa sổ ở yên chỗ cũ.
pub fn decide(r: &Request) -> Option<Allow> {
    if r.token_age > TOKEN_TTL {
        return None;
    }
    if r.from_compositor {
        return Some(Allow::Launch);
    }
    if r.since_tray_click.is_some_and(|t| t < TRAY_CLICK_GRACE) && r.tray_app != Some(false) {
        return Some(Allow::Tray);
    }
    if r.newer_than_keyboard_enter {
        return Some(Allow::Keyboard);
    }
    if r.serial.is_some() && r.serial == r.layer_press {
        return Some(Allow::LayerClick);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Duration = Duration::ZERO;

    #[test]
    fn app_asking_on_its_own_is_refused() {
        // Telegram có tin mới khi đang ở cửa sổ khác: `QWindow::alert` xin mã không kèm cú bấm nào.
        assert_eq!(decide(&Request::default()), None);
    }

    #[test]
    fn tray_click_lets_the_app_come_forward_briefly() {
        let r = Request { since_tray_click: Some(Duration::from_millis(400)), ..Default::default() };
        assert_eq!(decide(&r), Some(Allow::Tray));
        let late = Request { since_tray_click: Some(Duration::from_secs(4)), ..Default::default() };
        assert_eq!(decide(&late), None);
    }

    #[test]
    fn a_tray_click_is_only_for_the_app_that_was_clicked() {
        // Vừa bấm Slack (tiến trình 10); Telegram (20) có tin mới, tự xin mã và xin ra trước.
        let ask = |tray_app| Request { since_tray_click: Some(Duration::from_millis(400)), tray_app, ..Default::default() };
        let wayland = [10, 20, 30];
        let orphan = |_| None;
        assert_eq!(decide(&ask(is_tray_app(10, [Some(20); 2], wayland.into_iter(), false, orphan))), None);
        assert_eq!(decide(&ask(is_tray_app(10, [Some(10); 2], wayland.into_iter(), false, orphan))), Some(Allow::Tray));
        // Slack xin mã cho trình duyệt (30) mở link trong menu của nó.
        assert_eq!(decide(&ask(is_tray_app(10, [Some(30), Some(10)], wayland.into_iter(), false, orphan))), Some(Allow::Tray));
        // Biểu tượng của tiến trình không nối Wayland (99): không biết là app nào, vẫn cho.
        assert_eq!(is_tray_app(99, [Some(20); 2], wayland.into_iter(), false, orphan), None);
        assert_eq!(decide(&ask(None)), Some(Allow::Tray));
        // App khác vẫn được theo luật khác, như đang được dùng.
        let typing = Request { newer_than_keyboard_enter: true, ..ask(Some(false)) };
        assert_eq!(decide(&typing), Some(Allow::Keyboard));
    }

    #[test]
    fn helper_and_main_process_are_the_same_app() {
        // Compositor 5 mở hai app 10 và 20; 10 mở tiến trình phụ 11, 11 mở 12.
        let parent = |pid| match pid {
            10 | 20 => Some(5),
            11 => Some(10),
            12 => Some(11),
            5 => Some(1),
            _ => None,
        };
        let ask = |tray, asking, has_window| is_tray_app(tray, [Some(asking), None], [10, 11, 12, 20].into_iter(), has_window, parent);
        let same = |tray, asking| ask(tray, asking, false);
        assert_eq!(same(10, 12), Some(true), "con cháu của tiến trình giữ biểu tượng");
        assert_eq!(same(12, 10), Some(true), "tổ tiên của nó");
        assert_eq!(same(10, 20), Some(false), "anh em: chỉ chung compositor");
        assert_eq!(same(11, 20), Some(false));
        assert_eq!(same(1, 10), None, "dừng trước init");
        // Slack (10) đang mở cửa sổ, Brave (11) do nó mở lên: bấm khay Slack không cho Brave ra trước.
        assert_eq!(ask(10, 11, true), Some(false), "trình duyệt app mở");
        assert_eq!(ask(11, 10, true), Some(false), "terminal đã mở app");
        assert_eq!(ask(10, 10, true), Some(true), "chính app đó");
    }

    #[test]
    fn parent_is_read_past_a_name_with_spaces_and_parentheses() {
        assert_eq!(stat_ppid("42 (Web) Content (x) S 7 42 42 0"), Some(7));
        assert_eq!(stat_ppid("42"), None);
    }

    #[test]
    fn launch_token_from_the_menu_is_allowed_while_fresh() {
        let r = Request { from_compositor: true, ..Default::default() };
        assert_eq!(decide(&r), Some(Allow::Launch));
        let old = Request { token_age: Duration::from_secs(11), from_compositor: true, ..Default::default() };
        assert_eq!(decide(&old), None);
    }

    #[test]
    fn user_input_after_focus_or_on_a_notification_is_allowed() {
        let typing = Request { token_age: NOW, newer_than_keyboard_enter: true, ..Default::default() };
        assert_eq!(decide(&typing), Some(Allow::Keyboard));
        let notification = Request { serial: Some(100), layer_press: Some(100), ..Default::default() };
        assert_eq!(decide(&notification), Some(Allow::LayerClick));
        let stale = Request { token_age: Duration::from_secs(30), newer_than_keyboard_enter: true, ..Default::default() };
        assert_eq!(decide(&stale), None);
    }

    #[test]
    fn input_after_a_bar_click_is_not_that_click() {
        // Bấm thanh bar (100), bấm và gõ trong A (150), Alt+Tab sang B: A xin ra trước bằng 150.
        let left = Request { serial: Some(150), layer_press: Some(100), ..Default::default() };
        assert_eq!(decide(&left), None);
        let before = Request { serial: Some(90), layer_press: Some(100), ..Default::default() };
        assert_eq!(decide(&before), None);
    }
}
