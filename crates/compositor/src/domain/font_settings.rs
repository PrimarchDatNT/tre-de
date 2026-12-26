//! Một thiết lập chữ cho cả phiên: chữ của TRE và chữ của mọi app khử răng cưa cùng một kiểu.
//!
//! Nguồn duy nhất là lựa chọn của TRE: cách xếp điểm con mà màn hình đầu tiên báo qua DRM (không báo
//! thì R, G, B ngang, như terminal của Zed), hinting nhẹ, làm dày nét bằng FreeType. TRE không đọc thiết
//! lập chữ của KDE, GNOME hay XFCE: cùng một màn hình thì chữ ra giống nhau trên mọi máy (Arch có hay
//! không có KDE, Debian, màn hình đăng nhập). Lúc vào phiên compositor chép thiết lập này sang chỗ từng
//! loại app đọc:
//!
//! - chữ của TRE (thanh bar, thanh tiêu đề, màn khoá, màn đăng nhập): biến `TRE_TEXT_AA` và
//!   `TRE_TEXT_HINT` mà `textrender` đọc ([`FontSettings::text_aa_env`], [`FontSettings::text_hint_env`]);
//! - app Qt (konsole, Dolphin…), Chromium, Electron và mọi app đọc fontconfig: luật fontconfig của TRE
//!   ([`FontSettings::fontconfig_conf`], [`FontSettings::session_fontconfig`]);
//! - app GTK, Chromium, Electron (Brave, Slack, VS Code): khoá `org.gnome.desktop.interface`
//!   `font-antialiasing`, `font-rgba-order`, `font-hinting` (portal Settings của phiên đọc từ đó);
//! - app X11 (qua xwayland-satellite): tài nguyên Xft (`xrdb`), theo X server của phiên.
//!
//! Hai cách chép cho app, theo [`AppScope`]:
//!
//! - Arch ([`AppScope::Account`], như trước): tệp `~/.config/fontconfig/conf.d/90-tre-text.conf` và
//!   gsettings, nằm lại sau phiên;
//! - distro khác ([`AppScope::Session`], thường là máy còn có GNOME, XFCE): chỉ trong phiên TRE, để phiên
//!   GNOME, XFCE của cùng tài khoản không bị đổi chữ. fontconfig đọc tệp của phiên qua `FONTCONFIG_FILE`
//!   (`$XDG_RUNTIME_DIR/tre/fonts.conf`: cấu hình của hệ thống rồi luật của TRE); app GTK đọc ba khoá qua
//!   portal Settings của tre-portal ([`FontSettings::app_text`]), không ghi dconf.
//!
//! Ngoài ra FreeType làm dày nét chữ ([`FREETYPE_DEFAULT`]) để chữ của app đậm như chữ của TRE và
//! của Zed.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// Biến môi trường FreeType đọc thuộc tính lúc khởi động (`FREETYPE_PROPERTIES`).
pub const FREETYPE_ENV: &str = "FREETYPE_PROPERTIES";

/// Giá trị mặc định của [`FREETYPE_ENV`] trong phiên TRE (người dùng đã tự đặt thì giữ nguyên).
///
/// Qt chỉ trộn chữ có chỉnh gamma với font dạng CFF (`QFontEngineFT::expectsGammaCorrectedBlending`
/// trả về `stemDarkeningDriver`); font TrueType như RobotoMono, Noto Sans thì trộn thẳng theo độ phủ,
/// nên chữ sáng trên nền tối mảnh hơn chữ của Zed và của TRE (trộn kiểu DirectWrite). Đo trên lapHP
/// (RobotoMono Nerd Font Medium 16 px, chữ sáng trên nền tối, lượng mực của nét): Zed 681, konsole
/// 625; bộ hinting tự động của FreeType làm dày nét mức mặc định 661, mức 450 (dưới đây) 683.
/// Qt đã dùng bộ hinting tự động với `hintslight`, nên chỉ cần bật làm dày nét.
pub const FREETYPE_DEFAULT: &str = "autofitter:no-stem-darkening=0 autofitter:darkening-parameters=500,450,1000,450,1667,450,2333,0";

