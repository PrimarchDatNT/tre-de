//! Kết thúc tiến trình cùng mọi con cháu của nó ([`descendants`]): tiến trình mà giết đi là mất cả
//! phiên (kể cả khi nó là con cháu của tiến trình đang chọn) thì hỏi lại trước, dòng trạng thái báo
//! kết quả, và lúc nào thì SIGKILL tiến trình không chịu thoát. Phần quyết định là thuần, test
//! được trên mọi hệ điều hành; phần gửi tín hiệu qua pidfd ([`pidfd`]) chỉ có trên Linux.
//!
//! Không phải tiến trình nào cũng kết thúc được bằng tín hiệu: [`plan`] chọn cách trước. Tiến trình của
//! người dùng khác thì giải thích (kernel trả EPERM, trước đây hiện thành một câu khó hiểu); một phần của
//! Waydroid thì dừng cả phiên Waydroid qua tiến trình `waydroid session` của mình, vì Android chạy bằng
//! uid riêng trong container của root (vụ HP 26-12-2026: bấm End task trên Waydroid chỉ nhận lỗi).
//!
//! Chữ hiện trên cửa sổ (câu cảnh báo, lỗi) bằng tiếng Anh như mọi chữ khác của giao diện.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::time::{Duration, Instant};

use crate::draw::{Button, Tone};
use crate::proc::{Proc, Tag, Waydroid, owned_by};

/// Sau SIGTERM chừng này mà tiến trình vẫn sống thì gửi SIGKILL (như Windows: End task nhắc
/// lần hai thì giết hẳn).
pub const FORCE_AFTER: Duration = Duration::from_secs(2);

/// Phiên Waydroid đã nhận SIGTERM được chừng này để tự dừng container (Android tắt mất vài giây, lâu hơn
/// trên ổ HDD) trước khi bị SIGKILL: giết sớm thì nó không kịp báo dịch vụ container.
pub const WAYDROID_GRACE: Duration = Duration::from_secs(30);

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

/// Bấm End task trên một tiến trình thì làm gì (trước khi hỏi lại, xem [`Confirm`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// Kết thúc nó cùng mọi con cháu (SIGTERM, rồi SIGKILL nếu không thoát).
    End,
    /// Dừng cả Waydroid: SIGTERM tiến trình `waydroid session` của mình (`session`), không có thì chạy
    /// `waydroid session stop` (dịch vụ container nhận lệnh dừng từ mọi người dùng qua D-Bus).
    StopWaydroid { session: Option<Target> },
    /// Không làm được: câu giải thích.
    Refuse(String),
}

/// Câu ngắn hiện sẵn dưới tên tiến trình đang chọn, và cách bấm End task (xem [`Plan`]). `owner`: tên
/// người dùng của uid thật của nó ("root", "uid 10057" cho app Android); `session`: tiến trình
/// `waydroid session` của mình đang chạy, nếu có.
pub fn plan(p: &Proc, my_uid: u32, owner: &str, session: Option<Target>) -> (Plan, Option<String>) {
    let mine = p.uids.is_none_or(|u| owned_by(u, my_uid));
    match &p.tag {
        Tag::Waydroid(Waydroid::Android) if !mine => {
            (Plan::StopWaydroid { session }, Some("Android app in Waydroid: close its window, or stop all of Waydroid here.".into()))
        }
        Tag::Waydroid(Waydroid::Android | Waydroid::Host | Waydroid::Session) => {
            (Plan::StopWaydroid { session }, Some("Part of Waydroid: End task stops Waydroid and every Android app in it.".into()))
        }
        _ if mine => (Plan::End, None),
        Tag::Container(kind) => (
            Plan::Refuse(format!(
                "{} (pid {}) runs as {owner} in a {kind} container: Task Manager can only end your own processes. Stop the container instead.",
                p.comm, p.pid
            )),
            Some(format!("Runs as {owner} in a {kind} container: can't be ended from here.")),
        ),
        _ => (
            Plan::Refuse(format!("{} (pid {}) runs as {owner}, not as you: only an administrator can end it (sudo kill {}).", p.comm, p.pid, p.pid)),
            Some(format!("Runs as {owner}: only an administrator can end it.")),
        ),
    }
}

/// Câu cảnh báo khi dừng Waydroid (phải bấm lần hai).
pub const STOP_WAYDROID: &str = "Stops Waydroid and every Android app in it.";

/// Câu báo đã nhờ phiên Waydroid tự dừng.
pub fn stopping_waydroid(session: &Target) -> String {
    format!("Stopping Waydroid: asked its session ({}, pid {}) to shut Android down...", session.name, session.pid)
}

/// Câu báo đã chạy `waydroid session stop` (không có phiên nào của mình).
pub const STOPPING_WAYDROID_CMD: &str = "Stopping Waydroid with \"waydroid session stop\"...";

/// Một tiến trình sẽ nhận tín hiệu: pid, lúc bắt đầu (nhận ra pid đã bị cấp lại) và tên.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub pid: i32,
    pub start: u64,
    pub name: String,
}

