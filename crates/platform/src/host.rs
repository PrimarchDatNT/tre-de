//! Desktop đã cài trên máy (KDE Plasma, GNOME, XFCE), để TRE dùng lại đồ của desktop có sẵn (terminal,
//! trình hiện thông báo…) thay vì kéo gói mới, mà không làm phiền phiên của desktop đó. Chữ của TRE
//! không bao giờ theo desktop nào (xem `ui_kit::fonts`).
//!
//! Rẻ: chỉ xem vài tệp có không, không chạy lệnh nào. Có bản `*_from` cho test.

use std::path::Path;

/// Một desktop có thể cài cạnh TRE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Kde,
    Gnome,
    Xfce,
}

impl Host {
    /// Mọi desktop, theo thứ tự ưu tiên khi máy có nhiều desktop.
    pub const ALL: [Host; 3] = [Host::Kde, Host::Gnome, Host::Xfce];

    /// Chương trình chỉ desktop đó có: thấy nó là desktop đã cài.
    fn marker(self) -> &'static str {
        match self {
            Host::Kde => "/usr/bin/plasmashell",
            Host::Gnome => "/usr/bin/gnome-shell",
            Host::Xfce => "/usr/bin/xfce4-session",
        }
    }
}

/// Các desktop đã cài trên máy này, theo [`Host::ALL`].
pub fn installed() -> Vec<Host> {
    installed_from(|p| Path::new(p).exists())
}

/// Như [`installed`], hỏi tệp có không bằng `exists`.
pub fn installed_from(exists: impl Fn(&str) -> bool) -> Vec<Host> {
    Host::ALL.into_iter().filter(|h| exists(h.marker())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_desktops_in_priority_order() {
        let have = |list: &'static [&'static str]| move |p: &str| list.contains(&p);
        assert_eq!(installed_from(have(&["/usr/bin/xfce4-session", "/usr/bin/gnome-shell"])), [Host::Gnome, Host::Xfce]);
        assert_eq!(installed_from(have(&["/usr/bin/plasmashell"])), [Host::Kde]);
        assert!(installed_from(have(&[])).is_empty());
    }
}
