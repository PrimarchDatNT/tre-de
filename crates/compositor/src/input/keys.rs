#![cfg(target_os = "linux")]
//! Phím tắt của compositor: phím nào làm việc gì (không dính trạng thái, có test).

use layout::Direction;
use smithay::input::keyboard::keysyms;

use crate::input::media::media_key;
use crate::state::desks::Desk;
use crate::state::outputs::ScaleStep;

/// Việc compositor làm khi bấm phím tắt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Desk(Desk),
    Terminal,
    /// Mở trình quản lý tệp (tre-filemanager).
    Files,
    /// Mở trình quản lý tiến trình (Ctrl+Shift+Esc): cửa sổ riêng, sống sót khi máy quá tải.
    Taskman,
    Close,
    /// Chuyển cửa sổ đang chọn sang desktop kế tiếp (1 → 2 → 3 → 1).
    Move,
    /// Chuyển cửa sổ đang chọn sang một desktop.
    MoveTo(Desk),
    /// Chuyển cửa sổ đang chọn sang màn hình phụ, hay từ màn hình phụ về màn hình chính.
    MoveToScreen,
    /// Shift+mũi tên. Desktop 2: đổi chỗ cửa sổ đang chọn với ô bên cạnh. Desktop 3: xếp cửa sổ
    /// đang chọn vào nửa / một phần tư màn hình, phóng to, thôi xếp.
    Shove(Direction),
    /// Ctrl+mũi tên, Desktop 2: dời khe của ô đang chọn theo mũi tên (đổi cỡ ô).
    Resize(Direction),
    /// Desktop 2: ô đang chọn tạm chiếm cả vùng (bấm lại để về như cũ). Desktop 3: phóng to / thôi.
    Zoom,
    /// Ẩn / hiện thanh bar trên cả ba desktop: cửa sổ dùng hết màn hình (`state::geometry::toggle_bar`).
    ToggleBar,
    Arrow(Direction),
    /// Alt+Tab (`1`) / Alt+Shift+Tab (`-1`): cửa sổ dùng gần nhất trên desktop đang xem.
    Switch(isize),
    Equalize,
    TogglePolicy,
    /// Khoá màn hình.
    Lock,
    /// Khoá rồi tắt màn hình (`state::screen_power`).
    ScreenOff,
    /// Màn hình đang tắt: phím vừa bấm chỉ bật lại màn hình, không gửi cho màn khoá.
    Wake,
    /// Đổi tỉ lệ của màn hình đang có con trỏ.
    Scale(ScaleStep),
    /// Super+P: đổi vòng chế độ hiển thị khi cắm nhiều màn hình (`state::displays::cycle_display_mode`).
    DisplayMode,
    Quit,
    /// Ctrl+Alt+F1…F12: chuyển sang TTY khác (chỉ khi chạy trên phần cứng).
    VtSwitch(i32),
    /// Phím âm lượng / độ sáng: chuyển cho thanh bar (xem `input::media`).
    Media(ipc::KeyPress),
    /// Mở / đóng lịch sử clipboard của thanh bar.
    Clipboard,
    /// Chụp màn hình: chạy Spectacle với các tham số này (xem `services::screenshot`).
    Screenshot(&'static [&'static str]),
    /// Chạy lệnh của một dòng `bind.… = run …` (chỉ số trong `input::keymap::Keymap`).
    Run(usize),
}

