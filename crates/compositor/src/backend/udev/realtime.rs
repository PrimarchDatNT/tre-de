#![cfg(target_os = "linux")]
//! Compositor đi trước app khi máy bận, cả ở CPU lẫn GPU (như KWin).
//!
//! - **CPU:** luồng chính và luồng input chạy SCHED_RR, nên máy bận (LLM, build chạy hết mọi nhân)
//!   thì compositor vẫn được chạy ngay khi có việc. nice không đủ: nice chỉ so trong cùng một cgroup,
//!   mà app mở qua systemd-run (hay dịch vụ của user) nằm ở cgroup khác với compositor
//!   (`session-N.scope`), mỗi cgroup một phần CPU ngang nhau. Đo 16-12-2026, llama-server chạy 12
//!   luồng ở cgroup riêng: compositor nice -12 vẫn có lần dựng cảnh 85–101 ms "chờ tới lượt CPU".
//! - **GPU:** context OpenGL ES mức ưu tiên cao (`EGL_IMG_context_priority`): lệnh vẽ của compositor
//!   chen lên trước lệnh vẽ của app đang chờ GPU, khung kịp vblank cả khi app vẽ nặng.
//!
//! Mức thấp nhất của SCHED_RR cho luồng chính (như KWin), nên luồng âm thanh (PipeWire xin mức cao
//! hơn qua rtkit) vẫn đi trước; luồng input cao hơn một bậc để con trỏ vẫn chạy cả khi luồng chính
//! đang chạy dở trong kernel (nạp lại buffer GPU từ swap) trên cùng nhân. `SCHED_RESET_ON_FORK`: app
//! mở từ compositor và luồng mở sau đó không thừa kế (về SCHED_OTHER, nice 0).
//!
//! Cả hai cần CAP_SYS_NICE (`setcap` cho /usr/bin/tre trong `packaging/arch/PKGBUILD`); thiếu thì
//! log ghi một dòng và compositor chạy như cũ (Smithay ghi mức ưu tiên GPU nhận được:
//! "EGL context created priority=…"). `TRE_NO_RT=1` tắt cả hai.

/// Mức SCHED_RR (1–99) của luồng chính.
pub(super) const MAIN: i32 = 1;
/// Mức SCHED_RR của luồng input `tre:input`.
pub(super) const INPUT: i32 = 2;

/// Người dùng tắt ưu tiên thời gian thực (`TRE_NO_RT=1`).
pub(super) fn disabled() -> bool {
    std::env::var_os("TRE_NO_RT").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Cho luồng đang gọi chạy SCHED_RR mức `priority`; kết quả chỉ ghi ra log.
pub(super) fn realtime(thread: &str, priority: i32) {
    if disabled() {
        eprintln!("Luồng {thread} chạy mức ưu tiên thường (TRE_NO_RT).");
        return;
    }
    let param = libc::sched_param { sched_priority: priority };
    // SAFETY: pid 0 là chính luồng đang gọi; chỉ đổi cách kernel xếp lịch cho luồng này.
    let rc = unsafe { libc::sched_setscheduler(0, libc::SCHED_RR | libc::SCHED_RESET_ON_FORK, &param) };
    if rc == 0 {
        eprintln!("Luồng {thread} chạy ưu tiên thời gian thực (SCHED_RR {priority}).");
    } else {
        eprintln!(
            "Luồng {thread} không chạy được ưu tiên thời gian thực: {} \
             (thiếu quyền CAP_SYS_NICE: sudo setcap cap_ipc_lock,cap_sys_nice=ep /usr/bin/tre).",
            std::io::Error::last_os_error()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Luồng (và app) mở từ luồng thời gian thực về lại lịch thường: một bản build mở từ terminal của
    /// bar mà thừa kế SCHED_RR thì chiếm hẳn một nhân, đi trước mọi tác vụ thường.
    #[test]
    fn threads_started_after_do_not_inherit_realtime() {
        std::thread::spawn(|| {
            realtime("thử", MAIN);
            // SAFETY: chỉ hỏi cách xếp lịch của chính luồng này.
            if unsafe { libc::sched_getscheduler(0) } & !libc::SCHED_RESET_ON_FORK != libc::SCHED_RR {
                return; // Máy không cho SCHED_RR (CI, thiếu RLIMIT_RTPRIO): không có gì để thử.
            }
            let child = std::thread::spawn(|| unsafe { libc::sched_getscheduler(0) }).join().unwrap();
            assert_eq!(child, libc::SCHED_OTHER);
            let out = std::process::Command::new("sh").args(["-c", "cut -d' ' -f41 /proc/self/stat"]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0", "app mở ra chạy SCHED_OTHER");
        })
        .join()
        .unwrap();
    }
}
