#![cfg(target_os = "linux")]
//! fcitx5 và xwayland-satellite không ra swap: gõ phím đi qua fcitx5, app X11 đi qua satellite và Xwayland,
//! trang của chúng nằm trong swap là phải chờ ổ đĩa. Chỉ khi chạy trên phần cứng ([`enable`]).
//!
//! - Mở chúng trong một scope riêng của systemd --user với `MemorySwapMax=0`: đặt từ lúc mở, vì chuyển tiến
//!   trình sang cgroup khác sau đó thì bộ nhớ cũ vẫn tính cho cgroup cũ. `PartOf=tre-session.target` và
//!   `app::session_end` dừng scope khi đăng xuất (chúng không còn nằm trong scope của phiên logind).
//! - Sau [`SETTLE`], giữ code của chúng trong RAM (`platform::memlock::hold`).

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use platform::memlock::{FileSpan, code_of, hold};

/// Chờ chương trình nạp xong thư viện của nó rồi mới giữ code.
const SETTLE: Duration = Duration::from_secs(10);

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Phiên thật trên phần cứng: bật.
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

/// Tên scope, không trùng giữa các lần mở: `tre-<pid compositor>-<thứ tự>-<name>`.
fn unit(name: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("tre-{}-{}-{name}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Mọi scope phiên này đã mở (mẫu cho `systemctl --user stop`).
pub fn units_of_this_session() -> String {
    format!("tre-{}-*.scope", std::process::id())
}

/// `systemd-run … --` đứng trước lệnh mở chương trình `name`; rỗng (mở thẳng) nếu không chạy trên phần
/// cứng, không có hay không chạy được systemd-run. Chạy thử và chờ: chỉ gọi trong một việc của
/// `ProcessLauncher`.
pub fn prefix(name: &str) -> Vec<String> {
    if !ENABLED.load(Ordering::Relaxed) {
        return Vec::new();
    }
    usable(|| scope_command(&unit(name)), succeeds)
}

fn scope_command(unit: &str) -> Vec<String> {
    let unit = format!("--unit={unit}");
    ["systemd-run", "--user", "--scope", "-q", "--collect", &unit, "-p", "MemorySwapMax=0", "-p", "PartOf=tre-session.target", "--"]
        .map(String::from)
        .into()
}

/// Lệnh do `command` dựng, nếu `probe` chạy được nó với `true`. Mỗi lần dựng một tên scope: scope của lần
/// thử có thể chưa được dọn khi mở thật.
fn usable(command: impl Fn() -> Vec<String>, probe: impl FnOnce(&[String]) -> bool) -> Vec<String> {
    let mut trial = command();
    trial.push("true".into());
    if probe(&trial) {
        return command();
    }
    eprintln!("Không chạy được systemd-run: mở thẳng, chương trình có thể bị đẩy ra swap.");
    Vec::new()
}

/// Tối đa 5 giây: user manager không trả lời thì không giữ các việc mở chương trình khác.
fn succeeds(argv: &[String]) -> bool {
    Command::new("timeout")
        .arg("5")
        .args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Sau [`SETTLE`], giữ code của tiến trình `pid` và các con của nó (Xwayland của satellite) trong RAM.
pub fn hold_later(pid: u32) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("hold-code".into()).spawn(move || {
        std::thread::sleep(SETTLE);
        let bytes = hold(code_with_children(pid));
        if bytes > 0 {
            eprintln!("Giữ thêm {:.1} MB code của tiến trình {pid} trong RAM.", bytes as f64 / (1 << 20) as f64);
        }
    });
    if let Err(e) = spawned {
        eprintln!("Không giữ được code của tiến trình {pid}: {e}");
    }
}

fn code_with_children(pid: u32) -> Vec<FileSpan> {
    let mut spans = code_of(pid);
    let tasks = std::fs::read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten();
    for task in tasks {
        let children = std::fs::read_to_string(task.path().join("children")).unwrap_or_default();
        spans.extend(children.split_whitespace().filter_map(|c| c.parse().ok()).flat_map(code_of));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scope_has_no_swap_and_is_stopped_with_the_session() {
        let prefix = usable(|| scope_command(&unit("fcitx5")), |trial| {
            assert_eq!(trial.last().map(String::as_str), Some("true"));
            true
        });
        assert_eq!(prefix[0], "systemd-run");
        assert_eq!(prefix.last().map(String::as_str), Some("--"));
        for wanted in ["--scope", "--collect", "MemorySwapMax=0", "PartOf=tre-session.target"] {
            assert!(prefix.iter().any(|a| a == wanted), "{wanted}");
        }
        // Mẫu lúc đăng xuất khớp tên scope đã mở.
        let pattern = units_of_this_session();
        let (head, tail) = pattern.split_once('*').unwrap();
        let name = prefix.iter().find_map(|a| a.strip_prefix("--unit=")).unwrap();
        assert!(format!("{name}{tail}").starts_with(head), "{name} {pattern}");
        assert!(usable(|| scope_command("x"), |_| false).is_empty(), "không chạy được thì mở thẳng");
        assert_ne!(unit("a"), unit("a"));
    }

    #[test]
    fn code_of_the_children_is_held_too() {
        let mut child = Command::new("sh").args(["-c", "sleep 5; true"]).spawn().unwrap();
        let sleeping = |spans: &[FileSpan]| spans.iter().any(|s| s.path.ends_with("/sleep") || s.path.ends_with("/coreutils"));
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !sleeping(&code_with_children(child.id())) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let spans = code_with_children(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert!(sleeping(&spans), "{spans:?}");
    }
}
