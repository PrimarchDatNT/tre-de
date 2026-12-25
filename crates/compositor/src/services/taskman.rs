#![cfg(target_os = "linux")]
//! Trình quản lý tiến trình (`tre-taskman`) chạy chờ sẵn từ lúc vào phiên.
//!
//! Mở một chương trình lúc RAM và swap đã hết thì có khi không bao giờ xong: kernel vứt code của nó
//! khỏi RAM trước khi nó kịp chạy tới (đo 25-12-2026 trong một cgroup cạn RAM: 2.423 lần đọc lại từ ổ,
//! 20 giây chưa hiện cửa sổ). Mà đó đúng là lúc cần nó. Nên bản chạy chờ đã nạp font, nối vào compositor,
//! vẽ thử một khung và khoá hết trong RAM; bấm Ctrl+Shift+Esc chỉ gửi một byte qua stdin của nó.

use std::io::{PipeWriter, Write};
use std::process::Command;

use crate::ports::ProcessLauncher;

#[derive(Default)]
pub struct Taskman {
    /// Đầu ghi vào stdin của bản chạy chờ: mỗi byte là một lần "hiện cửa sổ". Compositor thoát thì ống
    /// đóng, nó thoát theo; nó chết thì ghi báo lỗi (EPIPE).
    wake: Option<PipeWriter>,
}

impl Taskman {
    /// Mở bản chạy chờ, chưa hiện cửa sổ (lúc vào phiên). Phím tắt bấm trước đó đã mở một bản thì thôi: mở nữa
    /// là đóng ống của bản đang hiện, cửa sổ của nó tự tắt.
    pub fn start(&mut self, launcher: &mut dyn ProcessLauncher) {
        if self.wake.is_some() {
            return;
        }
        self.spawn(launcher, &["--standby"]);
    }

    /// Hiện cửa sổ: báo bản đang chờ; không có (chạy lồng, hay nó đã bị kết thúc) thì mở bản mới, hiện luôn
    /// và ở lại chờ các lần sau.
    pub fn show(&mut self, launcher: &mut dyn ProcessLauncher) {
        if self.wake.as_mut().is_some_and(|w| w.write_all(b"\n").is_ok()) {
            return;
        }
        self.spawn(launcher, &["--standby", "--show"]);
    }

    fn spawn(&mut self, launcher: &mut dyn ProcessLauncher, args: &[&str]) {
        let opened = std::io::pipe().and_then(|(stdin, wake)| {
            launcher.spawn(Command::new("tre-taskman").args(args).stdin(stdin))?;
            Ok(wake)
        });
        match opened {
            Ok(wake) => self.wake = Some(wake),
            Err(e) => eprintln!("Không mở được trình quản lý tiến trình (tre-taskman): {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;
    use crate::ports::fake::FakeLauncher;

    #[test]
    fn a_waiting_task_manager_is_woken_not_started_again() {
        let mut fake = FakeLauncher::default();
        let (mut stdin, wake) = std::io::pipe().unwrap();
        let mut taskman = Taskman { wake: Some(wake) };
        taskman.show(&mut fake);
        taskman.show(&mut fake);
        assert!(fake.spawned.is_empty(), "bản đang chờ còn sống: không mở thêm");
        drop(taskman);
        let mut got = Vec::new();
        stdin.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"\n\n", "mỗi lần bấm một byte, rồi ống đóng khi compositor thoát");
    }

    /// Giữ lại cả lệnh (kèm đầu đọc stdin của nó), như một chương trình con còn sống.
    #[derive(Default)]
    struct Alive(Vec<Command>);

    impl ProcessLauncher for Alive {
        fn spawn(&mut self, cmd: &mut Command) -> std::io::Result<u32> {
            self.0.push(std::mem::replace(cmd, Command::new("")));
            Ok(1)
        }
        fn has_exited(&mut self, _: u32) -> bool {
            false
        }
        fn reap(&mut self) {}
    }

    #[test]
    fn the_one_started_at_login_answers_the_shortcut() {
        let mut launcher = Alive::default();
        let mut taskman = Taskman::default();
        taskman.start(&mut launcher);
        taskman.show(&mut launcher);
        assert_eq!(launcher.0.len(), 1);
    }

    #[test]
    fn one_opened_before_autostart_keeps_running() {
        let mut launcher = Alive::default();
        let mut taskman = Taskman::default();
        taskman.show(&mut launcher);
        taskman.start(&mut launcher);
        assert_eq!(launcher.0.len(), 1);
    }

    #[test]
    fn a_dead_task_manager_is_replaced_and_shown() {
        // FakeLauncher không giữ stdin của lệnh: ống đóng ngay, như khi tre-taskman đã chết.
        let mut fake = FakeLauncher::default();
        let mut taskman = Taskman::default();
        taskman.start(&mut fake);
        assert_eq!(fake.spawned[0].program, "tre-taskman");
        assert_eq!(fake.spawned[0].args, ["--standby"], "lúc vào phiên chưa hiện cửa sổ");
        taskman.show(&mut fake);
        assert_eq!(fake.spawned.len(), 2);
        assert_eq!(fake.spawned[1].args, ["--standby", "--show"]);
    }

    #[test]
    fn a_missing_program_is_tried_again_next_time() {
        let mut fake = FakeLauncher::default();
        fake.missing.insert("tre-taskman".into());
        let mut taskman = Taskman::default();
        taskman.start(&mut fake);
        fake.missing.clear();
        taskman.show(&mut fake);
        assert_eq!(fake.spawned.len(), 1);
    }
}
