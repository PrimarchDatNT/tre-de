//! Phần dùng chung của compositor, thanh bar và màn khoá mà không dính tới giao diện hay Wayland:
//!
//! - [`xdg`]: thư mục theo chuẩn XDG (cấu hình, dữ liệu, trạng thái, thư mục chạy);
//! - [`app_text`]: thiết lập chữ TRE đưa cho app GTK qua portal (máy còn desktop khác);
//! - [`keyfile`]: đọc file kiểu INI của freedesktop (`.desktop`, `kdeglobals`);
//! - [`desktop_entry`]: luật chung của file `.desktop` (hiện trong desktop nào, mã `%u` trong `Exec`);
//! - [`distro`]: distro của máy (`/etc/os-release`), để gợi ý lệnh cài gói đúng distro;
//! - [`host`]: desktop đã cài trên máy (KDE, GNOME, XFCE), để dùng lại đồ của nó;
//! - [`path`]: tìm chương trình trong `PATH`;
//! - [`time`]: giờ, tên ngày và tháng (giao diện dùng tiếng Anh);
//! - [`secret`]: giữ mật khẩu và xoá trắng khi bỏ đi;
//! - [`input`]: mã nút chuột của Linux;
//! - `caps`: bỏ capability thừa (chỉ trên Linux);
//! - `memlock`: giữ bộ nhớ của chương trình trong RAM (chỉ trên Linux);
//! - `logpipe`: ghi log (stderr) mà không bắt luồng gọi chờ ổ đĩa (chỉ trên Linux).
//!
//! Mọi hàm đọc biến môi trường (hay file hệ thống) đều có bản `*_from` nhận hàm đọc biến (hay đọc
//! file), để test không phải đổi biến môi trường của cả chương trình.

pub mod app_text;
#[cfg(target_os = "linux")]
pub mod caps;
pub mod desktop_entry;
pub mod distro;
pub mod host;
pub mod input;
pub mod keyfile;
#[cfg(target_os = "linux")]
pub mod logpipe;
#[cfg(target_os = "linux")]
pub mod memlock;
pub mod path;
pub mod secret;
pub mod time;
pub mod xdg;