/// Tên việc dùng trong `bind.` của file cấu hình. Thêm việc người dùng gọi được thì thêm ở đây và ở
/// bảng trong docs/shortcuts.md.
pub const ACTIONS: &[(&str, Action)] = &[
    ("desk-1", Action::Desk(Desk::One)),
    ("desk-2", Action::Desk(Desk::Two)),
    ("desk-3", Action::Desk(Desk::Three)),
    ("move-to-desk-1", Action::MoveTo(Desk::One)),
    ("move-to-desk-2", Action::MoveTo(Desk::Two)),
    ("move-to-desk-3", Action::MoveTo(Desk::Three)),
    ("move-to-next-desk", Action::Move),
    ("move-to-screen", Action::MoveToScreen),
    ("terminal", Action::Terminal),
    ("files", Action::Files),
    ("taskman", Action::Taskman),
    ("close", Action::Close),
    ("focus-left", Action::Arrow(Direction::Left)),
    ("focus-right", Action::Arrow(Direction::Right)),
    ("focus-up", Action::Arrow(Direction::Up)),
    ("focus-down", Action::Arrow(Direction::Down)),
    ("move-left", Action::Shove(Direction::Left)),
    ("move-right", Action::Shove(Direction::Right)),
    ("move-up", Action::Shove(Direction::Up)),
    ("move-down", Action::Shove(Direction::Down)),
    ("resize-left", Action::Resize(Direction::Left)),
    ("resize-right", Action::Resize(Direction::Right)),
    ("resize-up", Action::Resize(Direction::Up)),
    ("resize-down", Action::Resize(Direction::Down)),
    ("zoom", Action::Zoom),
    ("toggle-bar", Action::ToggleBar),
    ("switch-window", Action::Switch(1)),
    ("switch-window-back", Action::Switch(-1)),
    ("equalize", Action::Equalize),
    ("toggle-tiling", Action::TogglePolicy),
    ("lock", Action::Lock),
    ("screen-off", Action::ScreenOff),
    ("scale-up", Action::Scale(ScaleStep::Up)),
    ("scale-down", Action::Scale(ScaleStep::Down)),
    ("scale-reset", Action::Scale(ScaleStep::Reset)),
    ("display-mode", Action::DisplayMode),
    ("quit", Action::Quit),
    ("clipboard", Action::Clipboard),
    ("screenshot", Action::Screenshot(&[])),
    ("screenshot-screen", Action::Screenshot(&["-f"])),
    ("screenshot-window", Action::Screenshot(&["-a"])),
    ("screenshot-area", Action::Screenshot(&["-r"])),
];

