//! Kết thúc tiến trình: tiến trình mà giết đi là mất cả phiên thì hỏi lại trước, dòng trạng thái
//! báo kết quả, và lúc nào thì SIGKILL tiến trình không chịu thoát. Phần quyết định là thuần, test
//! được trên mọi hệ điều hành; phần gửi tín hiệu qua pidfd ([`pidfd`]) chỉ có trên Linux.
//!
//! Chữ hiện trên cửa sổ (câu cảnh báo, lỗi) bằng tiếng Anh như mọi chữ khác của giao diện.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::time::{Duration, Instant};

use crate::draw::{Button, Tone};

/// Sau SIGTERM chừng này mà tiến trình vẫn sống thì gửi SIGKILL (như Windows: End task nhắc
/// lần hai thì giết hẳn).
pub const FORCE_AFTER: Duration = Duration::from_secs(2);

/// Thời gian để bấm lần hai xác nhận, cũng là thời gian một dòng trạng thái còn hiện.
pub const CONFIRM_FOR: Duration = Duration::from_secs(5);

/// Chính tiến trình này và compositor đã mở nó.
#[derive(Clone, Copy, Debug)]
pub struct Me {
    pub pid: i32,
    /// Tiến trình cha nếu nó là compositor (mở bằng Ctrl+Shift+Esc), xem [`parent_compositor`].
    pub parent: Option<i32>,
}

/// Tiến trình cha `ppid` (comm `comm`, đọc từ /proc/<ppid>/comm) là compositor không: `tre` khi
/// cài từ gói, `compositor` khi chạy bản dựng thẳng từ cargo. Mở từ terminal thì cha là shell:
/// không coi là compositor (kết thúc shell chỉ đóng terminal đó).
pub fn parent_compositor(ppid: i32, comm: &str) -> Option<i32> {
    matches!(comm.trim_end(), "tre" | "compositor").then_some(ppid)
}

/// Vì sao kết thúc tiến trình này làm mất cả phiên hay nhiều app (câu tiếng Anh, hiện trên cửa
/// sổ); `None` nếu không có gì đặc biệt. `name`: tên đang hiện (comm, hoặc tên đầy đủ).
pub fn danger(pid: i32, name: &str, me: Me) -> Option<String> {
    if pid == 1 {
        return Some(format!("Ending {name} (pid 1) takes down the whole system."));
    }
    if Some(pid) == me.parent || name == "tre" {
        return Some("Ending tre closes the whole session and every app.".into());
    }
    if name == "systemd" {
        return Some("Ending systemd stops every service of your session.".into());
    }
    // comm của xwayland-satellite bị kernel cắt còn "xwayland-satell".
    if name == "Xwayland" || name.starts_with("xwayland-satell") {
        return Some(format!("Ending {name} closes every X11 app."));
    }
    None
}

/// Bấm End task / Del thì làm gì.
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    /// Gửi tín hiệu kết thúc.
    End,
    /// Tiến trình quan trọng: hiện cảnh báo, chờ bấm lần hai.
    Ask(String),
    /// Không làm (chính mình): câu giải thích.
    Refuse(String),
}

/// Hỏi lại trước khi kết thúc tiến trình quan trọng: lần bấm đầu chỉ cảnh báo, lần bấm thứ hai
/// trong [`CONFIRM_FOR`] trên đúng tiến trình đó mới kết thúc. Dời vệt chọn thì huỷ.
#[derive(Debug, Default)]
pub struct Confirm {
    armed: Option<(i32, Instant)>,
}

impl Confirm {
    pub fn request(&mut self, pid: i32, name: &str, me: Me, now: Instant) -> Decision {
        if pid == me.pid {
            self.armed = None;
            return Decision::Refuse("Task Manager can't end itself. Press Esc to close it.".into());
        }
        let Some(reason) = danger(pid, name, me) else {
            self.armed = None;
            return Decision::End;
        };
        match self.armed.take() {
            Some((armed, at)) if armed == pid && now.duration_since(at) < CONFIRM_FOR => Decision::End,
            _ => {
                self.armed = Some((pid, now));
                Decision::Ask(format!("{reason} Press Del again to confirm."))
            }
        }
    }

