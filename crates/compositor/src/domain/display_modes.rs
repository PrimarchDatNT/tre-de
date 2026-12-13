//! Chế độ hiển thị khi cắm nhiều màn hình: mở rộng, soi gương, chỉ màn hình chính, chỉ màn hình
//! ngoài. Phần thuần của việc đổi vòng bằng Super+P: biết đang ở chế độ nào và chế độ kế tiếp là
//! gì. Không phụ thuộc Smithay nên test chạy được trên mọi máy.
//!
//! - **Mở rộng**: mọi màn hình bật, xếp cạnh nhau, desktop trải rộng.
//! - **Soi gương**: mọi màn hình bật, hiện cùng một hình.
//! - **Chỉ màn hình chính**: màn hình chính bật, còn lại tắt.
//! - **Chỉ màn hình ngoài**: màn hình chính tắt, còn lại bật.
//!
//! Super+P đổi theo vòng: Mở rộng → Soi gương → Chỉ màn hình chính → Chỉ màn hình ngoài → Mở rộng.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// Chế độ hiển thị đang dùng.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Extend,
    Mirror,
    OnlyPrimary,
    OnlyExternal,
}

impl Mode {
    /// Chữ tắt cho log.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Extend => "mở rộng",
            Mode::Mirror => "soi gương",
            Mode::OnlyPrimary => "chỉ màn hình chính",
            Mode::OnlyExternal => "chỉ màn hình ngoài",
        }
    }

    /// Đọc chế độ từ chuỗi IPC (lệnh `set_mode` của bar), dạng snake_case tiếng Anh.
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "extend" => Some(Mode::Extend),
            "mirror" => Some(Mode::Mirror),
            "only_primary" => Some(Mode::OnlyPrimary),
            "only_external" => Some(Mode::OnlyExternal),
            _ => None,
        }
    }
}

/// Có cần đổi trạng thái nguồn của một màn hình không: màn hình đang `currently_off`, người dùng
/// muốn `turn_on`. Cần đổi khi trạng thái hiện tại trùng với lệnh (đang tắt mà bảo bật, hoặc đang
/// bật mà bảo tắt). Điều kiện ngược (`currently_off != turn_on`) bỏ qua đúng hai trường hợp đó.
pub fn power_needs_change(currently_off: bool, turn_on: bool) -> bool {
    currently_off == turn_on
}

/// Soi gương: tỉ lệ cho màn hình phụ có `pixels` điểm ảnh thật (đã xoay) để cỡ logic của nó vừa đủ
/// chứa trọn màn hình chính cỡ logic `main` (desktop, thanh bar hiện đủ trên mọi màn hình, kiểu
/// "Replica of" của KDE). Làm tròn xuống tới bậc 1/120 (bậc của wp_fractional_scale) để cỡ logic không
/// nhỏ hơn màn hình chính; giữ trong khoảng tỉ lệ cho phép.
pub fn mirror_scale(pixels: (i32, i32), main: (i32, i32), (min, max): (f64, f64)) -> f64 {
    if main.0 <= 0 || main.1 <= 0 || pixels.0 <= 0 || pixels.1 <= 0 {
        return 1.0;
    }
    let fit = (pixels.0 as f64 / main.0 as f64).min(pixels.1 as f64 / main.1 as f64);
    // Bớt một chút trước khi làm tròn xuống: phép chia số thực ra 1,0000000002 vẫn là 1.
    ((fit * 120.0 + 1e-6).floor() / 120.0).clamp(min, max)
}

/// Trạng thái màn hình gọn, chỉ để tính chế độ: tên mọi màn hình đang cắm, màn hình chính, đang
/// soi gương không, và các màn hình đang tắt.
pub struct Displays<'a> {
    pub names: &'a [String],
    pub primary: &'a str,
    pub mirror: bool,
    pub off: &'a [String],
}

