#![cfg(target_os = "linux")]
//! Những gì chạy khi vào phiên: app tự khởi động, trình hiện thông báo, thiết lập chữ chung cho TRE
//! và mọi app. App X11 ở `services::xwayland`.

use platform::distro::{Package, install_hint};

use crate::domain::font_settings::{self, FontSettings, Subpixels};
use crate::ports::ProcessLauncher;

pub fn spawn(launcher: &mut dyn ProcessLauncher, cmd: &std::path::Path, args: &[&str]) {
    if let Err(e) = launcher.spawn(std::process::Command::new(cmd).args(args)) {
        eprintln!("Không chạy được {}: {e}", cmd.display());
    }
}

/// App tự khởi động khi vào phiên:
///
/// - theo chuẩn freedesktop (`~/.config/autostart`, `/etc/xdg/autostart`), bỏ mục dành riêng cho
///   desktop khác (`OnlyShowIn=KDE`…), ví dụ khay cập nhật của CachyOS, KDE Connect;
/// - bộ gõ fcitx5 (trừ khi người dùng tắt mục tự khởi động của nó): compositor tự mở, và nếu một
///   phiên khác của cùng người dùng đang giữ fcitx5 (Plasma ở VT khác) thì bảo bản đó thoát trước.
///   Khi Xwayland chỉ mở theo nhu cầu (`x11_on_demand`), fcitx5 mở không kèm `DISPLAY`: thấy `DISPLAY`
///   là nó nối ngay vào X (cho XIM) và làm Xwayland mở luôn lúc vào phiên. Xwayland mở thì
///   `services::xwayland` bảo nó nối vào sau;
/// - trình hiện thông báo mako, nếu máy có (xem `start_notifications`);
/// - trình hỏi mật khẩu polkit, nếu máy có và chưa có mục tự khởi động nào mở nó (xem
///   `POLKIT_AGENTS`);
/// - các lệnh trong `~/.config/tre/autostart`, mỗi dòng một lệnh.
///
/// Trước đó, thiết lập chữ của phiên được chép sang gsettings cho app GTK, Chromium, Electron
/// (`sync_text_settings`). App X11 nhận thiết lập qua Xft khi Xwayland mở (`services::xwayland`).
pub fn autostart(launcher: &mut dyn ProcessLauncher, text: Option<&FontSettings>, x11_on_demand: bool) {
    let sh = std::path::Path::new("sh");
    if let Some(settings) = text {
        sync_text_settings(settings, |cmd| spawn(launcher, sh, &["-c", cmd]));
    }
    let mut want_fcitx = platform::path::find_in_path("fcitx5").is_some();
    let mut want_polkit = true;
    for (name, entry) in crate::domain::apps::collect(&crate::domain::apps::autostart_dirs()) {
        let run = entry.should_run(platform::desktop_entry::DESKTOP, platform::path::program_exists);
        if entry.program() == "fcitx5" {
            want_fcitx &= run;
        } else if run {
            want_polkit &= !is_polkit_agent(entry.program());
            eprintln!("Tự khởi động: {name}");
            spawn(launcher, sh, &["-c", &entry.command()]);
        }
    }
    if want_fcitx {
        spawn(launcher, sh, &["-c", &fcitx_command(x11_on_demand)]);
    }
    start_notifications(launcher);
    if want_polkit {
        start_polkit_agent(launcher);
    }
    let text = platform::xdg::app_config_dir().and_then(|d| std::fs::read_to_string(d.join("autostart")).ok());
    for line in text.iter().flat_map(|t| t.lines()).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        spawn(launcher, sh, &["-c", line]);
    }
}

/// Lệnh mở fcitx5 (xem `autostart`).
fn fcitx_command(x11_on_demand: bool) -> String {
    let env = if x11_on_demand { "env -u DISPLAY " } else { "" };
    format!("fcitx5-remote -e >/dev/null 2>&1; sleep 0.5; exec {env}fcitx5 -d -r")
}

/// Trình hỏi mật khẩu polkit (pkexec, Pamac, System Settings, mount ổ cần xác thực…) ở chỗ từng distro
/// đặt, bản KDE trước (cùng giao diện với app Qt của KDE). Mục tự khởi động của chúng chỉ dành cho
/// desktop của mình (`OnlyShowIn=KDE`), nên ngoài KDE không ai mở: pkexec báo "Error creating textual
/// authentication agent", Pamac không cài được gì. GNOME không có bản chạy riêng (GNOME Shell tự hỏi),
/// nên máy GNOME dùng bản của MATE hay LXDE (gói Debian gợi ý cài `mate-polkit`).
const POLKIT_AGENTS: [&str; 9] = [
    "/usr/lib/polkit-kde-authentication-agent-1",
    "/usr/libexec/polkit-kde-authentication-agent-1",
    "/usr/lib/x86_64-linux-gnu/libexec/polkit-kde-authentication-agent-1",
    "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1",
    "/usr/libexec/polkit-gnome-authentication-agent-1",
    "/usr/lib/mate-polkit/polkit-mate-authentication-agent-1",
    "/usr/libexec/polkit-mate-authentication-agent-1",
    "/usr/bin/lxqt-policykit-agent",
    "/usr/bin/lxpolkit",
];

