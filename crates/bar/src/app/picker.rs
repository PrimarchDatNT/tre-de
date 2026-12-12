//! Cửa sổ chọn chế độ hiển thị (Super+P): chuột bấm và lệnh gửi cho compositor. Mở, đóng, vẽ và
//! hẹn giờ ẩn nằm ở `app::surfaces`; bố cục và chỗ bấm nằm ở `ui::picker`.

use smithay_client_toolkit::seat::pointer::PointerEventKind;

use platform::input::BTN_LEFT;

use super::*;

impl Bar {
    /// Chuột trên cửa sổ chọn chế độ: bấm trúng nút nào thì gửi lệnh nút đó rồi đóng.
    pub(super) fn picker_pointer(&mut self, kind: &PointerEventKind, x: f32, y: f32) {
        if !matches!(kind, PointerEventKind::Press { button, .. } if *button == BTN_LEFT) {
            return;
        }
        let l = crate::ui::picker::layout(self.outputs.len());
        let Some(hit) = crate::ui::picker::hit(&l, x, y) else { return };
        self.picker_click(hit);
    }

    /// Bấm một nút của cửa sổ chọn chế độ.
    fn picker_click(&mut self, hit: crate::ui::picker::PickHit) {
        use crate::ui::picker::PickHit;
        match hit {
            PickHit::Mode(mode) => {
                self.link.send(ipc::Command::SetMode { mode: mode.wire().into() });
            }
            PickHit::Primary(i) => {
                let Some(o) = self.outputs.get(i) else { return };
                self.link.send(ipc::Command::SetPrimary { name: o.name.clone() });
            }
        }
        // Hỏi lại danh sách màn hình (compositor đổi xong), rồi đóng cửa sổ.
        self.request_outputs();
        self.close_picker();
    }
}