/// Phím tắt, khi đang giữ phím chính (Alt hoặc Super):
///
/// | Phím | Việc |
/// |---|---|
/// | `1` `2` `3` | Chuyển Desktop 1 / 2 / 3 |
/// | `Shift+1` `Shift+2` `Shift+3` | Chuyển cửa sổ đang chọn sang Desktop 1 / 2 / 3 |
/// | `Shift+4` | Chuyển cửa sổ đang chọn sang màn hình phụ; đang ở màn hình phụ thì về màn hình chính |
/// | `V` | Mở / đóng lịch sử clipboard (như KDE) |
/// | `Enter` | Mở terminal |
/// | `E` | Mở trình quản lý tệp (tre-filemanager) |
/// | `W` hoặc `Q` | Đóng cửa sổ đang chọn |
/// | `M` | Chuyển cửa sổ sang desktop kế tiếp (1 → 2 → 3 → 1) |
/// | Mũi tên | Desktop 1: tab trước/sau. Desktop 2: chuyển ô. Desktop 3: cửa sổ trước/sau |
/// | `Shift+mũi tên` | Desktop 2: đổi chỗ với ô bên cạnh. Desktop 3: xếp nửa trái/phải, phóng to, một phần tư |
/// | `Ctrl+mũi tên` | Desktop 2: đổi cỡ ô đang chọn (dời khe theo mũi tên) |
/// | `F` | Desktop 2: ô đang chọn tạm chiếm cả vùng, bấm lại để về. Desktop 3: phóng to / thôi |
/// | `Shift+F` | Ẩn / hiện thanh bar: cả ba desktop dùng hết màn hình |
/// | `R` | Chia đều các ô |
/// | `T` | Desktop 2: đổi kiểu chia: thông minh / cột chính + phụ |
/// | `P` | Đổi chế độ màn hình khi cắm nhiều màn hình: mở rộng → soi gương → chỉ màn hình chính → chỉ màn hình ngoài |
/// | `L` | Khoá màn hình |
/// | `Shift+L` | Khoá rồi tắt màn hình (bấm phím, chạm chuột thì sáng lại); chạy cả lúc đang khoá |
/// | `Ctrl+=` `Ctrl+-` `Ctrl+0` | Phóng to / thu nhỏ / về tỉ lệ mặc định (màn hình có con trỏ) |
/// | `Shift+E` | Thoát compositor |
/// | `Shift+S` | Chụp một vùng màn hình (Spectacle) |
/// | `Print` | Chụp cửa sổ đang chọn (Spectacle) |
///
/// Không cần phím chính: `Print` mở Spectacle, `Shift+Print` chụp cả màn hình (như KDE).
///
/// Menu ứng dụng mở bằng phím Super bấm một mình (xem `input::mod`), như KDE. `Super+Space` để cho
/// bộ gõ (fcitx5 đổi tiếng Việt / tiếng Anh bằng tổ hợp này), compositor không giữ.
///
/// `Alt+Tab` chuyển sang cửa sổ dùng gần nhất trên desktop đang xem (cả khi phím chính là Super;
/// khi đó `Super+Tab` cũng được). Giữ Alt bấm Tab tiếp để lùi xa hơn, thêm Shift để đi ngược lại.
///
/// `Ctrl+Alt+T` mở terminal, không cần phím chính. Phím âm lượng / độ sáng trên bàn phím không cần
/// phím chính và chạy cả khi khoá màn hình: xem `input::media`.
fn binding(sym: Option<u32>, shift: bool, ctrl: bool) -> Option<Action> {
    let sym = sym?;
    if ctrl {
        return Some(match sym {
            keysyms::KEY_equal | keysyms::KEY_plus | keysyms::KEY_KP_Add => Action::Scale(ScaleStep::Up),
            keysyms::KEY_minus | keysyms::KEY_KP_Subtract => Action::Scale(ScaleStep::Down),
            keysyms::KEY_0 | keysyms::KEY_KP_0 => Action::Scale(ScaleStep::Reset),
            keysyms::KEY_Left => Action::Resize(Direction::Left),
            keysyms::KEY_Right => Action::Resize(Direction::Right),
            keysyms::KEY_Up => Action::Resize(Direction::Up),
            keysyms::KEY_Down => Action::Resize(Direction::Down),
            _ => return None,
        });
    }
    Some(match sym {
        keysyms::KEY_1 if shift => Action::MoveTo(Desk::One),
        keysyms::KEY_2 if shift => Action::MoveTo(Desk::Two),
        keysyms::KEY_3 if shift => Action::MoveTo(Desk::Three),
        keysyms::KEY_4 if shift => Action::MoveToScreen,
        keysyms::KEY_1 => Action::Desk(Desk::One),
        keysyms::KEY_2 => Action::Desk(Desk::Two),
        keysyms::KEY_3 => Action::Desk(Desk::Three),
        keysyms::KEY_Return => Action::Terminal,
        keysyms::KEY_v => Action::Clipboard,
        keysyms::KEY_w | keysyms::KEY_q => Action::Close,
        keysyms::KEY_m => Action::Move,
        keysyms::KEY_f if shift => Action::ToggleBar,
        keysyms::KEY_f => Action::Zoom,
        keysyms::KEY_r => Action::Equalize,
        keysyms::KEY_t => Action::TogglePolicy,
        keysyms::KEY_p => Action::DisplayMode,
        keysyms::KEY_l if shift => Action::ScreenOff,
        keysyms::KEY_l => Action::Lock,
        keysyms::KEY_e if shift => Action::Quit,
        keysyms::KEY_e => Action::Files,
        keysyms::KEY_s if shift => Action::Screenshot(&["-r"]),
        keysyms::KEY_Left if shift => Action::Shove(Direction::Left),
        keysyms::KEY_Right if shift => Action::Shove(Direction::Right),
        keysyms::KEY_Up if shift => Action::Shove(Direction::Up),
        keysyms::KEY_Down if shift => Action::Shove(Direction::Down),
        keysyms::KEY_Left => Action::Arrow(Direction::Left),
        keysyms::KEY_Right => Action::Arrow(Direction::Right),
        keysyms::KEY_Up => Action::Arrow(Direction::Up),
        keysyms::KEY_Down => Action::Arrow(Direction::Down),
        _ => return None,
    })
}

/// Một lần bấm phím, đã qua kiểu bàn phím.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyCombo {
    /// Keysym theo kiểu bàn phím đang dùng.
    pub sym: u32,
    /// Keysym theo kiểu Latin (phím tắt vẫn đúng chỗ khi đang gõ kiểu bàn phím khác).
    pub latin: Option<u32>,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Đang giữ phím chính (Alt hoặc Super, xem `Mod`).
    pub held: bool,
}

