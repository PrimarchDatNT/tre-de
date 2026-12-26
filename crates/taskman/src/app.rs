//! Cửa sổ toplevel cỡ cố định (popup như JetBrains Toolbox: nổi trên mọi desktop, không theo
//! rule xếp ô, có thanh tiêu đề do compositor vẽ), bàn phím + chuột, tự vẽ bằng CPU. Không dùng
//! GPU: mở nhẹ và không phụ thuộc driver đồ hoạ — máy quá tải tới đâu cửa sổ này vẫn lên được.
//!
//! Ba cơ chế sinh tồn (cần capability đặt lúc đóng gói, xem PKGBUILD):
//! - `nice -10`: luôn có CPU trước các app khác (compositor cũng là -10).
//! - `mlockall`: kernel không bao giờ swap cửa sổ này ra đĩa. Khoá sau khi khung hình đầu đã vẽ
//!   và gửi đi, lúc kết nối Wayland, bộ đệm SHM, font và ảnh đều đã có; có CAP_IPC_LOCK thì khoá
//!   cả bộ nhớ cấp sau này (MCL_FUTURE).
//! - `oom_score_adj = -1000`: OOM killer không bao giờ chọn nó.
//!
//! Chạy chờ (`--standby`, compositor mở lúc vào phiên): làm hết mọi việc trên, vẽ thử một khung ở tỉ lệ
//! của màn hình rồi khoá bộ nhớ, chưa tạo cửa sổ. Mỗi byte ở stdin là một lần hiện cửa sổ, đóng cửa sổ
//! thì về chờ tiếp, stdin đóng (compositor thoát) thì thoát. Mở mới lúc RAM đã hết thì có khi không
//! bao giờ xong (xem `services/taskman.rs` của compositor).
//!
//! Không có quyền nào trong ba cái thì vẫn chạy bình thường, chỉ mất phần bảo hiểm đó.
//!
//! Thứ tự lúc mở: mọi việc có thể mở tiến trình con (nạp font chạy `fc-match`) và kết nối Wayland
//! làm trước, rồi mới nâng ưu tiên và miễn OOM (tiến trình con thừa hưởng nice và oom_score_adj),
//! rồi bỏ CAP_SYS_NICE, CAP_SYS_RESOURCE (chỉ giữ CAP_IPC_LOCK, MCL_FUTURE cần nó tới lúc thoát).
//! Sau đó chương trình không mở tiến trình con nào nữa.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::reexports::client::protocol::wl_shm;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};

use platform::input::BTN_LEFT;
use platform::memlock::CAP_IPC_LOCK;
use textrender::Canvas;
use ui_kit::retained::{Damage, PixelRect};
use ui_kit::wl;

use crate::draw::{Action, Drawn, Hit, Sort, Tone};
use crate::kill::{self, Decision, Plan, Step, Target, pidfd::PidFd};
use crate::list::{List, Wheel};
use crate::proc::{Tag, Waydroid, owned_by};
use crate::sample::{self, Sampler};
use crate::sys::{History, Stats};
use crate::draw;

/// Hai lần đọc /proc cách nhau ít nhất chừng này (F5 ngay sau lần đọc mỗi giây thì bỏ qua): %CPU
/// tính trên khoảng quá ngắn chỉ có vài tick, nhảy lung tung.
const MIN_SCAN_GAP: Duration = Duration::from_millis(500);

/// Bấm chuột trong khoảng này sau khi danh sách tự sắp lại (đọc /proc mỗi giây) là bấm vào dòng
/// người dùng đã thấy trước đó: mắt thấy dòng mới, nhắm và bấm mất hơn chừng này.
const AIM_GRACE: Duration = Duration::from_millis(300);

/// Lần đọc thứ hai sau khi mở cửa sổ (tốc độ cần hai lần đọc): sớm hơn nhịp mỗi giây cho các thẻ có số
/// nhanh, không sớm hơn [`MIN_SCAN_GAP`].
const FIRST_TICK: Duration = Duration::from_millis(500);