/// Con cháu của `root` trong bảng (pid, ppid) đọc từ /proc, cha trước con, không gồm `root`.
/// Bỏ `skip` (chính cửa sổ này) cùng con cháu của nó: kết thúc shell đã mở cửa sổ này không
/// được kết thúc luôn cửa sổ.
pub fn descendants(root: i32, table: &[(i32, i32)], skip: i32) -> Vec<i32> {
    let mut out = Vec::new();
    // Bảng đọc lần lượt từng tiến trình nên có thể lệch (pid bị cấp lại giữa chừng): nhớ pid đã
    // gặp để không bao giờ lặp vòng.
    let mut seen = std::collections::HashSet::from([root, skip]);
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(parent) = queue.pop_front() {
        for &(pid, ppid) in table {
            if ppid == parent && seen.insert(pid) {
                out.push(pid);
                queue.push_back(pid);
            }
        }
    }
    out
}

/// Con cháu đầu tiên mà kết thúc là mất cả phiên (xem [`danger`]): câu cảnh báo, kèm tên nó.
pub fn tree_danger(kids: &[Target], me: Me) -> Option<String> {
    kids.iter().find_map(|k| danger(k.pid, &k.name, me).map(|reason| format!("Also ends {}. {reason}", k.name)))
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
        self.request_tree(pid, name, None, me, now)
    }

    /// Như [`Confirm::request`], `inner`: câu cảnh báo khi trong số con cháu sẽ bị kết thúc theo
    /// có tiến trình quan trọng (xem [`tree_danger`]): cũng phải bấm lần hai.
    pub fn request_tree(&mut self, pid: i32, name: &str, inner: Option<String>, me: Me, now: Instant) -> Decision {
        if pid == me.pid {
            self.armed = None;
            return Decision::Refuse("Task Manager can't end itself. Press Esc to close it.".into());
        }
        let Some(reason) = danger(pid, name, me).or(inner) else {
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
    /// thúc (danh sách trống, chính cửa sổ này, hay `refused`: tiến trình của người khác, xem [`plan`]),
    /// đỏ khi đang chờ xác nhận.
    pub fn button(&self, selected: Option<i32>, refused: bool, me: Me, now: Instant) -> Button {
        match selected {
            None => Button::Disabled,
            Some(pid) if pid == me.pid || refused => Button::Disabled,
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

/// Câu báo đã gửi SIGTERM cho tiến trình `name` và `kids` tiến trình con cháu của nó.
pub fn ending_tree(name: &str, pid: i32, kids: usize) -> String {
    match kids {
        0 => ending(name, pid),
        1 => format!("Ending {name} (pid {pid}) and 1 child process..."),
        n => format!("Ending {name} (pid {pid}) and {n} child processes..."),
    }
}

/// Câu báo đã SIGKILL tiến trình `name` vì nó không thoát trong `grace` sau SIGTERM.
pub fn forced(name: &str, pid: i32, grace: Duration) -> String {
    format!("Force-ended {name} (pid {pid}): it did not close in {} s.", grace.as_secs())
}

/// Câu báo đã gửi SIGTERM trước đó, đang chờ tiến trình `name` thoát.
pub fn already_ending(name: &str, pid: i32) -> String {
    format!("Already ending {name} (pid {pid}).")
}

/// Câu báo lỗi khi gửi tín hiệu cho tiến trình `name` thất bại với mã lỗi `errno`.
pub fn failure(name: &str, pid: i32, errno: i32) -> String {
    match errno {
        libc::EPERM => format!("Not allowed to end {name} (pid {pid}): it belongs to another user, so only an administrator can end it."),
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
        assert_eq!(c.button(None, false, ME, t0), Button::Disabled, "danh sách trống");
        assert_eq!(c.button(Some(ME.pid), false, ME, t0), Button::Disabled, "chính cửa sổ này");
        assert_eq!(c.button(Some(400), false, ME, t0), Button::Ready);
        assert_eq!(c.button(Some(400), true, ME, t0), Button::Disabled, "tiến trình của người khác");
        c.request(400, "tre", ME, t0);
        assert_eq!(c.button(Some(400), false, ME, t0), Button::Confirm);
        assert_eq!(c.button(Some(401), false, ME, t0), Button::Ready, "chỉ tiến trình đang hỏi");
        assert_eq!(c.button(Some(400), false, ME, t0 + CONFIRM_FOR), Button::Ready, "hết hạn");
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
        assert_eq!(forced("brave", 9, FORCE_AFTER), "Force-ended brave (pid 9): it did not close in 2 s.");
        assert_eq!(forced("waydroid", 9, WAYDROID_GRACE), "Force-ended waydroid (pid 9): it did not close in 30 s.");
        assert_eq!(already_ending("brave", 9), "Already ending brave (pid 9).");
    }

    #[test]
    fn failures_read_naturally() {
        assert_eq!(failure("sshd", 700, libc::EPERM), "Not allowed to end sshd (pid 700): it belongs to another user, so only an administrator can end it.");
        assert_eq!(failure("brave", 9, libc::ESRCH), "brave (pid 9) has already exited.");
        assert!(failure("brave", 9, libc::EINVAL).starts_with("Could not end brave (pid 9): "));
    }

    #[test]
    fn descendants_are_the_whole_subtree_parents_first() {
        // 10 → 11 → 13, 10 → 12; 20 không liên quan; 500 là chính cửa sổ này (con của 11), 501 con của nó.
        let table = [(10, 1), (11, 10), (12, 10), (13, 11), (20, 1), (500, 11), (501, 500)];
        assert_eq!(descendants(10, &table, 500), [11, 12, 13], "bỏ chính mình và con cháu của mình");
        assert_eq!(descendants(12, &table, 500), Vec::<i32>::new(), "không có con");
        assert_eq!(descendants(99, &table, 500), Vec::<i32>::new(), "pid không có trong bảng");
        // Bảng lệch (pid bị cấp lại giữa lúc đọc) tạo vòng: không lặp mãi, không gồm chính gốc.
        assert_eq!(descendants(30, &[(31, 30), (30, 31)], 500), [31]);
    }

    #[test]
    fn a_critical_descendant_needs_a_second_press() {
        let t = |pid, name: &str| Target { pid, start: 0, name: name.into() };
        assert_eq!(tree_danger(&[t(900, "zsh"), t(901, "cargo")], ME), None);
        let inner = tree_danger(&[t(900, "zsh"), t(401, "tre")], ME).unwrap();
        assert!(inner.starts_with("Also ends tre. "), "{inner}");
        let mut c = Confirm::default();
        let t0 = Instant::now();
        assert_eq!(c.request_tree(900, "tre-term", None, ME, t0), Decision::End, "cây không có gì quan trọng");
        assert!(matches!(c.request_tree(900, "tre-term", Some(inner.clone()), ME, t0), Decision::Ask(_)));
        assert_eq!(c.request_tree(900, "tre-term", Some(inner), ME, t0 + Duration::from_secs(1)), Decision::End);
    }

    #[test]
    fn ending_a_tree_says_how_many_children() {
        assert_eq!(ending_tree("brave", 9, 0), "Ending brave (pid 9)...");
        assert_eq!(ending_tree("zsh", 9, 1), "Ending zsh (pid 9) and 1 child process...");
        assert_eq!(ending_tree("cargo", 9, 5), "Ending cargo (pid 9) and 5 child processes...");
    }

    fn proc_of(uids: (u32, u32), tag: Tag) -> Proc {
        Proc { uids: Some(uids), tag, ..Proc::new(5980, "surfaceflinger", 'S', 40_000) }
    }

    #[test]
    fn waydroid_is_stopped_through_its_session() {
        let session = Target { pid: 4100, start: 7, name: "waydroid".into() };
        // Android `system` (uid 1000 = người dùng của máy): kernel cho giết, nhưng phải dừng cả phiên.
        let (p, hint) = plan(&proc_of((1000, 1000), Tag::Waydroid(Waydroid::Android)), 1000, "datnt", Some(session.clone()));
        assert_eq!(p, Plan::StopWaydroid { session: Some(session.clone()) });
        assert!(hint.unwrap().starts_with("Part of Waydroid"));
        // App Android (uid 10057): không giết được, vẫn dừng được cả Waydroid.
        let (p, hint) = plan(&proc_of((10057, 10057), Tag::Waydroid(Waydroid::Android)), 1000, "uid 10057", None);
        assert_eq!(p, Plan::StopWaydroid { session: None });
        assert!(hint.unwrap().contains("close its window"));
        // Dịch vụ container của root.
        let (p, _) = plan(&proc_of((0, 0), Tag::Waydroid(Waydroid::Host)), 1000, "root", Some(session.clone()));
        assert_eq!(p, Plan::StopWaydroid { session: Some(session) });
        // `waydroid app launch` của mình: kết thúc như thường.
        assert_eq!(plan(&proc_of((1000, 1000), Tag::Waydroid(Waydroid::Tool)), 1000, "datnt", None), (Plan::End, None));
    }

    #[test]
    fn other_users_get_an_explanation_not_an_error() {
        let (p, hint) = plan(&proc_of((0, 0), Tag::None), 1000, "root", None);
        assert_eq!(p, Plan::Refuse("surfaceflinger (pid 5980) runs as root, not as you: only an administrator can end it (sudo kill 5980).".into()));
        assert_eq!(hint.as_deref(), Some("Runs as root: only an administrator can end it."));
        let (p, _) = plan(&proc_of((0, 0), Tag::Container("Docker".into())), 1000, "root", None);
        assert!(matches!(p, Plan::Refuse(m) if m.contains("in a Docker container")));
        assert_eq!(plan(&proc_of((1000, 0), Tag::None), 1000, "datnt", None).0, Plan::End, "sudo mình mở");
        assert_eq!(plan(&proc_of((1000, 1000), Tag::Container("Flatpak".into())), 1000, "datnt", None).0, Plan::End, "Flatpak của mình");
        let unknown = Proc::new(9, "x", 'S', 1);
        assert_eq!(plan(&unknown, 1000, "?", None).0, Plan::End, "chưa đọc được chủ: thử, lỗi thì báo");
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
