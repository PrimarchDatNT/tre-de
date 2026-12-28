//! Giao diện (port) giữa `Comp` và thế giới bên ngoài mà không gắn với Smithay, để phần dùng nó
//! test được bằng bản giả:
//!
//! - [`ProcessLauncher`] / [`Spawner`]: mở chương trình con (app, terminal, màn khoá, autostart) trên luồng
//!   riêng và theo dõi nó thoát chưa. Bản thật là `services::process::Children`.
//!
//! Ranh giới còn lại, nơi compositor vẽ ra (phần cứng hay cửa sổ lồng), là trait
//! `render::backend::Backend` (dính kiểu của Smithay nên nằm ở tầng render).

use std::io;
use std::process::Command;

/// Số của một việc mở chương trình ([`ProcessLauncher::run`]).
pub type JobId = u64;

/// Một việc mở chương trình: tra cứu (đọc file, tìm trong PATH…) rồi mở qua [`Spawner`].
pub type Job = Box<dyn FnOnce(&mut dyn Spawner) + Send>;

/// Việc đã đi tới đâu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    /// Việc chưa chạy tới, đang chạy, hay còn chương trình nó mở đang chạy.
    Running,
    /// Mọi chương trình việc đó mở đã thoát.
    Exited,
    /// Việc xong mà không mở được chương trình nào.
    Failed,
}

/// Mặt dùng trong một việc: mở chương trình (chờ nó `exec` xong).
pub trait Spawner {
    /// Mở chương trình (ưu tiên CPU thường), giữ lại để dọn khi nó thoát; trả về mã tiến trình.
    fn spawn(&mut self, cmd: &mut Command) -> io::Result<u32>;
}

/// Mặt của luồng chính: không lời gọi nào ở đây chờ ổ đĩa hay tiến trình khác.
pub trait ProcessLauncher {
    /// Xếp `job` vào hàng; các việc chạy lần lượt theo thứ tự xếp.
    fn run(&mut self, job: Job) -> JobId;
    /// Như [`run`](Self::run), ở hàng riêng của các chương trình chạy chờ (`services::standby`): một `exec` đang
    /// kẹt ổ đĩa ở hàng chung không giữ màn khoá lại sau nó.
    fn run_standby(&mut self, job: Job) -> JobId;
    fn state(&mut self, job: JobId) -> JobState;
    /// Dọn các chương trình con đã thoát (đồng hồ mỗi giây gọi).
    fn reap(&mut self);
}

/// Việc chỉ mở một lệnh; mở không được thì ghi log kèm `what`.
pub fn opening(mut cmd: Command, what: &'static str) -> Job {
    Box::new(move |spawner| {
        if let Err(e) = spawner.spawn(&mut cmd) {
            eprintln!("{what}: {e}");
        }
    })
}

/// Xếp việc [`opening`] vào hàng chung.
pub fn run_one(launcher: &mut dyn ProcessLauncher, cmd: Command, what: &'static str) -> JobId {
    launcher.run(opening(cmd, what))
}

/// Lệnh chạy qua `sh -c`.
pub fn shell(command: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", command]);
    cmd
}

/// Bản giả cho test: ghi lại lệnh được mở, không chạy gì. Việc chạy ngay trong `run`, trừ khi `hold`.
#[cfg(test)]
pub mod fake {
    use std::collections::{HashMap, HashSet};

    use super::*;

    /// Một lệnh đã "mở".
    #[derive(Clone, Debug, PartialEq)]
    pub struct Spawned {
        pub program: String,
        pub args: Vec<String>,
        pub env: Vec<(String, String)>,
        pub dir: Option<std::path::PathBuf>,
    }

    impl Spawned {
        pub fn of(cmd: &Command) -> Self {
            let s = |o: &std::ffi::OsStr| o.to_string_lossy().into_owned();
            Self {
                program: s(cmd.get_program()),
                args: cmd.get_args().map(s).collect(),
                env: cmd.get_envs().filter_map(|(k, v)| Some((s(k), s(v?)))).collect(),
                dir: cmd.get_current_dir().map(Into::into),
            }
        }
    }

    #[derive(Default)]
    pub struct FakeLauncher {
        pub spawned: Vec<Spawned>,
        /// Mã tiến trình coi như đã thoát.
        pub exited: HashSet<u32>,
        /// Chương trình mở không được (báo lỗi như khi không có file).
        pub missing: HashSet<String>,
        /// Việc ở hàng chung nằm chờ tới `run_held` (như luồng mở chương trình đang kẹt).
        pub hold: bool,
        /// Giữ lại cả lệnh (kèm đầu đọc stdin của nó), như chương trình con còn sống.
        pub keep: bool,
        pub(crate) kept: Vec<Command>,
        pub(crate) held: Vec<(JobId, Job)>,
        pub(crate) jobs: HashMap<JobId, Vec<u32>>,
        pub(crate) current: JobId,
        pub(crate) next_job: JobId,
        pub(crate) next_pid: u32,
    }

    impl FakeLauncher {
        fn execute(&mut self, id: JobId, job: Job) {
            self.current = id;
            job(self);
        }

        pub fn run_held(&mut self) {
            for (id, job) in std::mem::take(&mut self.held) {
                self.execute(id, job);
            }
        }
    }

    impl Spawner for FakeLauncher {
        fn spawn(&mut self, cmd: &mut Command) -> io::Result<u32> {
            let s = Spawned::of(cmd);
            if self.missing.contains(&s.program) {
                return Err(io::ErrorKind::NotFound.into());
            }
            self.spawned.push(s);
            if self.keep {
                self.kept.push(std::mem::replace(cmd, Command::new("")));
            }
            self.next_pid += 1;
            let pid = 1000 + self.next_pid;
            self.jobs.entry(self.current).or_default().push(pid);
            Ok(pid)
        }
    }

    impl ProcessLauncher for FakeLauncher {
        fn run(&mut self, job: Job) -> JobId {
            self.next_job += 1;
            let id = self.next_job;
            if self.hold {
                self.held.push((id, job));
            } else {
                self.execute(id, job);
            }
            id
        }

        fn run_standby(&mut self, job: Job) -> JobId {
            let hold = std::mem::take(&mut self.hold);
            let id = self.run(job);
            self.hold = hold;
            id
        }

        fn state(&mut self, job: JobId) -> JobState {
            if self.held.iter().any(|(id, _)| *id == job) {
                return JobState::Running;
            }
            match self.jobs.get(&job) {
                None => JobState::Failed,
                Some(pids) if pids.iter().all(|p| self.exited.contains(p)) => JobState::Exited,
                Some(_) => JobState::Running,
            }
        }

        fn reap(&mut self) {}
    }
}
