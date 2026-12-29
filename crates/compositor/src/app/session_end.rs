#![cfg(target_os = "linux")]
//! Phiên TRE kết thúc thật khi compositor thoát (đăng xuất, `quit`).
//!
//! 1. Dừng mọi thứ TRE đã mở mà còn sống. App tự khởi động như at-spi-bus-launcher, app mở từ thanh bar,
//!    tiến trình chạy nền mở trong terminal của TRE nằm chung scope của phiên logind
//!    (`session-N.scope`). Trên Debian (`KillUserProcesses=no`) chúng sống tiếp, nên phiên đứng mãi ở
//!    "closing". user manager của người dùng (tre-portal, dịch vụ của Evolution, `XDG_CURRENT_DESKTOP=TRE`
//!    trong môi trường của nó) cũng sống tới lần đăng nhập sau. Compositor gửi SIGTERM cho mọi tiến
//!    trình của người dùng trong scope đó, trừ chính nó, tổ tiên của nó (màn hình đăng nhập, shell TTY
//!    khi chạy tay) và tiến trình có trước nó (đã chạy trong phiên TTY trước khi mở TRE). Sau
//!    [`GRACE`] thì SIGKILL tiến trình còn sót. Giống `KillUserProcesses=yes`, chỉ cho phiên TRE.
//! 2. Bỏ các biến chỉ của TRE khỏi môi trường của systemd --user và D-Bus (`FREETYPE_PROPERTIES`,
//!    `FONTCONFIG_FILE`, socket IPC). user manager còn sống thêm vài giây sau phiên cuối
//!    (UserStopDelaySec) hay suốt khi còn phiên khác, nên phiên GNOME, XFCE mở ngay sau đó không thừa
//!    hưởng thiết lập chữ và terminal (PATH) của TRE. dbus-daemon không bỏ được biến, nên đặt giá trị trung tính.
//!
//! Chỉ chạy cho phiên thật trên phần cứng (không phải màn hình đăng nhập, không chạy lồng).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::domain::font_settings;

/// Chờ chừng này sau SIGTERM rồi mới SIGKILL (logind chờ 90 giây; app thoát gọn trong vài trăm ms).
const GRACE: Duration = Duration::from_secs(2);

/// Phiên kết thúc: dừng tiến trình còn sót; `last` (không còn phiên TRE nào khác của người dùng) thì bỏ
/// cả biến của TRE khỏi môi trường systemd / D-Bus (phiên TRE kia còn cần chúng).
pub fn finish(last: bool) {
    if last {
        clear_activation_env();
    }
    // fcitx5, xwayland-satellite nằm ở scope riêng (`services::swapless`), ngoài scope của phiên.
    #[cfg(target_os = "linux")]
    run("systemctl", &["--user", "stop", "--no-block", &crate::services::swapless::units_of_this_session()]);
    stop_leftovers();
}

/// Biến chỉ của TRE (tên, giá trị trung tính cho dbus-daemon), nếu chính TRE đã đặt. Tên desktop
/// (`TRE`) cũng bỏ: GNOME đặt lại của nó lúc vào phiên, XFCE không đặt, nên không bỏ thì app D-Bus của
/// phiên XFCE mở ngay sau đó thấy `XDG_CURRENT_DESKTOP=TRE`. Phiên Plasma, GNOME chạy song song ở TTY khác
/// đã đặt tên của nó (`user_env`, môi trường đang có của systemd --user) thì để nguyên.
fn tre_only_vars(user_env: Option<&str>) -> Vec<(&'static str, String)> {
    let mut vars = vec![(ipc::ENV, String::new())];
    for name in ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP"] {
        if std::env::var(name).is_ok_and(|v| v == platform::desktop_entry::DESKTOP) && still_ours(user_env, name) {
            vars.push((name, String::new()));
        }
    }
    if std::env::var(font_settings::FREETYPE_ENV).is_ok_and(|v| v == font_settings::FREETYPE_DEFAULT) {
        vars.push((font_settings::FREETYPE_ENV, String::new()));
    }
    let session_conf = platform::xdg::app_runtime_dir().map(|d| d.join(font_settings::SESSION_FONTCONFIG));
    if std::env::var_os(font_settings::FONTCONFIG_ENV).is_some_and(|v| session_conf.is_some_and(|c| c.as_os_str() == v)) {
        vars.push((font_settings::FONTCONFIG_ENV, font_settings::SYSTEM_FONTCONFIG.to_owned()));
    }
    vars
}

