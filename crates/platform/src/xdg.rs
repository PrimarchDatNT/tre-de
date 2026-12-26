//! Thư mục theo chuẩn XDG Base Directory: biến môi trường rỗng coi như chưa đặt.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Tên thư mục riêng của distro trong các thư mục XDG.
pub const APP_DIR: &str = "tre";
/// Tên thư mục trước 0.21.0, khi desktop còn tên linux-distro.
const OLD_APP_DIR: &str = "linux-distro";

fn env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// `$NAME` nếu có và không rỗng, không thì `$HOME/<fallback>`.
fn home_dir(get: &impl Fn(&str) -> Option<OsString>, name: &str, fallback: &str) -> Option<PathBuf> {
    get(name).filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| get("HOME").map(|h| PathBuf::from(h).join(fallback)))
}

/// Danh sách thư mục cách nhau bằng `:` trong `$NAME`, không có (hoặc rỗng, hoặc không phải UTF-8)
/// thì `default`.
fn dir_list(get: &impl Fn(&str) -> Option<OsString>, name: &str, default: &str) -> Vec<PathBuf> {
    let list = get(name).and_then(|v| v.into_string().ok()).filter(|v| !v.is_empty()).unwrap_or_else(|| default.into());
    list.split(':').filter(|d| !d.is_empty()).map(PathBuf::from).collect()
}

/// `$XDG_CONFIG_HOME`, hoặc `~/.config`.
pub fn config_home() -> Option<PathBuf> {
    config_home_from(env)
}

pub fn config_home_from(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    home_dir(&get, "XDG_CONFIG_HOME", ".config")
}

/// `$XDG_CONFIG_DIRS`, hoặc `/etc/xdg`.
pub fn config_dirs() -> Vec<PathBuf> {
    config_dirs_from(env)
}

pub fn config_dirs_from(get: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    dir_list(&get, "XDG_CONFIG_DIRS", "/etc/xdg")
}

/// `$XDG_DATA_HOME`, hoặc `~/.local/share`.
pub fn data_home() -> Option<PathBuf> {
    data_home_from(env)
}

pub fn data_home_from(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    home_dir(&get, "XDG_DATA_HOME", ".local/share")
}

/// `$XDG_DATA_DIRS`, hoặc `/usr/local/share:/usr/share`.
pub fn data_dirs() -> Vec<PathBuf> {
    data_dirs_from(env)
}

pub fn data_dirs_from(get: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    dir_list(&get, "XDG_DATA_DIRS", "/usr/local/share:/usr/share")
}

/// `$XDG_STATE_HOME`, hoặc `~/.local/state`.
pub fn state_home() -> Option<PathBuf> {
    state_home_from(env)
}

pub fn state_home_from(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    home_dir(&get, "XDG_STATE_HOME", ".local/state")
}

/// `$XDG_CACHE_HOME`, hoặc `~/.cache`.
pub fn cache_home() -> Option<PathBuf> {
    cache_home_from(env)
}

pub fn cache_home_from(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    home_dir(&get, "XDG_CACHE_HOME", ".cache")
}

/// Thư mục bộ đệm của distro: `~/.cache/tre` (xoá được, tự tạo lại).
pub fn app_cache_dir() -> Option<PathBuf> {
    cache_home().map(|c| c.join(APP_DIR))
}

/// Thư mục cấu hình của distro: `~/.config/tre`.
pub fn app_config_dir() -> Option<PathBuf> {
    config_home().map(|c| app_dir_in(&c))
}

/// Thư mục trạng thái của distro: `~/.local/state/tre`.
pub fn app_state_dir() -> Option<PathBuf> {
    state_home().map(|s| app_dir_in(&s))
}

/// Thư mục chạy của TRE trong phiên: `$XDG_RUNTIME_DIR/tre` (mất khi người dùng không còn phiên nào).
pub fn app_runtime_dir() -> Option<PathBuf> {
    app_runtime_dir_from(env)
}

