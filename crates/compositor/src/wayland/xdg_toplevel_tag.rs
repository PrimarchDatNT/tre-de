#![cfg(target_os = "linux")]
//! xdg-toplevel-tag: app gắn cho cửa sổ một nhãn cố định ("main window", "region-selection"…) để
//! compositor áp luật riêng theo loại cửa sổ. TRE chưa dùng nhãn: Smithay ghi nó vào dữ liệu của
//! bề mặt (`XdgToplevelTagSurfaceData`), compositor không làm gì thêm.
//!
//! Vẫn phải có global này: KWindowSystem 6.31 (Manjaro stable 12/2026) gửi `set_toplevel_tag` mà
//! không kiểm compositor có giao thức hay không, nên Spectacle chết (SIGSEGV ở `wl_proxy_get_version`)
//! ngay lúc mở màn chọn vùng (Super+Shift+S). KWindowSystem 6.33 đã kiểm; KWin có giao thức này.

use smithay::delegate_xdg_toplevel_tag;
use smithay::wayland::xdg_toplevel_tag::XdgToplevelTagHandler;

use crate::state::Comp;

impl XdgToplevelTagHandler for Comp {}

delegate_xdg_toplevel_tag!(Comp);