impl Displays<'_> {
    fn on(&self) -> Vec<&str> {
        self.names.iter().map(|n| n.as_str()).filter(|n| !self.off.iter().any(|o| o == n)).collect()
    }

    /// Chế độ hiện tại. Dưới hai màn hình thì luôn là mở rộng (không có gì để chuyển).
    pub fn current(&self) -> Mode {
        if self.names.len() < 2 {
            return Mode::Extend;
        }
        if self.mirror {
            return Mode::Mirror;
        }
        let on = self.on();
        if on.len() == self.names.len() {
            return Mode::Extend;
        }
        if on.contains(&self.primary) {
            Mode::OnlyPrimary
        } else {
            Mode::OnlyExternal
        }
    }

    /// Chế độ kế tiếp trong vòng Super+P. Dưới hai màn hình: `None` (phím không làm gì).
    pub fn next(&self) -> Option<Mode> {
        if self.names.len() < 2 {
            return None;
        }
        Some(match self.current() {
            Mode::Extend => Mode::Mirror,
            Mode::Mirror => Mode::OnlyPrimary,
            Mode::OnlyPrimary => Mode::OnlyExternal,
            Mode::OnlyExternal => Mode::Extend,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_scale_fits_the_main_screen_inside_the_other() {
        let limits = (0.5, 4.0);
        // Màn ngoài 1920×1080 soi màn laptop 1366×768: tỉ lệ 1,4 (168/120), cỡ logic 1371×771 ≥ 1366×768.
        let s = mirror_scale((1920, 1080), (1366, 768), limits);
        assert_eq!(s, 168.0 / 120.0);
        assert!((1920.0 / s).round() >= 1366.0 && (1080.0 / s).round() >= 768.0);
        // Màn laptop soi màn ngoài: thu nhỏ, cỡ logic vẫn chứa được 1920×1080.
        let s = mirror_scale((1366, 768), (1920, 1080), limits);
        assert!(s < 1.0 && (1366.0 / s).round() >= 1920.0 && (768.0 / s).round() >= 1080.0, "{s}");
        // Cùng cỡ: giữ 1, không bị làm tròn xuống 119/120.
        assert_eq!(mirror_scale((1920, 1080), (1920, 1080), limits), 1.0);
        // Màn chính đã phóng 2× (cỡ logic 960×540): màn phụ cùng độ phân giải cũng 2×.
        assert_eq!(mirror_scale((1920, 1080), (960, 540), limits), 2.0);
        // Cỡ lạ: không chia cho 0, giữ trong khoảng cho phép.
        assert_eq!(mirror_scale((1920, 1080), (0, 0), limits), 1.0);
        assert_eq!(mirror_scale((640, 480), (3840, 2160), limits), 0.5);
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn one_screen_has_no_modes() {
        let n = names(&["eDP-1"]);
        let d = Displays { names: &n, primary: "eDP-1", mirror: false, off: &[] };
        assert_eq!(d.current(), Mode::Extend);
        assert_eq!(d.next(), None);
    }

    #[test]
    fn cycle_goes_extend_mirror_only_primary_only_external() {
        let n = names(&["eDP-1", "HDMI-A-1"]);
        let d = Displays { names: &n, primary: "eDP-1", mirror: false, off: &[] };
        assert_eq!(d.current(), Mode::Extend);
        assert_eq!(d.next(), Some(Mode::Mirror));
        let d = Displays { names: &n, primary: "eDP-1", mirror: true, off: &[] };
        assert_eq!(d.current(), Mode::Mirror);
        assert_eq!(d.next(), Some(Mode::OnlyPrimary));
        let off = names(&["HDMI-A-1"]);
        let d = Displays { names: &n, primary: "eDP-1", mirror: false, off: &off };
        assert_eq!(d.current(), Mode::OnlyPrimary);
        assert_eq!(d.next(), Some(Mode::OnlyExternal));
        let off = names(&["eDP-1"]);
        let d = Displays { names: &n, primary: "eDP-1", mirror: false, off: &off };
        assert_eq!(d.current(), Mode::OnlyExternal);
        assert_eq!(d.next(), Some(Mode::Extend));
    }

    #[test]
    fn primary_changed_is_followed() {
        let n = names(&["eDP-1", "HDMI-A-1"]);
        let d = Displays { names: &n, primary: "HDMI-A-1", mirror: false, off: &[] };
        assert_eq!(d.current(), Mode::Extend);
        let off = names(&["eDP-1"]);
        let d = Displays { names: &n, primary: "HDMI-A-1", mirror: false, off: &off };
        assert_eq!(d.current(), Mode::OnlyPrimary, "tắt màn ngoài, màn chính (HDMI) vẫn bật");
        let off = names(&["HDMI-A-1"]);
        let d = Displays { names: &n, primary: "HDMI-A-1", mirror: false, off: &off };
        assert_eq!(d.current(), Mode::OnlyExternal, "màn hình chính tắt là chế độ chỉ màn hình ngoài");
    }

    #[test]
    fn mirror_with_a_screen_off_still_counts_as_mirror() {
        let n = names(&["eDP-1", "HDMI-A-1"]);
        let d = Displays { names: &n, primary: "eDP-1", mirror: true, off: &[] };
        assert_eq!(d.current(), Mode::Mirror);
        let off = names(&["HDMI-A-1"]);
        let d = Displays { names: &n, primary: "eDP-1", mirror: true, off: &off };
        assert_eq!(d.current(), Mode::Mirror, "soi gương mà tắt một màn hình thì vẫn coi là soi gương");
    }

    #[test]
    fn mode_parses_ipc_names_and_rejects_unknown() {
        assert_eq!(Mode::parse("extend"), Some(Mode::Extend));
        assert_eq!(Mode::parse("mirror"), Some(Mode::Mirror));
        assert_eq!(Mode::parse("only_primary"), Some(Mode::OnlyPrimary));
        assert_eq!(Mode::parse("only_external"), Some(Mode::OnlyExternal));
        assert_eq!(Mode::parse("mở rộng"), None);
        assert_eq!(Mode::parse(""), None);
        assert_eq!(Mode::parse("OnlyPrimary"), None);
    }

    #[test]
    fn power_change_is_needed_exactly_when_state_matches_the_request() {
        // Đang bật mà bảo tắt, hay đang tắt mà bảo bật: phải đổi.
        assert!(power_needs_change(false, false), "màn đang bật, bảo tắt");
        assert!(power_needs_change(true, true), "màn đang tắt, bảo bật");
        // Đã đúng trạng thái rồi: không làm gì.
        assert!(!power_needs_change(false, true), "màn đang bật, bảo bật");
        assert!(!power_needs_change(true, false), "màn đang tắt, bảo tắt");
    }
}
