//! Vì sao một lần vẽ kéo dài: luồng canh (`backend::udev::watchdog`) đọc vài ms một lần luồng chính
//! đang làm gì (trạng thái và `wchan`, hàm kernel nó đang ngủ trong đó) cùng áp lực RAM của máy
//! (PSI), phần này gom các mẫu thành một lý do đọc được cho dòng "Giật hình" và `tre --stats`.
//!
//! Dựng cảnh bị kẹt trong kernel thì cả màn hình đứng, con trỏ cũng đứng: ví dụ chờ khoá buffer GPU
//! mà app khác đang giữ (`i915_gem_ww_ctx_backoff`, khi app đó phải nạp lại buffer từ swap), hay chờ
//! đọc lại bộ nhớ của chính compositor từ swap. Không cần `trace-cmd` hay quyền root để biết loại nào.

use std::fmt::Write as _;

/// Luồng chính đang chờ gì.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wait {
    /// Đang chạy, hoặc sẵn sàng chạy mà chờ tới lượt CPU.
    Cpu,
    /// Khoá buffer GPU mà tiến trình khác đang giữ (ww-mutex, dma-resv của driver).
    GpuLock,
    /// Chờ GPU vẽ xong (fence).
    Gpu,
    /// Đọc lại bộ nhớ từ swap hay file từ ổ đĩa.
    Memory,
    /// Chờ màn hình nhận khung (commit DRM, vblank).
    Display,
    /// Chỗ khác trong kernel: xem `wchan`.
    Other,
}

impl Wait {
    fn describe(self) -> &'static str {
        match self {
            Wait::Cpu => "đang chạy trên CPU (hoặc chờ tới lượt CPU)",
            Wait::GpuLock => "chờ khoá buffer GPU mà app khác đang giữ",
            Wait::Gpu => "chờ GPU vẽ xong",
            Wait::Memory => "chờ đọc bộ nhớ từ swap hay ổ đĩa",
            Wait::Display => "chờ màn hình nhận khung",
            Wait::Other => "chờ trong kernel",
        }
    }
}

/// Phân loại một mẫu: trạng thái tiến trình (`R`, `S`, `D`… trong `/proc/…/stat`) và `wchan`.
pub fn classify(state: char, wchan: &str) -> Wait {
    if state == 'R' {
        return Wait::Cpu;
    }
    let has = |keys: &[&str]| keys.iter().any(|k| wchan.contains(k));
    if has(&["ww_", "dma_resv"]) {
        Wait::GpuLock
    } else if has(&["fence", "i915_request_wait", "syncobj", "gem_wait", "object_wait"]) {
        Wait::Gpu
    } else if has(&["drm_atomic", "commit_wait", "flip_done", "vblank"]) {
        Wait::Display
    } else if has(&["swap", "folio", "page", "bit_wait_io", "io_schedule", "extent", "filemap", "shmem"]) {
        Wait::Memory
    } else {
        Wait::Other
    }
}

/// Độ dài tối đa của `wchan` giữ lại (tên hàm kernel; dài hơn thì cắt).
const NAME: usize = 40;

/// Lý do một lần vẽ kéo dài, gom từ các mẫu của luồng canh. Kiểu `Copy` để nằm trong bộ đệm vòng của
/// `domain::stats` mà không cấp phát.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stall {
    pub wait: Wait,
    wchan: [u8; NAME],
    wchan_len: u8,
    /// Số mẫu rơi vào chỗ chờ trên, trên tổng số mẫu.
    pub hits: u16,
    pub samples: u16,
    /// Áp lực RAM (PSI "some" avg10, %: phần thời gian có tiến trình phải chờ bộ nhớ).
    pub memory_pressure: Option<f32>,
}

impl Stall {
    /// Chỗ chờ gặp nhiều nhất trong các mẫu `(trạng thái, wchan)`; không có mẫu thì `None`.
    pub fn from_samples(samples: &[(char, String)], memory_pressure: Option<f32>) -> Option<Self> {
        let mut counts: Vec<((Wait, &str), u16)> = Vec::new();
        for (state, wchan) in samples {
            let wait = classify(*state, wchan);
            // Đang chạy thì wchan là "0": gộp mọi mẫu chạy làm một.
            let key = (wait, if wait == Wait::Cpu { "" } else { wchan.as_str() });
            match counts.iter_mut().find(|(k, _)| *k == key) {
                Some((_, n)) => *n += 1,
                None => counts.push((key, 1)),
            }
        }
        // Bằng nhau thì lấy chỗ gặp trước (lúc bắt đầu kẹt).
        let ((wait, wchan), hits) = counts.into_iter().rev().max_by_key(|(_, n)| *n)?;
        let mut name = [0u8; NAME];
        let mut len = wchan.len().min(NAME);
        while !wchan.is_char_boundary(len) {
            len -= 1;
        }
        name[..len].copy_from_slice(&wchan.as_bytes()[..len]);
        Some(Self { wait, wchan: name, wchan_len: len as u8, hits, samples: samples.len().min(u16::MAX as usize) as u16, memory_pressure })
    }