/// Gói trình hỏi mật khẩu polkit nên cài: bản KDE trên Arch; trên Debian (thường là máy GNOME, không
/// có KDE) bản của MATE, nhỏ và chỉ cần GTK 3.
const POLKIT_AGENT_PACKAGE: Package = Package { arch: "polkit-kde-agent", debian: "mate-polkit" };

/// Trình hỏi mật khẩu polkit đầu tiên có trên máy (`exists`).
fn polkit_agent(exists: impl Fn(&str) -> bool) -> Option<&'static str> {
    POLKIT_AGENTS.into_iter().find(|p| exists(p))
}

/// `program` (tên chương trình của một mục tự khởi động) là một trình hỏi mật khẩu polkit.
fn is_polkit_agent(program: &str) -> bool {
    POLKIT_AGENTS.iter().any(|p| p.rsplit('/').next() == Some(program))
}

fn start_polkit_agent(launcher: &mut dyn ProcessLauncher) {
    match polkit_agent(|p| std::path::Path::new(p).is_file()) {
        Some(agent) => spawn(launcher, std::path::Path::new(agent), &[]),
        None => eprintln!("Không có trình hỏi mật khẩu polkit: pkexec, Pamac không hỏi được mật khẩu (cài: {}).", install_hint(POLKIT_AGENT_PACKAGE)),
    }
}

/// Cấu hình mako kèm theo distro (packaging/mako.conf), dùng khi người dùng chưa có cấu hình riêng.
const MAKO_CONFIG: &str = "/usr/share/tre/mako.conf";
/// Gói của mako (Debian đặt tên khác).
const MAKO: Package = Package { arch: "mako", debian: "mako-notifier" };

/// Mở trình hiện thông báo mako (nếu máy có). Thiếu trình hiện thông báo, app hiện thông báo qua
/// D-Bus (Slack khi có tin nhắn mới…) phải chờ 25 giây rồi mới bỏ cuộc, vì file dịch vụ của Plasma
/// chờ plasmashell, mà ngoài Plasma thì không có plasmashell; trong lúc chờ app đứng hình.
///
/// `mako.service` (người dùng bật cho sway, niri; hay D-Bus vừa mở vì có app báo sớm) giữ tên D-Bus
/// với cấu hình mặc định của mako thì mako của TRE không mở được: tắt nó trước. Người dùng có cấu
/// hình riêng thì hai bản như nhau, không đụng tới.
fn start_notifications(launcher: &mut dyn ProcessLauncher) {
    if platform::path::find_in_path("mako").is_none() {
        eprintln!("Không có mako: app hiện thông báo sẽ bị treo 25 giây mỗi lần (cài: {}).", install_hint(MAKO));
        return;
    }
    let own = platform::xdg::config_home().is_some_and(|c| c.join("mako/config").is_file());
    let tre_config = !own && std::path::Path::new(MAKO_CONFIG).is_file();
    spawn(launcher, std::path::Path::new("sh"), &["-c", &mako_command(tre_config)]);
}

/// Lệnh mở mako (xem `start_notifications`).
fn mako_command(tre_config: bool) -> String {
    if tre_config {
        format!("systemctl --user stop mako.service 2>/dev/null; exec mako --config {MAKO_CONFIG}")
    } else {
        "exec mako".into()
    }
}

