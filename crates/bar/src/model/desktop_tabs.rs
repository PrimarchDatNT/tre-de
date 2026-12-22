//! Kiểu ba tab chọn desktop ghi trong file cấu hình, đọc lúc bar mở để khung đầu tiên đã đúng kiểu;
//! sau đó theo compositor báo (`ipc::State::desktop_tabs`).

use ipc::DesktopTabs;

/// Dòng `desktop-tabs = …` hợp lệ cuối cùng (như compositor đọc). Không có hay sai thì `None`.
pub fn from_config(text: &str) -> Option<DesktopTabs> {
    text.lines()
        .filter_map(|raw| raw.split('#').next()?.split_once('='))
        .filter(|(k, _)| k.trim() == "desktop-tabs")
        .filter_map(|(_, v)| DesktopTabs::from_name(v.trim()))
        .next_back()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_valid_line_wins() {
        assert_eq!(from_config("accent = 3daee9\ndesktop-tabs = edge  # sát mép\n"), Some(DesktopTabs::Edge));
        assert_eq!(from_config("desktop-tabs = strip\ndesktop-tabs = slices\ndesktop-tabs = sai\n"), Some(DesktopTabs::Slices));
        assert_eq!(from_config("# desktop-tabs = strip\nscale = 2\n"), None);
    }
}
