#![cfg(target_os = "linux")]
//! Trình quản lý tiến trình (`tre-taskman`) chạy chờ sẵn từ lúc vào phiên.
//!
//! Mở một chương trình lúc RAM và swap đã hết thì có khi không bao giờ xong: kernel vứt code của nó
//! khỏi RAM trước khi nó kịp chạy tới (đo 25-12-2026 trong một cgroup cạn RAM: 2.423 lần đọc lại từ ổ,
//! 20 giây chưa hiện cửa sổ). Mà đó đúng là lúc cần nó. Nên bản chạy chờ đã nạp font, nối vào compositor,
//! vẽ thử một khung và khoá hết trong RAM; bấm Ctrl+Shift+Esc chỉ gửi một byte qua stdin của nó.

use std::process::Command;

use crate::ports::ProcessLauncher;
use crate::services::standby::Standby;

#[derive(Default)]
pub struct Taskman {
    /// Bản chạy chờ: mỗi byte là một lần "hiện cửa sổ".
    standby: Standby,
}

impl Taskman {
    /// Mở bản chạy chờ, chưa hiện cửa sổ (lúc vào phiên). Phím tắt bấm trước đó đã mở một bản thì thôi: mở nữa
    /// là đóng ống của bản đang hiện, cửa sổ của nó tự tắt.
    pub fn start(&mut self, launcher: &mut dyn ProcessLauncher) {
        if self.standby.started() {
            return;
        }
        self.spawn(launcher, &["--standby"]);
    }

    /// Hiện cửa sổ: báo bản đang chờ; không có (chạy lồng, hay nó đã bị kết thúc) thì mở bản mới, hiện luôn
    /// và ở lại chờ các lần sau.
    pub fn show(&mut self, launcher: &mut dyn ProcessLauncher) {
        if self.standby.wake(launcher) {
            return;
        }
        self.spawn(launcher, &["--standby", "--show"]);
    }

    fn spawn(&mut self, launcher: &mut dyn ProcessLauncher, args: &[&str]) {
        let mut cmd = Command::new("tre-taskman");
        cmd.args(args);
        self.standby.open(launcher, cmd, "Không mở được trình quản lý tiến trình (tre-taskman)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fake::FakeLauncher;

    /// Bản đang chạy giữ đầu đọc stdin của nó.
    fn alive() -> FakeLauncher {
        FakeLauncher { keep: true, ..Default::default() }
    }

    #[test]
    fn a_waiting_task_manager_is_woken_not_started_again() {
        let mut fake = alive();
        let mut taskman = Taskman::default();
        taskman.start(&mut fake);
        taskman.show(&mut fake);
        taskman.show(&mut fake);
        assert_eq!(fake.spawned.len(), 1, "bản đang chờ còn sống: không mở thêm");
    }

    #[test]
    fn one_opened_before_autostart_keeps_running() {
        let mut fake = alive();
        let mut taskman = Taskman::default();
        taskman.show(&mut fake);
        taskman.start(&mut fake);
        assert_eq!(fake.spawned.len(), 1);
    }

    /// Bấm phím tắt trong lúc bản chờ còn đang được mở (luồng mở chương trình bận): không mở thêm.
    #[test]
    fn a_press_before_it_has_started_waits_in_the_pipe() {
        let mut fake = FakeLauncher { hold: true, keep: true, ..Default::default() };
        let mut taskman = Taskman::default();
        taskman.start(&mut fake);
        taskman.show(&mut fake);
        fake.run_held();
        assert_eq!(fake.spawned.len(), 1);
    }

    #[test]
    fn a_dead_task_manager_is_replaced_and_shown() {
        let mut fake = alive();
        let mut taskman = Taskman::default();
        taskman.start(&mut fake);
        assert_eq!(fake.spawned[0].program, "tre-taskman");
        assert_eq!(fake.spawned[0].args, ["--standby"], "lúc vào phiên chưa hiện cửa sổ");
        // Đã thoát mà ống vẫn ghi được (tiến trình khác còn giữ bản sao đầu đọc).
        fake.exited.insert(1001);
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