/// Tên tệp fontconfig của TRE trong `~/.config/fontconfig/conf.d/` ([`AppScope::Account`]; fontconfig đọc
/// thư mục này trước `~/.config/fontconfig/fonts.conf`, nên luật người dùng ghi ở đó vẫn được ưu tiên).
pub const FONTCONFIG_FILE: &str = "90-tre-text.conf";

/// Biến môi trường chỉ tệp cấu hình chính của fontconfig ([`AppScope::Session`]).
pub const FONTCONFIG_ENV: &str = "FONTCONFIG_FILE";
/// Tệp cấu hình fontconfig của phiên, trong `$XDG_RUNTIME_DIR/tre` ([`AppScope::Session`]).
pub const SESSION_FONTCONFIG: &str = "fonts.conf";
/// Cấu hình fontconfig của hệ thống mà tệp của phiên đọc trước.
pub const SYSTEM_FONTCONFIG: &str = "/etc/fonts/fonts.conf";

/// Thiết lập chữ của TRE đến với app trong phiên bằng cách nào.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppScope {
    /// Ghi vào cấu hình của tài khoản (tệp fontconfig trong `~/.config`, gsettings): cách của Arch.
    Account,
    /// Chỉ trong phiên TRE (`FONTCONFIG_FILE`, portal Settings): máy còn chạy desktop khác.
    Session,
}

impl AppScope {
    /// Arch giữ cách cũ; distro khác (Debian…) chỉ trong phiên.
    pub fn for_family(family: platform::distro::Family) -> Self {
        match family {
            platform::distro::Family::Arch => AppScope::Account,
            platform::distro::Family::Debian | platform::distro::Family::Other => AppScope::Session,
        }
    }
}

/// Cách xếp điểm con của một màn hình (DRM báo).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subpixels {
    HorizontalRgb,
    HorizontalBgr,
    VerticalRgb,
    VerticalBgr,
    /// Màn không báo, hoặc không có điểm con (OLED, máy chiếu): như Zed, coi là R, G, B ngang.
    Unknown,
}

/// Thiết lập chữ, theo tên gsettings và Xft. Chỉ dựng được từ màn hình ([`FontSettings::for_screen`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FontSettings {
    /// gsettings `font-antialiasing`: `none`, `grayscale`, `rgba`.
    pub antialiasing: &'static str,
    /// gsettings `font-rgba-order` (và Xft.rgba): `rgb`, `bgr`, `vrgb`, `vbgr`.
    pub rgba_order: &'static str,
    /// gsettings `font-hinting`: `none`, `slight`, `medium`, `full`.
    pub hinting: &'static str,
}

impl FontSettings {
    /// Thiết lập của TRE cho màn hình `screen`: khử răng cưa điểm con đúng thứ tự màn báo, hinting nhẹ
    /// (như mặc định của fontconfig).
    pub fn for_screen(screen: Subpixels) -> Self {
        let rgba_order = match screen {
            Subpixels::HorizontalBgr => "bgr",
            Subpixels::VerticalRgb => "vrgb",
            Subpixels::VerticalBgr => "vbgr",
            Subpixels::HorizontalRgb | Subpixels::Unknown => "rgb",
        };
        Self { antialiasing: "rgba", rgba_order, hinting: "slight" }
    }

