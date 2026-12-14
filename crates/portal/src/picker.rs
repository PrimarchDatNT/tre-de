//! Tìm và chạy `tre-filemanager --file-dialog`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::SystemTime;

use futures_lite::{AsyncReadExt, AsyncWriteExt, future};

use crate::spec::{Answer, Request};

/// Biến môi trường cho chương trình hộp thoại: đường dẫn một chương trình hiểu `--file-dialog` (để
/// thử), hay `kde` / `off` để luôn dùng hộp của KDE.
pub const ENV: &str = "TRE_FILE_DIALOG";

pub enum Outcome {
    Chosen(Answer),
    Cancelled,
    /// Frontend đóng yêu cầu (app thoát, hay huỷ): hộp thoại đã bị tắt.
    Closed,
}

/// tre-filemanager có hộp thoại, nếu máy có. Dịch vụ D-Bus chạy với PATH của systemd
/// (`/usr/local/bin:/usr/bin`), còn tre-filemanager hay cài ở `~/.local/bin`: tìm cả ở đó.
pub fn find() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os(ENV) {
        return (v != "kde" && v != "off" && !v.is_empty()).then(|| PathBuf::from(v));
    }
    let home_bin = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&path).chain(home_bin).chain(["/usr/local/bin".into(), "/usr/bin".into()]);
    dirs.map(|d| d.join("tre-filemanager")).find(|exe| exe.is_file()).filter(|exe| has_file_dialog(exe))
}

/// Bản tre-filemanager cũ không có `--file-dialog` sẽ coi nó là thư mục cần mở và hiện cửa sổ File Manager:
/// chỉ dùng bản có chữ đó trong tệp chạy (dòng `--help` của nó). Nhớ kết quả theo thời điểm sửa của tệp.
fn has_file_dialog(exe: &Path) -> bool {
    static SEEN: Mutex<Option<(PathBuf, SystemTime, u64, bool)>> = Mutex::new(None);
    let Ok(meta) = std::fs::metadata(exe) else { return false };
    let (modified, len) = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, m, l, ok)) = &*seen
        && p == exe
        && *m == modified
        && *l == len
    {
        return *ok;
    }
    let ok = std::fs::read(exe).is_ok_and(|bytes| contains(&bytes, b"--file-dialog"));
    *seen = Some((exe.to_path_buf(), modified, len, ok));
    ok
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    let first = needle[0];
    haystack.iter().enumerate().filter(|&(_, &b)| b == first).any(|(i, _)| haystack[i..].starts_with(needle))
}

/// Biến cho biết màn hình của phiên, lấy từ môi trường của systemd lúc mở hộp thoại.
const DISPLAY_VARS: &[&str] = &["WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", "XCURSOR_THEME", "XCURSOR_SIZE"];

/// Biến màn hình của phiên lúc này, như compositor đặt cho systemd lúc khởi động
/// (`dbus-update-activation-environment --systemd`). Môi trường của chính cổng này có thể thiếu hay
/// cũ: xdg-desktop-portal gọi cổng ngay khi nó chạy (có khi trước lúc compositor đặt biến), và bus của
/// người dùng sống qua các lần đăng nhập nên cổng có thể còn từ phiên trước. Không hỏi được systemd thì
/// dùng môi trường của cổng.
pub async fn session_env(conn: &zbus::Connection) -> Vec<(String, String)> {
    let get = async {
        let props = zbus::fdo::PropertiesProxy::builder(conn)
            .destination("org.freedesktop.systemd1")?
            .path("/org/freedesktop/systemd1")?
            .build()
            .await?;
        let manager = zbus::names::InterfaceName::from_static_str_unchecked("org.freedesktop.systemd1.Manager");
        let value = props.get(manager, "Environment").await?;
        Ok::<_, zbus::Error>(Vec::<String>::try_from(value)?)
    };
    match get.await {
        Ok(vars) => display_vars(vars),
        Err(_) => Vec::new(),
    }
}

fn display_vars(vars: Vec<String>) -> Vec<(String, String)> {
    vars.iter()
        .filter_map(|kv| kv.split_once('='))
        .filter(|(k, v)| DISPLAY_VARS.contains(k) && !v.is_empty())
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

/// Chạy hộp thoại tới khi người dùng chọn, huỷ, hay `close` báo frontend đóng yêu cầu (thì tắt hộp thoại).
/// `env` đè lên môi trường của cổng (xem [`session_env`]).
/// Lỗi (không chạy được, thoát mã khác 0 / 1, câu trả lời hỏng): người gọi dùng hộp khác.
pub async fn run(exe: &Path, request: &Request, env: &[(String, String)], close: &async_channel::Receiver<()>) -> Result<Outcome, String> {
    let json = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    let mut child = async_process::Command::new(exe)
        .arg("--file-dialog")
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("không chạy được {}: {e}", exe.display()))?;
    let mut stdin = child.stdin.take().ok_or("không có stdin")?;
    let mut stdout = child.stdout.take().ok_or("không có stdout")?;
    stdin.write_all(&json).await.map_err(|e| format!("không gửi được yêu cầu: {e}"))?;
    drop(stdin);
    let finished = async {
        let mut out = Vec::new();
        let read = stdout.read_to_end(&mut out).await;
        let status = child.status().await;
        Some((read, status, out))
    };
    let closed = async {
        // Kênh đóng (đối tượng Request không đăng ký được) không phải là frontend đóng: chờ tiếp.
        if close.recv().await.is_err() {
            future::pending::<()>().await;
        }
        None
    };
    // Bị đóng: `child` bị bỏ cùng `finished` nên tiến trình bị tắt (kill_on_drop).
    let Some((read, status, out)) = future::or(finished, closed).await else { return Ok(Outcome::Closed) };
    read.map_err(|e| format!("không đọc được câu trả lời: {e}"))?;
    match status.map_err(|e| e.to_string())?.code() {
        Some(0) => serde_json::from_slice(&out).map(Outcome::Chosen).map_err(|e| format!("câu trả lời hỏng: {e}")),
        Some(1) => Ok(Outcome::Cancelled),
        code => Err(format!("{} thoát với mã {code:?}", exe.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_flag_in_a_binary() {
        assert!(contains(b"xx--file-dialogyy", b"--file-dialog"));
        assert!(!contains(b"--file-dialo", b"--file-dialog"));
        assert!(!contains(b"", b"--file-dialog"));
    }

    #[test]
    fn takes_only_the_display_from_the_session() {
        let vars = ["PATH=/usr/bin", "WAYLAND_DISPLAY=wayland-1", "DISPLAY=", "XDG_CURRENT_DESKTOP=TRE", "junk"];
        let env = display_vars(vars.iter().map(|v| v.to_string()).collect());
        assert_eq!(env, [("WAYLAND_DISPLAY".into(), "wayland-1".into()), ("XDG_CURRENT_DESKTOP".into(), "TRE".into())]);
    }
}
