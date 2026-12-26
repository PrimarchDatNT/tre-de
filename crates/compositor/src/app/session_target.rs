#![cfg(target_os = "linux")]
//! Target systemd --user của phiên (`packaging/tre-session.target`): kéo theo
//! `graphical-session.target` như Plasma, sway, niri. Thiếu nó thì dịch vụ người dùng
//! `WantedBy=graphical-session.target` (vd dịch vụ chèn font cho Slack) không chạy trong phiên TRE.
//!
//! Systemd --user, và target này, là của chung mọi phiên của một người dùng (TRE ở hai TTY), nên chỉ
//! phiên TRE cuối cùng mới được tắt nó: mỗi phiên giữ một khoá chung ([`SessionLock`]) tới lúc thoát.
//! `packaging/tre-session` hỏi cùng khoá đó trước khi tắt target còn sót từ phiên bị sập.

use std::fs::File;
use std::path::Path;

const TARGET: &str = "tre-session.target";
/// Trong `$XDG_RUNTIME_DIR`; `packaging/tre-session` dùng cùng tên.
const LOCK_FILE: &str = "tre-session.lock";

/// Khoá chung (flock) của các phiên TRE trên phần cứng đang chạy. Phiên sập thì kernel tự nhả.
pub struct SessionLock(File);

impl SessionLock {
    pub fn take() -> Option<Self> {
        Self::take_in(Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?))
    }

    fn take_in(dir: &Path) -> Option<Self> {
        let file = File::options().create(true).truncate(false).write(true).open(dir.join(LOCK_FILE)).ok()?;
        file.lock_shared().ok()?;
        Some(Self(file))
    }

    /// Không phiên nào khác còn giữ khoá. Đúng thì khoá thành khoá riêng: phiên mở đúng lúc này chờ
    /// (`take`) tới khi khoá được nhả.
    fn is_last(&self) -> bool {
        self.0.unlock().is_ok() && self.0.try_lock().is_ok()
    }
}

/// Lệnh `sh` lúc vào phiên: chuyển biến môi trường cho dbus/systemd (`$0`:
/// dbus-update-activation-environment, `$@`: tên các biến) rồi mới bật target, để dịch vụ mở app
/// trong đúng phiên này.
///
/// Phiên trước vừa sập hay vừa thoát thì dịch vụ của nó có thể còn đang dừng. Bật target ngay lúc đó
/// là systemd huỷ các lệnh dừng còn chờ, dịch vụ đó chạy tiếp với biến của phiên cũ: `--job-mode=fail`
/// không huỷ gì mà báo lỗi, thử lại tới khi dừng xong. Quá 30 giây thì bật luôn. Người dùng đăng xuất
/// trong lúc chờ (không phiên nào còn giữ khoá) thì thôi, không bật target cho phiên đã hết.
pub fn start_script() -> String {
    format!(
        "\"$0\" --systemd \"$@\" || exit; \
         i=0; until flock -n \"$XDG_RUNTIME_DIR/{LOCK_FILE}\" true; do \
         systemctl --user start --no-block --job-mode=fail {TARGET} 2>/dev/null && exit; \
         i=$((i+1)); [ $i -ge 100 ] && exec systemctl --user start --no-block {TARGET}; sleep 0.3; done"
    )
}

/// Phiên kết thúc: tắt target, trừ khi còn phiên TRE khác; `graphical-session.target` và dịch vụ gắn
/// với nó (portal, dịch vụ của người dùng) dừng theo. `--no-block`: chỉ xếp việc cho systemd, đăng
/// xuất không chờ dịch vụ dừng. Phiên sập thì `tre-session` tắt target cũ ở lần vào sau. Trả về
/// `true` nếu đây là phiên TRE cuối cùng (đã tắt target).
pub fn stop(lock: Option<SessionLock>) -> bool {
    if lock.as_ref().is_some_and(|l| !l.is_last()) {
        eprintln!("Còn phiên TRE khác đang chạy: để nguyên {TARGET}.");
        return false;
    }
    let stopped = std::process::Command::new("systemctl")
        .args(["--user", "stop", "--no-block", TARGET])
        .stdin(std::process::Stdio::null())
        .status();
    if let Err(e) = stopped {
        eprintln!("Không tắt được {TARGET}: {e}");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_session_stops_the_target() {
        let dir = std::env::temp_dir().join(format!("tre-session-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = SessionLock::take_in(&dir).unwrap();
        let second = SessionLock::take_in(&dir).unwrap();
        assert!(!second.is_last(), "phiên đầu còn chạy");
        drop(second);
        assert!(first.is_last());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
