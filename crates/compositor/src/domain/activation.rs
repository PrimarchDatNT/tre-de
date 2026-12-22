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
/// tiến trình phụ giữ).
pub fn is_tray_app(tray: u32, asking: [Option<u32>; 2], mut clients: impl Iterator<Item = u32>) -> Option<bool> {
    if asking.contains(&Some(tray)) {
        return Some(true);
    }
    clients.any(|pid| pid == tray).then_some(false)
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
        assert_eq!(decide(&ask(is_tray_app(10, [Some(20); 2], wayland.into_iter()))), None);
        assert_eq!(decide(&ask(is_tray_app(10, [Some(10); 2], wayland.into_iter()))), Some(Allow::Tray));
        // Slack xin mã cho trình duyệt (30) mở link trong menu của nó.
        assert_eq!(decide(&ask(is_tray_app(10, [Some(30), Some(10)], wayland.into_iter()))), Some(Allow::Tray));
        // Biểu tượng của tiến trình không nối Wayland (99): không biết là app nào, vẫn cho.
        assert_eq!(is_tray_app(99, [Some(20); 2], wayland.into_iter()), None);
        assert_eq!(decide(&ask(None)), Some(Allow::Tray));
        // App khác vẫn được theo luật khác, như đang được dùng.
        let typing = Request { newer_than_keyboard_enter: true, ..ask(Some(false)) };
        assert_eq!(decide(&typing), Some(Allow::Keyboard));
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
