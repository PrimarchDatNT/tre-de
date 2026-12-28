//! Ghi log (stderr) mà luồng gọi không bao giờ phải chờ ổ đĩa: compositor, thanh bar, tre-taskman.
//!
//! `tre-session` chạy compositor với stdout và stderr là `~/.local/state/tre/session.log`; thanh bar,
//! tre-taskman và app mở từ TRE ghi chung file đó. Ghi một dòng vào file thường chỉ là chép vào page
//! cache, nhưng khi trang bẩn của cả máy đã tới ngưỡng (`vm.dirty_ratio`: một chương trình khác đang
//! ghi nhiều) kernel bắt chính luồng ghi chờ trong `balance_dirty_pages`. Thử trên lapHP (26-12-2026,
//! HDD 5400 rpm, hai `dd` ghi 38 MB/s, PSI io "full" 61%): luồng chính của compositor đứng 60–70 ms
//! mỗi lần ghi một dòng log, cả màn hình đứng theo.
//!
//! [`detach`] đổi stderr (và stdout, nếu cùng file) thành một pipe 1 MB; một luồng riêng chép pipe
//! vào file. Luồng gọi `eprintln!` chỉ chờ khi pipe đầy (1 MB log chưa kịp ghi). Chương trình con vẫn
//! ghi thẳng vào file ([`log_to_file`], hay [`child_stdio`] trong `pre_exec`): app ghi nhiều log thì tự nó chờ, không
//! làm đầy pipe của TRE. Lúc thoát (`exit`, panic) [`flush`] chờ pipe ghi hết, tối đa [`FLUSH_WAIT`].

use std::os::fd::RawFd;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Cỡ pipe (byte). Mặc định của Linux là 64 KB; người dùng thường được tới `fs.pipe-max-size` (1 MB).
const PIPE_SIZE: libc::c_int = 1 << 20;

/// Lúc thoát chờ luồng ghi chép hết pipe vào file tối đa bấy lâu.
pub const FLUSH_WAIT: Duration = Duration::from_secs(2);

struct Pipe {
    /// Đầu đọc (của luồng ghi; [`flush`] hỏi còn bao nhiêu byte chưa đọc).
    read: RawFd,
    /// Chép fd của file log gốc (CLOEXEC), cho chương trình con.
    child: ChildStdio,
    /// Luồng ghi đang ghi dở một đoạn vừa đọc.
    busy: AtomicBool,
}

static PIPE: OnceLock<Pipe> = OnceLock::new();

/// Cho chương trình con ghi thẳng vào file log thay vì vào pipe của tiến trình này: chép giá trị
/// (lấy bằng [`child_stdio`] trước khi `fork`) vào `pre_exec` rồi gọi [`ChildStdio::apply`].
#[derive(Clone, Copy, Debug)]
pub struct ChildStdio {
    file: RawFd,
    /// (st_dev, st_ino) của pipe.
    pipe: (u64, u64),
}

impl ChildStdio {
    /// Trong chương trình con (giữa `fork` và `exec`): fd 1, 2 nào đang là pipe log thì trỏ lại vào
    /// file. fd đã được đặt riêng (`Stdio::null()`, pipe khác…) thì để nguyên. Chỉ gọi `fstat` và `dup2`
    /// (an toàn sau `fork`).
    pub fn apply(&self) {
        for fd in [1, 2] {
            if stat_of(fd).is_some_and(|st| (st.st_dev, st.st_ino) == self.pipe) {
                // SAFETY: dup2 chỉ đổi bảng fd của tiến trình con này.
                unsafe {
                    libc::dup2(self.file, fd);
                }
            }
        }
    }
}

fn stat_of(fd: RawFd) -> Option<libc::stat> {
    // SAFETY: fstat chỉ ghi vào `st`; stat toàn số 0 là giá trị hợp lệ của kiểu C này.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    (unsafe { libc::fstat(fd, &mut st) } == 0).then_some(st)
}

