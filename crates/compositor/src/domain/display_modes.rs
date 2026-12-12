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
}