/// Quyết định thiết lập chữ của phiên (xem `domain::font_settings`): của KDE, máy không có KDE thì của
/// GNOME, không có nữa thì theo màn hình `screen`. Gọi một lần lúc vào phiên, khi chương trình còn một
/// luồng và trước khi mở thanh bar, vì nó đặt biến môi trường cho mọi chương trình mở sau đó:
///
/// - `TRE_TEXT_AA` và `TRE_TEXT_HINT` cho chữ của TRE, nếu `tre_text` (cả màn hình đăng nhập);
/// - còn lại chỉ trong phiên của người dùng (`session`): `FREETYPE_PROPERTIES` (làm dày nét chữ của
///   app) và tệp fontconfig của TRE. Biến người dùng đã tự đặt thì giữ nguyên.
pub fn apply_text_settings(screen: Subpixels, tre_text: bool, session: bool) -> FontSettings {
    let kde = platform::xdg::kdeglobals().and_then(|p| std::fs::read_to_string(p).ok());
    // Không có kdeglobals (máy GNOME): hỏi gsettings, chỉ trong phiên người dùng (tài khoản của màn
    // đăng nhập không có thiết lập GNOME nào).
    let gnome = (session && kde.is_none()).then(gnome_text_settings).flatten();
    let settings = FontSettings::effective(kde.as_deref(), gnome.as_deref(), screen);
    let source = if kde.as_deref().and_then(FontSettings::from_kdeglobals).is_some() {
        "KDE"
    } else if gnome.as_deref().and_then(FontSettings::from_gsettings).is_some() {
        "GNOME"
    } else {
        "màn hình"
    };
    eprintln!(
        "Chữ: khử răng cưa {} {}, hinting {} (theo {}).",
        settings.antialiasing,
        settings.rgba_order,
        settings.hinting,
        source
    );
    if tre_text {
        for (name, value) in [(textrender::AA_ENV, settings.text_aa_env()), (textrender::HINT_ENV, settings.text_hint_env())] {
            if let Some(value) = value
                && std::env::var_os(name).is_none()
            {
                // An toàn: lúc này chương trình mới chạy một luồng (xem app/mod.rs).
                unsafe { std::env::set_var(name, value) };
            }
        }
    }
    if session {
        if std::env::var_os(font_settings::FREETYPE_ENV).is_none() {
            unsafe { std::env::set_var(font_settings::FREETYPE_ENV, font_settings::FREETYPE_DEFAULT) };
        }
        write_fontconfig(&settings);
    }
    settings
}

/// Thiết lập chữ của GNOME (kết quả `font_settings::GSETTINGS_QUERY`), nếu máy có gsettings.
fn gnome_text_settings() -> Option<String> {
    if !platform::path::program_exists("gsettings") {
        return None;
    }
    let out = std::process::Command::new("sh").args(["-c", font_settings::GSETTINGS_QUERY]).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Ghi tệp fontconfig của TRE (`~/.config/fontconfig/conf.d/90-tre-text.conf`), chỉ khi nội dung đổi:
/// thời điểm sửa của thư mục cấu hình fontconfig làm bộ đệm font của TRE tìm lại font (`ui_kit::fontconfig`).
fn write_fontconfig(settings: &FontSettings) {
    let Some(dir) = platform::xdg::config_home().map(|c| c.join("fontconfig/conf.d")) else { return };
    let path = dir.join(font_settings::FONTCONFIG_FILE);
    let content = settings.fontconfig_conf();
    if std::fs::read_to_string(&path).is_ok_and(|old| old == content) {
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, content)) {
        eprintln!("Không ghi được {}: {e}", path.display());
    }
}

/// Chép thiết lập chữ của phiên sang gsettings.
fn sync_text_settings(settings: &FontSettings, mut spawn: impl FnMut(&str)) {
    if platform::path::program_exists("gsettings") {
        spawn(&settings.gsettings_command());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polkit_agent_is_the_first_one_installed() {
        let kde = "/usr/lib/polkit-kde-authentication-agent-1";
        let gnome = "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1";
        let both = [gnome, kde];
        assert_eq!(polkit_agent(|p| both.contains(&p)), Some(kde), "bản KDE trước");
        let only_gnome = [gnome];
        assert_eq!(polkit_agent(|p| only_gnome.contains(&p)), Some(gnome));
        assert_eq!(polkit_agent(|_| false), None);
        assert!(is_polkit_agent("polkit-kde-authentication-agent-1"));
        assert!(is_polkit_agent("lxqt-policykit-agent"));
        assert!(is_polkit_agent("lxpolkit"), "mục tự khởi động của lxpolkit chạy cả trong phiên TRE");
        assert!(!is_polkit_agent("fcitx5"));
    }

    #[test]
    fn fcitx_stays_off_x_until_xwayland_runs() {
        assert_eq!(fcitx_command(false), "fcitx5-remote -e >/dev/null 2>&1; sleep 0.5; exec fcitx5 -d -r");
        assert!(fcitx_command(true).ends_with("exec env -u DISPLAY fcitx5 -d -r"));
    }

    #[test]
    fn mako_service_yields_only_to_the_tre_config() {
        assert_eq!(mako_command(false), "exec mako", "cấu hình riêng của người dùng: để nguyên mako.service");
        assert!(mako_command(true).starts_with("systemctl --user stop mako.service"));
        assert!(mako_command(true).ends_with(MAKO_CONFIG));
    }
}