    /// Huỷ lần hỏi đang chờ; trả về `true` nếu có lần hỏi để huỷ.
    pub fn cancel(&mut self) -> bool {
        self.armed.take().is_some()
    }

    /// Đang chờ bấm lần hai cho tiến trình `pid`.
    pub fn waiting_for(&self, pid: i32, now: Instant) -> bool {
        self.armed.is_some_and(|(armed, at)| armed == pid && now.duration_since(at) < CONFIRM_FOR)
    }

    /// Nút End task trông thế nào khi đang chọn tiến trình `selected`: mờ khi không có gì để kết
    /// thúc (danh sách trống, hay chính cửa sổ này), đỏ khi đang chờ xác nhận.
    pub fn button(&self, selected: Option<i32>, me: Me, now: Instant) -> Button {
        match selected {
            None => Button::Disabled,
            Some(pid) if pid == me.pid => Button::Disabled,
            Some(pid) if self.waiting_for(pid, now) => Button::Confirm,
            Some(_) => Button::Ready,
        }
    }
}

/// Dòng trạng thái dưới danh sách: kết quả lần End task vừa rồi, tự ẩn sau [`CONFIRM_FOR`].
#[derive(Debug, Default)]
pub struct Status {
    msg: Option<(String, Tone, Instant)>,
}

impl Status {
    pub fn set(&mut self, text: impl Into<String>, tone: Tone, now: Instant) {
        self.msg = Some((text.into(), tone, now + CONFIRM_FOR));
    }

    pub fn clear(&mut self) {
        self.msg = None;
    }

    /// Câu đang hiện lúc `now` (đã hết hạn thì không còn).
    pub fn visible(&self, now: Instant) -> Option<(&str, Tone)> {
        self.msg.as_ref().filter(|(_, _, until)| now < *until).map(|(t, tone, _)| (t.as_str(), *tone))
    }
}

/// Câu báo đã gửi SIGTERM cho tiến trình `name`.
pub fn ending(name: &str, pid: i32) -> String {
    format!("Ending {name} (pid {pid})...")
}

/// Câu báo đã SIGKILL tiến trình `name` vì nó không thoát sau SIGTERM.
pub fn forced(name: &str, pid: i32) -> String {
    format!("Force-ended {name} (pid {pid}): it did not close in {} s.", FORCE_AFTER.as_secs())
}

/// Câu báo đã gửi SIGTERM trước đó, đang chờ tiến trình `name` thoát.
pub fn already_ending(name: &str, pid: i32) -> String {
    format!("Already ending {name} (pid {pid}).")
}

/// Câu báo lỗi khi gửi tín hiệu cho tiến trình `name` thất bại với mã lỗi `errno`.
pub fn failure(name: &str, pid: i32, errno: i32) -> String {
    match errno {
        libc::EPERM => format!("Not allowed to end {name} (pid {pid}): it runs as another user."),
        libc::ESRCH => format!("{name} (pid {pid}) has already exited."),
        _ => format!("Could not end {name} (pid {pid}): {}.", std::io::Error::from_raw_os_error(errno)),
    }
}

/// Một tiến trình đã nhận SIGTERM, tới lượt kiểm tra.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Đã thoát: bỏ khỏi danh sách chờ.
    Gone,
    /// Quá [`FORCE_AFTER`] mà vẫn sống: SIGKILL rồi bỏ khỏi danh sách chờ.
    Force,
    /// Chờ tiếp.
    Wait,
}

pub fn step(exited: bool, now: Instant, force_at: Instant) -> Step {
    if exited {
        Step::Gone
    } else if now >= force_at {
        Step::Force
    } else {
        Step::Wait
    }
}