/// Việc compositor làm với một lần bấm phím `k` (không có: phím gửi cho app). `locked`: màn hình
/// đang khoá, chỉ phím âm lượng / độ sáng, chuyển TTY và tắt màn hình còn chạy.
pub fn classify(k: &KeyCombo, locked: bool) -> Option<Action> {
    let (sym, latin, held) = (k.sym, k.latin, k.held);
    // Ctrl+Alt+F1…F12 cho ra các keysym XF86Switch_VT_1…12.
    if (keysyms::KEY_XF86Switch_VT_1..=keysyms::KEY_XF86Switch_VT_12).contains(&sym) {
        return Some(Action::VtSwitch((sym - keysyms::KEY_XF86Switch_VT_1 + 1) as i32));
    }
    // Phím âm lượng / độ sáng: chạy cả khi đang khoá, không cần phím chính.
    if let Some(key) = media_key(sym) {
        return Some(Action::Media(ipc::KeyPress { key, fine: k.shift }));
    }
    // Đang khoá: mọi phím khác chỉ đến chương trình khoá, phím tắt không chạy; trừ tắt màn hình
    // (đang nhìn màn khoá cũng tắt được).
    if locked {
        return (held && k.shift && !k.ctrl && latin == Some(keysyms::KEY_l)).then_some(Action::ScreenOff);
    }
    // Lối thoát khẩn cấp, dùng được kể cả khi phím chính bị cấu hình sai.
    if k.ctrl && k.alt && sym == keysyms::KEY_BackSpace {
        return Some(Action::Quit);
    }
    // Ctrl+Alt+T: mở terminal như Ubuntu, KDE (không cần phím chính).
    if k.ctrl && k.alt && !k.shift && latin == Some(keysyms::KEY_t) {
        return Some(Action::Terminal);
    }
    // Ctrl+Shift+Esc: trình quản lý tiến trình (như Task Manager của Windows) — lối thoát khi
    // máy đang quá tải, không cần phím chính.
    if k.ctrl && k.shift && !k.alt && sym == keysyms::KEY_Escape {
        return Some(Action::Taskman);
    }
    // Alt+Tab như mọi desktop khác, dù phím chính là Alt hay Super.
    if (k.alt || held)
        && !k.ctrl
        && matches!(latin, Some(keysyms::KEY_Tab | keysyms::KEY_ISO_Left_Tab))
    {
        return Some(Action::Switch(if k.shift { -1 } else { 1 }));
    }
    // Chụp màn hình bằng Spectacle, phím như KDE: Print mở Spectacle, Shift+Print
    // chụp cả màn hình, phím chính+Print chụp cửa sổ đang chọn.
    if latin == Some(keysyms::KEY_Print) || sym == keysyms::KEY_Print {
        let args: &'static [&'static str] = if held { &["-a"] } else if k.shift { &["-f"] } else { &[] };
        return Some(Action::Screenshot(args));
    }
    if !held {
        return None;
    }
    binding(latin, k.shift, k.ctrl)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(sym: u32) -> KeyCombo {
        KeyCombo { sym, latin: Some(sym), ..Default::default() }
    }

    #[test]
    fn shortcuts_need_the_mod_key() {
        assert_eq!(classify(&key(keysyms::KEY_2), false), None, "không giữ phím chính: gửi cho app");
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_2) }, false), Some(Action::Desk(Desk::Two)));
        assert_eq!(classify(&KeyCombo { held: true, shift: true, ..key(keysyms::KEY_3) }, false), Some(Action::MoveTo(Desk::Three)));
        // Shift+4 gõ ra "$", nhưng phím tắt theo phím Latin không Shift.
        let dollar = KeyCombo { sym: keysyms::KEY_dollar, latin: Some(keysyms::KEY_4), held: true, shift: true, ..Default::default() };
        assert_eq!(classify(&dollar, false), Some(Action::MoveToScreen));
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_4) }, false), None, "Super+4 chưa dùng");
        assert_eq!(classify(&KeyCombo { held: true, ctrl: true, ..key(keysyms::KEY_minus) }, false), Some(Action::Scale(ScaleStep::Down)));
        // Kiểu bàn phím khác (ví dụ tiếng Nga): theo vị trí phím Latin.
        let cyrillic = KeyCombo { sym: keysyms::KEY_Cyrillic_tse, latin: Some(keysyms::KEY_w), held: true, ..Default::default() };
        assert_eq!(classify(&cyrillic, false), Some(Action::Close));
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_v) }, false), Some(Action::Clipboard));
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_f) }, false), Some(Action::Zoom));
        assert_eq!(classify(&KeyCombo { held: true, shift: true, ..key(keysyms::KEY_f) }, false), Some(Action::ToggleBar));
        assert_eq!(classify(&KeyCombo { shift: true, ..key(keysyms::KEY_f) }, false), None, "F hoa là của app");
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_t) }, false), Some(Action::TogglePolicy));
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_p) }, false), Some(Action::DisplayMode), "Super+P đổi chế độ màn hình");
        let shift_left = KeyCombo { held: true, shift: true, ..key(keysyms::KEY_Left) };
        assert_eq!(classify(&shift_left, false), Some(Action::Shove(Direction::Left)));
        let ctrl_down = KeyCombo { held: true, ctrl: true, ..key(keysyms::KEY_Down) };
        assert_eq!(classify(&ctrl_down, false), Some(Action::Resize(Direction::Down)));
        assert_eq!(classify(&KeyCombo { held: false, ..ctrl_down }, false), None, "Ctrl+mũi tên trong app");
        assert_eq!(classify(&key(keysyms::KEY_v), false), None, "V không kèm phím chính là của app");
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_e) }, false), Some(Action::Files));
        assert_eq!(classify(&KeyCombo { held: true, shift: true, ..key(keysyms::KEY_e) }, false), Some(Action::Quit), "Super+Shift+E vẫn là thoát phiên");
    }

    #[test]
    fn super_space_goes_to_the_input_method() {
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_space) }, false), None);
        assert_eq!(classify(&KeyCombo { held: true, shift: true, ..key(keysyms::KEY_space) }, false), None);
    }

    #[test]
    fn global_keys_work_without_the_mod_key() {
        assert_eq!(classify(&KeyCombo { ctrl: true, alt: true, ..key(keysyms::KEY_t) }, false), Some(Action::Terminal));
        let taskman = classify(&KeyCombo { ctrl: true, shift: true, ..key(keysyms::KEY_Escape) }, false);
        assert_eq!(taskman, Some(Action::Taskman), "Ctrl+Shift+Esc mở trình quản lý tiến trình");
        assert_eq!(classify(&KeyCombo { ctrl: true, alt: true, ..key(keysyms::KEY_BackSpace) }, false), Some(Action::Quit));
        assert_eq!(classify(&KeyCombo { alt: true, ..key(keysyms::KEY_Tab) }, false), Some(Action::Switch(1)));
        assert_eq!(classify(&KeyCombo { alt: true, shift: true, ..key(keysyms::KEY_ISO_Left_Tab) }, false), Some(Action::Switch(-1)));
        assert_eq!(classify(&key(keysyms::KEY_Print), false), Some(Action::Screenshot(&[])));
        assert_eq!(classify(&KeyCombo { shift: true, ..key(keysyms::KEY_Print) }, false), Some(Action::Screenshot(&["-f"])));
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_Print) }, false), Some(Action::Screenshot(&["-a"])));
    }

    #[test]
    fn only_media_and_vt_keys_while_locked() {
        assert_eq!(classify(&KeyCombo { held: true, ..key(keysyms::KEY_1) }, true), None);
        assert_eq!(classify(&KeyCombo { ctrl: true, alt: true, ..key(keysyms::KEY_BackSpace) }, true), None);
        assert_eq!(classify(&key(keysyms::KEY_XF86Switch_VT_2), true), Some(Action::VtSwitch(2)));
        let vol = classify(&KeyCombo { shift: true, ..key(keysyms::KEY_XF86AudioRaiseVolume) }, true);
        assert_eq!(vol, Some(Action::Media(ipc::KeyPress { key: ipc::MediaKey::VolumeUp, fine: true })));
    }

    #[test]
    fn screen_off_also_from_the_lock_screen() {
        let super_l = KeyCombo { held: true, ..key(keysyms::KEY_l) };
        let super_shift_l = KeyCombo { shift: true, ..super_l };
        assert_eq!(classify(&super_l, false), Some(Action::Lock));
        assert_eq!(classify(&super_shift_l, false), Some(Action::ScreenOff));
        assert_eq!(classify(&super_shift_l, true), Some(Action::ScreenOff), "đang khoá vẫn tắt được màn hình");
        assert_eq!(classify(&super_l, true), None, "Super+L lúc khoá là của màn khoá");
        assert_eq!(classify(&KeyCombo { shift: true, ..key(keysyms::KEY_l) }, true), None, "chữ L hoa gõ vào ô mật khẩu");
    }
}