    /// Giá trị `TRE_TEXT_AA` cho chữ của TRE; `None` là giữ mặc định của `textrender` (R, G, B ngang).
    /// `textrender` chưa vẽ được điểm con xếp dọc hay chữ không khử răng cưa: dùng khử răng cưa xám.
    pub fn text_aa_env(&self) -> Option<&'static str> {
        match (self.antialiasing, self.rgba_order) {
            ("rgba", "rgb") => None,
            ("rgba", "bgr") => Some("bgr"),
            _ => Some("gray"),
        }
    }

    /// Giá trị `TRE_TEXT_HINT` cho chữ của TRE; `None` là giữ mặc định của `textrender` (hinting dọc,
    /// tức `slight`). `medium` của FreeType dùng chỉ dẫn của font, như `full`.
    pub fn text_hint_env(&self) -> Option<&'static str> {
        match self.hinting {
            "none" => Some("none"),
            "medium" | "full" => Some("full"),
            _ => None,
        }
    }

    /// Lệnh shell đặt gsettings (chỉ khi khác, để không đánh thức app vô ích).
    pub fn gsettings_command(&self) -> String {
        let set = |key: &str, value: &str| {
            format!(
                "[ \"$(gsettings get org.gnome.desktop.interface {key})\" = \"'{value}'\" ] || gsettings set org.gnome.desktop.interface {key} '{value}'"
            )
        };
        [set("font-antialiasing", self.antialiasing), set("font-rgba-order", self.rgba_order), set("font-hinting", self.hinting)].join("; ")
    }

    /// Tài nguyên Xft cho app X11.
    pub fn xft_resources(&self) -> String {
        format!(
            "Xft.antialias: {}\nXft.hinting: {}\nXft.hintstyle: {}\nXft.rgba: {}\nXft.lcdfilter: lcddefault\n",
            u8::from(self.antialiasing != "none"),
            u8::from(self.hinting != "none"),
            self.hint_style(),
            self.rgba()
        )
    }

    /// Lệnh chép tài nguyên Xft vào X server của phiên. Xwayland có thể chưa nhận kết nối ngay: thử
    /// lại vài lần.
    pub fn xrdb_command(&self) -> String {
        let res = self.xft_resources().replace('\n', "\\n");
        format!("for i in 1 2 3 4 5 6 7 8 9 10; do printf '{res}' | xrdb -merge 2>/dev/null && break; sleep 0.5; done")
    }

    /// Tệp fontconfig ([`FONTCONFIG_FILE`]): cách khử răng cưa, thứ tự điểm con và hinting.
    pub fn fontconfig_conf(&self) -> String {
        format!(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\">\n\
             <!-- TRE ghi lúc vào phiên, theo màn hình (thiết lập chữ của TRE). Đừng sửa tệp này: thêm luật\n     \
             vào ~/.config/fontconfig/fonts.conf (fontconfig đọc tệp đó sau tệp này). -->\n\
             <fontconfig>\n{}</fontconfig>\n",
            self.fontconfig_match()
        )
    }

    /// Tệp cấu hình chính của fontconfig cho phiên TRE ([`AppScope::Session`], biến
    /// [`FONTCONFIG_ENV`]): cấu hình của hệ thống `system` (cả luật của người dùng mà nó đọc), luật của
    /// TRE, rồi đọc lại `~/.config/fontconfig/fonts.conf` để luật riêng của người dùng vẫn thắng như ở
    /// [`FontSettings::fontconfig_conf`]. Chỉ app mở trong phiên TRE đọc tệp này.
    pub fn session_fontconfig(&self, system: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\">\n\
             <!-- TRE ghi lúc vào phiên (FONTCONFIG_FILE của phiên TRE), theo màn hình. Phiên khác không\n     \
             đọc tệp này. -->\n\
             <fontconfig>\n <include ignore_missing=\"yes\">{system}</include>\n{} \
             <include ignore_missing=\"yes\" prefix=\"xdg\">fontconfig/fonts.conf</include>\n</fontconfig>\n",
            self.fontconfig_match()
        )
    }

    /// Luật `<match>` của TRE: cách khử răng cưa, thứ tự điểm con và hinting.
    fn fontconfig_match(&self) -> String {
        let assign = |name: &str, value: String| format!("  <edit mode=\"assign\" name=\"{name}\">{value}</edit>\n");
        let mut edits = assign("antialias", format!("<bool>{}</bool>", self.antialiasing != "none"));
        edits += &assign("rgba", format!("<const>{}</const>", self.rgba()));
        edits += &assign("hinting", format!("<bool>{}</bool>", self.hinting != "none"));
        edits += &assign("hintstyle", format!("<const>{}</const>", self.hint_style()));
        format!(" <match target=\"font\">\n{edits} </match>\n")
    }

    /// Ba khoá chữ của `org.gnome.desktop.interface` cho portal Settings của tre-portal
    /// ([`AppScope::Session`]), dạng [`platform::app_text`].
    pub fn app_text(&self) -> String {
        platform::app_text::render(&[
            ("font-antialiasing", self.antialiasing),
            ("font-rgba-order", self.rgba_order),
            ("font-hinting", self.hinting),
        ])
    }

    /// Thứ tự điểm con kiểu fontconfig, Xft (`none` khi không khử răng cưa điểm con).
    fn rgba(&self) -> &'static str {
        if self.antialiasing == "rgba" { self.rgba_order } else { "none" }
    }

    /// Kiểu hinting của fontconfig, Xft.
    fn hint_style(&self) -> &'static str {
        match self.hinting {
            "none" => "hintnone",
            "medium" => "hintmedium",
            "full" => "hintfull",
            _ => "hintslight",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_from_the_screen_only() {
        let s = FontSettings::for_screen(Subpixels::HorizontalRgb);
        assert_eq!(s, FontSettings { antialiasing: "rgba", rgba_order: "rgb", hinting: "slight" });
        assert_eq!(FontSettings::for_screen(Subpixels::Unknown), s, "màn không báo: R, G, B ngang như Zed");
        assert_eq!(FontSettings::for_screen(Subpixels::HorizontalBgr).rgba_order, "bgr");
        assert_eq!(FontSettings::for_screen(Subpixels::VerticalBgr).rgba_order, "vbgr");
        assert!(s.gsettings_command().contains("gsettings set org.gnome.desktop.interface font-antialiasing 'rgba'"));
        assert!(s.xft_resources().contains("Xft.rgba: rgb\n"));
        assert!(s.xft_resources().contains("Xft.hintstyle: hintslight\n"));
        assert!(s.xrdb_command().contains("printf 'Xft.antialias: 1\\nXft.hinting: 1\\n"));
        assert!(s.xrdb_command().contains("| xrdb -merge"));
    }

    #[test]
    fn grayscale_and_no_antialiasing_are_written_for_apps() {
        let gray = FontSettings { antialiasing: "grayscale", rgba_order: "rgb", hinting: "none" };
        assert!(gray.xft_resources().contains("Xft.rgba: none"));
        let off = FontSettings { antialiasing: "none", rgba_order: "rgb", hinting: "full" };
        assert!(off.xft_resources().contains("Xft.antialias: 0"));
        assert!(off.xft_resources().contains("Xft.hintstyle: hintfull"));
    }

    #[test]
    fn tre_text_follows_the_screen() {
        let tre = |screen| FontSettings::for_screen(screen).text_aa_env();
        assert_eq!(tre(Subpixels::HorizontalRgb), None, "mặc định của textrender");
        assert_eq!(tre(Subpixels::Unknown), None);
        assert_eq!(tre(Subpixels::HorizontalBgr), Some("bgr"));
        assert_eq!(tre(Subpixels::VerticalRgb), Some("gray"));
        assert_eq!(FontSettings { antialiasing: "grayscale", rgba_order: "rgb", hinting: "slight" }.text_aa_env(), Some("gray"));
        // textrender hiểu các giá trị này.
        for v in ["bgr", "gray"] {
            assert_ne!(textrender::Settings::parse(Some(v), None, None, None), textrender::Settings::RECOMMENDED);
        }
    }

    #[test]
    fn tre_text_hinting_is_slight() {
        assert_eq!(FontSettings::for_screen(Subpixels::Unknown).hinting, "slight");
        assert_eq!(FontSettings::for_screen(Subpixels::HorizontalBgr).text_hint_env(), None, "hinting nhẹ, mặc định của textrender");
        let hint = |hinting| FontSettings { antialiasing: "rgba", rgba_order: "rgb", hinting }.text_hint_env();
        assert_eq!(hint("none"), Some("none"));
        assert_eq!(hint("medium"), Some("full"));
        // textrender hiểu các giá trị này.
        assert_eq!(textrender::Settings::parse(None, None, None, Some("full")), textrender::Settings::ZED_LCD);
        assert_eq!(textrender::Settings::parse(None, None, None, Some("none")).hinting, textrender::Hinting::None);
    }

    #[test]
    fn fontconfig_file() {
        let rgb = FontSettings::for_screen(Subpixels::HorizontalRgb).fontconfig_conf();
        assert!(rgb.starts_with("<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig"));
        assert!(rgb.contains("<edit mode=\"assign\" name=\"rgba\"><const>rgb</const></edit>"));
        assert!(rgb.contains("name=\"antialias\"><bool>true</bool>"));
        assert!(rgb.contains("name=\"hintstyle\"><const>hintslight</const>"));
        assert!(!rgb.contains("<include"), "tệp trong conf.d chỉ có luật");
        assert!(rgb.trim_end().ends_with("</fontconfig>"));
        let gray = FontSettings { antialiasing: "grayscale", rgba_order: "rgb", hinting: "none" }.fontconfig_conf();
        assert!(gray.contains("<const>none</const>") && gray.contains("name=\"hinting\"><bool>false</bool>"));
        let off = FontSettings { antialiasing: "none", rgba_order: "rgb", hinting: "slight" }.fontconfig_conf();
        assert!(off.contains("name=\"antialias\"><bool>false</bool>"));
    }

    #[test]
    fn session_fontconfig_reads_the_system_first_and_the_user_last() {
        let s = FontSettings::for_screen(Subpixels::HorizontalBgr);
        let conf = s.session_fontconfig(SYSTEM_FONTCONFIG);
        let system = conf.find("<include ignore_missing=\"yes\">/etc/fonts/fonts.conf</include>").unwrap();
        let rules = conf.find("<const>bgr</const>").unwrap();
        let user = conf.find("prefix=\"xdg\">fontconfig/fonts.conf</include>").unwrap();
        assert!(system < rules && rules < user, "hệ thống, luật của TRE, rồi luật riêng của người dùng");
        assert_eq!(conf.matches("<match").count(), 1);
        assert!(conf.trim_end().ends_with("</fontconfig>"));
    }

    #[test]
    fn app_text_has_the_three_gsettings_keys() {
        let text = FontSettings::for_screen(Subpixels::HorizontalBgr).app_text();
        let keys = platform::app_text::parse(&text);
        assert_eq!(keys, [("font-antialiasing", "rgba"), ("font-rgba-order", "bgr"), ("font-hinting", "slight")]);
    }

    #[test]
    fn only_arch_writes_into_the_account() {
        use platform::distro::Family;
        assert_eq!(AppScope::for_family(Family::Arch), AppScope::Account);
        assert_eq!(AppScope::for_family(Family::Debian), AppScope::Session);
        assert_eq!(AppScope::for_family(Family::Other), AppScope::Session);
    }

    #[test]
    fn freetype_default_is_well_formed() {
        // FreeType đọc "module:thuộc-tính=giá-trị", cách nhau bằng dấu cách; darkening-parameters là
        // 4 cặp (x, y) với x tăng dần.
        let parts: Vec<&str> = FREETYPE_DEFAULT.split(' ').collect();
        assert_eq!(parts[0], "autofitter:no-stem-darkening=0");
        let params: Vec<i32> = parts[1].strip_prefix("autofitter:darkening-parameters=").unwrap().split(',').map(|v| v.parse().unwrap()).collect();
        assert_eq!(params.len(), 8);
        assert!(params.chunks(2).map(|p| p[0]).collect::<Vec<_>>().windows(2).all(|w| w[0] < w[1]));
    }
}
