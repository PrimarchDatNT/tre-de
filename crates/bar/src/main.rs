//! Thanh bar của distro.
//!
//! Trên Linux, bar chạy dạng layer-shell trên compositor: giữ 34 px trên cùng màn hình, nhận danh
//! sách cửa sổ qua IPC (crate `ipc`) và gửi lệnh khi bấm. Bar tự vẽ bằng CPU với `textrender`
//! (kiểu chữ mặc định của distro), không cần GPU.
//!
//! ```sh
//! bar                              # chạy thật (compositor thường tự mở bar)
//! bar --preview bar.png [--width 1280] [--scale 2] [--desk 3] [--windows 20] [--loading MS] [--focus ID]   # xuất ảnh xem trước, chạy cả trên macOS
//!                                  # (--loading: spinner lúc vừa vào phiên, khung lúc MS mili giây;
//!                                  # --focus: chọn cửa sổ mẫu ID, ví dụ 9 là cửa sổ trên màn hình phụ)
//! bar --preview-panel bang.png [--page main|wifi|bt|tray|night|clipboard|clipboard-qr|clipboard-edit|display|display-keep|accent|accent-edit|accent-typed|accent-tabs|windows|tab-menu|tab-menu-side] [--scale 2]   # xem trước trung tâm điều khiển
//! bar --preview… [--accent 3daee9]   # xem trước với màu nhấn khác
//! bar --preview bar.png [--desktop-tabs strip|slices|edge]   # kiểu ba tab chọn desktop
//! bar --preview-osd muc.png [--scale 2]   # xem trước bảng mức âm lượng / độ sáng
//! bar --preview-launcher menu.png [--scale 2]   # xem trước menu ứng dụng
//! bar --preview-hub bang.png [--page hub|hub-calendar|display…] [--screen 1366x768] [--keyboard] [--scale 2]
//!                                  # xem trước bảng gộp khi không có thanh bar (--keyboard: bàn phím đang
//!                                  # ở nút đầu tiên của cột bên phải)
//! ```

// Tầng (ai được dùng ai: xem docs/architecture.md):
// - model: dữ liệu và luật thuần (trạng thái máy, khay, trình phát nhạc, app), mọi hệ điều hành, có test;
// - ui: vẽ bằng CPU và tìm chỗ bấm (thanh bar, trung tâm điều khiển, menu ứng dụng, bảng mức);
// - services: luồng chạy nền nói chuyện với D-Bus, udev, công cụ dòng lệnh, file;
// - link: nói chuyện với compositor (trait `CompositorLink`, bản thật qua socket IPC);
// - app: nối tất cả lại trên Wayland (layer-shell), nhận sự kiện, gửi lệnh cho compositor.
mod link;
mod model;
mod services;
mod ui;
#[cfg(target_os = "linux")]
mod app;

/// Bản xem trước thanh bar: `focus` là cửa sổ đang chọn, mặc định cửa sổ cuối của desktop đang xem.
#[allow(clippy::too_many_arguments)]
fn preview(path: &str, width: u32, scale: f32, desk: u8, desktop_tabs: ipc::DesktopTabs, extra_windows: usize, loading: Option<u64>, focus: Option<u64>) {
    let Some(mut fonts) = ui::bar::Fonts::load() else {
        eprintln!("Không tìm thấy font để vẽ.");
        std::process::exit(1);
    };
    let mut state = ui::bar::sample_state();
    state.desk = desk;
    state.desktop_tabs = desktop_tabs;
    // `--windows N`: thêm N cửa sổ mẫu vào desktop đang xem (xem dải tab khi không đủ chỗ).
    let apps = ["firefox", "org.kde.konsole", "org.kde.dolphin", "slack", "code", "org.kde.kate"];
    for i in 0..extra_windows {
        let app_id = apps[i % apps.len()].to_string();
        state.windows.push(ipc::WindowInfo { id: 100 + i as u64, title: format!("Cửa sổ {i}"), app_id, desk, minimized: false, floating: false, pid: Some(4000 + i as u32), screen: None });
    }
    state.focused = focus.or_else(|| state.current().last().map(|w| w.id));
    let sys = model::system::sample();
    let tray = model::tray::sample_items();
    // Biểu tượng app trên tab: tìm như thanh bar thật (file .desktop của máy, hình app cài, Papirus).
    let mut finder = services::icons::IconFinder::for_apps();
    let icon_names = model::apps::icon_map(&services::apps::load_all());
    let px = (ui::bar::TAB_ICON * scale).round() as u32;
    let tab_icons = state.windows.iter().map(|w| (w.app_id.clone(), finder.load_app_icon(&w.app_id, &icon_names, px))).collect();
    let frame = ui::bar::Frame {
        state: &state,
        clock: &platform::time::clock(),
        hover: Some(ui::bar::Hit::Tab(3)),
        system: &sys,
        panel_open: false,
        tray: &tray,
        clipboard: Some(false),
        tab_scroll: 0,
        reveal_focused: true,
        startup: loading.map(|ms| model::startup::Startup::dots(std::time::Duration::from_millis(ms))),
        names: &model::apps::name_map(&model::apps::sample_apps()),
        tab_icons: &tab_icons,
    };
    let (drawn, _) = ui::bar::draw(&mut fonts, &frame, width, scale);
    ui_kit::png::save(path, &drawn.canvas);
    println!("{path}");
}

