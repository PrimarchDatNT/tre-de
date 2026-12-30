#![cfg(target_os = "linux")]
//! Thông báo trên màn hình của compositor (chụp màn hình, cấu hình phím tắt sai).

use std::collections::HashMap;
use std::path::Path;

/// Báo qua trình hiện thông báo (mako). Không có thì thôi, ghi log. Chặn tới khi có trả lời: không
/// gọi ở vòng sự kiện chính.
pub fn notify(icon: &str, summary: &str, body: &str, image: Option<&Path>) {
    let mut hints: HashMap<&str, zvariant::Value> = HashMap::new();
    if let Some(path) = image {
        hints.insert(
            "image-path",
            zvariant::Value::from(path.display().to_string()),
        );
    }
    let sent = zbus::blocking::Connection::session().and_then(|c| {
        c.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "TRE",
                0u32,
                icon,
                summary,
                plain(body),
                Vec::<&str>::new(),
                hints,
                5000i32,
            ),
        )
    });
    if let Err(e) = sent {
        eprintln!("Không báo được (thông báo): {e}");
    }
}

/// Phần thân thông báo là mã định dạng (`<b>`, `&amp;`): chữ thường phải thoát ba dấu này.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    #[test]
    fn body_is_shown_as_typed() {
        assert_eq!(
            super::plain("run <lệnh> && x"),
            "run &lt;lệnh&gt; &amp;&amp; x"
        );
    }
}
