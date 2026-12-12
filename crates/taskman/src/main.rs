//! Trình quản lý tiến trình của TRE (`tre-taskman`).
//!
//! Cửa sổ riêng, mở bằng Ctrl+Shift+Esc hay chạy thẳng `tre-taskman`. Sống sót khi máy quá tải
//! (xem `app.rs`): không bị swap, không bị OOM giết, ưu tiên CPU cao hơn mọi app. Bấm Del để kết
//! thúc tiến trình đang chọn — tiến trình nào cũng của bạn, không cần mật khẩu.
//!
//! ```sh
//! taskman                     # mở cửa sổ
//! taskman --preview anh.png [--width 1440] [--height 900] [--scale 2] [--state busy|idle]
//! ```

#[cfg(target_os = "linux")]
mod app;
mod draw;
mod proc;

/// Dữ liệu mẫu cho bản xem trước.
fn demo(state: &str) -> (proc::Mem, Vec<proc::Proc>, Vec<f32>) {
    let busy = state == "busy";
    let mem = proc::Mem {
        total_kb: 8_000_000,
        avail_kb: if busy { 300_000 } else { 4_500_000 },
        swap_total_kb: 15_700_000,
        swap_used_kb: if busy { 8_500_000 } else { 900_000 },
    };
    let mut procs = vec![
        proc::Proc { pid: 60830, comm: "tre".into(), state: 'R', rss_kb: 210_000, ticks: 0 },
        proc::Proc { pid: 4012, comm: "brave".into(), state: 'D', rss_kb: 3_100_000, ticks: 0 },
        proc::Proc { pid: 4013, comm: "brave --type=ren".into(), state: 'S', rss_kb: 900_000, ticks: 0 },
        proc::Proc { pid: 4090, comm: "telegram-deskt".into(), state: 'S', rss_kb: 640_000, ticks: 0 },
        proc::Proc { pid: 4120, comm: "opentubex".into(), state: 'S', rss_kb: 780_000, ticks: 0 },
        proc::Proc { pid: 3679, comm: "rustc".into(), state: 'R', rss_kb: 1_400_000, ticks: 0 },
        proc::Proc { pid: 3701, comm: "cargo".into(), state: 'S', rss_kb: 40_000, ticks: 0 },
        proc::Proc { pid: 3750, comm: "tre-bar".into(), state: 'S', rss_kb: 120_000, ticks: 0 },
        proc::Proc { pid: 3802, comm: "zsh".into(), state: 'S', rss_kb: 9_000, ticks: 0 },
        proc::Proc { pid: 3811, comm: "hermes".into(), state: 'S', rss_kb: 300_000, ticks: 0 },
        proc::Proc { pid: 3850, comm: "makepkg".into(), state: 'S', rss_kb: 6_000, ticks: 0 },
    ];
    if busy {
        procs.push(proc::Proc { pid: 3900, comm: "ld".into(), state: 'D', rss_kb: 2_200_000, ticks: 0 });
    }
    procs.sort_by(|a, b| b.rss_kb.cmp(&a.rss_kb));
    let cpu = procs.iter().enumerate().map(|(i, _)| if busy { [12.0, 55.0, 8.0, 0.0][i % 4] } else { 0.0 }).collect();
    (mem, procs, cpu)
}

fn preview(path: &str, width: u32, height: u32, scale: f32, state: &str) {
    let Some(mut fonts) = draw::Fonts::load() else {
        eprintln!("Không tìm thấy font để vẽ.");
        std::process::exit(1);
    };
    let (mem, procs, cpu) = demo(state);
    let view = draw::View { mem: &mem, procs: &procs, cpu: &cpu, sel: 1, scroll: 0, sort: draw::Sort::Ram };
    let canvas = draw::draw(&mut fonts, &view, width, height, scale);
    ui_kit::png::save(path, &canvas);
    println!("{path}");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut preview_path = None;
    let (mut width, mut height, mut scale) = (draw::WIDTH as u32, draw::HEIGHT as u32, 1.0f32);
    let mut state = String::from("idle");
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
            "--state" => state = args.next().unwrap_or_default(),
            other => {
                eprintln!("Không hiểu tham số: {other}");
                std::process::exit(2);
            }
        }
    }
    if let Some(path) = preview_path {
        preview(&path, width, height, scale, &state);
        return;
    }
    run();
}

#[cfg(target_os = "linux")]
fn run() {
    if let Err(e) = app::run() {
        eprintln!("Trình quản lý tiến trình dừng vì lỗi: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn run() {
    eprintln!("Trình quản lý tiến trình chỉ chạy thật trên Linux (Wayland). Trên máy này dùng: taskman --preview anh.png");
    std::process::exit(1);
}
