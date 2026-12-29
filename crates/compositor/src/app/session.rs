#![cfg(target_os = "linux")]
//! Những gì chạy khi vào phiên: app tự khởi động, trình hiện thông báo, thiết lập chữ chung cho TRE
//! và mọi app. App X11 ở `services::xwayland`.

use platform::distro::{Package, install_hint};
use platform::host::Host;

use crate::domain::font_settings::{self, AppScope, FontSettings, Subpixels};
use crate::ports::Spawner;

fn spawn(spawner: &mut dyn Spawner, cmd: &std::path::Path, args: &[&str]) {
    if let Err(e) = spawner.spawn(std::process::Command::new(cmd).args(args)) {
        eprintln!("Không chạy được {}: {e}", cmd.display());
    }
}

/// App tự khởi động khi vào phiên:
///
/// - theo chuẩn freedesktop (`~/.config/autostart`, `/etc/xdg/autostart`), bỏ mục dành riêng cho
///   desktop khác (`OnlyShowIn=KDE`…), ví dụ khay cập nhật của CachyOS, KDE Connect, và mục trong
///   [`SKIPPED_AUTOSTART`] trừ khi người dùng cho chạy (`autostart-allow` trong cấu hình, `allow`);
/// - bộ gõ fcitx5 (trừ khi người dùng tắt mục tự khởi động của nó): compositor tự mở, và nếu một
///   phiên khác của cùng người dùng đang giữ fcitx5 (Plasma ở VT khác) thì bảo bản đó thoát trước.
///   Khi Xwayland chỉ mở theo nhu cầu (`x11_on_demand`), fcitx5 mở không kèm `DISPLAY`: thấy `DISPLAY`
///   là nó nối ngay vào X (cho XIM) và làm Xwayland mở luôn lúc vào phiên. Xwayland mở thì
///   `services::xwayland` bảo nó nối vào sau;
/// - trình hiện thông báo: xfce4-notifyd trên máy có XFCE, không thì mako (xem `start_notifications`);
/// - trình hỏi mật khẩu polkit, nếu máy có và chưa có mục tự khởi động nào mở nó (xem
///   `POLKIT_AGENTS`);
/// - các lệnh trong `~/.config/tre/autostart`, mỗi dòng một lệnh.
///
/// Trước đó, thiết lập chữ của phiên được chép sang gsettings cho app GTK, Chromium, Electron
/// (`sync_text_settings`). App X11 nhận thiết lập qua Xft khi Xwayland mở (`services::xwayland`).
pub fn autostart(spawner: &mut dyn Spawner, text: Option<&FontSettings>, x11_on_demand: bool, allow: &[String]) {
    let sh = std::path::Path::new("sh");
    if let Some(settings) = text {
        sync_text_settings(settings, |cmd| spawn(spawner, sh, &["-c", cmd]));
    }
    let mut want_fcitx = platform::path::find_in_path("fcitx5").is_some();
    let mut want_polkit = true;
    for (name, entry) in crate::domain::apps::collect(&crate::domain::apps::autostart_dirs()) {
        let run = entry.should_run(platform::desktop_entry::DESKTOP, platform::path::program_exists);
        if run && skipped(&name, allow) {
            eprintln!("Không tự khởi động {name} trong phiên TRE (cho chạy: autostart-allow = {name}).");
            continue;
        }
        if entry.program() == "fcitx5" {
            want_fcitx &= run;
        } else if run {
            want_polkit &= !is_polkit_agent(entry.program());
            eprintln!("Tự khởi động: {name}");
            spawn(spawner, sh, &["-c", &crate::domain::apps::cachyos_command(&entry.command())]);
        }
    }
    if want_fcitx {
        let scope = crate::services::swapless::prefix("fcitx5");
        spawn(spawner, sh, &["-c", &fcitx_command(x11_on_demand, &scope)]);
    }
    start_notifications(spawner);
    if want_polkit {
        start_polkit_agent(spawner);
    }
    let text = platform::xdg::app_config_dir().and_then(|d| std::fs::read_to_string(d.join("autostart")).ok());
    for line in text.iter().flat_map(|t| t.lines()).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        spawn(spawner, sh, &["-c", &crate::domain::apps::cachyos_command(line)]);
    }
}

