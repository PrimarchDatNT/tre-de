//! Chương trình con của compositor.
//!
//! - Thanh bar: sập (hay bị tắt) thì mở lại ngay. Nếu nó cứ sập ngay sau khi mở (cài hỏng, thiếu
//!   thư viện…) thì chờ lâu dần, 1, 2, 4… tối đa 30 giây, để không quay vòng tốn máy.
//! - Màn hình đăng nhập (`tre --greeter`): chương trình đăng nhập thoát thì compositor thoát theo.
//! - Mọi chương trình khác mở từ compositor (terminal, màn khoá, autostart, xwayland-satellite…):
//!   thoát thì được dọn, không nằm lại thành tiến trình "zombie" tới hết phiên.
//!
//! Một đồng hồ mỗi giây gọi `Bar::tick` và `Children::reap`; không dùng tín hiệu SIGCHLD, vì đổi
//! cách xử lý tín hiệu thì app con thừa hưởng theo.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use crate::ports::{Job, JobId, JobState, ProcessLauncher, Spawner};

/// Chương trình con chạy ở mức ưu tiên CPU thường (nice 0), không thừa kế mức của compositor:
/// compositor được ananicy-cpp đặt nice -12 (packaging/ananicy-tre.rules), app mở từ nó
/// không nên giành CPU như vậy; còn nếu compositor bị nice 16 (thừa kế từ màn hình đăng nhập) thì
/// app cũng không nên chậm theo (hạ nice cần quyền nên khi đó lệnh này không làm gì).
fn normal_priority(cmd: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    // App ghi log thẳng vào session.log, không qua pipe của compositor (platform::logpipe): app ghi
    // nhiều thì tự nó chờ ổ, không làm đầy pipe mà luồng vẽ cũng ghi vào. logpipe chỉ có trên Linux.
    #[cfg(target_os = "linux")]
    let log = platform::logpipe::child_stdio();
    // An toàn: setpriority, fstat, dup2 là lời gọi hệ thống, dùng được giữa fork và exec.
    unsafe {
        cmd.pre_exec(move || {
            libc::setpriority(libc::PRIO_PROCESS, 0, 0);
            #[cfg(target_os = "linux")]
            if let Some(log) = log {
                log.apply();
            }
            Ok(())
        })
    }
}

/// Tin từ luồng mở chương trình về luồng chính.
enum Event {
    Spawned(JobId, Child),
    /// Việc xong; `true` nếu có mở được chương trình nào.
    Done(JobId, bool),
}

/// Mặt [`Spawner`] trên luồng mở chương trình.
struct Worker<'a> {
    job: JobId,
    events: &'a Sender<Event>,
    opened: bool,
}

impl Spawner for Worker<'_> {
    fn spawn(&mut self, cmd: &mut Command) -> std::io::Result<u32> {
        // Ghi thẳng vào file log, không cần `pre_exec`: std dùng được `posix_spawn` (không chép bảng trang
        // của compositor đang khoá trong RAM).
        #[cfg(target_os = "linux")]
        platform::logpipe::log_to_file(cmd);
        let child = cmd.spawn()?;
        let pid = child.id();
        self.opened = true;
        let _ = self.events.send(Event::Spawned(self.job, child));
        Ok(pid)
    }
}

/// Con thừa hưởng nice của luồng mở nó: về 0 (xem `normal_priority`). Gọi trước mỗi việc, phòng
/// ananicy-cpp đặt lại nice -12 cho cả luồng này.
fn nice_zero() {
    // SAFETY: chỉ đổi mức ưu tiên của luồng đang gọi (0).
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 0) };
}

/// Luồng `spawn`: chạy lần lượt các việc. `exec` chờ ổ đĩa (binary chưa trong RAM) là chuyện của riêng nó.
fn work(jobs: Receiver<(JobId, Job)>, events: Sender<Event>) {
    nice_zero();
    // Quyền là của từng luồng. CAP_IPC_LOCK giữ lại: sau mlockall(MCL_FUTURE) thiếu nó thì không xin thêm
    // bộ nhớ được (như luồng ghi log, `platform::logpipe`).
    #[cfg(target_os = "linux")]
    let _ = platform::caps::keep(&[platform::memlock::CAP_IPC_LOCK]);
    for (id, job) in jobs {
        nice_zero();
        let mut worker = Worker { job: id, events: &events, opened: false };
        // Một việc panic (hook đã ghi log) không được kéo theo các việc sau: thanh bar, màn khoá.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&mut worker)));
        let _ = events.send(Event::Done(id, worker.opened));
    }
}

