//! Nền và biểu tượng của màn hình đăng nhập, đọc từ file cấu hình của cả máy ([`PATH`], root ghi). Màn đăng
//! nhập (`tre-greeter`) và compositor của nó (`tre --greeter`, tô nền trước khung hình đầu) đọc chung ở đây
//! để cùng một màu.
//!
//! ```text
//! background = 080808   # nền, mã màu như `accent` trong cấu hình TRE (viết #080808 cũng được)
//! logo = ffffff         # tô biểu tượng một màu; có dòng này thì biểu tượng vẽ to hơn
//! ```
//!
//! Không có file, đọc không được hay giá trị sai thì mục đó giữ như mặc định: màn đăng nhập hỏng là không
//! vào máy được, nên không lỗi nào ở đây được làm nó dừng.

use std::path::Path;

use textrender::Rgb;

use crate::palette;

pub const PATH: &str = "/etc/tre/greeter.conf";

/// `None`: như mặc định.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GreeterLook {
    pub background: Option<Rgb>,
    pub logo: Option<Rgb>,
}

impl GreeterLook {
    /// Đọc `path`; dòng sai thì bỏ qua và báo ra stderr (log của màn đăng nhập).
    pub fn load(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                eprintln!("Không đọc được {}: {e}. Màn đăng nhập dùng nền mặc định.", path.display());
                return Self::default();
            }
        };
        let (look, bad) = Self::parse(&text);
        for line in bad {
            eprintln!("{}: bỏ qua dòng sai: {line}", path.display());
        }
        look
    }

    /// Cấu hình và các dòng sai. Một mục có nhiều dòng thì dòng hợp lệ cuối cùng thắng.
    pub fn parse(text: &str) -> (Self, Vec<&str>) {
        let mut look = Self::default();
        let mut bad = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            // Giá trị là từ đầu tiên sau dấu "=": phần còn lại là ghi chú, mà mã màu mở đầu bằng "#" vẫn đọc được.
            let (key, value) = line.split_once('=').map_or((line, ""), |(k, v)| (k.trim(), v));
            let color = value.split_whitespace().next().and_then(palette::parse_hex);
            match (key, color) {
                // Chữ của màn đăng nhập là chữ sáng: nền sáng thì không đọc được.
                ("background", Some(c)) if palette::on_color(c) == palette::FG => look.background = Some(c),
                ("logo", Some(c)) => look.logo = Some(c),
                _ => bad.push(line),
            }
        }
        (look, bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(text: &str) -> GreeterLook {
        GreeterLook::parse(text).0
    }

    const HP: GreeterLook = GreeterLook { background: Some([8; 3]), logo: Some([255; 3]) };

    #[test]
    fn valid_lines() {
        assert_eq!(GreeterLook::parse("# HP\nbackground = 080808\nlogo = ffffff\n"), (HP, vec![]));
        assert_eq!(look("  background=#080808   # nền\r\nlogo = #fff # trắng"), HP);
        assert_eq!(look("logo = ffffff"), GreeterLook { logo: Some([255; 3]), ..Default::default() }, "mỗi mục riêng");
        assert_eq!(look("background = 101010\nbackground = 080808\nbackground = sai\n").background, Some([8; 3]));
    }

    #[test]
    fn bad_values_keep_the_default() {
        for text in ["", "background", "background =", "background = 08080", "nền = 080808", "= 080808", "[look]", "\0\u{feff}"] {
            assert_eq!(look(text), GreeterLook::default(), "{text:?}");
        }
        let (kept, bad) = GreeterLook::parse("background = trắng\nlogo = ffffff\nrác\n");
        assert_eq!(kept, GreeterLook { logo: Some([255; 3]), ..Default::default() }, "dòng sai không kéo theo dòng đúng");
        assert_eq!(bad, ["background = trắng", "rác"]);
        assert_eq!(look("background = ffffff").background, None, "nền sáng làm mất chữ");
    }

    #[test]
    fn unreadable_file_is_the_default() {
        let dir = std::env::temp_dir().join(format!("tre-greeter-look-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("greeter.conf");
        assert_eq!(GreeterLook::load(&file), GreeterLook::default(), "chưa có file");
        assert_eq!(GreeterLook::load(&dir), GreeterLook::default(), "là thư mục");
        std::fs::write(&file, b"background = \xff\xfe\nlogo = ffffff\n").unwrap();
        assert_eq!(GreeterLook::load(&file), GreeterLook::default(), "không phải UTF-8");
        std::fs::write(&file, "background = 080808\nlogo = ffffff\n").unwrap();
        assert_eq!(GreeterLook::load(&file), HP);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