/// Mục tự khởi động TRE bỏ qua mặc định (bật lại bằng `autostart-allow = <tên>.desktop` trong
/// `~/.config/tre/config`):
///
/// - lịch nhắc của Evolution: kéo theo evolution-data-server và gnome-online-accounts, ~200 MB RAM cho
///   một thứ ít người dùng ngoài GNOME;
/// - light-locker: khoá màn hình X11 của LightDM (máy XFCE). Nó mở Xwayland lúc vào phiên và nghe tín
///   hiệu Lock của logind như TRE, nên khoá hai lần; TRE đã có tre-lock;
/// - xiccd: daemon màu cho X11 (máy XFCE), chỉ để mở Xwayland lúc vào phiên;
/// - pulseaudio (`start-pulseaudio-x11`, máy chạy PulseAudio như Debian XFCE): nạp module X11 vào
///   PulseAudio (báo địa chỉ máy chủ âm thanh cho app X11 ở xa, tắt tiếng theo yêu cầu X11). Phiên
///   Wayland không cần, mà module đó làm Xwayland (~60 MB) mở ngay lúc vào phiên.
pub const SKIPPED_AUTOSTART: [&str; 4] =
    ["org.gnome.Evolution-alarm-notify.desktop", "light-locker.desktop", "xiccd.desktop", "pulseaudio.desktop"];

/// Mục tự khởi động `name` có bị bỏ qua không (xem [`SKIPPED_AUTOSTART`]).
fn skipped(name: &str, allow: &[String]) -> bool {
    SKIPPED_AUTOSTART.contains(&name) && !allow.iter().any(|a| a == name)
}

/// Lệnh mở fcitx5 (xem `autostart`), sau `scope` (`services::swapless`).
fn fcitx_command(x11_on_demand: bool, scope: &[String]) -> String {
    let env = if x11_on_demand { "env -u DISPLAY " } else { "" };
    let scope: String = scope.iter().map(|a| format!("{a} ")).collect();
    format!("fcitx5-remote -e >/dev/null 2>&1; sleep 0.5; exec {scope}{env}fcitx5 -d -r")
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

fn start_polkit_agent(spawner: &mut dyn Spawner) {
    match polkit_agent(|p| std::path::Path::new(p).is_file()) {
        Some(agent) => spawn(spawner, std::path::Path::new(agent), &[]),
        None => eprintln!("Không có trình hỏi mật khẩu polkit: pkexec, Pamac không hỏi được mật khẩu (cài: {}).", install_hint(POLKIT_AGENT_PACKAGE)),
    }
}

/// Cấu hình mako kèm theo distro (packaging/mako.conf), dùng khi người dùng chưa có cấu hình riêng.
const MAKO_CONFIG: &str = "/usr/share/tre/mako.conf";
/// Gói của mako (Debian đặt tên khác).
const MAKO: Package = Package { arch: "mako", debian: "mako-notifier" };

/// Trình hiện thông báo của phiên.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notifier {
    Mako,
    /// Của XFCE, chạy được trên Wayland (layer-shell): chương trình ở đường dẫn này.
    XfceNotifyd,
}

/// Tệp D-Bus của xfce4-notifyd: dòng `Exec=` cho biết chỗ chương trình (thư mục multiarch trên Debian).
const XFCE_NOTIFYD_SERVICE: &str = "/usr/share/dbus-1/services/org.xfce.xfce4-notifyd.Notifications.service";

/// Chọn trình hiện thông báo: máy có XFCE (`hosts`) và xfce4-notifyd (`notifyd`) thì dùng lại nó (không
/// cần gói mới), trừ khi người dùng có cấu hình mako riêng (`own_mako`); không thì mako nếu có (`mako`);
/// không có mako mà có xfce4-notifyd thì nó.
fn pick_notifier(hosts: &[Host], notifyd: bool, mako: bool, own_mako: bool) -> Option<Notifier> {
    let xfce_first = hosts.contains(&Host::Xfce) && !own_mako;
    match (notifyd, mako) {
        (true, _) if xfce_first => Some(Notifier::XfceNotifyd),
        (_, true) => Some(Notifier::Mako),
        (true, false) => Some(Notifier::XfceNotifyd),
        (false, false) => None,
    }
}

/// Chương trình xfce4-notifyd, đọc từ tệp D-Bus của nó.
fn xfce_notifyd() -> Option<String> {
    let text = std::fs::read_to_string(XFCE_NOTIFYD_SERVICE).ok()?;
    let exec = platform::keyfile::entries(&text).find(|e| e.group == "D-BUS Service" && e.key == "Exec")?.value.trim().to_owned();
    std::path::Path::new(&exec).is_file().then_some(exec)
}

