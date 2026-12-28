#![cfg(target_os = "linux")]
//! ext-session-lock (khoá màn hình) và idle-inhibit (app xin giữ màn hình). Cách khoá, mở khoá,
//! tự khoá ở `state::lock`.

use smithay::delegate_idle_inhibit;
use smithay::output::Output;
use smithay::reexports::wayland_protocols::ext::session_lock::v1::server::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource};
use smithay::wayland::idle_inhibit::IdleInhibitHandler;
use smithay::wayland::session_lock::{
    ExtLockSurfaceUserData, LockSurface, SessionLockHandler, SessionLockManagerGlobalData, SessionLockManagerState,
    SessionLockState, SessionLocker,
};

use crate::state::Comp;
use crate::state::lock::LockRequest;

impl SessionLockHandler for Comp {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        // Chỉ các màn hình đang bật mới cần che kín trước khi báo "đã khoá": màn hình người
        // dùng tắt (chế độ "chỉ màn hình…") không vẽ khung nào, chờ nó là khoá treo mãi ở
        // "Checking" sau khi nhập đúng mật khẩu.
        match self.lock.request(confirmation, self.enabled_outputs().into_iter()) {
            LockRequest::Refused => eprintln!("Đã có chương trình khoá khác đang giữ khoá: từ chối yêu cầu mới."),
            LockRequest::TakenOver => {}
            LockRequest::Started => {
                eprintln!("Khoá màn hình…");
                self.enter_lock();
                self.check_lock_confirmed();
            }
        }
    }

    fn unlock(&mut self) {
        eprintln!("Mở khoá màn hình.");
        self.lock.unlocked();
        // Người dùng sắp mở lại app (trình duyệt hỏi kho khoá lúc khởi động).
        crate::services::secret_warm::kick();
        self.arrange();
        self.refresh_pointer_focus();
        self.queue_redraw();
    }

    fn new_surface(&mut self, surface: LockSurface, wl_output: WlOutput) {
        let Some(output) = Output::from_resource(&wl_output) else { return };
        if let Some(geo) = self.space.output_geometry(&output) {
            surface.with_pending_state(|s| s.size = Some((geo.size.w as u32, geo.size.h as u32).into()));
        }
        crate::state::outputs::send_scale(surface.wl_surface(), &output);
        self.lock.add_surface(output, surface);
        // Bàn phím và chuột chuyển sang bề mặt khoá vừa có.
        self.arrange();
        self.refresh_pointer_focus();
    }
}

/// Bề mặt khoá của chương trình không giữ khoá: không bao giờ hiện, không nhận gì.
struct IgnoredLockSurface;

impl Dispatch<ExtSessionLockSurfaceV1, IgnoredLockSurface> for Comp {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtSessionLockSurfaceV1,
        _: ext_session_lock_surface_v1::Request,
        _: &IgnoredLockSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

// Như `delegate_session_lock!` của Smithay, nhưng tự xử lý ext_session_lock_v1 để chặn chương
// trình không giữ khoá: Smithay 0.7 vẫn gọi `unlock()` cả khi yêu cầu mở khoá đến từ một đối
// tượng khoá đã bị từ chối, và vẫn nhận bề mặt khoá từ nó (có thể dựng màn khoá giả để lừa mật khẩu).
smithay::reexports::wayland_server::delegate_global_dispatch!(Comp: [
    ExtSessionLockManagerV1: SessionLockManagerGlobalData
] => SessionLockManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Comp: [
    ExtSessionLockManagerV1: ()
] => SessionLockManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Comp: [
    ExtSessionLockSurfaceV1: ExtLockSurfaceUserData
] => SessionLockManagerState);

impl Dispatch<ExtSessionLockV1, SessionLockState> for Comp {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ExtSessionLockV1,
        request: ext_session_lock_v1::Request,
        data: &SessionLockState,
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let is_owner = state.lock.is_owner(resource);
        match request {
            ext_session_lock_v1::Request::UnlockAndDestroy if !is_owner => {
                eprintln!("Một chương trình không giữ khoá xin mở khoá màn hình: ngắt kết nối nó.");
                resource.post_error(ext_session_lock_v1::Error::InvalidUnlock, "this lock does not hold the session lock");
            }
            // Đối tượng mới phải được khởi tạo, không thì wayland-backend panic và cả phiên chết (`post_error`
            // lên đối tượng chưa khởi tạo cũng vậy). Không ngắt kết nối: chương trình bị từ chối khoá (tre-lock
            // chạy chờ) xin bề mặt ngay, chưa kịp đọc `finished`.
            ext_session_lock_v1::Request::GetLockSurface { id, .. } if !is_owner => {
                eprintln!("Một chương trình không giữ khoá xin hiện bề mặt khoá: bỏ qua.");
                data_init.init(id, IgnoredLockSurface);
            }
            request => {
                <SessionLockManagerState as Dispatch<ExtSessionLockV1, SessionLockState, Self>>::request(
                    state, client, resource, request, data, dh, data_init,
                );
            }
        }
    }
}

impl IdleInhibitHandler for Comp {
    fn inhibit(&mut self, surface: WlSurface) {
        self.lock.inhibit(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.lock.uninhibit(&surface);
    }
}

delegate_idle_inhibit!(Comp);