/// Như [`app_runtime_dir`], đọc biến bằng `get`. `XDG_RUNTIME_DIR` phải là đường dẫn tuyệt đối.
pub fn app_runtime_dir_from(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    get("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_absolute()).map(|d| d.join(APP_DIR))
}

/// Thư mục `tre` trong `base`. Chưa có mà còn thư mục tên cũ (`linux-distro`) thì đổi tên thư mục cũ,
/// để giữ cấu hình, lịch sử clipboard, lượt mở app… Script phiên (`tre-session`) cũng làm vậy trước
/// khi tạo thư mục log; ở đây cho lần chạy không qua script (chạy lồng trong desktop khác).
fn app_dir_in(base: &Path) -> PathBuf {
    let dir = base.join(APP_DIR);
    let old = base.join(OLD_APP_DIR);
    if !dir.exists() && old.is_dir() {
        // Compositor và thanh bar có thể cùng đổi một lúc: bên chậm hơn không thấy thư mục cũ nữa.
        let _ = std::fs::rename(&old, &dir);
    }
    dir
}

/// Thư mục ảnh của người dùng: `XDG_PICTURES_DIR` trong `user-dirs.dirs` của xdg-user-dirs (máy tiếng
/// Việt có thể là `~/Ảnh`), không có thì `~/Pictures`.
pub fn pictures_dir() -> Option<PathBuf> {
    let home = PathBuf::from(env("HOME")?);
    let user_dirs = config_home().and_then(|c| std::fs::read_to_string(c.join("user-dirs.dirs")).ok());
    Some(pictures_dir_in(user_dirs.as_deref(), &home))
}

/// Như [`pictures_dir`], với nội dung `user-dirs.dirs` và thư mục nhà cho sẵn.
pub fn pictures_dir_in(user_dirs: Option<&str>, home: &Path) -> PathBuf {
    let value = user_dirs.into_iter().flat_map(str::lines).find_map(|l| l.trim().strip_prefix("XDG_PICTURES_DIR="));
    let dir = value.map(|v| v.trim().trim_matches('"')).and_then(|v| match v.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => v.starts_with('/').then(|| PathBuf::from(v)),
    });
    // "$HOME/" là tắt thư mục này (xdg-user-dirs): dùng mặc định.
    dir.filter(|d| d != home).unwrap_or_else(|| home.join("Pictures"))
}

/// File cấu hình của KDE (`~/.config/kdeglobals`): kiểu chữ, terminal mặc định…
pub fn kdeglobals() -> Option<PathBuf> {
    config_home().map(|c| c.join("kdeglobals"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(list: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name| list.iter().find(|(k, _)| *k == name).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn empty_variables_fall_back_to_home() {
        let get = vars(&[("HOME", "/home/a"), ("XDG_CONFIG_HOME", ""), ("XDG_DATA_HOME", "/d")]);
        assert_eq!(config_home_from(&get), Some(PathBuf::from("/home/a/.config")));
        assert_eq!(data_home_from(&get), Some(PathBuf::from("/d")));
        assert_eq!(state_home_from(&get), Some(PathBuf::from("/home/a/.local/state")));
        assert_eq!(config_home_from(vars(&[])), None, "không có HOME thì không đoán");
    }

    #[test]
    fn dir_lists_skip_empty_parts_and_default() {
        let get = vars(&[("XDG_DATA_DIRS", "/a::/b:"), ("XDG_CONFIG_DIRS", "")]);
        assert_eq!(data_dirs_from(&get), [PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(config_dirs_from(&get), [PathBuf::from("/etc/xdg")]);
        assert_eq!(data_dirs_from(vars(&[])), [PathBuf::from("/usr/local/share"), PathBuf::from("/usr/share")]);
    }

    #[test]
    fn runtime_dir_needs_an_absolute_path() {
        assert_eq!(app_runtime_dir_from(vars(&[("XDG_RUNTIME_DIR", "/run/user/1000")])), Some(PathBuf::from("/run/user/1000/tre")));
        assert_eq!(app_runtime_dir_from(vars(&[("XDG_RUNTIME_DIR", "run")])), None);
        assert_eq!(app_runtime_dir_from(vars(&[])), None);
    }

    #[test]
    fn pictures_dir_follows_user_dirs() {
        let home = Path::new("/home/a");
        let dirs = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_PICTURES_DIR=\"$HOME/Ảnh\"\n";
        assert_eq!(pictures_dir_in(Some(dirs), home), PathBuf::from("/home/a/Ảnh"));
        assert_eq!(pictures_dir_in(Some("XDG_PICTURES_DIR=\"/data/img\"\n"), home), PathBuf::from("/data/img"));
        assert_eq!(pictures_dir_in(Some("XDG_PICTURES_DIR=\"$HOME/\"\n"), home), PathBuf::from("/home/a/Pictures"), "đã tắt");
        assert_eq!(pictures_dir_in(None, home), PathBuf::from("/home/a/Pictures"));
    }

    #[test]
    fn old_app_dir_is_renamed_once() {
        let base = std::env::temp_dir().join(format!("tre-xdg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join(OLD_APP_DIR)).unwrap();
        std::fs::write(base.join(OLD_APP_DIR).join("autostart"), "cmd\n").unwrap();
        let dir = app_dir_in(&base);
        assert_eq!(dir, base.join(APP_DIR));
        assert_eq!(std::fs::read_to_string(dir.join("autostart")).unwrap(), "cmd\n");
        assert!(!base.join(OLD_APP_DIR).exists());
        // Đã có thư mục mới: thư mục cũ (tạo lại) để nguyên.
        std::fs::create_dir_all(base.join(OLD_APP_DIR)).unwrap();
        app_dir_in(&base);
        assert!(base.join(OLD_APP_DIR).exists() && dir.join("autostart").exists());
        // Không có gì: không tạo thư mục nào (người gọi tự tạo khi cần ghi).
        let empty = base.join("trong");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(!app_dir_in(&empty).exists());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