/// stderr đang là một file thường (`tre-session` chuyển vào session.log) thì đổi nó (và stdout nếu
/// cùng file) thành pipe, có luồng `<who>:log` chép vào file; terminal, pipe, journald: để nguyên.
/// Trả `true` nếu log đi qua pipe. Gọi sớm, một lần, trước khi có luồng khác ghi stderr. Luồng ghi
/// chỉ gọi `read` / `write` (không đọc biến môi trường), nên đặt biến môi trường sau đó vẫn an toàn
/// như khi chỉ có một luồng.
pub fn detach(who: &str) -> bool {
    if PIPE.get().is_some() {
        return true;
    }
    let Some(err) = stat_of(2) else { return false };
    if err.st_mode & libc::S_IFMT != libc::S_IFREG {
        return false;
    }
    let same_out = stat_of(1).is_some_and(|o| (o.st_dev, o.st_ino) == (err.st_dev, err.st_ino));
    // SAFETY: fcntl / pipe2 / close chỉ thao tác trên fd của tiến trình này.
    let (file, read, write) = unsafe {
        let file = libc::fcntl(2, libc::F_DUPFD_CLOEXEC, 3);
        if file < 0 {
            return false;
        }
        let mut fds = [0 as libc::c_int; 2];
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            libc::close(file);
            return false;
        }
        // Không được 1 MB (giới hạn của người dùng) thì giữ cỡ mặc định.
        libc::fcntl(fds[1], libc::F_SETPIPE_SZ, PIPE_SIZE);
        (file, fds[0], fds[1])
    };
    let Some(p) = stat_of(write) else {
        // SAFETY: đóng các fd vừa mở ở trên, chưa ai dùng.
        unsafe {
            libc::close(file);
            libc::close(read);
            libc::close(write);
        }
        return false;
    };
    let pipe = Pipe { read, child: ChildStdio { file, pipe: (p.st_dev, p.st_ino) }, busy: AtomicBool::new(false) };
    if PIPE.set(pipe).is_err() {
        return true;
    }
    let name: String = format!("{who}:log").chars().take(15).collect();
    if std::thread::Builder::new().name(name).spawn(move || copy(read, file)).is_err() {
        // Không có luồng ghi thì giữ stderr là file như cũ (pipe sẽ đầy và chặn người ghi).
        // SAFETY: đóng đầu ghi chưa ai dùng; PIPE còn đó nhưng không fd nào trỏ vào pipe.
        unsafe {
            libc::close(write);
        }
        return false;
    }
    // SAFETY: dup2 đổi fd 1, 2 của tiến trình này sang đầu ghi của pipe; bản gốc của file đã giữ ở
    // `file`. Các luồng đang ghi dở vào fd cũ vẫn ghi xong vào file.
    unsafe {
        libc::dup2(write, 2);
        if same_out {
            libc::dup2(write, 1);
        }
        libc::close(write);
        libc::atexit(flush_at_exit);
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        flush();
    }));
    true
}

/// Luồng ghi: chép từng đoạn trong pipe vào file. Chờ ổ đĩa (balance_dirty_pages, journal của ext4)
/// là việc của riêng luồng này.
///
/// Mở trước khi chương trình bỏ quyền của nó, mà quyền là của từng luồng: tự bỏ ở đây. CAP_IPC_LOCK giữ
/// lại, vì sau mlockall(MCL_FUTURE) thiếu nó thì luồng này không xin thêm bộ nhớ được.
fn copy(read: RawFd, file: RawFd) {
    let _ = crate::caps::keep(&[crate::memlock::CAP_IPC_LOCK]);
    let mut buf = vec![0u8; 64 * 1024];
    let busy = &PIPE.get().expect("PIPE đặt trước khi chạy luồng ghi").busy;
    loop {
        // SAFETY: đọc vào bộ đệm của luồng này, đúng cỡ của nó.
        let n = unsafe { libc::read(read, buf.as_mut_ptr().cast(), buf.len()) };
        if n == 0 {
            return;
        }
        if n < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        busy.store(true, Ordering::SeqCst);
        let mut rest = &buf[..n as usize];
        while !rest.is_empty() {
            // SAFETY: ghi phần còn lại của đoạn vừa đọc.
            let w = unsafe { libc::write(file, rest.as_ptr().cast(), rest.len()) };
            if w < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break; // ổ đầy, file đã đóng…: bỏ đoạn này, như `eprintln!` vào file hỏng
            }
            rest = &rest[w as usize..];
        }
        busy.store(false, Ordering::SeqCst);
    }
}