    /// Hàm kernel luồng chính ngủ trong đó (rỗng khi đang chạy).
    pub fn wchan(&self) -> &str {
        std::str::from_utf8(&self.wchan[..self.wchan_len as usize]).unwrap_or("")
    }

    /// Ví dụ "chờ khoá buffer GPU mà app khác đang giữ (i915_gem_ww_ctx_backoff, 9/10 mẫu), áp lực RAM 35%".
    pub fn describe(&self) -> String {
        let mut s = self.wait.describe().to_string();
        let wchan = self.wchan();
        if wchan.is_empty() || wchan == "0" {
            let _ = write!(s, " ({}/{} mẫu)", self.hits, self.samples);
        } else {
            let _ = write!(s, " ({wchan}, {}/{} mẫu)", self.hits, self.samples);
        }
        if let Some(p) = self.memory_pressure {
            let _ = write!(s, ", áp lực RAM {p:.0}%");
        }
        s
    }
}

/// Đọc "some avg10" trong `/proc/pressure/memory`:
/// `some avg10=12.34 avg60=… total=…` (dòng `full` bỏ qua).
pub fn memory_pressure(psi: &str) -> Option<f32> {
    let line = psi.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace().find_map(|f| f.strip_prefix("avg10="))?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(state: char, wchan: &str) -> (char, String) {
        (state, wchan.to_string())
    }

    #[test]
    fn kernel_wait_sites_are_classified() {
        // Các chỗ đã gặp trên máy thật (trace 14-12-2026).
        assert_eq!(classify('S', "i915_gem_ww_ctx_backoff"), Wait::GpuLock);
        assert_eq!(classify('D', "dma_resv_lock_slow"), Wait::GpuLock);
        assert_eq!(classify('S', "dma_fence_default_wait"), Wait::Gpu);
        assert_eq!(classify('S', "i915_request_wait"), Wait::Gpu);
        assert_eq!(classify('D', "folio_wait_bit_common"), Wait::Memory);
        assert_eq!(classify('D', "bit_wait_io"), Wait::Memory);
        assert_eq!(classify('D', "read_extent_buffer_pages"), Wait::Memory);
        assert_eq!(classify('D', "drm_atomic_helper_wait_for_flip_done"), Wait::Display);
        assert_eq!(classify('R', "0"), Wait::Cpu);
        assert_eq!(classify('S', "futex_wait_queue"), Wait::Other);
    }

    #[test]
    fn the_most_common_wait_wins() {
        let samples = [s('R', "0"), s('S', "i915_gem_ww_ctx_backoff"), s('S', "i915_gem_ww_ctx_backoff"), s('R', "0"), s('S', "i915_gem_ww_ctx_backoff")];
        let st = Stall::from_samples(&samples, Some(35.4)).unwrap();
        assert_eq!(st.wait, Wait::GpuLock);
        assert_eq!((st.hits, st.samples), (3, 5));
        assert_eq!(st.wchan(), "i915_gem_ww_ctx_backoff");
        assert_eq!(st.describe(), "chờ khoá buffer GPU mà app khác đang giữ (i915_gem_ww_ctx_backoff, 3/5 mẫu), áp lực RAM 35%");
    }

    #[test]
    fn running_samples_merge_and_ties_keep_the_first() {
        let st = Stall::from_samples(&[s('R', "0"), s('R', "0"), s('D', "bit_wait_io"), s('D', "bit_wait_io")], None).unwrap();
        assert_eq!(st.wait, Wait::Cpu);
        assert_eq!(st.describe(), "đang chạy trên CPU (hoặc chờ tới lượt CPU) (2/4 mẫu)");
        assert!(Stall::from_samples(&[], None).is_none());
    }

    #[test]
    fn long_wchan_is_cut_on_a_char_boundary() {
        let long = "a".repeat(39) + "ế";
        let st = Stall::from_samples(&[s('S', &long)], None).unwrap();
        assert_eq!(st.wchan(), "a".repeat(39));
    }

    #[test]
    fn psi_some_avg10_is_read() {
        let psi = "some avg10=12.34 avg60=5.00 avg300=1.00 total=123\nfull avg10=3.00 avg60=1.00 avg300=0.50 total=45\n";
        assert_eq!(memory_pressure(psi), Some(12.34));
        assert_eq!(memory_pressure("full avg10=3.00\n"), None);
        assert_eq!(memory_pressure(""), None);
    }
}