/// Tên desktop `name` trong môi trường của systemd --user (`systemctl --user show-environment`) còn là của
/// TRE. Không đọc được thì coi như còn.
fn still_ours(user_env: Option<&str>, name: &str) -> bool {
    user_env.is_none_or(|env| env.lines().any(|l| l.split_once('=') == Some((name, platform::desktop_entry::DESKTOP))))
}

/// Bỏ biến của TRE khỏi môi trường kích hoạt của dbus-daemon (giá trị trung tính) rồi của systemd.
fn clear_activation_env() {
    let user_env = std::process::Command::new("timeout")
        .args(["2", "systemctl", "--user", "show-environment"])
        .stdin(std::process::Stdio::null())
        .output();
    let user_env = user_env.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let vars = tre_only_vars(user_env.as_deref());
    let neutral: Vec<String> = vars.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let names: Vec<&str> = vars.iter().map(|(k, _)| *k).collect();
    run("dbus-update-activation-environment", &neutral.iter().map(String::as_str).collect::<Vec<_>>());
    run("systemctl", &[&["--user", "unset-environment"][..], &names].concat());
    if let Some(path) = user_env.as_deref().and_then(super::session_target::path_without_ours) {
        run("systemctl", &["--user", "set-environment", &path]);
    }
}

/// Chạy một lệnh ngắn, chờ tối đa 2 giây (bus đang đóng thì thôi).
fn run(program: &str, args: &[&str]) {
    let Some(path) = platform::path::find_in_path(program) else { return };
    let child = std::process::Command::new("timeout").arg("2").arg(path).args(args).stdin(std::process::Stdio::null()).status();
    if let Err(e) = child {
        eprintln!("Không chạy được {program}: {e}");
    }
}