/// Fd của file log cho chương trình con (xem [`ChildStdio`]); `None` khi log không đi qua pipe.
pub fn child_stdio() -> Option<ChildStdio> {
    PIPE.get().map(|p| p.child)
}

/// Đặt stdout, stderr của `cmd` thẳng vào file log, ở fd nào của tiến trình này đang là pipe log. Khác
/// [`ChildStdio::apply`]: không cần `pre_exec`, nên std mở chương trình được bằng `posix_spawn`. Ghi đè
/// `Stdio` đã đặt cho hai fd đó.
pub fn log_to_file(cmd: &mut std::process::Command) {
    let Some(log) = child_stdio() else { return };
    for fd in [1, 2] {
        if !stat_of(fd).is_some_and(|st| (st.st_dev, st.st_ino) == log.pipe) {
            continue;
        }
        // SAFETY: `file` mở trong `detach`, không bao giờ đóng.
        let file = unsafe { std::os::fd::BorrowedFd::borrow_raw(log.file) };
        let Ok(file) = file.try_clone_to_owned() else { continue };
        if fd == 1 {
            cmd.stdout(file);
        } else {
            cmd.stderr(file);
        }
    }
}

/// Chờ luồng ghi chép hết những gì đã ghi vào stderr (tối đa [`FLUSH_WAIT`]). Gọi trước khi thoát;
/// `exit` và panic tự gọi.
pub fn flush() {
    let Some(p) = PIPE.get() else { return };
    let until = Instant::now() + FLUSH_WAIT;
    // Hai lần liền thấy pipe rỗng và luồng ghi rảnh: lần đầu có thể rơi đúng lúc nó vừa đọc xong mà
    // chưa kịp báo bận.
    let mut idle = 0;
    while idle < 2 && Instant::now() < until {
        let mut queued: libc::c_int = 0;
        // SAFETY: FIONREAD ghi số byte còn trong pipe vào `queued`.
        let ok = unsafe { libc::ioctl(p.read, libc::FIONREAD, &mut queued) } == 0;
        idle = if ok && queued == 0 && !p.busy.load(Ordering::SeqCst) { idle + 1 } else { 0 };
        std::thread::sleep(Duration::from_millis(5));
    }
}