/// Mở trình hiện thông báo (xem [`pick_notifier`]). Thiếu trình hiện thông báo, app hiện thông báo qua
/// D-Bus (Slack khi có tin nhắn mới…) phải chờ 25 giây rồi mới bỏ cuộc, vì file dịch vụ của Plasma
/// chờ plasmashell, mà ngoài Plasma thì không có plasmashell; trong lúc chờ app đứng hình.
///
/// `mako.service` (người dùng bật cho sway, niri; hay D-Bus vừa mở vì có app báo sớm) giữ tên D-Bus
/// với cấu hình mặc định của mako thì mako của TRE không mở được: tắt nó trước. Người dùng có cấu
/// hình riêng thì hai bản như nhau, không đụng tới.
///
/// Máy có XFCE: xfce4-notifyd chạy thẳng như một chương trình con của phiên (cùng biến môi trường, nên lên
/// Wayland), giữ tên D-Bus trước khi app nào gọi nên không bao giờ rơi vào mako hay bản X11 của nó.
fn start_notifications(spawner: &mut dyn Spawner) {
    let own = platform::xdg::config_home().is_some_and(|c| c.join("mako/config").is_file());
    let notifyd = xfce_notifyd();
    let mako = platform::path::find_in_path("mako").is_some();
    match pick_notifier(&platform::host::installed(), notifyd.is_some(), mako, own) {
        Some(Notifier::XfceNotifyd) => {
            let program = notifyd.unwrap_or_default();
            eprintln!("Thông báo: xfce4-notifyd của XFCE ({program}).");
            spawn(spawner, std::path::Path::new(&program), &[]);
        }
        Some(Notifier::Mako) => {
            let tre_config = !own && std::path::Path::new(MAKO_CONFIG).is_file();
            spawn(spawner, std::path::Path::new("sh"), &["-c", &mako_command(tre_config)]);
        }
        None => eprintln!("Không có mako: app hiện thông báo sẽ bị treo 25 giây mỗi lần (cài: {}).", install_hint(MAKO)),
    }
}

/// Lệnh mở mako (xem `start_notifications`).
fn mako_command(tre_config: bool) -> String {
    if tre_config {
        format!("systemctl --user stop mako.service 2>/dev/null; exec mako --config {MAKO_CONFIG}")
    } else {
        "exec mako".into()
    }
}

/// Quyết định thiết lập chữ của phiên (xem `domain::font_settings`): của TRE, theo màn hình `screen`,
/// không theo desktop nào. Gọi một lần lúc vào phiên, khi chương trình còn một luồng và trước khi mở
/// thanh bar, vì nó đặt biến môi trường cho mọi chương trình mở sau đó:
///
/// - `TRE_TEXT_AA` và `TRE_TEXT_HINT` cho chữ của TRE, nếu `tre_text` (cả màn hình đăng nhập);
/// - còn lại chỉ trong phiên của người dùng (`session`): `FREETYPE_PROPERTIES` (làm dày nét chữ của
///   app) và luật fontconfig của TRE, ghi theo [`AppScope`]. Biến người dùng đã tự đặt thì giữ nguyên.
pub fn apply_text_settings(screen: Subpixels, tre_text: bool, session: bool) -> FontSettings {
    let settings = FontSettings::for_screen(screen);
    eprintln!("Chữ: khử răng cưa {} {}, hinting {} (của TRE, theo màn hình).", settings.antialiasing, settings.rgba_order, settings.hinting);
    if tre_text {
        for (name, value) in [(textrender::AA_ENV, settings.text_aa_env()), (textrender::HINT_ENV, settings.text_hint_env())] {
            if let Some(value) = value {
                set_env_default(name, value);
            }
        }
    }
    if session {
        set_env_default(font_settings::FREETYPE_ENV, font_settings::FREETYPE_DEFAULT);
        match app_scope() {
            AppScope::Account => write_fontconfig(&settings),
            AppScope::Session => write_session_text(&settings),
        }
    }
    settings
}

/// Thiết lập chữ của TRE đến với app bằng cách nào trên máy này (xem `domain::font_settings`).
fn app_scope() -> AppScope {
    AppScope::for_family(platform::distro::family())
}

/// Đặt biến môi trường `name` nếu người dùng chưa đặt.
fn set_env_default(name: &str, value: &str) {
    if std::env::var_os(name).is_none() {
        // An toàn: chỉ gọi lúc chương trình mới chạy một luồng (xem app/mod.rs).
        unsafe { std::env::set_var(name, value) };
    }
}

/// Ghi tệp fontconfig của TRE (`~/.config/fontconfig/conf.d/90-tre-text.conf`, [`AppScope::Account`]),
/// chỉ khi nội dung đổi.
fn write_fontconfig(settings: &FontSettings) {
    let Some(dir) = platform::xdg::config_home().map(|c| c.join("fontconfig/conf.d")) else { return };
    write_if_changed(&dir.join(font_settings::FONTCONFIG_FILE), &settings.fontconfig_conf());
}