/// Ảnh xem trước trung tâm điều khiển với trạng thái mẫu, đặt trên nền tối như trên màn hình.
fn preview_panel(path: &str, scale: f32, page: &str) {
    let Some(mut fonts) = ui::bar::Fonts::load() else {
        eprintln!("Không tìm thấy font để vẽ.");
        std::process::exit(1);
    };
    let sample = ui::panel::sample::Sample::new(page);
    let today = chrono::Local::now().date_naive();
    let composed = sample.compose(&mut fonts, today, scale);
    let height = composed.height;
    let frame = ui::panel::draw_frame(&mut fonts, composed, scale, sample.ui.pointer());
    let argb = ui::popup_argb(&frame.canvas, scale, ui::panel::RADIUS);
    let m = (16.0 * scale) as u32;
    let mut out = textrender::Canvas::new(frame.canvas.width + 2 * m, frame.canvas.height + 2 * m, ui_kit::palette::WALLPAPER);
    ui_kit::shape::blend_premultiplied(&mut out, &argb, frame.canvas.width, m, m);
    ui_kit::png::save(path, &out);
    println!("{path} ({height} pixel logic)");
}

/// Ảnh xem trước các kiểu bảng mức, xếp chồng.
fn preview_osd(path: &str, scale: f32) {
    let Some(mut fonts) = ui::bar::Fonts::load() else {
        eprintln!("Không tìm thấy font để vẽ.");
        std::process::exit(1);
    };
    let kinds = [
        ui::osd::Osd::Volume { level: 0.45, muted: false },
        ui::osd::Osd::Volume { level: 0.45, muted: true },
        ui::osd::Osd::Brightness { level: 0.8 },
        ui::osd::Osd::Mic { muted: true },
        ui::osd::Osd::Media {
            icon: ui::glyphs::I_PLAY,
            title: "A very long song title to test truncation (extended mix)".into(),
            subtitle: "Some Artist · Spotify".into(),
        },
        ui::osd::Osd::Media { icon: ui::glyphs::I_NEXT, title: "mpv".into(), subtitle: String::new() },
        ui::osd::Osd::no_player(),
        ui::osd::Osd::no_backlight(),
        ui::osd::Osd::Desk(2),
    ];
    let m = (16.0 * scale) as u32;
    let (w, h) = ((ui::osd::WIDTH * scale).round() as u32, (ui::osd::HEIGHT * scale).round() as u32);
    let mut out = textrender::Canvas::new(w + 2 * m, (h + m) * kinds.len() as u32 + m, ui_kit::palette::WALLPAPER);
    for (i, kind) in kinds.iter().enumerate() {
        let canvas = ui::osd::draw(&mut fonts, kind, scale).canvas;
        let argb = ui::popup_argb(&canvas, scale, ui::osd::RADIUS);
        ui_kit::shape::blend_premultiplied(&mut out, &argb, canvas.width, m, m + i as u32 * (h + m));
    }
    ui_kit::png::save(path, &out);
    println!("{path}");
}

