//! Thiết lập chữ TRE đưa cho app GTK trong phiên, khi máy còn chạy desktop khác (Debian cài GNOME,
//! XFCE): compositor ghi tệp [`FILE`] trong `$XDG_RUNTIME_DIR/tre` lúc vào phiên, tre-portal đọc và trả
//! qua portal Settings (khoá `org.gnome.desktop.interface`). Không ghi dconf nên phiên GNOME, XFCE của
//! cùng tài khoản không bị đổi. Máy Arch không có tệp này (compositor ghi thẳng gsettings).
//!
//! Mỗi dòng `khoá=giá trị`; dòng khác bị bỏ qua.

use std::path::PathBuf;

/// Tên tệp trong thư mục chạy của TRE (`$XDG_RUNTIME_DIR/tre`).
pub const FILE: &str = "app-text";

/// Đường dẫn tệp ([`crate::xdg::app_runtime_dir`]).
pub fn path() -> Option<PathBuf> {
    crate::xdg::app_runtime_dir().map(|d| d.join(FILE))
}

/// Nội dung tệp cho các cặp (khoá, giá trị).
pub fn render(keys: &[(&str, &str)]) -> String {
    keys.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
}

/// Các cặp (khoá, giá trị) đọc từ `text`, theo thứ tự trong tệp. Khoá phải là tên khoá gsettings (chữ
/// thường, số, gạch nối), giá trị không rỗng.
pub fn parse(text: &str) -> Vec<(&str, &str)> {
    text.lines()
        .filter_map(|l| l.trim().split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_junk() {
        let text = render(&[("font-antialiasing", "rgba"), ("font-hinting", "slight")]);
        assert_eq!(text, "font-antialiasing=rgba\nfont-hinting=slight\n");
        assert_eq!(parse(&text), [("font-antialiasing", "rgba"), ("font-hinting", "slight")]);
        assert_eq!(parse("# ghi chú\nBad Key=x\nfont-rgba-order=\n font-rgba-order = bgr \n"), [("font-rgba-order", "bgr")]);
    }
}
