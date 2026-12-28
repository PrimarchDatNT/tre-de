//! Mật khẩu đang gõ: xoá trắng bộ nhớ khi bỏ đi, để không còn bản sao trong bộ nhớ của chương trình.

/// Ghi đè bằng số 0 (trình biên dịch không được bỏ qua bước này).
pub fn wipe(bytes: &mut [u8]) {
    for b in bytes {
        // An toàn: ghi vào vùng nhớ hợp lệ; write_volatile để trình biên dịch không bỏ qua.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
}

/// Xoá trắng rồi làm rỗng một chuỗi.
pub fn wipe_string(s: &mut String) {
    // An toàn: ghi 0 vào các byte hiện có, chuỗi vẫn là UTF-8 hợp lệ trước khi bị cắt về rỗng.
    wipe(unsafe { s.as_bytes_mut() });
    s.clear();
}

/// Mật khẩu đang gõ. Cấp sẵn chỗ để chuỗi không phải chuyển chỗ (để lại bản sao cũ trong bộ nhớ),
/// và xoá trắng mỗi khi bỏ đi.
pub struct Secret(String);

/// Số byte tối đa của mật khẩu (khoảng 85 chữ tiếng Việt có dấu): gõ thêm thì bỏ, để chuỗi không bao
/// giờ phải chuyển sang vùng nhớ lớn hơn.
pub const SECRET_CAPACITY: usize = 256;

impl Default for Secret {
    fn default() -> Self {
        Self::new()
    }
}

/// Chỗ cho một mật khẩu, khoá trong RAM để không bao giờ ra swap. Khoá không được (RLIMIT_MEMLOCK đã đầy)
/// thì thôi. Không mở khoá lại: khoá tính theo trang, mở trang này là mở cả mật khẩu khác nằm cùng trang.
fn locked_buffer() -> String {
    let buffer = String::with_capacity(SECRET_CAPACITY);
    #[cfg(target_os = "linux")]
    // An toàn: mlock chỉ đổi cách kernel giữ các trang của vùng vừa cấp.
    unsafe {
        libc::mlock(buffer.as_ptr().cast(), buffer.capacity());
    }
    buffer
}

impl Secret {
    pub fn new() -> Self {
        Self(locked_buffer())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn chars(&self) -> usize {
        self.0.chars().count()
    }

    /// Thêm chữ vừa gõ; quá `SECRET_CAPACITY` byte thì bỏ (không chuyển chỗ chuỗi).
    pub fn push_str(&mut self, s: &str) {
        if self.0.len() + s.len() <= SECRET_CAPACITY {
            self.0.push_str(s);
        }
    }

    /// Bỏ ký tự cuối, xoá trắng các byte của nó.
    pub fn pop(&mut self) {
        let old = self.0.len();
        if self.0.pop().is_some() {
            let new = self.0.len();
            // An toàn: các byte [new, old) vẫn nằm trong vùng đã cấp của chuỗi.
            unsafe {
                let p = self.0.as_mut_vec().as_mut_ptr();
                for i in new..old {
                    std::ptr::write_volatile(p.add(i), 0);
                }
            }
        }
    }

    pub fn clear(&mut self) {
        wipe_string(&mut self.0);
    }

    /// Lấy mật khẩu ra (để kiểm tra), để lại một chuỗi rỗng.
    pub fn take(&mut self) -> String {
        std::mem::replace(&mut self.0, locked_buffer())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_edits() {
        let mut s = Secret::new();
        s.push_str("mậtk");
        assert_eq!(s.chars(), 4);
        s.pop();
        assert_eq!(s.chars(), 3);
        assert_eq!(s.take(), "mật");
        assert!(s.is_empty());
        let mut t = String::from("abc");
        wipe_string(&mut t);
        assert!(t.is_empty());
    }

    /// Vùng nhớ chứa `at` có được khoá trong RAM không (cờ `lo` của /proc/self/smaps).
    #[cfg(target_os = "linux")]
    fn is_locked(at: usize) -> bool {
        let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap();
        let mut inside = false;
        for line in smaps.lines() {
            if let Some((from, to)) = line.split(' ').next().and_then(|r| r.split_once('-')) {
                let hex = |s| usize::from_str_radix(s, 16);
                inside = matches!((hex(from), hex(to)), (Ok(from), Ok(to)) if (from..to).contains(&at));
            } else if inside && let Some(flags) = line.strip_prefix("VmFlags:") {
                return flags.split_whitespace().any(|f| f == "lo");
            }
        }
        false
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn password_buffers_are_locked_in_ram() {
        let mut s = Secret::new();
        assert!(is_locked(s.0.as_ptr() as usize));
        s.push_str("abc");
        let taken = s.take();
        assert!(is_locked(taken.as_ptr() as usize));
        assert!(is_locked(s.0.as_ptr() as usize), "chỗ thay vào sau khi lấy ra");
    }

    #[test]
    fn secret_never_moves_to_a_bigger_buffer() {
        let mut s = Secret::new();
        let start = s.0.as_ptr();
        for _ in 0..SECRET_CAPACITY {
            s.push_str("ệ");
        }
        assert!(s.0.len() <= SECRET_CAPACITY, "dài quá chỗ đã cấp");
        assert_eq!(s.0.as_ptr(), start, "chuỗi không được chuyển chỗ");
        assert_eq!(s.chars(), SECRET_CAPACITY / "ệ".len());
    }
}