/// Giữ lại các capability trong `keep` (số bit, như CAP_IPC_LOCK = 14), bỏ mọi cái khác khỏi tập
/// effective, permitted và inheritable: bỏ rồi không lấy lại được. Chương trình có file capability
/// (setcap trong PKGBUILD) gọi sau khi đã dùng xong CAP_SYS_NICE / CAP_SYS_RESOURCE, và ngay đầu
/// `--preview` (không cần quyền nào).
pub fn keep_caps(keep: &[u32]) -> std::io::Result<()> {
    // linux/capability.h, phiên bản 3: hai khối 32 bit.
    #[repr(C)]
    struct Header {
        version: u32,
        pid: libc::c_int,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Data {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }
    const VERSION_3: u32 = 0x2008_0522;
    let mut header = Header { version: VERSION_3, pid: 0 };
    let mut data = [Data::default(); 2];
    // An toàn: header và hai khối data đúng bố cục kernel đòi cho phiên bản 3, sống tới hết lời gọi.
    if unsafe { libc::syscall(libc::SYS_capget, &mut header as *mut Header, data.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut mask = [0u32; 2];
    for &bit in keep.iter().filter(|&&b| b < 64) {
        mask[(bit / 32) as usize] |= 1 << (bit % 32);
    }
    if data.iter().zip(mask).all(|(d, m)| (d.effective | d.permitted | d.inheritable) & !m == 0) {
        return Ok(());
    }
    for (d, m) in data.iter_mut().zip(mask) {
        d.effective &= m;
        d.permitted &= m;
        d.inheritable &= m;
    }
    // An toàn: như capget ở trên; capset chỉ thu hẹp quyền của chính tiến trình này (pid 0).
    if unsafe { libc::syscall(libc::SYS_capset, &header as *const Header, data.as_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Nâng ưu tiên CPU (nice -10), miễn OOM, rồi bỏ CAP_SYS_NICE và CAP_SYS_RESOURCE. Gọi sau mọi
/// việc có thể mở tiến trình con: tiến trình con thừa hưởng nice và oom_score_adj (kể cả mức
/// tối thiểu -1000 nó được hạ về), tức là ai cũng mở được một chương trình tuỳ ý mà OOM killer
/// không bao giờ giết. Mỗi bước lỗi thì bỏ qua.
fn survive() {
    // An toàn: setpriority chỉ đổi mức nice của chính luồng này (luồng chính, chưa có luồng nào khác).
    unsafe {
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, -10);
    }
    if let Err(e) = set_oom_score_adj() {
        eprintln!("tre-taskman: không đặt được oom_score_adj ({e}), vẫn tiếp tục");
    }
    if let Err(e) = keep_caps(&[CAP_IPC_LOCK]) {
        eprintln!("tre-taskman: không bỏ được capability thừa ({e})");
    }
}

/// Kết quả giành quyền chạy một cửa sổ.
enum Instance {
    /// Giữ khoá: giữ file tới khi thoát (bị giết thì kernel tự nhả khoá).
    First(std::fs::File),
    /// Đã có cửa sổ khác đang chạy.
    Running,
    /// Không tạo được file khoá: vẫn mở cửa sổ, chỉ mất phần chống mở trùng.
    Unknown,
}

/// Tên file khoá, riêng cho từng compositor: bản chạy chờ giữ khoá suốt phiên, không được chặn phiên khác của
/// cùng người dùng (TRE lồng, desktop thứ hai). WAYLAND_DISPLAY có khi là cả đường dẫn.
fn lock_name(display: Option<&std::ffi::OsStr>) -> String {
    let display = display.and_then(|d| std::path::Path::new(d).file_name()).unwrap_or_default();
    format!("tre-taskman-{}.lock", display.to_string_lossy())
}

/// Giữ độc quyền chạy một cửa sổ: khoá file `lock_name` trong thư mục chạy của phiên (XDG_RUNTIME_DIR, không có
/// thì ~/.cache).
fn single_instance() -> Instance {
    use std::os::fd::AsRawFd;
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
    else {
        return Instance::Unknown;
    };
    let name = lock_name(std::env::var_os("WAYLAND_DISPLAY").as_deref());
    let Ok(file) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(name)) else {
        return Instance::Unknown;
    };
    // An toàn: flock trên file vừa mở, không đụng bộ nhớ nào.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Instance::First(file);
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK) { Instance::Running } else { Instance::Unknown }
}

/// Đặt oom_score_adj = -1000. Chương trình có file capability (setcap trong PKGBUILD) bị kernel
/// đánh dấu không dump được, khi đó file trong /proc/self thuộc root và mở để ghi bị từ chối
/// (EACCES) dù có CAP_SYS_RESOURCE: bật dumpable trong lúc ghi rồi tắt lại.
fn set_oom_score_adj() -> std::io::Result<()> {
    const PATH: &str = "/proc/self/oom_score_adj";
    let err = match std::fs::write(PATH, "-1000") {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => e,
        other => return other,
    };
    // An toàn: prctl chỉ đọc/đổi cờ dumpable của chính tiến trình này.
    if unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) } == 1 {
        // Vẫn dump được: bị từ chối vì thiếu CAP_SYS_RESOURCE, thử lại cũng vậy.
        return Err(err);
    }
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) };
    let result = std::fs::write(PATH, "-1000");
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) };
    result
}

/// Bộ nhớ đã xin thì giữ luôn, không trả kernel: mỗi khung hình dùng một ảnh vài MB, trả rồi xin lại
/// thì lúc máy hết RAM lần vẽ nào cũng phải chờ.
fn keep_heap() {
    // An toàn: mallopt chỉ đổi cách glibc giữ bộ nhớ của tiến trình này.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_MMAP_MAX, 0);
        libc::mallopt(libc::M_TRIM_THRESHOLD, -1);
    }
}

/// Khoá bộ nhớ của mình trong RAM. MCL_FUTURE (khoá cả bộ nhớ cấp sau này) chỉ khi có
/// CAP_IPC_LOCK: không có thì lần cấp thêm vượt RLIMIT_MEMLOCK sẽ thất bại (chương trình dừng).
/// Không dùng MCL_ONFAULT: nạp sẵn cả phần code chưa chạy tới (đường kết thúc tiến trình).
fn lock_memory() {
    let full = platform::memlock::can_lock_all();
    let flags = if full { libc::MCL_CURRENT | libc::MCL_FUTURE } else { libc::MCL_CURRENT };
    // An toàn: mlockall chỉ đổi cách kernel giữ trang của tiến trình này.
    if unsafe { libc::mlockall(flags) } != 0 {
        eprintln!("tre-taskman: mlockall không chạy được (thiếu capability), vẫn tiếp tục");
    }
}

/// Tỉ lệ của khung đầu, khi chưa biết cửa sổ hiện ở màn hình nào: mọi màn hình cùng tỉ lệ thì là nó (khỏi vẽ khung
/// sai cỡ rồi xin thêm bộ đệm), không thì 1. Bề mặt mới được coi là ở tỉ lệ 1, `scale_factor_changed` chỉ báo khi
/// khác: đoán lớn hơn 1 mà sai thì ở màn hình tỉ lệ 1 không có ai sửa lại.
fn first_scale(mut outputs: impl Iterator<Item = i32>) -> f32 {
    let first = outputs.next().unwrap_or(1).max(1);
    if outputs.all(|s| s == first) { first as f32 } else { 1.0 }
}

