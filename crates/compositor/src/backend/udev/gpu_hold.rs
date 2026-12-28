#![cfg(target_os = "linux")]
//! GPU dựng cảnh có để buffer của app ở chỗ `mlock` giữ được không (`services::gpu_hold`).
//!
//! Chỉ GPU tích hợp của Intel chạy i915: buffer của nó nằm ở shmem, map dmabuf là map chính các trang đó nên
//! `mlock` giữ được (amdgpu, xe không để buffer ở shmem). Card rời có VRAM riêng, map vào CPU có thể làm
//! driver dời buffer.

/// `render_dev`: số thiết bị của GPU dựng cảnh.
pub(super) fn check(render_dev: libc::dev_t) -> Result<(), String> {
    let sys = format!("/sys/dev/char/{}:{}/device", libc::major(render_dev), libc::minor(render_dev));
    let name = |path: String| {
        let target = std::fs::canonicalize(&path).map_err(|e| format!("không đọc được {path} ({e})"))?;
        Ok::<_, String>(target.file_name().unwrap_or_default().to_string_lossy().into_owned())
    };
    supported(&name(format!("{sys}/driver"))?, &name(sys)?)
}

/// GPU dùng driver `driver` ở địa chỉ `device` giữ được buffer bằng `mlock` không.
fn supported(driver: &str, device: &str) -> Result<(), String> {
    if driver != "i915" {
        return Err(format!("GPU dùng driver {driver}, chỉ i915 để buffer ở bộ nhớ khoá được"));
    }
    // iGPU Intel luôn ở 00:02; chỗ khác là card rời.
    if !device.starts_with("0000:00:02.") {
        return Err(format!("GPU i915 ở {device} là card rời, có VRAM riêng"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_integrated_intel_gpu_on_i915() {
        assert!(supported("i915", "0000:00:02.0").is_ok());
        assert!(supported("i915", "0000:03:00.0").is_err(), "card rời");
        assert!(supported("xe", "0000:00:02.0").is_err());
        assert!(supported("amdgpu", "0000:00:02.0").is_err());
    }
}
