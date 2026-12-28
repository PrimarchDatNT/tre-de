//! Trình quản lý tiến trình của TRE (`tre-taskman`).
//!
//! Cửa sổ riêng, mở bằng Ctrl+Shift+Esc hay chạy thẳng `tre-taskman`. Sống sót khi máy quá tải
//! (xem `app.rs`): không bị swap, không bị OOM giết, ưu tiên CPU cao hơn mọi app. Trên cùng là câu kết
//! luận (máy đang chậm vì đâu), năm thẻ CPU / Memory / Swap / Disk / GPU có biểu đồ 60 giây, áp lực
//! (PSI) của CPU, bộ nhớ, ổ đĩa; dưới là danh sách tiến trình, bấm đầu cột để sắp theo CPU, RAM, swap,
//! ổ đĩa, GPU. Chỉ đọc số liệu khi cửa sổ đang mở. Bấm Del để kết thúc tiến trình đang chọn: tiến trình
//! của người dùng khác (như root) thì có câu giải thích; một phần của Waydroid thì dừng cả Waydroid;
//! tiến trình mà kết thúc là mất cả phiên (compositor, systemd, Xwayland) phải bấm Del lần hai.
//!
//! ```sh
//! taskman                     # mở cửa sổ (bản chạy chờ đang giữ chỗ: nhờ compositor hiện nó)
//! taskman --standby [--show]  # chạy chờ, mỗi byte ở stdin là một lần hiện cửa sổ (compositor mở kiểu này)
//! taskman --preview anh.png [--width 980] [--height 680] [--scale 2] [--state idle|busy|confirm|waydroid|refuse]
//! ```

#[cfg(target_os = "linux")]
mod app;
mod demo;
mod draw;
mod kill;
mod list;
mod proc;
#[cfg(target_os = "linux")]
mod sample;
mod sys;

fn preview(path: &str, width: u32, height: u32, scale: f32, state: &str) {
    let Some(mut fonts) = draw::Fonts::load() else {
        eprintln!("Không tìm thấy font để vẽ.");
        std::process::exit(1);
    };
    if !demo::STATES.contains(&state) {
        eprintln!("--state là một trong: {}", demo::STATES.join(", "));
        std::process::exit(2);
    }
    let d = demo::demo(state);
    let view = draw::View {
        stats: &d.stats,
        history: &d.history,
        rows: &d.rows,
        sel: d.sel,
        scroll: 0,
        sort: d.sort,
        status: d.status.as_ref().map(|(s, t)| (s.as_str(), *t)),
        hint: d.hint.as_deref(),
        button: d.button,
        action: d.action,
    };
    let canvas = draw::preview(&mut fonts, &view, (width, height), scale, None);
    ui_kit::png::save(path, &canvas);
    println!("{path}");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut preview_path = None;
    let (mut width, mut height, mut scale) = (draw::WIDTH as u32, draw::HEIGHT as u32, 1.0f32);
    let mut state = String::from("idle");
    let (mut standby, mut show) = (false, false);
    let number = |v: Option<String>, name: &str| -> f32 {
        v.and_then(|v| v.parse().ok()).unwrap_or_else(|| {
            eprintln!("{name} cần một số");
            std::process::exit(2);
        })
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--preview" => preview_path = args.next(),
            "--width" => width = number(args.next(), "--width") as u32,
            "--height" => height = number(args.next(), "--height") as u32,
            "--scale" => scale = number(args.next(), "--scale"),
            "--standby" => standby = true,
            "--show" => show = true,
            "--state" => state = args.next().unwrap_or_default(),
            other => {
                eprintln!("Không hiểu tham số: {other}");
                std::process::exit(2);
            }
        }
    }
    if let Some(path) = preview_path {
        // Bản xem trước không cần quyền nào của file capability (setcap trong PKGBUILD): bỏ hết
        // trước khi nạp font (có thể chạy `fc-match`) và ghi file.
        #[cfg(target_os = "linux")]
        if let Err(e) = platform::caps::keep(&[]) {
            eprintln!("tre-taskman: không bỏ được capability ({e})");
        }
        preview(&path, width, height, scale, &state);
        return;
    }
    run(standby, show || !standby);
}

#[cfg(target_os = "linux")]
fn run(standby: bool, show: bool) {
    if let Err(e) = app::run(standby, show) {
        eprintln!("Trình quản lý tiến trình dừng vì lỗi: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn run(_standby: bool, _show: bool) {
    eprintln!("Trình quản lý tiến trình chỉ chạy thật trên Linux (Wayland). Trên máy này dùng: taskman --preview anh.png");
    std::process::exit(1);
}