/// Ảnh xem trước menu ứng dụng: chưa gõ gì (app hay mở trước), và đang tìm "trinh".
fn preview_launcher(path: &str, scale: f32) {
    let Some(mut fonts) = ui::bar::Fonts::load() else {
        eprintln!("Không tìm thấy font để vẽ.");
        std::process::exit(1);
    };
    let mut apps = model::apps::sample_apps();
    apps.sort_by_key(|a| model::apps::fold(&a.name));
    let counts = std::collections::HashMap::from([("org.kde.konsole.desktop".to_string(), 9), ("firefox.desktop".to_string(), 4)]);
    // Một biểu tượng mẫu (dải màu) cho Konsole, các app khác hiện chữ cái đầu.
    let size = 64u32;
    let rgba = (0..size * size).flat_map(|i| [0x41, 0xc7 - (i / size) as u8, 0x7c, 255]).collect();
    let icons = std::collections::HashMap::from([("utilities-terminal".to_string(), Some(std::sync::Arc::new(ui_kit::Icon { w: size, h: size, rgba })))]);
    let mut states = Vec::new();
    let mut l = ui::launcher::Launcher::default();
    l.refresh(&apps, &counts);
    l.hover = Some(2);
    states.push(l);
    let mut l = ui::launcher::Launcher { query: "trinh".into(), ..Default::default() };
    l.refresh(&apps, &counts);
    l.move_by(1);
    states.push(l);
    let m = (16.0 * scale) as u32;
    let (w, h) = ((ui::launcher::WIDTH * scale).round() as u32, (ui::launcher::HEIGHT * scale).round() as u32);
    let mut out = textrender::Canvas::new(w + 2 * m, (h + m) * states.len() as u32 + m, ui_kit::palette::WALLPAPER);
    for (i, l) in states.iter().enumerate() {
        let canvas = ui::launcher::draw(&mut fonts, &apps, l, &icons, ui::launcher::WIDTH, true, scale).canvas;
        let argb = ui::popup_argb(&canvas, scale, ui::launcher::RADIUS);
        ui_kit::shape::blend_premultiplied(&mut out, &argb, canvas.width, m, m + i as u32 * (h + m));
    }
    ui_kit::png::save(path, &out);
    println!("{path}");
}

