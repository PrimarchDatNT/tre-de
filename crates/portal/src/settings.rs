//! Cổng `org.freedesktop.impl.portal.Settings` của phiên TRE: chỉ ba khoá chữ của
//! `org.gnome.desktop.interface` (`font-antialiasing`, `font-rgba-order`, `font-hinting`), lấy từ tệp
//! compositor ghi lúc vào phiên ([`platform::app_text`]).
//!
//! Dùng khi máy còn chạy desktop khác (Debian cài GNOME, XFCE): app GTK 3 (phiên TRE đặt
//! `GTK_USE_PORTAL=1`) và GTK 4 đọc thiết lập qua portal Settings, xdg-desktop-portal gộp mọi cổng ghi
//! trong `tre-portals.conf` (`Settings=tre;kde;gtk;`) và cổng đứng trước thắng. Nhờ vậy app trong phiên
//! TRE khử răng cưa như chữ của TRE mà không phải ghi dconf (phiên GNOME đọc chung dconf). Không có tệp
//! (máy Arch: compositor ghi thẳng gsettings) thì cổng này không trả khoá nào, các cổng sau lo hết.

use std::collections::HashMap;

use zbus::zvariant::OwnedValue;

/// Nhóm khoá duy nhất cổng này trả.
const NAMESPACE: &str = "org.gnome.desktop.interface";

/// Lỗi trả cho xdg-desktop-portal: khoá không có ở cổng này (nó hỏi tiếp cổng sau).
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.portal.Error")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotFound(String),
}

pub struct Settings;

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl Settings {
    async fn read_all(&self, namespaces: Vec<String>) -> HashMap<String, HashMap<String, OwnedValue>> {
        read_all(current().as_deref(), &namespaces)
    }

    async fn read(&self, namespace: String, key: String) -> Result<OwnedValue, Error> {
        read(current().as_deref(), &namespace, &key).ok_or_else(|| Error::NotFound(format!("{namespace} {key}")))
    }

    #[zbus(property)]
    async fn version(&self) -> u32 {
        1
    }
}

/// Nội dung tệp của phiên, nếu có.
fn current() -> Option<String> {
    std::fs::read_to_string(platform::app_text::path()?).ok()
}

/// Mọi khoá của tệp `text` thuộc nhóm khớp một mẫu trong `patterns` (rỗng: mọi nhóm).
fn read_all(text: Option<&str>, patterns: &[String]) -> HashMap<String, HashMap<String, OwnedValue>> {
    let mut out = HashMap::new();
    let wanted = patterns.is_empty() || patterns.iter().any(|p| matches(p, NAMESPACE));
    let keys: HashMap<String, OwnedValue> = text.map(platform::app_text::parse).unwrap_or_default().into_iter().map(|(k, v)| (k.to_owned(), string(v))).collect();
    if wanted && !keys.is_empty() {
        out.insert(NAMESPACE.to_owned(), keys);
    }
    out
}

/// Một khoá của tệp `text`.
fn read(text: Option<&str>, namespace: &str, key: &str) -> Option<OwnedValue> {
    (namespace == NAMESPACE).then_some(())?;
    platform::app_text::parse(text?).into_iter().find(|(k, _)| *k == key).map(|(_, v)| string(v))
}

/// Mẫu nhóm của portal Settings: đúng tên, hoặc tiền tố kết thúc bằng `*` (`org.gnome.*`).
fn matches(pattern: &str, namespace: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => namespace.starts_with(prefix),
        None => pattern == namespace,
    }
}

fn string(v: &str) -> OwnedValue {
    OwnedValue::from(zbus::zvariant::Str::from(v.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "font-antialiasing=rgba\nfont-rgba-order=bgr\nfont-hinting=slight\n";

    fn as_str(v: &OwnedValue) -> String {
        String::try_from(v.try_clone().unwrap()).unwrap()
    }

    #[test]
    fn read_all_answers_only_the_wanted_namespace() {
        let all = read_all(Some(TEXT), &["org.gnome.*".into()]);
        let keys = &all[NAMESPACE];
        assert_eq!(keys.len(), 3);
        assert_eq!(as_str(&keys["font-rgba-order"]), "bgr");
        assert_eq!(read_all(Some(TEXT), &[]).len(), 1, "không lọc: mọi nhóm");
        assert!(read_all(Some(TEXT), &["org.freedesktop.appearance".into()]).is_empty());
        assert!(read_all(None, &["org.gnome.*".into()]).is_empty(), "máy Arch: không có tệp, không trả gì");
    }

    #[test]
    fn read_one_key() {
        assert_eq!(read(Some(TEXT), NAMESPACE, "font-hinting").map(|v| as_str(&v)).as_deref(), Some("slight"));
        assert!(read(Some(TEXT), NAMESPACE, "gtk-theme").is_none(), "khoá khác: cổng sau trả");
        assert!(read(Some(TEXT), "org.gnome.desktop.wm.preferences", "font-hinting").is_none());
        assert!(read(None, NAMESPACE, "font-hinting").is_none());
    }

    #[test]
    fn namespace_patterns() {
        assert!(matches("org.gnome.*", NAMESPACE));
        assert!(matches(NAMESPACE, NAMESPACE));
        assert!(!matches("org.gnome.desktop.interface.a11y", NAMESPACE));
        assert!(!matches("org.kde.*", NAMESPACE));
    }
}