/// Một hàng việc và tên luồng chạy nó. Luồng mở ở việc đầu tiên (sau khi mọi biến môi trường của phiên đã đặt).
struct Lane {
    name: &'static str,
    jobs: Option<Sender<(JobId, Job)>>,
}

/// Các chương trình con đang chạy, chờ dọn khi thoát. Mở chúng trên luồng riêng.
pub struct Children {
    common: Lane,
    standby: Lane,
    events: Receiver<Event>,
    report: Sender<Event>,
    list: Vec<(JobId, Child)>,
    pending: HashSet<JobId>,
    failed: HashSet<JobId>,
    next: JobId,
}

impl Default for Children {
    fn default() -> Self {
        let (report, events) = channel();
        let lane = |name| Lane { name, jobs: None };
        Self { common: lane("spawn"), standby: lane("spawn-standby"), events, report, list: Vec::new(), pending: HashSet::new(), failed: HashSet::new(), next: 0 }
    }
}

impl Children {
    /// Nhận tin từ luồng mở chương trình, không chờ.
    fn drain(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Spawned(job, child) => self.list.push((job, child)),
                Event::Done(job, opened) => {
                    self.pending.remove(&job);
                    if !opened {
                        self.failed.insert(job);
                    }
                }
            }
        }
    }

    /// Bỏ những chương trình đã thoát; thoát vì lỗi thì ghi log.
    fn collect(&mut self) {
        self.list.retain_mut(|(_, c)| match c.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                if !status.success() {
                    eprintln!("Chương trình con {} đã thoát ({status}).", c.id());
                }
                false
            }
            Err(e) => {
                eprintln!("Không theo dõi được chương trình con {}: {e}", c.id());
                false
            }
        });
    }
}

impl Lane {
    /// `false`: không mở được luồng, lần sau thử lại.
    fn send(&mut self, id: JobId, job: Job, report: &Sender<Event>) -> bool {
        let jobs = self.jobs.get_or_insert_with(|| {
            let (tx, rx) = channel();
            let report = report.clone();
            // Không mở được luồng thì `rx` bị bỏ: gửi việc báo lỗi ở dưới.
            if let Err(e) = std::thread::Builder::new().name(self.name.into()).spawn(move || work(rx, report)) {
                eprintln!("Không mở được luồng mở chương trình: {e}");
            }
            tx
        });
        let sent = jobs.send((id, job)).is_ok();
        if !sent {
            self.jobs = None;
        }
        sent
    }
}

impl Children {
    /// Ghi sổ một việc vừa xếp.
    fn queued(&mut self, id: JobId, sent: bool) -> JobId {
        if sent { self.pending.insert(id) } else { self.failed.insert(id) };
        id
    }
}

impl ProcessLauncher for Children {
    fn run(&mut self, job: Job) -> JobId {
        self.next += 1;
        let sent = self.common.send(self.next, job, &self.report);
        self.queued(self.next, sent)
    }

    fn run_standby(&mut self, job: Job) -> JobId {
        self.next += 1;
        let sent = self.standby.send(self.next, job, &self.report);
        self.queued(self.next, sent)
    }

    fn state(&mut self, job: JobId) -> JobState {
        self.drain();
        if self.pending.contains(&job) {
            return JobState::Running;
        }
        if self.failed.contains(&job) {
            return JobState::Failed;
        }
        self.collect();
        if self.list.iter().any(|(j, _)| *j == job) { JobState::Running } else { JobState::Exited }
    }

    fn reap(&mut self) {
        self.drain();
        self.collect();
    }
}

/// Thanh bar chạy được chừng này thì coi là ổn: lần sập sau mở lại ngay.
const STABLE: Duration = Duration::from_secs(30);
const MIN_DELAY: Duration = Duration::from_secs(1);
const MAX_DELAY: Duration = Duration::from_secs(30);

/// Chờ bao lâu rồi mở lại thanh bar vừa thoát, biết nó đã chạy được bao lâu và lần chờ trước.
fn restart_delay(ran_for: Duration, prev: Duration) -> Duration {
    if ran_for >= STABLE {
        Duration::ZERO
    } else {
        (prev * 2).clamp(MIN_DELAY, MAX_DELAY)
    }
}