/// Đọc stdin của bản chạy chờ: `Some(true)` là hiện cửa sổ, `Some(false)` là compositor đã thoát.
fn read_wake(mut stdin: impl Read) -> Option<bool> {
    match stdin.read(&mut [0u8; 64]) {
        Ok(n) => Some(n > 0),
        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => None,
        Err(_) => Some(false),
    }
}

/// Bản khác đang chạy: nhờ compositor hiện cửa sổ của nó. Ngoài TRE thì không có ai để nhờ.
fn ask_compositor() {
    let Some(path) = ipc::discover() else { return };
    let sent = std::os::unix::net::UnixStream::connect(path).and_then(|mut s| s.write_all(ipc::encode(&ipc::Command::Taskman).as_bytes()));
    if let Err(e) = sent {
        eprintln!("tre-taskman: đang chạy rồi, không nhờ được compositor hiện cửa sổ ({e})");
    }
}

/// SIGTERM cho đúng tiến trình (`pid`, `start`): qua pidfd (trả về pidfd để SIGKILL sau nếu nó
/// không thoát), kernel không có pidfd thì kill(pid). Cả hai đường đều kiểm tra lại pid chưa bị
/// cấp cho tiến trình khác ngay trước khi gửi. Lỗi: mã errno.
fn send_term(pid: i32, start: u64) -> Result<Option<PidFd>, i32> {
    let errno = |e: std::io::Error| e.raw_os_error().unwrap_or(0);
    match PidFd::open(pid) {
        Ok(fd) => {
            // pidfd mở sau lần đọc /proc: pid phải vẫn là tiến trình đang hiện.
            if !sample::same_process(pid, start) {
                return Err(libc::ESRCH);
            }
            fd.signal(libc::SIGTERM).map_err(errno)?;
            Ok(Some(fd))
        }
        Err(e) if e.raw_os_error() == Some(libc::ESRCH) => Err(libc::ESRCH),
        Err(e) => {
            // Kernel cũ không có pidfd (ENOSYS): kill bằng pid ngay sau khi kiểm tra lại lúc bắt
            // đầu (khe giữa hai việc còn lại vài micro giây), không hẹn SIGKILL vì lúc tới hạn pid
            // có thể đã thuộc tiến trình khác.
            eprintln!("tre-taskman: không mở được pidfd ({e}), gửi SIGTERM thường cho pid {pid}");
            if !sample::same_process(pid, start) {
                return Err(libc::ESRCH);
            }
            // An toàn: kill chỉ gửi tín hiệu; pid > 0 (tên thư mục số trong /proc).
            if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 { Ok(None) } else { Err(errno(std::io::Error::last_os_error())) }
        }
    }
}

