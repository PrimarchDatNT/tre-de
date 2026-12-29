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
/// Thư mục có `xdg-terminal-exec` của TRE; `packaging/tre-session` đưa nó lên đầu PATH của phiên nếu máy có tre-term.
const BIN_DIR: &str = "/usr/lib/tre/bin";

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
///
/// PATH của systemd giữ nguyên, chỉ thêm [`BIN_DIR`] lên đầu nếu phiên có nó: thông báo "có bản mới" của
/// Cachy-Update đến từ một timer của systemd, bấm vào thì mở terminal qua GLib.
pub fn start_script() -> String {
    format!(
        "\"$0\" --systemd \"$@\" || exit; \
         case $PATH in {BIN_DIR}:*) p=$(systemctl --user show-environment | sed -n 's/^PATH=//p'); \
         case $p in ''|'$'*|{BIN_DIR}:*) ;; *) systemctl --user set-environment \"PATH={BIN_DIR}:$p\";; esac;; esac; \
         i=0; until flock -n \"$XDG_RUNTIME_DIR/{LOCK_FILE}\" true; do \
         systemctl --user start --no-block --job-mode=fail {TARGET} 2>/dev/null && exit; \
         i=$((i+1)); [ $i -ge 100 ] && exec systemctl --user start --no-block {TARGET}; sleep 0.3; done"
    )
}

/// `PATH=…` để đặt lại cho systemd --user (môi trường `user_env`) khi phiên kết thúc: bỏ [`BIN_DIR`] mà
/// [`start_script`] đã thêm, giữ nguyên phần còn lại (có thể là PATH của phiên Plasma ở TTY khác). `None`: không
/// có gì để bỏ.
pub fn path_without_ours(user_env: &str) -> Option<String> {
    let rest = user_env.lines().find_map(|l| l.strip_prefix("PATH=")?.strip_prefix(BIN_DIR)?.strip_prefix(':'))?;
    Some(format!("PATH={rest}"))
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
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    /// Thư mục tạm có chương trình giả `name` với nội dung `body` (sh).
    fn fake_bin(name: &str, body: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tre-fake-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(dir.join(name), PermissionsExt::from_mode(0o755)).unwrap();
        dir
    }

    #[test]
    fn terminal_dir_is_added_to_the_systemd_path_and_only_it_is_removed() {
        let dir = fake_bin("systemctl", "[ \"$2\" = show-environment ] && echo \"PATH=$FAKE\" || echo \"$@\"");
        let run = |session: &str, fake: &str| {
            let mut sh = Command::new("sh");
            sh.args(["-c", &start_script(), "true"]).env("XDG_RUNTIME_DIR", &dir).env("FAKE", fake);
            sh.env("PATH", format!("{session}{}:/usr/bin:/bin", dir.display()));
            String::from_utf8(sh.output().unwrap().stdout).unwrap()
        };
        assert_eq!(run("/usr/lib/tre/bin:", "/usr/bin"), "--user set-environment PATH=/usr/lib/tre/bin:/usr/bin\n");
        assert_eq!(run("/usr/lib/tre/bin:", "/usr/lib/tre/bin:/usr/bin"), "", "phiên trước sập, còn nguyên");
        assert_eq!(run("", "/usr/bin"), "", "máy không có tre-term");
        std::fs::remove_dir_all(&dir).unwrap();

        let plasma = "HOME=/h\nPATH=/usr/lib/tre/bin:/home/a/bin:/usr/bin\nX=1";
        assert_eq!(path_without_ours(plasma).as_deref(), Some("PATH=/home/a/bin:/usr/bin"), "PATH của Plasma còn nguyên");
        assert_eq!(path_without_ours("PATH=/home/a/bin:/usr/bin"), None);
    }

    /// `packaging/xdg-terminal-exec`: tre-term trong phiên TRE, terminal khác ngoài phiên TRE.
    #[test]
    fn xdg_terminal_exec_opens_tre_term_only_in_tre() {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../packaging/xdg-terminal-exec");
        let dir = fake_bin("tre-term", "printf '[%s]' tre \"$@\"");
        std::fs::write(dir.join("xdg-terminal-exec"), "#!/bin/sh\nprintf '[%s]' khac \"$@\"\n").unwrap();
        std::fs::set_permissions(dir.join("xdg-terminal-exec"), PermissionsExt::from_mode(0o755)).unwrap();
        let run = |desktop: &str, args: &[&str]| {
            let mut sh = Command::new("sh");
            sh.arg(script).args(args).current_dir("/").env("XDG_CURRENT_DESKTOP", desktop);
            sh.env("PATH", format!("/usr/lib/tre/bin:{}:/usr/lib/tre/bin:/usr/bin:/bin", dir.display()));
            String::from_utf8(sh.output().unwrap().stdout).unwrap()
        };
        assert_eq!(run("TRE", &["echo", "a b", "--title=x"]), "[tre][-d][/][-e][echo][a b][--title=x]", "tham số của lệnh giữ nguyên");
        assert_eq!(run("TRE", &["--app-id=a", "--dir=/tmp", "--title=Cập nhật", "--", "arch-update"]), "[tre][-d][/tmp][-T][Cập nhật][-e][arch-update]");
        assert_eq!(run("TRE", &[]), "[tre][-d][/]");
        assert_eq!(run("KDE", &["echo", "a b"]), "[khac][echo][a b]", "bỏ thư mục của TRE khỏi PATH, không gọi lại chính nó");
        std::fs::rename(dir.join("xdg-terminal-exec"), dir.join("ghostty")).unwrap();
        if !std::path::Path::new("/usr/bin/xdg-terminal-exec").exists() {
            assert_eq!(run("KDE", &["echo", "a b"]), "[khac][-e][echo][a b]");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