/// pidfd: tay cầm trỏ đúng một tiến trình. Gửi tín hiệu qua nó thì không bao giờ trúng tiến
/// trình khác, kể cả khi tiến trình cũ đã chết và pid được cấp lại (có từ Linux 5.3).
#[cfg(target_os = "linux")]
pub mod pidfd {
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

    #[derive(Debug)]
    pub struct PidFd(OwnedFd);

    impl PidFd {
        /// Mở pidfd của tiến trình `pid` (lỗi ENOSYS: kernel cũ hơn 5.3).
        pub fn open(pid: i32) -> io::Result<Self> {
            // An toàn: lời gọi hệ thống chỉ nhận số, trả về fd mới (hoặc -1).
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // An toàn: fd vừa được kernel cấp, chưa ai giữ; OwnedFd đóng nó khi bỏ.
            Ok(Self(unsafe { OwnedFd::from_raw_fd(fd as RawFd) }))
        }

        /// Gửi tín hiệu `sig` (0: chỉ kiểm tra còn gửi được không).
        pub fn signal(&self, sig: i32) -> io::Result<()> {
            // An toàn: fd còn mở (của self), siginfo NULL như kill(2).
            let rc = unsafe { libc::syscall(libc::SYS_pidfd_send_signal, self.0.as_raw_fd(), sig, std::ptr::null::<libc::siginfo_t>(), 0) };
            if rc < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
        }