/// Chạy `waydroid session stop` (không có phiên Waydroid nào của mình để gửi SIGTERM). Tiến trình con
/// không được thừa hưởng phần sinh tồn của cửa sổ này: trả nice về 0 và oom_score_adj về 0 (tăng thì
/// không cần quyền; tiến trình có file capability không dump được nên /proc/self thuộc root, bật
/// dumpable trước khi ghi, như `set_oom_score_adj`). mlockall không theo qua fork / exec, capability
/// cũng mất khi exec một chương trình thường.
fn spawn_waydroid_stop() -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new("waydroid");
    cmd.args(["session", "stop"]).stdin(Stdio::null());
    // An toàn: chỉ gọi hàm hệ thống an toàn sau fork (setpriority, prctl, open, write, close), không cấp
    // phát; đường dẫn là chuỗi C hằng.
    unsafe {
        cmd.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS, 0, 0);
            libc::prctl(libc::PR_SET_DUMPABLE, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong);
            let fd = libc::open(c"/proc/self/oom_score_adj".as_ptr(), libc::O_WRONLY);
            if fd >= 0 {
                libc::write(fd, b"0".as_ptr().cast(), 1);
                libc::close(fd);
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// Chép phần `r` của ảnh RGB `canvas` vào ảnh B, G, R, 0xff `dst` cùng cỡ.
fn bgrx_rect(canvas: &Canvas, dst: &mut [u8], r: PixelRect) {
    let w = canvas.width as usize;
    for y in r.y.max(0) as usize..(r.y.max(0) as usize + r.h as usize).min(canvas.height as usize) {
        for x in r.x.max(0) as usize..(r.x.max(0) as usize + r.w as usize).min(w) {
            let (s, d) = ((y * w + x) * 3, (y * w + x) * 4);
            dst[d..d + 4].copy_from_slice(&[canvas.pixels[s + 2], canvas.pixels[s + 1], canvas.pixels[s], 0xff]);
        }
    }
}

/// Tiến trình đã nhận SIGTERM qua pidfd, chờ thoát.
struct Pending {
    fd: PidFd,
    pid: i32,
    name: String,
    /// Tới lúc này còn sống thì SIGKILL.
    force_at: Instant,
}

struct App {
    registry_state: RegistryState,
    compositor: CompositorState,
    xdg: XdgShell,
    shm: Shm,
    pool: SlotPool,
    seat_state: SeatState,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    output_state: OutputState,
    scale: f32,
    loop_handle: LoopHandle<'static, App>,
    qh: QueueHandle<App>,

    /// Không có khi đang chạy chờ.
    window: Option<Window>,
    /// Đồng hồ mỗi giây (đọc /proc, vẽ lại) đang chạy; chỉ chạy khi có cửa sổ.
    ticking: bool,
    configured: bool,
    width: u32,
    height: u32,
    /// Đóng cửa sổ: thoát, hoặc về chạy chờ.
    exit: bool,
    /// Compositor đã thoát (stdin của bản chạy chờ đóng): thoát hẳn.
    orphan: bool,
    /// Đã khoá bộ nhớ (sau khung hình đầu).
    locked: bool,

    fonts: draw::Fonts,
    /// Ảnh đang hiện và các phần trên nó (giữ qua các lần đóng / mở: mở lại chỉ vẽ phần khác).
    frame: Option<Drawn>,
    /// `frame` đã đổi sang định dạng bộ đệm Wayland; chỉ vùng vẽ lại được đổi lại.
    bgrx: Vec<u8>,
    /// Bề mặt mới tạo chưa có ảnh: lần gửi đầu phải gửi cả ảnh dù không phần nào đổi.
    fresh_surface: bool,
    /// State đã đổi từ lần vẽ trước: vẽ một lần sau loạt sự kiện đang chờ (`flush`).
    dirty: bool,
    /// Chuột đang ở trên phần bấm được nào.
    hover: Option<Hit>,

    sampler: Sampler,
    stats: Stats,
    history: History,
    list: List,
    wheel: Wheel,
    last_scan: Option<Instant>,
    /// Các dòng đang hiện trước lần đọc /proc gần nhất làm chúng đổi, và lúc đổi (xem [`AIM_GRACE`]).
    /// Người dùng tự cuộn / dời vệt chọn / đổi cột sắp xếp thì bỏ.
    reordered: Option<(Vec<(i32, u64)>, Instant)>,
    /// `waydroid session stop` đang chạy (dọn khi nó thoát).
    helpers: Vec<Child>,

    me: kill::Me,
    confirm: kill::Confirm,
    status: kill::Status,
    /// SIGTERM đã gửi, chờ thoát; quá hạn thì SIGKILL.
    pending: Vec<Pending>,
}

pub fn run(standby: bool, show: bool) -> Result<(), Box<dyn std::error::Error>> {
    // Một cửa sổ mỗi lúc: spam Ctrl+Shift+Esc không mở thêm cửa sổ nữa.
    let _lock = match single_instance() {
        Instance::First(file) => Some(file),
        Instance::Running => {
            // Bản chạy chờ thì không nhờ: compositor vừa mở nó, nhờ lại là chạy vòng.
            if !standby {
                ask_compositor();
            }
            return Ok(());
        }
        Instance::Unknown => {
            eprintln!("tre-taskman: không tạo được file khoá, vẫn mở cửa sổ (có thể mở trùng)");
            None
        }
    };
    // Log vào session.log qua luồng riêng: ổ đang ghi dồn thì luồng ghi phải chờ (platform::logpipe).
    platform::logpipe::detach("tre-taskman");
    keep_heap();
    // Nạp font có thể chạy `fc-match`: làm trước `survive`, để tiến trình con không thừa hưởng
    // nice -10 và oom_score_adj -1000.
    let Some(fonts) = draw::Fonts::load() else {
        return Err("không tìm thấy font để vẽ".into());
    };

    let conn = Connection::connect_to_env()?;
    let (globals, mut event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let xdg = XdgShell::bind(&globals, &qh)?;
    let seat_state = SeatState::new(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new()?;
    // Đủ hai ảnh ở tỉ lệ 1; tỉ lệ lớn hơn thì lần vẽ thử của bản chạy chờ (hay lần vẽ đầu) nới ra, trước
    // khi khoá bộ nhớ.
    let pool = SlotPool::new(2 * draw::WIDTH as usize * draw::HEIGHT as usize * 4, &shm)?;

    // Bảo hiểm sinh tồn (mỗi cái lỗi thì bỏ qua, không chặn cửa sổ mở), rồi bỏ quyền thừa. Từ đây
    // không mở tiến trình con nào nữa.
    survive();
    // An toàn: sysconf và getppid không nhận con trỏ nào.
    let page_kb = (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) / 1024) as u64;
    let ppid = unsafe { libc::getppid() };
    // Luồng đọc dòng lệnh: tạo sau `survive` (thừa hưởng nice -10), trước mlockall.
    let sampler = Sampler::new(page_kb);
    let parent_comm = std::fs::read_to_string(format!("/proc/{ppid}/comm")).unwrap_or_default();

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        compositor,
        xdg,
        shm,
        pool,
        seat_state,
        keyboard: None,
        pointer: None,
        output_state,
        scale: 1.0,
        loop_handle: event_loop.handle(),
        qh,
        window: None,
        ticking: false,
        configured: false,
        width: draw::WIDTH as u32,
        height: draw::HEIGHT as u32,
        exit: false,
        orphan: false,
        locked: false,
        fonts,
        frame: None,
        bgrx: Vec::new(),
        fresh_surface: false,
        dirty: false,
        hover: None,
        sampler,
        stats: Stats::default(),
        history: History::default(),
        list: List::new(Sort::Ram),
        wheel: Wheel::default(),
        last_scan: None,
        reordered: None,
        helpers: Vec::new(),
        me: kill::Me { pid: std::process::id() as i32, parent: kill::parent_compositor(ppid, &parent_comm) },
        confirm: kill::Confirm::default(),
        status: kill::Status::default(),
        pending: Vec::new(),
    };

    if standby {
        // Hỏi tỉ lệ màn hình rồi vẽ thử một khung, để lần hiện đầu không phải nạp hay xin thêm gì.
        event_queue.roundtrip(&mut app)?;
        app.warm_up();
        let stdin = std::fs::File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
        app.loop_handle.insert_source(Generic::new(stdin, Interest::READ, Mode::Level), |_, stdin, app| {
            match read_wake(&**stdin) {
                Some(true) => app.show(),
                Some(false) => (app.exit, app.orphan) = (true, true),
                None => {}
            }
            Ok(PostAction::Continue)
        })?;
    }
    if show {
        app.show();
    }

    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;
    loop {
        while !app.exit {
            event_loop.dispatch(None, &mut app)?;
            app.flush();
        }
        if app.orphan || !standby {
            return Ok(());
        }
        app.hide();
    }
}

impl App {
    /// Tạo cửa sổ và bắt đầu đọc số liệu (lần hai sau [`FIRST_TICK`], rồi mỗi giây). Đang có cửa sổ thì
    /// thôi (đưa nó ra trước là việc của compositor).
    fn show(&mut self) {
        if self.window.is_some() {
            return;
        }
        self.scale = first_scale(self.output_scales());
        let surface = self.compositor.create_surface(&self.qh);
        // Cửa sổ toplevel cỡ cố định (min = max): compositor cho nổi trên mọi desktop như hộp công
        // cụ JetBrains Toolbox, không theo rule xếp ô, và vẽ thanh tiêu đề cho nó (server-side).
        let window = self.xdg.create_window(surface, WindowDecorations::RequestServer, &self.qh);
        window.set_title("Task Manager");
        window.set_app_id("tre-taskman");
        window.set_min_size(Some((self.width, self.height)));
        window.set_max_size(Some((self.width, self.height)));
        window.commit();
        self.window = Some(window);
        self.fresh_surface = true;
        self.rescan();
        if self.ticking {
            return;
        }
        let every = Duration::from_secs(1);
        let timer = self.loop_handle.insert_source(Timer::from_duration(FIRST_TICK), move |_, _, app| {
            app.ticking = app.window.is_some();
            if !app.ticking {
                return TimeoutAction::Drop;
            }
            app.rescan();
            app.force_pending();
            app.helpers.retain_mut(|c| matches!(c.try_wait(), Ok(None)));
            app.dirty = true;
            TimeoutAction::ToDuration(every)
        });
        match timer {
            Ok(_) => self.ticking = true,
            Err(e) => eprintln!("tre-taskman: không hẹn được giờ đọc lại mỗi giây ({e})"),
        }
    }

    /// Đóng cửa sổ và về chạy chờ: lần hiện sau bắt đầu như mới mở (sắp theo RAM, chưa chọn gì, biểu đồ
    /// trống). Hẹn SIGKILL cũng bỏ, như khi đóng cửa sổ là thoát. Ảnh đã vẽ thì giữ.
    fn hide(&mut self) {
        self.window = None;
        self.configured = false;
        self.exit = false;
        self.forget();
    }

    /// Bỏ những gì chỉ có nghĩa trong một lần mở cửa sổ.
    fn forget(&mut self) {
        self.list = List::new(Sort::Ram);
        self.wheel = Wheel::default();
        self.sampler.reset();
        self.stats = Stats::default();
        self.history = History::default();
        self.last_scan = None;
        self.reordered = None;
        self.hover = None;
        self.confirm = kill::Confirm::default();
        self.status = kill::Status::default();
        self.pending.clear();
    }

    fn output_scales(&self) -> impl Iterator<Item = i32> + '_ {
        self.output_state.outputs().filter_map(|o| self.output_state.info(&o)).map(|i| i.scale_factor)
    }

    /// Vẽ thử ở tỉ lệ của màn hình (font, hình chữ, ảnh, bộ đệm SHM đều được cấp và chạm tới) rồi khoá
    /// hết trong RAM. Hai bộ đệm cùng lúc: khung thứ hai tới khi compositor còn giữ bộ đệm của khung đầu.
    fn warm_up(&mut self) {
        self.scale = self.output_scales().max().unwrap_or(1).max(1) as f32;
        self.rescan();
        drop((self.render(true), self.render(true)));
        self.forget();
        self.locked = true;
        lock_memory();
    }

    fn rows(&self) -> usize {
        draw::rows_for(self.height as f32)
    }

    /// Đọc lại số liệu (/proc, /sys: toàn bộ trong RAM của kernel, không đụng đĩa). Lần đọc trước chưa
    /// quá MIN_SCAN_GAP thì bỏ qua. Không vẽ.
    fn rescan(&mut self) {
        let now = Instant::now();
        if self.last_scan.is_some_and(|t| now.duration_since(t) < MIN_SCAN_GAP) {
            return;
        }
        self.last_scan = Some(now);
        let (stats, rows) = self.sampler.sample();
        self.history.push(&stats);
        self.stats = stats;
        let visible = self.rows();
        let before = self.list.visible_keys(visible);
        if self.list.replace(rows, visible) {
            self.selection_changed();
        }
        if self.list.visible_keys(visible) != before {
            self.reordered = Some((before, now));
        }
        self.dirty = true;
    }

    /// Vệt chọn sang tiến trình khác: huỷ lần hỏi lại đang chờ (cùng câu cảnh báo của nó).
    fn selection_changed(&mut self) {
        if self.confirm.cancel() {
            self.status.clear();
        }
    }

    /// Tiến trình đã nhận SIGTERM: đã thoát thì bỏ (đóng pidfd); quá hạn mà vẫn sống thì SIGKILL qua
    /// đúng pidfd đó, không thể trúng tiến trình khác dù pid đã được cấp lại.
    fn force_pending(&mut self) {
        let now = Instant::now();
        let mut forced = None;
        self.pending.retain(|p| match kill::step(p.fd.exited(), now, p.force_at) {
            Step::Gone => false,
            Step::Wait => true,
            Step::Force => {
                match p.fd.signal(libc::SIGKILL) {
                    Ok(()) => {
                        eprintln!("tre-taskman: SIGKILL tiến trình {} ({}) vì không thoát sau SIGTERM", p.name, p.pid);
                        forced = Some(kill::forced(&p.name, p.pid));
                    }
                    Err(e) => eprintln!("tre-taskman: không SIGKILL được {} ({}): {e}", p.name, p.pid),
                }
                false
            }
        });
        if let Some(msg) = forced {
            self.status.set(msg, Tone::Info, now);
            self.dirty = true;
        }
    }

    /// Tiến trình `waydroid session` của mình đang chạy (cái mở sớm nhất), để dừng Waydroid.
    fn waydroid_session(&self) -> Option<Target> {
        let me = self.sampler.my_uid;
        self.list
            .rows
            .iter()
            .map(|r| &r.proc)
            .filter(|p| p.tag == Tag::Waydroid(Waydroid::Session) && p.uids.is_some_and(|u| owned_by(u, me)))
            .min_by_key(|p| p.start)
            .map(|p| Target { pid: p.pid, start: p.start, name: p.comm.clone() })
    }

    /// Bấm End task trên tiến trình đang chọn làm gì, và câu ngắn về nó (xem `kill::plan`).
    fn plan(&self) -> Option<(Plan, Option<String>)> {
        let p = self.list.selected()?;
        let owner = p.uids.map_or_else(|| "another user".to_string(), |u| self.sampler.user(u.0));
        Some(kill::plan(p, self.sampler.my_uid, &owner, self.waydroid_session()))
    }

    /// Bấm nút End task / phím Del. Tiến trình của người khác: giải thích. Một phần của Waydroid: hỏi
    /// lại, rồi dừng cả Waydroid. Còn lại: kết thúc tiến trình đang chọn cùng mọi con cháu của nó (kết
    /// thúc `cargo` mà để `rustc` chạy tiếp thì máy vẫn quá tải); trong cây có tiến trình mà kết thúc là
    /// mất cả phiên thì hỏi lại trước; rồi SIGTERM, FORCE_AFTER sau vẫn sống thì SIGKILL (xem
    /// `force_pending`).
    fn end_task(&mut self) {
        let now = Instant::now();
        let Some((plan, _)) = self.plan() else { return };
        let Some(p) = self.list.selected() else { return };
        let (pid, start, name) = (p.pid, p.start, p.comm.clone());
        match plan {
            Plan::Refuse(msg) => {
                self.confirm.cancel();
                self.status.set(msg, Tone::Error, now);
            }
            Plan::StopWaydroid { session } => match self.confirm.request_tree(pid, &name, Some(kill::STOP_WAYDROID.into()), self.me, now) {
                Decision::Refuse(msg) => self.status.set(msg, Tone::Error, now),
                Decision::Ask(msg) => self.status.set(msg, Tone::Warn, now),
                Decision::End => self.stop_waydroid(session, now),
            },
            Plan::End => {
                let kids = self.children_of(pid, start);
                let inner = kill::tree_danger(&kids, self.me);
                match self.confirm.request_tree(pid, &name, inner, self.me, now) {
                    Decision::Refuse(msg) => self.status.set(msg, Tone::Error, now),
                    Decision::Ask(msg) => self.status.set(msg, Tone::Warn, now),
                    Decision::End => self.terminate(pid, start, &name, &kids, now),
                }
            }
        }
    }

    /// Dừng cả Waydroid: SIGTERM phiên `waydroid session` của mình (nó tự báo dịch vụ container dừng
    /// Android, rồi thoát), cho nó [`kill::WAYDROID_GRACE`] trước khi SIGKILL. Không có phiên nào (đã
    /// chết, hay phiên của người khác) thì chạy `waydroid session stop`: dịch vụ container nhận lệnh dừng
    /// từ mọi người dùng.
    fn stop_waydroid(&mut self, session: Option<Target>, now: Instant) {
        self.pending.retain(|p| !p.fd.exited());
        if let Some(t) = session {
            if self.pending.iter().any(|p| p.pid == t.pid) {
                self.status.set("Already stopping Waydroid.", Tone::Info, now);
                return;
            }
            match send_term(t.pid, t.start) {
                Ok(fd) => {
                    eprintln!("tre-taskman: dừng Waydroid: SIGTERM phiên {} ({})", t.name, t.pid);
                    if let Some(fd) = fd {
                        self.pending.push(Pending { fd, pid: t.pid, name: t.name.clone(), force_at: now + kill::WAYDROID_GRACE });
                    }
                    self.status.set(kill::stopping_waydroid(&t), Tone::Info, now);
                    return;
                }
                // Phiên vừa thoát: thử bằng lệnh.
                Err(libc::ESRCH) => {}
                Err(errno) => {
                    self.status.set(kill::failure(&t.name, t.pid, errno), Tone::Error, now);
                    return;
                }
            }
        }
        match spawn_waydroid_stop() {
            Ok(child) => {
                eprintln!("tre-taskman: dừng Waydroid: chạy waydroid session stop (pid {})", child.id());
                self.helpers.push(child);
                self.status.set(kill::STOPPING_WAYDROID_CMD, Tone::Info, now);
            }
            Err(e) => self.status.set(format!("Could not run \"waydroid session stop\": {e}."), Tone::Error, now),
        }
    }

    /// Con cháu của tiến trình (`pid`, `start`), cha trước con, đọc lại /proc lúc này (danh sách
    /// đang hiện có thể cũ tới một giây). Không gồm chính cửa sổ này. Tiến trình đó đã thoát (pid
    /// có thể đã thuộc tiến trình khác) thì không có con cháu nào.
    fn children_of(&self, pid: i32, start: u64) -> Vec<kill::Target> {
        let all = sample::read_all(4);
        if !all.iter().any(|s| s.pid == pid && s.start == start) {
            return Vec::new();
        }
        let by_pid: HashMap<i32, &crate::proc::Stat> = all.iter().map(|s| (s.pid, s)).collect();
        let table: Vec<(i32, i32)> = all.iter().map(|s| (s.pid, s.ppid)).collect();
        kill::descendants(pid, &table, self.me.pid)
            .into_iter()
            .filter_map(|k| by_pid.get(&k))
            .map(|s| kill::Target { pid: s.pid, start: s.start, name: s.comm.clone() })
            .collect()
    }

    /// Gửi SIGTERM cho tiến trình rồi cho từng con cháu `kids` (qua pidfd, kiểm tra lại lúc bắt
    /// đầu của từng cái) và hẹn SIGKILL; kết quả lên dòng trạng thái. Không gửi được cho tiến trình
    /// đang chọn (EPERM, đã thoát) thì không đụng tới con cháu của nó.
    fn terminate(&mut self, pid: i32, start: u64, name: &str, kids: &[kill::Target], now: Instant) {
        // Bỏ mục đã thoát (pid có thể đã được cấp lại). Còn mục của đúng tiến trình này: đã gửi
        // SIGTERM mà nó chưa thoát, không gửi lại, không hẹn SIGKILL lần hai.
        self.pending.retain(|p| !p.fd.exited());
        if self.pending.iter().any(|p| p.pid == pid) {
            self.status.set(kill::already_ending(name, pid), Tone::Info, now);
            return;
        }
        match send_term(pid, start) {
            Ok(fd) => {
                eprintln!("tre-taskman: SIGTERM tiến trình {name} ({pid})");
                if let Some(fd) = fd {
                    self.pending.push(Pending { fd, pid, name: name.to_string(), force_at: now + kill::FORCE_AFTER });
                }
            }
            Err(errno) => {
                self.status.set(kill::failure(name, pid, errno), Tone::Error, now);
                return;
            }
        }
        let mut ended = 0;
        for k in kids {
            if self.pending.iter().any(|p| p.pid == k.pid) {
                continue;
            }
            // Con cháu của người dùng khác (EPERM) hay đã thoát (ESRCH): bỏ qua.
            if let Ok(fd) = send_term(k.pid, k.start) {
                ended += 1;
                if let Some(fd) = fd {
                    self.pending.push(Pending { fd, pid: k.pid, name: k.name.clone(), force_at: now + kill::FORCE_AFTER });
                }
            }
        }
        if ended > 0 {
            eprintln!("tre-taskman: SIGTERM {ended} tiến trình con cháu của {name} ({pid})");
        }
        self.status.set(kill::ending_tree(name, pid, ended), Tone::Info, now);
    }

    /// Một phím. `repeat`: phím đang giữ tự lặp — Del và F5 bỏ qua (giữ Del không được kết thúc
    /// hàng loạt tiến trình), phím di chuyển thì lặp được. Không có phím tắt chữ cái: gõ nhầm một
    /// chữ không được giết tiến trình nào.
    fn key(&mut self, event: &KeyEvent, repeat: bool) {
        let visible = self.rows();
        let moved = match event.keysym {
            Keysym::Escape => {
                self.exit = true;
                return;
            }
            Keysym::Delete | Keysym::KP_Delete if !repeat => {
                self.end_task();
                false
            }
            Keysym::F5 if !repeat => {
                self.rescan();
                false
            }
            Keysym::Up => self.nav(|l| l.move_by(-1, visible)),
            Keysym::Down => self.nav(|l| l.move_by(1, visible)),
            Keysym::Home => self.nav(|l| l.select(0, visible)),
            Keysym::End => self.nav(|l| l.select(usize::MAX, visible)),
            Keysym::Page_Up => self.nav(|l| l.move_by(-(visible as isize), visible)),
            Keysym::Page_Down => self.nav(|l| l.move_by(visible as isize, visible)),
            _ => return,
        };
        if moved {
            self.selection_changed();
        }
        self.dirty = true;
    }

    /// Người dùng tự dời vệt chọn (có thể cuộn danh sách): từ đây bấm chuột theo đúng những gì
    /// đang hiện (xem [`AIM_GRACE`]).
    fn nav(&mut self, f: impl FnOnce(&mut List) -> bool) -> bool {
        self.reordered = None;
        f(&mut self.list)
    }

    /// Phần bấm được dưới (x, y) của ảnh đang hiện.
    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.frame.as_ref().and_then(|f| ui_kit::hit_test(&f.regions(), x, y))
    }

    /// Chuột tới (x, y), hay rời cửa sổ (`None`): chỉ phần có câu trả lời "đang rê chuột" đổi mới vẽ lại.
    fn hover_at(&mut self, at: Option<(f32, f32)>) {
        let hover = at.and_then(|(x, y)| self.hit_at(x, y));
        if hover != self.hover {
            self.hover = hover;
            self.dirty = true;
        }
    }

    /// Bấm chuột trái. Không đọc lại /proc (chỉ đồng hồ mỗi giây và F5 đọc): đổi cột sắp xếp chỉ
    /// sắp lại danh sách đang có.
    fn click(&mut self, x: f32, y: f32) {
        let now = Instant::now();
        let visible = self.rows();
        match self.hit_at(x, y) {
            Some(Hit::Sort(sort)) => {
                self.reordered = None;
                self.list.set_sort(sort, visible);
            }
            Some(Hit::Row(i)) => {
                // Danh sách vừa tự sắp lại chưa tới AIM_GRACE: người dùng nhắm vào tiến trình đã
                // thấy ở dòng đó trước khi sắp lại (nó đã thoát thì không chọn gì).
                let aimed = self.reordered.as_ref().filter(|(_, at)| now.duration_since(*at) < AIM_GRACE).and_then(|(old, _)| old.get(i).copied());
                let changed = match aimed {
                    Some(k) => self.list.select_key(k, visible),
                    None => self.list.select_row(i, visible),
                };
                if changed {
                    self.selection_changed();
                }
            }
            Some(Hit::Kill) => self.end_task(),
            None => return,
        }
        self.dirty = true;
    }

    /// Đưa ảnh về state lúc này (chỉ vẽ lại phần đổi) rồi chép vào một bộ đệm của `pool`. `force`: cần
    /// một bộ đệm dù không có gì đổi (bề mặt mới, vẽ thử). `None`: không có gì để gửi, hay không cấp được.
    fn render(&mut self, force: bool) -> Option<(Buffer, Damage)> {
        let now = Instant::now();
        let selected = self.list.selected();
        let (plan, hint) = self.plan().unzip();
        let refused = matches!(plan, Some(Plan::Refuse(_)));
        let button = self.confirm.button(selected.map(|p| p.pid), refused, self.me, now);
        let action = if matches!(plan, Some(Plan::StopWaydroid { .. })) { Action::StopWaydroid } else { Action::EndTask };
        let hint = hint.flatten();
        let view = draw::View {
            stats: &self.stats,
            history: &self.history,
            rows: &self.list.rows,
            sel: self.list.selected_index(),
            scroll: self.list.scroll,
            sort: self.list.sort,
            status: self.status.visible(now),
            hint: hint.as_deref(),
            button,
            action,
        };
        let size = (self.width, self.height);
        let damage = match self.frame.as_mut() {
            Some(frame) => draw::update(&mut self.fonts, frame, &view, size, self.scale, self.hover),
            None => {
                self.frame = Some(draw::draw(&mut self.fonts, &view, size, self.scale, self.hover));
                Damage::Full
            }
        };
        let canvas = &self.frame.as_ref()?.canvas;
        let len = canvas.pixels.len() / 3 * 4;
        let damage = if self.bgrx.len() != len { Damage::Full } else { damage };
        match &damage {
            Damage::None if !force => return None,
            Damage::None => {}
            Damage::Full => {
                self.bgrx.resize(len, 0);
                ui_kit::pixels::write_bgrx(canvas, &mut self.bgrx);
            }
            Damage::Rects(rects) => rects.iter().for_each(|r| bgrx_rect(canvas, &mut self.bgrx, *r)),
        }
        let (w, h) = (canvas.width as i32, canvas.height as i32);
        let Ok((buffer, data)) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Xrgb8888) else {
            eprintln!("tre-taskman: không cấp được bộ nhớ cho ảnh {w}×{h}");
            return None;
        };
        data[..len].copy_from_slice(&self.bgrx);
        Some((buffer, if force { Damage::Full } else { damage }))
    }

    /// Vẽ nếu state đã đổi (sau mỗi loạt sự kiện), chỉ báo compositor các vùng vẽ lại.
    fn flush(&mut self) {
        if !self.dirty || self.window.is_none() || !self.configured {
            return;
        }
        self.dirty = false;
        let fresh = self.fresh_surface;
        let Some((buffer, damage)) = self.render(fresh) else { return };
        let Some(window) = &self.window else { return };
        let surface = window.wl_surface();
        wl::set_scale(surface, None, (self.width as i32, self.height as i32), self.scale);
        match &damage {
            Damage::Rects(rects) => rects.iter().for_each(|r| surface.damage_buffer(r.x, r.y, r.w as i32, r.h as i32)),
            _ => surface.damage_buffer(0, 0, i32::MAX, i32::MAX),
        }
        if buffer.attach_to(surface).is_ok() {
            window.commit();
            self.fresh_surface = false;
            // Khung hình đầu đã gửi: kết nối Wayland, bộ đệm SHM, font đều đã có, khoá hết.
            if !self.locked {
                self.locked = true;
                lock_memory();
            }
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        let factor = factor.max(1) as f32;
        if factor != self.scale {
            self.scale = factor;
            self.dirty = true;
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl WindowHandler for App {
    /// Nút đóng trên thanh tiêu đề (do compositor vẽ) hay phím tắt của desktop: thoát.
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    /// Compositor báo cỡ/trạng thái: vẽ lại. Cỡ do mình chọn (cửa sổ cỡ cố định) nên không
    /// cần theo `configure.new_size`.
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, _: WindowConfigure, _: u32) {
        self.configured = true;
        self.dirty = true;
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(&event, false);
    }

    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(&event, true);
    }

    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            match &event.kind {
                PointerEventKind::Press { button, .. } if *button == BTN_LEFT => {
                    self.click(event.position.0 as f32, event.position.1 as f32);
                }
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    self.hover_at(Some((event.position.0 as f32, event.position.1 as f32)));
                }
                PointerEventKind::Leave { .. } => self.hover_at(None),
                // Bánh xe / bàn di chuột: cuộn danh sách (3 dòng một nấc), không dời vệt chọn.
                PointerEventKind::Axis { vertical, .. } => {
                    let rows = self.wheel.add(vertical.value120, vertical.discrete, vertical.absolute, f64::from(draw::ROW_H));
                    if rows != 0 && self.list.scroll_by(rows, self.rows()) {
                        self.reordered = None;
                        self.dirty = true;
                    }
                }
                _ => {}
            }
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

smithay_client_toolkit::delegate_registry!(App);
smithay_client_toolkit::delegate_dispatch2!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    smithay_client_toolkit::registry_handlers![OutputState, SeatState];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_compositor_has_its_own_lock() {
        let name = |d: &str| lock_name(Some(d.as_ref()));
        assert_ne!(name("wayland-1"), name("wayland-2"));
        assert_eq!(name("/run/user/1000/wayland-1"), name("wayland-1"));
        assert_eq!(lock_name(None), "tre-taskman-.lock");
    }

    #[test]
    fn first_frame_is_never_too_big_for_a_scale_1_screen() {
        assert_eq!(first_scale([2, 2].into_iter()), 2.0);
        assert_eq!(first_scale([2, 1].into_iter()), 1.0);
        assert_eq!(first_scale([1, 2].into_iter()), 1.0);
        assert_eq!(first_scale([].into_iter()), 1.0);
    }

    #[test]
    fn standby_shows_on_a_byte_and_ends_with_the_compositor() {
        let (stdin, mut compositor) = std::io::pipe().unwrap();
        compositor.write_all(b"\n\n").unwrap();
        assert_eq!(read_wake(&stdin), Some(true), "bấm hai lần liền: một lần hiện");
        drop(compositor);
        assert_eq!(read_wake(&stdin), Some(false), "stdin đóng: compositor đã thoát");
    }
}
