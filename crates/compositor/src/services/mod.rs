//! Việc với bên ngoài compositor: chương trình con, IPC cho thanh bar, D-Bus chụp màn hình, dịch vụ
//! khay ứng dụng chạy nền, socket X11 cho app X11, báo tre-prefetch app vừa mở, giữ nóng kho khoá,
//! trình quản lý tiến trình chạy chờ sẵn, khoá màn hình khi logind bảo, giữ buffer GPU của app trong RAM, nạp lại
//! phím tắt khi file cấu hình đổi, gửi thông báo trên màn hình.

pub mod prefetch;
pub mod process;
pub mod disk;
#[cfg(target_os = "linux")]
pub mod gpu_hold;
#[cfg(target_os = "linux")]
pub mod standby;
#[cfg(target_os = "linux")]
pub mod swapless;
#[cfg(target_os = "linux")]
pub mod ipc_server;
#[cfg(target_os = "linux")]
pub mod keymap_watch;
#[cfg(target_os = "linux")]
pub mod logind;
#[cfg(target_os = "linux")]
pub mod notify;
#[cfg(target_os = "linux")]
pub mod screenshot;
#[cfg(target_os = "linux")]
pub mod secret_warm;
#[cfg(target_os = "linux")]
pub mod taskman;
#[cfg(target_os = "linux")]
pub mod tray_watcher;
#[cfg(target_os = "linux")]
pub mod xwayland;