        /// Tiến trình đã thoát chưa (kể cả còn là zombie chờ cha dọn: SIGKILL cũng vô ích):
        /// pidfd đọc được (POLLIN) khi tiến trình kết thúc.
        pub fn exited(&self) -> bool {
            let mut p = libc::pollfd { fd: self.0.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // An toàn: một pollfd trên stack, không chờ (timeout 0).
            let rc = unsafe { libc::poll(&mut p, 1, 0) };
            if rc < 0 {
                return self.signal(0).is_err();
            }
            rc > 0 && p.revents != 0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: Me = Me { pid: 500, parent: Some(400) };

    #[test]
    fn critical_processes_are_recognised() {
        assert!(danger(1, "systemd", ME).is_some());
        assert!(danger(400, "whatever", ME).unwrap().contains("tre"), "compositor đã mở cửa sổ này");
        assert!(danger(401, "tre", ME).is_some(), "compositor mở từ chỗ khác");
        assert!(danger(800, "systemd", ME).is_some(), "systemd --user");
        assert!(danger(801, "Xwayland", ME).unwrap().contains("X11"));
        assert!(danger(802, "xwayland-satell", ME).is_some());
        assert!(danger(803, "xwayland-satellite", ME).is_some());
        assert_eq!(danger(804, "tre-bar", ME), None, "thanh bar tự được mở lại");
        assert_eq!(danger(805, "brave", ME), None);
        let from_terminal = Me { pid: 500, parent: None };
        assert_eq!(danger(400, "zsh", from_terminal), None, "mở từ terminal: shell cha không phải compositor");
    }

    #[test]
    fn only_a_compositor_parent_counts() {
        assert_eq!(parent_compositor(400, "tre\n"), Some(400));
        assert_eq!(parent_compositor(400, "compositor\n"), Some(400), "bản dựng từ cargo");
        assert_eq!(parent_compositor(400, "zsh\n"), None);
    }

    #[test]
    fn the_button_shows_what_a_press_does() {
        let mut c = Confirm::default();
        let t0 = Instant::now();
        assert_eq!(c.button(None, ME, t0), Button::Disabled, "danh sách trống");
        assert_eq!(c.button(Some(ME.pid), ME, t0), Button::Disabled, "chính cửa sổ này");
        assert_eq!(c.button(Some(400), ME, t0), Button::Ready);
        c.request(400, "tre", ME, t0);
        assert_eq!(c.button(Some(400), ME, t0), Button::Confirm);
        assert_eq!(c.button(Some(401), ME, t0), Button::Ready, "chỉ tiến trình đang hỏi");
        assert_eq!(c.button(Some(400), ME, t0 + CONFIRM_FOR), Button::Ready, "hết hạn");
    }

    #[test]
    fn ordinary_processes_end_at_once() {
        let mut c = Confirm::default();
        assert_eq!(c.request(900, "brave", ME, Instant::now()), Decision::End);
    }

    #[test]
    fn never_ends_itself() {
        let mut c = Confirm::default();
        assert!(matches!(c.request(ME.pid, "taskman", ME, Instant::now()), Decision::Refuse(_)));
    }

    #[test]
    fn critical_processes_need_a_second_press() {
        let mut c = Confirm::default();
        let t0 = Instant::now();
        let Decision::Ask(msg) = c.request(400, "tre", ME, t0) else { panic!("phải hỏi lại") };
        assert!(msg.contains("Press Del again"));
        assert_eq!(c.request(400, "tre", ME, t0 + Duration::from_secs(1)), Decision::End);
        // Đã kết thúc: lần sau lại phải hỏi.
        assert!(matches!(c.request(400, "tre", ME, t0 + Duration::from_secs(2)), Decision::Ask(_)));
    }

    #[test]
    fn the_confirmation_expires_and_is_per_process() {
        let mut c = Confirm::default();
        let t0 = Instant::now();
        c.request(400, "tre", ME, t0);
        assert!(matches!(c.request(400, "tre", ME, t0 + CONFIRM_FOR), Decision::Ask(_)), "quá 5 giây: hỏi lại");
        assert!(matches!(c.request(801, "Xwayland", ME, t0 + CONFIRM_FOR), Decision::Ask(_)), "tiến trình khác: hỏi riêng");
        assert!(matches!(c.request(400, "tre", ME, t0 + CONFIRM_FOR), Decision::Ask(_)));
    }

    #[test]
    fn moving_the_selection_cancels() {
        let mut c = Confirm::default();
        let t0 = Instant::now();
        c.request(400, "tre", ME, t0);
        assert!(c.cancel());
        assert!(!c.cancel(), "không còn gì để huỷ");
        assert!(matches!(c.request(400, "tre", ME, t0), Decision::Ask(_)));
        // Bấm End task trên tiến trình thường ở giữa cũng huỷ.
        assert_eq!(c.request(900, "brave", ME, t0), Decision::End);
        assert!(matches!(c.request(400, "tre", ME, t0), Decision::Ask(_)));
    }

    #[test]
    fn status_hides_after_a_while() {
        let mut s = Status::default();
        let t0 = Instant::now();
        assert_eq!(s.visible(t0), None);
        s.set("Ending brave", Tone::Info, t0);
        assert_eq!(s.visible(t0 + Duration::from_secs(1)), Some(("Ending brave", Tone::Info)));
        assert_eq!(s.visible(t0 + CONFIRM_FOR), None);
        s.set("x", Tone::Error, t0);
        s.clear();
        assert_eq!(s.visible(t0), None);
    }

    #[test]
    fn messages_read_naturally() {
        assert_eq!(ending("brave", 9), "Ending brave (pid 9)...");
        assert_eq!(forced("brave", 9), "Force-ended brave (pid 9): it did not close in 2 s.");
        assert_eq!(already_ending("brave", 9), "Already ending brave (pid 9).");
    }

    #[test]
    fn failures_read_naturally() {
        assert_eq!(failure("sshd", 700, libc::EPERM), "Not allowed to end sshd (pid 700): it runs as another user.");
        assert_eq!(failure("brave", 9, libc::ESRCH), "brave (pid 9) has already exited.");
        assert!(failure("brave", 9, libc::EINVAL).starts_with("Could not end brave (pid 9): "));
    }

    #[test]
    fn sigkill_only_after_the_grace_period() {
        let t0 = Instant::now();
        let at = t0 + FORCE_AFTER;
        assert_eq!(step(false, t0, at), Step::Wait);
        assert_eq!(step(false, at, at), Step::Force);
        assert_eq!(step(true, at, at), Step::Gone, "đã thoát thì không bao giờ SIGKILL");
        assert_eq!(step(true, t0, at), Step::Gone);
    }
}
