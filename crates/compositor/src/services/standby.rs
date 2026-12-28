#![cfg(target_os = "linux")]
//! Chương trình chạy chờ sẵn (`--standby`: trình quản lý tiến trình, màn khoá), đánh thức bằng một byte
//! qua stdin của nó. Compositor thoát thì ống đóng, nó thoát theo.

use std::io::{PipeWriter, Write};
use std::process::Command;

use crate::ports::{JobId, JobState, ProcessLauncher, opening};

#[derive(Default)]
pub struct Standby {
    /// Đầu ghi vào stdin của bản đang chạy chờ.
    wake: Option<PipeWriter>,
    /// Việc đã mở bản đó.
    job: Option<JobId>,
}

impl Standby {
    /// Đã mở một bản (chưa biết còn sống không).
    pub fn started(&self) -> bool {
        self.wake.is_some()
    }

    /// Gửi một byte cho bản đang chờ. `false`: chưa mở, hay nó đã chết. Hỏi cả tiến trình chứ không chỉ chờ EPIPE:
    /// một chương trình khác đang mở dở (fork rồi, chưa exec) có thể còn giữ bản sao đầu đọc của ống.
    pub fn wake(&mut self, launcher: &mut dyn ProcessLauncher) -> bool {
        !self.exited(launcher) && self.wake.as_mut().is_some_and(|w| w.write_all(b"\n").is_ok())
    }

    /// Bản đã mở không còn chạy (hay mở không được).
    pub fn exited(&self, launcher: &mut dyn ProcessLauncher) -> bool {
        self.job.is_none_or(|job| launcher.state(job) != JobState::Running)
    }

    /// Mở bản mới, đóng ống của bản cũ (nó thấy stdin đóng thì thoát). Byte gửi trước khi nó kịp chạy nằm
    /// chờ trong ống.
    pub fn open(&mut self, launcher: &mut dyn ProcessLauncher, mut cmd: Command, what: &'static str) {
        match std::io::pipe() {
            Ok((stdin, wake)) => {
                cmd.stdin(stdin);
                self.job = Some(launcher.run_standby(opening(cmd, what)));
                self.wake = Some(wake);
            }
            Err(e) => eprintln!("{what}: {e}"),
        }
    }
}