/// Dừng tiến trình còn sót trong scope của phiên (xem đầu module).
fn stop_leftovers() {
    let Some(scope) = std::fs::read_to_string("/proc/self/cgroup").ok().as_deref().and_then(session_scope) else {
        return; // không nằm trong một phiên logind (chạy dưới systemd, container…)
    };
    let Ok(procs) = std::fs::read_to_string(Path::new("/sys/fs/cgroup").join(scope.trim_start_matches('/')).join("cgroup.procs")) else {
        return;
    };
    let me = std::process::id() as i32;
    let ancestors = ancestors_of(me);
    let since = start_time(me).unwrap_or(0);
    let uid = unsafe { libc::getuid() };
    let pids = leftovers(&procs, me, &ancestors, |pid| start_time(pid).is_some_and(|t| t >= since) && owner(pid) == Some(uid));
    if pids.is_empty() {
        return;
    }
    eprintln!("Phiên kết thúc: dừng {} tiến trình còn sót trong {scope}.", pids.len());
    for &pid in &pids {
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let deadline = Instant::now() + GRACE;
    while Instant::now() < deadline && pids.iter().any(|&p| alive(p)) {
        std::thread::sleep(Duration::from_millis(50));
    }
    for &pid in pids.iter().filter(|&&p| alive(p)) {
        eprintln!("Tiến trình {pid} không thoát sau {} giây: SIGKILL.", GRACE.as_secs());
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

/// Scope của phiên logind trong `/proc/self/cgroup` (cgroup v2: dòng `0::/user.slice/…/session-3.scope`).
fn session_scope(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?.trim();
    let last = path.rsplit('/').next()?;
    (last.starts_with("session-") && last.ends_with(".scope")).then(|| path.to_owned())
}

/// PID trong `procs` (nội dung `cgroup.procs`) cần dừng: trừ `me`, tổ tiên của nó, và tiến trình
/// `ours` nói không phải của phiên TRE (có trước compositor, của người dùng khác).
fn leftovers(procs: &str, me: i32, ancestors: &[i32], ours: impl Fn(i32) -> bool) -> Vec<i32> {
    procs.lines().filter_map(|l| l.trim().parse().ok()).filter(|&p| p != me && !ancestors.contains(&p) && ours(p)).collect()
}

/// Cha, ông… của `pid` (tới PID 1).
fn ancestors_of(pid: i32) -> Vec<i32> {
    let mut out = Vec::new();
    let mut cur = pid;
    while let Some(parent) = stat_field(cur, 4).and_then(|v| v.parse::<i32>().ok()).filter(|&p| p > 1 && !out.contains(&p)) {
        out.push(parent);
        cur = parent;
    }
    out
}

/// Lúc tiến trình bắt đầu (tick kể từ lúc khởi động máy, trường 22 của `/proc/PID/stat`).
fn start_time(pid: i32) -> Option<u64> {
    stat_field(pid, 22)?.parse().ok()
}

/// Trường thứ `n` (đếm từ 1) của `/proc/PID/stat`. Tên chương trình (trường 2) có thể chứa dấu cách:
/// tách từ sau dấu `)` cuối.
fn stat_field(pid: i32, n: usize) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat_field_of(&text, n)
}

fn stat_field_of(text: &str, n: usize) -> Option<String> {
    let rest = &text[text.rfind(')')? + 1..];
    rest.split_whitespace().nth(n.checked_sub(3)?).map(str::to_owned)
}

/// UID thật của tiến trình.
fn owner(pid: i32) -> Option<u32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    text.lines().find_map(|l| l.strip_prefix("Uid:"))?.split_whitespace().next()?.parse().ok()
}

/// Tiến trình còn sống (và chưa thành zombie chờ cha dọn).
fn alive(pid: i32) -> bool {
    stat_field(pid, 3).is_some_and(|state| state != "Z" && state != "X")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_logind_session_scopes() {
        assert_eq!(session_scope("0::/user.slice/user-1000.slice/session-3.scope\n").as_deref(), Some("/user.slice/user-1000.slice/session-3.scope"));
        assert_eq!(session_scope("0::/user.slice/user-1000.slice/user@1000.service/app.slice/tre.scope\n"), None);
        assert_eq!(session_scope("12:pids:/\n0::/\n"), None);
    }

    #[test]
    fn another_desktops_name_is_left_alone() {
        let tre = "HOME=/home/a\nXDG_CURRENT_DESKTOP=TRE\nXDG_SESSION_DESKTOP=TRE\n";
        assert!(still_ours(Some(tre), "XDG_CURRENT_DESKTOP"));
        assert!(!still_ours(Some("XDG_CURRENT_DESKTOP=KDE\nXDG_SESSION_DESKTOP=TRE\n"), "XDG_CURRENT_DESKTOP"));
        assert!(!still_ours(Some("HOME=/home/a\n"), "XDG_CURRENT_DESKTOP"));
        assert!(still_ours(None, "XDG_CURRENT_DESKTOP"), "không hỏi được systemd: bỏ như cũ");
    }

    #[test]
    fn leftovers_skip_self_ancestors_and_older_processes() {
        let procs = "10\n20\n30\n40\nabc\n";
        let ours = |p: i32| p != 40; // 40: có trước compositor
        assert_eq!(leftovers(procs, 20, &[10], ours), [30]);
    }

    #[test]
    fn stat_fields_after_the_command_name() {
        let stat = "1234 (tre bar) S 77 1234 1234 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 1 0 98765 0 0";
        assert_eq!(stat_field_of(stat, 3).as_deref(), Some("S"));
        assert_eq!(stat_field_of(stat, 4).as_deref(), Some("77"));
        assert_eq!(stat_field_of(stat, 22).as_deref(), Some("98765"));
        let me = std::process::id() as i32;
        assert!(start_time(me).is_some() && alive(me));
        assert!(ancestors_of(me).iter().all(|&p| p > 1));
    }
}