extern "C" fn flush_at_exit() {
    flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;

    /// Chạy lại chính file test này trong tiến trình con có stderr là file, vì [`detach`] đổi fd 2
    /// của cả tiến trình.
    fn run_child(test: &str, path: &std::path::Path) -> String {
        let file = std::fs::File::create(path).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture", "--test-threads=1"])
            .env("TRE_LOGPIPE_TEST", path)
            .stdout(file.try_clone().unwrap())
            .stderr(file)
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn log_lines_reach_the_file_and_children_write_to_it_directly() {
        if let Some(path) = std::env::var_os("TRE_LOGPIPE_TEST") {
            assert!(detach("test"));
            // fd 2 giờ là pipe, không còn là file.
            assert_ne!(stat_of(2).unwrap().st_mode & libc::S_IFMT, libc::S_IFREG);
            eprintln!("dòng của tiến trình cha");
            let log = child_stdio().unwrap();
            let mut cmd = std::process::Command::new("sh");
            cmd.args(["-c", "echo 'dòng của tiến trình con' >&2; readlink /proc/self/fd/2 >&2"]);
            // SAFETY: apply chỉ gọi fstat / dup2.
            unsafe {
                cmd.pre_exec(move || {
                    log.apply();
                    Ok(())
                });
            }
            assert!(cmd.status().unwrap().success());
            let mut cmd = std::process::Command::new("sh");
            cmd.args(["-c", "echo 'dòng của con không pre_exec' >&2; echo \"stdout $(readlink /proc/$$/fd/1)\" >&2"]);
            log_to_file(&mut cmd);
            assert!(cmd.status().unwrap().success());
            let _ = path;
            // Luồng ghi đang chậm (như lúc chờ ổ): bắt nó ngủ 300 ms trong một signal handler, rồi ghi
            // và thoát ngay. `exit` phải chờ nó chép hết (atexit), không thì mất đuôi log.
            extern "C" fn nap(_: libc::c_int) {
                let ts = libc::timespec { tv_sec: 0, tv_nsec: 300_000_000 };
                // SAFETY: nanosleep dùng được trong signal handler.
                unsafe {
                    libc::nanosleep(&ts, std::ptr::null_mut());
                }
            }
            let writer = std::fs::read_dir("/proc/self/task")
                .unwrap()
                .filter_map(|t| {
                    let t = t.ok()?;
                    let comm = std::fs::read_to_string(t.path().join("comm")).ok()?;
                    if comm.trim() == "test:log" { t.file_name().to_str()?.parse::<libc::pid_t>().ok() } else { None }
                })
                .next()
                .expect("luồng ghi test:log");
            // SAFETY: đặt handler cho SIGUSR1 rồi gửi riêng cho luồng ghi của tiến trình này.
            unsafe {
                libc::signal(libc::SIGUSR1, nap as *const () as libc::sighandler_t);
                libc::syscall(libc::SYS_tgkill, libc::getpid(), writer, libc::SIGUSR1);
            }
            std::thread::sleep(Duration::from_millis(20));
            for i in 0..2000 {
                eprintln!("dòng {i} trước khi thoát");
            }
            std::process::exit(0);
        }
        let path = std::env::temp_dir().join(format!("tre-logpipe-{}.log", std::process::id()));
        let text = run_child("logpipe::tests::log_lines_reach_the_file_and_children_write_to_it_directly", &path);
        let _ = std::fs::remove_file(&path);
        assert!(text.contains("dòng của tiến trình cha"), "{text}");
        assert!(text.contains("dòng của tiến trình con"), "{text}");
        assert!(text.contains("dòng của con không pre_exec"), "{text}");
        assert!(text.contains(&format!("stdout {}", path.display())), "{text}");
        assert!(text.contains("dòng 1999 trước khi thoát"), "đuôi log bị mất khi thoát");
        // Tiến trình con thấy fd 2 là chính file log, không phải pipe.
        assert!(text.contains(&path.display().to_string()), "{text}");
        assert!(!text.contains("pipe:["), "{text}");
    }

    /// Chạy lại chính test này trong user namespace riêng, nơi nó có đủ mọi quyền: luồng ghi chỉ còn
    /// CAP_IPC_LOCK, luồng chính không mất gì.
    #[test]
    fn the_writer_keeps_no_other_capability() {
        const TEST: &str = "logpipe::tests::the_writer_keeps_no_other_capability";
        if std::env::var_os("TRE_LOGPIPE_TEST").is_some() {
            assert!(detach("test"));
            std::thread::sleep(Duration::from_millis(100));
            for t in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
                let read = |f: &str| std::fs::read_to_string(t.path().join(f)).unwrap();
                let status = read("status");
                eprintln!("{} {}", read("comm").trim(), status.lines().find_map(|l| l.strip_prefix("CapPrm:\t")).unwrap());
            }
            std::process::exit(0);
        }
        if !std::process::Command::new("unshare").args(["-Ur", "true"]).status().is_ok_and(|s| s.success()) {
            return; // máy không cho mở user namespace
        }
        let path = std::env::temp_dir().join(format!("tre-logpipe-caps-{}.log", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        let status = std::process::Command::new("unshare")
            .arg("-Ur")
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env("TRE_LOGPIPE_TEST", &path)
            .stdout(file.try_clone().unwrap())
            .stderr(file)
            .status()
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(status.success(), "{text}");
        assert!(text.contains("test:log 0000000000004000\n"), "{text}");
        assert!(text.lines().filter(|l| l.ends_with("0000000000004000")).count() == 1, "{text}");
    }

    #[test]
    fn a_terminal_or_pipe_is_left_alone() {
        if std::env::var_os("TRE_LOGPIPE_TEST_PIPE").is_some() {
            assert!(!detach("test"));
            assert!(child_stdio().is_none());
            std::process::exit(0);
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "logpipe::tests::a_terminal_or_pipe_is_left_alone", "--nocapture", "--test-threads=1"])
            .env("TRE_LOGPIPE_TEST_PIPE", "1")
            .stderr(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .output()
            .unwrap()
            .status;
        assert!(status.success());
    }
}