/// Thanh bar, được giữ cho luôn chạy.
pub struct Bar {
    path: PathBuf,
    /// Việc mở thanh bar đang chạy; `None`: đang chờ mở lại.
    job: Option<JobId>,
    started: Instant,
    delay: Duration,
    next_start: Option<Instant>,
}

impl Bar {
    /// Mở thanh bar ở `path`.
    pub fn start(path: PathBuf, launcher: &mut dyn ProcessLauncher) -> Self {
        let now = Instant::now();
        let mut bar = Self { path, job: None, started: now, delay: Duration::ZERO, next_start: None };
        bar.launch(now, launcher);
        bar
    }

    fn launch(&mut self, now: Instant, launcher: &mut dyn ProcessLauncher) {
        self.started = now;
        self.next_start = None;
        let path = self.path.clone();
        self.job = Some(launcher.run(Box::new(move |spawner| {
            if let Err(e) = spawner.spawn(&mut Command::new(&path)) {
                eprintln!("Không mở được thanh bar {}: {e}", path.display());
            }
        })));
    }

    fn schedule(&mut self, now: Instant) {
        self.delay = restart_delay(now.duration_since(self.started), self.delay);
        self.next_start = Some(now + self.delay);
        eprintln!("Mở lại thanh bar sau {} giây.", self.delay.as_secs());
    }

    /// Thanh bar đã thoát (hay mở không được) thì hẹn giờ mở lại; tới giờ thì mở.
    pub fn tick(&mut self, now: Instant, launcher: &mut dyn ProcessLauncher) {
        if let Some(job) = self.job {
            match launcher.state(job) {
                JobState::Running => return,
                JobState::Exited => eprintln!("Thanh bar đã thoát."),
                JobState::Failed => {}
            }
            self.job = None;
            self.schedule(now);
        }
        if self.next_start.is_some_and(|t| now >= t) {
            self.launch(now, launcher);
        }
    }
}

/// Chương trình đăng nhập của `tre --greeter` (greetd mở compositor, compositor mở chương trình này).
pub struct Greeter {
    child: Child,
}

impl Greeter {
    pub fn start(path: &std::path::Path) -> std::io::Result<Self> {
        let child = normal_priority(&mut Command::new(path)).spawn().map_err(|e| {
            std::io::Error::new(e.kind(), format!("không mở được màn hình đăng nhập {}: {e}", path.display()))
        })?;
        Ok(Self { child })
    }