/// Ảnh xem trước bảng gộp, trên màn hình cỡ `screen`; `keyboard`: bàn phím đang ở cột bên phải.
fn preview_hub(path: &str, scale: f32, page: &str, screen: Option<(f32, f32)>, desk: u8, keyboard: bool) {
    let Some(mut fonts) = ui::bar::Fonts::load() else {
        eprintln!("Không tìm thấy font để vẽ.");
        std::process::exit(1);
    };
    let mut hub = ui::hub::Hub::new(ui::hub::Layout::fit(screen));
    let mut sample = ui::panel::sample::Sample::new(if page == "main" { "hub" } else { page });
    sample.body = Some(hub.layout.body());
    let today = chrono::Local::now().date_naive();
    if keyboard {
        sample.ui.hover = None;
        let composed = sample.compose(&mut fonts, today, scale);
        sample.ui.focus = ui::focus::first(&ui::panel::draw_frame(&mut fonts, composed, scale, sample.ui.pointer()).regions());
    }
    let composed = sample.compose(&mut fonts, today, scale);
    hub.column = Some(ui::panel::draw_frame(&mut fonts, composed, scale, sample.ui.pointer()));
    let apps: Vec<_> = model::apps::sample_apps().into_iter().chain(model::apps::sample_apps()).collect();
    let mut menu = ui::launcher::Launcher { rows: hub.layout.rows, ..Default::default() };
    menu.refresh(&apps, &std::collections::HashMap::new());
    // Cửa sổ mẫu ở cả ba desktop và hai màn hình phụ, có cái thu nhỏ.
    let state = ipc::State { desk, ..ui::bar::sample_state() };
    let names = model::apps::name_map(&model::apps::sample_apps());
    let windows = if hub.layout.wins > 0.0 { ui::hub_windows::items(&state, &names, "") } else { Vec::new() };
    let mut finder = services::icons::IconFinder::for_apps();
    let icon_names = model::apps::icon_map(&services::apps::load_all());
    let px = (ui::bar::TAB_ICON * scale).round() as u32;
    let tab_icons = state.windows.iter().map(|w| (w.app_id.clone(), finder.load_app_icon(&w.app_id, &icon_names, px))).collect();
    menu.windows = hub.layout.wins > 0.0;
    let mut list = ui::hub_windows::List::default();
    list.sync(&windows, hub.layout.wins_h(), false);
    let view = ui::hub::View {
        desk,
        clock: &platform::time::clock(),
        today,
        battery: sample.sys.battery,
        calendar: sample.ui.page == ui::panel::Page::Calendar,
        head: None.into(),
        apps: &apps,
        menu: &menu,
        icons: &std::collections::HashMap::new(),
        apps_active: !keyboard,
        windows: &windows,
        list: &list,
        tab_icons: &tab_icons,
        windows_active: false,
    };
    hub.render(&mut fonts, &view, ui_kit::retained::Damage::Full, scale);
    let m = (16.0 * scale) as u32;
    let (w, h) = hub.size();
    let mut out = textrender::Canvas::new(w + 2 * m, h + 2 * m, ui_kit::palette::WALLPAPER);
    ui_kit::shape::blend_premultiplied(&mut out, &hub.argb, w, m, m);
    ui_kit::png::save(path, &out);
    println!("{path}");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut preview_path = None;
    let mut panel_path = None;
    let mut osd_path = None;
    let mut launcher_path = None;
    let mut hub_path = None;
    let (mut screen, mut keyboard) = (None, false);
    let mut page = String::from("main");
    let (mut width, mut scale, mut desk, mut extra_windows) = (1280u32, 1.0f32, 2u8, 0usize);
    let (mut loading, mut focus) = (None, None);
    let mut desktop_tabs = ipc::DesktopTabs::default();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--preview" => preview_path = args.next(),
            "--preview-panel" => panel_path = args.next(),
            "--preview-osd" => osd_path = args.next(),
            "--preview-launcher" => launcher_path = args.next(),
            "--preview-hub" => hub_path = args.next(),
            "--keyboard" => keyboard = true,
            "--screen" => {
                let size = args.next().and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
                screen = Some(size.expect("--screen cần cỡ, ví dụ 1366x768"));
            }
            "--page" => page = args.next().unwrap_or_default(),
            "--width" => width = args.next().and_then(|v| v.parse().ok()).expect("--width cần một số"),
            "--scale" => scale = args.next().and_then(|v| v.parse().ok()).expect("--scale cần một số"),
            "--desk" => desk = args.next().and_then(|v| v.parse().ok()).expect("--desk cần 1, 2 hoặc 3"),
            "--windows" => extra_windows = args.next().and_then(|v| v.parse().ok()).expect("--windows cần một số"),
            "--loading" => loading = Some(args.next().and_then(|v| v.parse().ok()).expect("--loading cần số mili giây")),
            "--focus" => focus = Some(args.next().and_then(|v| v.parse().ok()).expect("--focus cần mã cửa sổ")),
            "--desktop-tabs" => {
                desktop_tabs = args.next().as_deref().and_then(ipc::DesktopTabs::from_name).expect("--desktop-tabs cần classic, strip, slices hoặc edge");
            }
            // Ảnh xem trước với màu nhấn khác (mặc định: màu mặc định, không đọc cấu hình).
            "--accent" => ui_kit::palette::set_accent(
                args.next().as_deref().and_then(ui_kit::palette::parse_hex).expect("--accent cần mã màu, ví dụ 3daee9"),
            ),
            // In ra file biểu tượng tab dùng cho từng app_id (xem cửa sổ nào lấy hình nào).
            "--icon-for" => {
                let mut finder = services::icons::IconFinder::for_apps();
                let icon_names = model::apps::icon_map(&services::apps::load_all());
                for id in args.by_ref() {
                    let path = finder.find_app_icon(&id, &icon_names, 32);
                    println!("{id}\t{}", path.map_or("(không có)".into(), |p| p.display().to_string()));
                }
                return;
            }
            other => {
                eprintln!("Không hiểu tham số: {other}");
                std::process::exit(2);
            }
        }
    }
    if let Some(path) = preview_path {
        preview(&path, width, scale, desk, desktop_tabs, extra_windows, loading, focus);
        return;
    }
    if let Some(path) = panel_path {
        preview_panel(&path, scale, &page);
        return;
    }
    if let Some(path) = osd_path {
        preview_osd(&path, scale);
        return;
    }
    if let Some(path) = launcher_path {
        preview_launcher(&path, scale);
        return;
    }
    if let Some(path) = hub_path {
        preview_hub(&path, scale, &page, screen, desk, keyboard);
        return;
    }
    run();
}

#[cfg(target_os = "linux")]
fn run() {
    if let Err(e) = app::run() {
        eprintln!("bar dừng vì lỗi: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn run() {
    eprintln!("bar chỉ chạy thật trên Linux (Wayland). Trên máy này dùng: bar --preview bar.png");
    std::process::exit(1);
}
