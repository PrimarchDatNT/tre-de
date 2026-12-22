#![cfg(target_os = "linux")]
//! xdg-activation: app xin đưa cửa sổ của nó ra trước (luật ở `domain::activation`, đọc trạng thái
//! ở `state::launch`).

use smithay::delegate_xdg_activation;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::xdg_activation::{XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData};

use crate::state::Comp;

impl XdgActivationHandler for Comp {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.xdg_activation_state
    }

    fn request_activation(&mut self, token: XdgActivationToken, data: XdgActivationTokenData, surface: WlSurface) {
        let allowed = self.activation_allowed(&data, &surface);
        self.xdg_activation_state.remove_token(&token);
        let Some(id) = self.desks.id_of(&surface) else { return };
        // Ghi lại từng lần (hiếm: Qt xin mỗi lần cửa sổ mất bàn phím rồi có tin mới): cửa sổ tự nhảy
        // ra trước thì session.log cho biết app nào và theo luật nào.
        let app = self.window_app_id(id);
        match allowed {
            Some(why) => {
                eprintln!("Kích hoạt: đưa {app} ra trước ({}).", why.why());
                self.activate_window(id);
            }
            None => eprintln!("Kích hoạt: {app} xin ra trước, không cho (người dùng không vừa làm gì cho nó)."),
        }
    }
}

delegate_xdg_activation!(Comp);