    /// Mã thoát nếu chương trình đã thoát (bị giết bằng tín hiệu, hay không theo dõi được: 1).
    pub fn exited(&mut self) -> Option<i32> {
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(status.code().unwrap_or(1)),
            Err(e) => {
                eprintln!("Không theo dõi được màn hình đăng nhập: {e}");
                Some(1)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn restarts_at_once_after_a_long_run_and_backs_off_on_quick_crashes() {
        // Chạy lâu rồi mới sập: mở lại ngay.
        assert_eq!(restart_delay(S(600), S(8)), Duration::ZERO);
        // Sập ngay sau khi mở: 1, 2, 4… giây, không quá 30.
        let mut d = Duration::ZERO;
        let mut seen = Vec::new();
        for _ in 0..7 {
            d = restart_delay(Duration::from_millis(200), d);
            seen.push(d.as_secs());
        }
        assert_eq!(seen, [1, 2, 4, 8, 16, 30, 30]);
        // Chạy ổn một lúc thì lần sau lại mở ngay, rồi sập nhanh thì bắt đầu lại từ 1 giây.
        assert_eq!(restart_delay(S(45), d), Duration::ZERO);
        assert_eq!(restart_delay(S(1), Duration::ZERO), S(1));
    }

    fn wait(children: &mut Children, job: JobId, want: JobState) {
        let deadline = Instant::now() + S(5);
        while children.state(job) != want {
            assert!(Instant::now() < deadline, "việc {job} không thành {want:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(unix)]
    #[test]
    fn bar_is_started_again_after_it_exits() {
        // "Thanh bar" giả: chạy rồi thoát ngay.
        let mut children = Children::default();
        let mut bar = Bar::start(PathBuf::from("/usr/bin/true"), &mut children);
        let first = bar.job.unwrap();
        wait(&mut children, first, JobState::Exited);
        let t0 = Instant::now();
        // reap đã lấy trạng thái thoát; tick sau đó vẫn phải thấy nó đã thoát.
        children.reap();
        bar.tick(t0, &mut children);
        assert!(bar.job.is_none(), "đã thoát thì thôi giữ");
        assert_eq!(bar.next_start, Some(t0 + S(1)), "sập ngay sau khi mở: chờ 1 giây");
        bar.tick(t0 + Duration::from_millis(500), &mut children);
        assert!(bar.job.is_none(), "chưa tới giờ");
        bar.tick(t0 + S(1), &mut children);
        assert!(bar.job.is_some_and(|j| j != first), "đã mở lại");
    }

    #[cfg(unix)]
    #[test]
    fn greeter_exit_code_is_reported() {
        let wait = |path: &str| {
            let mut g = Greeter::start(std::path::Path::new(path)).unwrap();
            let deadline = Instant::now() + S(5);
            loop {
                if let Some(code) = g.exited() {
                    return code;
                }
                assert!(Instant::now() < deadline, "{path} chưa thoát");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert_eq!(wait("/usr/bin/true"), 0);
        assert_eq!(wait("/usr/bin/false"), 1);
        assert!(Greeter::start(std::path::Path::new("/khong/co/chuong-trinh")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn exited_children_are_reaped() {
        let mut children = Children::default();
        let job = crate::ports::run_one(&mut children, Command::new("/usr/bin/true"), "true");
        wait(&mut children, job, JobState::Exited);
        children.reap();
        assert!(children.list.is_empty());
        assert_eq!(children.state(job), JobState::Exited, "đã dọn vẫn là đã thoát");
        let missing = crate::ports::run_one(&mut children, Command::new("/khong/co/chuong-trinh"), "thử");
        wait(&mut children, missing, JobState::Failed);
    }

    #[cfg(unix)]
    #[test]
    fn a_panicking_job_fails_alone() {
        let mut children = Children::default();
        let bad = children.run(Box::new(|_| panic!("thử")));
        let next = crate::ports::run_one(&mut children, Command::new("/usr/bin/true"), "true");
        wait(&mut children, bad, JobState::Failed);
        wait(&mut children, next, JobState::Exited);
    }

    #[cfg(unix)]
    #[test]
    fn a_standby_program_does_not_queue_behind_a_stuck_job() {
        let mut children = Children::default();
        let (_release, gate) = channel::<()>();
        let stuck = children.run(Box::new(move |_| { let _ = gate.recv_timeout(S(20)); }));
        let locker = children.run_standby(crate::ports::opening(Command::new("/usr/bin/true"), "true"));
        wait(&mut children, locker, JobState::Exited);
        assert_eq!(children.state(stuck), JobState::Running);
    }

    /// Luồng chính không chờ việc mở chương trình: việc đang kẹt (như `exec` chờ ổ) thì `run`, `state`, `reap`
    /// vẫn về ngay, việc sau xếp sau và giữ thứ tự.
    #[cfg(unix)]
    #[test]
    fn a_stuck_job_does_not_stop_the_caller_and_jobs_keep_their_order() {
        let mut children = Children::default();
        let (release, gate) = channel::<()>();
        let (seen, order) = channel();
        let started = Instant::now();
        let first_seen = seen.clone();
        let stuck = children.run(Box::new(move |_| {
            let name = std::thread::current().name().map(str::to_owned);
            let _ = gate.recv_timeout(S(5));
            let _ = first_seen.send((1, name));
        }));
        let next = children.run(Box::new(move |s| {
            let _ = s.spawn(Command::new("sleep").arg("5"));
            let _ = seen.send((2, None));
        }));
        assert_eq!(children.state(stuck), JobState::Running);
        assert_eq!(children.state(next), JobState::Running, "chưa chạy tới cũng là đang chạy");
        children.reap();
        assert!(started.elapsed() < S(1), "luồng gọi đã phải chờ");
        release.send(()).unwrap();
        assert_eq!(order.recv_timeout(S(5)).unwrap(), (1, Some("spawn".to_owned())));
        assert_eq!(order.recv_timeout(S(5)).unwrap().0, 2);
        wait(&mut children, stuck, JobState::Failed);
        assert_eq!(children.state(next), JobState::Running, "việc xong mà chương trình còn chạy");
        for (_, c) in &mut children.list {
            let _ = c.kill();
        }
        wait(&mut children, next, JobState::Exited);
    }
}
