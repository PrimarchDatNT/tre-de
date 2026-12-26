//! Nạp font giao diện, theo cùng một thứ tự cho thanh bar, màn khoá, màn đăng nhập và thanh tiêu đề:
//!
//! 1. Google Sans biến thiên (gói TRE cài kèm);
//! 2. không có thì RobotoMono Nerd Font Propo;
//! 3. không có nữa thì một font đơn cách thường gặp.
//!
//! Biểu tượng lấy từ font Lucide (gói TRE cài kèm), biểu tượng Lucide chưa có thì từ RobotoMono Nerd
//! Font Propo (xem [`textrender::IconFonts`]).
//!
//! Chữ của TRE không theo desktop nào: không đọc font hay thiết lập chữ của KDE, GNOME, XFCE, nên cùng
//! một màn hình thì chữ ra giống hệt nhau trên Arch có hay không có KDE, trên Debian, ở màn hình đăng
//! nhập. Font tìm bằng tên file trong thư mục font của gói trước (`textrender::Font::find`), không qua
//! fontconfig.
//!
//! Cách render chữ là [`Settings::from_env`]: như terminal của Zed (điểm con RGB) nhưng hinting dọc,
//! đổi được bằng biến `TRE_TEXT_AA` (`rgb`, `bgr`, `gray`, `classic`) và `TRE_TEXT_HINT` (`slight`,
//! `full`, `none`); compositor đặt chúng theo màn hình.

use textrender::{Font, IconFonts, Renderer, Settings};

pub const NERD_REGULAR: &str = "RobotoMonoNerdFontPropo-Regular.ttf";
pub const NERD_BOLD: &str = "RobotoMonoNerdFontPropo-Bold.ttf";
pub const NERD_LIGHT: &str = "RobotoMonoNerdFontPropo-Light.ttf";
/// Font đơn cách thường gặp trên Linux, thử theo thứ tự.
pub const MONO_FALLBACKS: [&str; 4] = ["DejaVuSansMono.ttf", "dejavu/DejaVuSansMono.ttf", "NotoSansMono-Regular.ttf", "LiberationMono-Regular.ttf"];

/// Font đã nạp lấy từ đâu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Google Sans.
    Ui,
    /// RobotoMono Nerd Font Propo.
    Nerd,
    /// Font đơn cách dự phòng.
    Fallback,
}

impl Source {
    /// Font đơn cách (chữ số và dấu ":" rộng bằng nhau).
    pub fn monospaced(self) -> bool {
        matches!(self, Source::Nerd | Source::Fallback)
    }
}

/// Máy có font chữ giao diện (Google Sans của gói, hay trong `$TRE_FONT_DIR`). Test đo bố cục theo
/// thiết kế thì bỏ qua khi không có, thay vì đo bằng font dự phòng rộng hơn.
pub fn has_ui_font() -> bool {
    Font::find(textrender::UI_FONT_FILE).is_some()
}

/// Hai kiểu chữ của một giao diện (thường + đậm, hoặc thường + mảnh).
pub struct Pair {
    pub first: Renderer,
    pub second: Renderer,
    pub source: Source,
}

/// Google Sans ở độ đậm `weights.0` và `weights.1` (400 là chữ thường); không có thì RobotoMono Nerd
/// Font Propo Regular và file `nerd_second` (không có file đó thì Regular); không có nữa thì font dự
/// phòng cho cả hai.
pub fn load_pair(weights: (f32, f32), nerd_second: &str) -> Option<Pair> {
    let s = Settings::from_env();
    if let Some(ui) = textrender::UiFonts::find() {
        return Some(Pair { first: ui.renderer(weights.0, s), second: ui.renderer(weights.1, s), source: Source::Ui });
    }
    let icons = IconFonts::find();
    if let Some(regular) = Font::find(NERD_REGULAR) {
        let second = Font::find(nerd_second).unwrap_or_else(|| regular.clone());
        return Some(Pair { first: icons.attach(Renderer::new(regular, s)), second: icons.attach(Renderer::new(second, s)), source: Source::Nerd });
    }
    let fallback = MONO_FALLBACKS.iter().find_map(|f| Font::find(f))?;
    eprintln!("Không có RobotoMono Nerd Font Propo: dùng font dự phòng.");
    Some(Pair { first: icons.attach(Renderer::new(fallback.clone(), s)), second: icons.attach(Renderer::new(fallback, s)), source: Source::Fallback })
}

/// Một kiểu chữ: Google Sans ở độ đậm `weight`, không có thì file đầu tiên tìm thấy trong `files`.
pub fn load_single(weight: f32, files: &[&str]) -> Option<Renderer> {
    let s = Settings::from_env();
    if let Some(ui) = textrender::UiFonts::find() {
        return Some(ui.renderer(weight, s));
    }
    files.iter().find_map(|f| Font::find(f)).map(|font| IconFonts::find().attach(Renderer::new(font, s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_proportional_fonts_are_not_monospaced() {
        assert!(!Source::Ui.monospaced());
        assert!(Source::Nerd.monospaced() && Source::Fallback.monospaced());
    }
}