/// [`AppScope::Session`]: tệp fontconfig của phiên (đặt `FONTCONFIG_FILE` chỉ tới nó) và thiết lập cho
/// portal Settings của tre-portal, trong `$XDG_RUNTIME_DIR/tre`. Bỏ tệp trong `~/.config/fontconfig` mà
/// bản cũ đã ghi (phiên GNOME, XFCE cũng đọc nó).
fn write_session_text(settings: &FontSettings) {
    remove_account_fontconfig();
    let Some(dir) = platform::xdg::app_runtime_dir() else {
        eprintln!("Không có XDG_RUNTIME_DIR: app trong phiên dùng thiết lập chữ của hệ thống.");
        return;
    };
    let conf = dir.join(font_settings::SESSION_FONTCONFIG);
    if write_if_changed(&conf, &settings.session_fontconfig(font_settings::SYSTEM_FONTCONFIG)) {
        set_env_default(font_settings::FONTCONFIG_ENV, &conf.to_string_lossy());
    }
    write_if_changed(&dir.join(platform::app_text::FILE), &settings.app_text());
}

/// Xoá `~/.config/fontconfig/conf.d/90-tre-text.conf` nếu đúng là tệp TRE ghi.
fn remove_account_fontconfig() {
    let Some(path) = platform::xdg::config_home().map(|c| c.join("fontconfig/conf.d").join(font_settings::FONTCONFIG_FILE)) else { return };
    if std::fs::read_to_string(&path).is_ok_and(|t| t.contains("TRE ghi lúc vào phiên")) {
        match std::fs::remove_file(&path) {
            Ok(()) => eprintln!("Đã xoá {} (bản cũ ghi; nay thiết lập chữ của TRE chỉ dùng trong phiên TRE).", path.display()),
            Err(e) => eprintln!("Không xoá được {}: {e}", path.display()),
        }
    }
}

/// Ghi `content` vào `path` (tạo thư mục) nếu khác nội dung đang có. `true` nếu tệp có đúng nội dung đó.
fn write_if_changed(path: &std::path::Path, content: &str) -> bool {
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) {
        return true;
    }
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, content));
    if let Err(e) = &written {
        eprintln!("Không ghi được {}: {e}", path.display());
    }
    written.is_ok()
}

/// Chép thiết lập chữ của phiên sang gsettings ([`AppScope::Account`]; máy khác dùng portal Settings).
fn sync_text_settings(settings: &FontSettings, mut spawn: impl FnMut(&str)) {
    if app_scope() == AppScope::Account && platform::path::program_exists("gsettings") {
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
        assert_eq!(fcitx_command(false, &[]), "fcitx5-remote -e >/dev/null 2>&1; sleep 0.5; exec fcitx5 -d -r");
        assert!(fcitx_command(true, &[]).ends_with("exec env -u DISPLAY fcitx5 -d -r"));
        let scope = ["systemd-run".to_string(), "--".to_string()];
        assert!(fcitx_command(true, &scope).ends_with("exec systemd-run -- env -u DISPLAY fcitx5 -d -r"));
    }

    #[test]
    fn xfce_machines_reuse_xfce4_notifyd() {
        let xfce = [Host::Xfce];
        assert_eq!(pick_notifier(&xfce, true, false, false), Some(Notifier::XfceNotifyd));
        assert_eq!(pick_notifier(&xfce, true, true, false), Some(Notifier::XfceNotifyd), "máy XFCE có cả mako: vẫn của XFCE");
        assert_eq!(pick_notifier(&xfce, true, true, true), Some(Notifier::Mako), "có cấu hình mako riêng");
        assert_eq!(pick_notifier(&[Host::Gnome], true, true, false), Some(Notifier::Mako));
        assert_eq!(pick_notifier(&[Host::Kde], false, true, false), Some(Notifier::Mako), "Arch / KDE như cũ");
        assert_eq!(pick_notifier(&[], true, false, false), Some(Notifier::XfceNotifyd), "không có mako");
        assert_eq!(pick_notifier(&xfce, false, false, false), None);
    }

    #[test]
    fn heavy_and_x11_only_autostarts_are_skipped_unless_allowed() {
        assert!(skipped("org.gnome.Evolution-alarm-notify.desktop", &[]));
        assert!(skipped("light-locker.desktop", &[]));
        assert!(skipped("pulseaudio.desktop", &[]), "module X11 của PulseAudio mở Xwayland");
        assert!(!skipped("org.gnome.Evolution-alarm-notify.desktop", &["org.gnome.Evolution-alarm-notify.desktop".into()]));
        assert!(!skipped("at-spi-dbus-bus.desktop", &[]));
    }

    #[test]
    fn mako_service_yields_only_to_the_tre_config() {
        assert_eq!(mako_command(false), "exec mako", "cấu hình riêng của người dùng: để nguyên mako.service");
        assert!(mako_command(true).starts_with("systemctl --user stop mako.service"));
        assert!(mako_command(true).ends_with(MAKO_CONFIG));
    }
}
