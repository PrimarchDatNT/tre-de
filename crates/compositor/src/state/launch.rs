#![cfg(target_os = "linux")]
//! Đưa cửa sổ của app ra trước khi người dùng muốn, kể cả khi nó ở desktop khác: sang desktop chứa
//! nó, hiện lại nếu đang thu nhỏ, chọn nó.
//!
//! - xdg-activation: app xin đưa cửa sổ của nó ra trước (Slack khi bấm biểu tượng ở khay, bản thứ
//!   hai của app giao việc cho bản đang chạy, app mở link, bấm thông báo…). Để app không tự giành
//!   bàn phím lúc người dùng đang làm việc khác, chỉ đồng ý khi người dùng vừa làm gì cho nó: luật ở
//!   `domain::activation`.
//! - Mở app từ menu ứng dụng: app chỉ chạy một bản (Slack, Telegram, Discord…) đang mở thì bản vừa
//!   mở giao việc cho bản đang chạy rồi thoát, không có cửa sổ mới: compositor đưa cửa sổ đang có ra
//!   trước. App mở được nhiều cửa sổ (konsole, trình duyệt) vẫn mở cửa sổ mới như thường.
//! - Bấm biểu tượng ở khay: thanh bar báo tiến trình sở hữu biểu tượng, compositor đưa cửa sổ của
//!   tiến trình đó ra trước.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use layout::WinId;
use smithay::input::Seat;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::xdg_activation::XdgActivationTokenData;

use crate::domain::activation::{self, Allow};
use crate::domain::apps::app_matches;
use crate::ports::{JobId, JobState};
use crate::state::Comp;
use crate::state::surface::{client_pid, toplevel_app_id};

/// Sau khi mở app từ menu: cứ chừng này xem app đã mở cửa sổ mới hay đã giao việc cho bản đang
/// chạy, tối đa `LAUNCH_WAIT`.
const LAUNCH_CHECK_EVERY: Duration = Duration::from_millis(400);
const LAUNCH_WAIT: Duration = Duration::from_secs(6);

impl Comp {
    /// Có cho app đưa cửa sổ `surface` ra trước theo mã này không, vì sao (luật ở `domain::activation`).
    pub(crate) fn activation_allowed(&self, data: &XdgActivationTokenData, surface: &WlSurface) -> Option<Allow> {
        // Cú bấm / phím mã mang theo (app tự chọn: Qt gửi cả lần con trỏ đi vào cửa sổ của nó).
        let serial = data.serial.as_ref().and_then(|(serial, seat)| {
            Seat::<Self>::from_resource(seat).and_then(|s| s.get_keyboard()).map(|k| (*serial, k))
        });
        let request = activation::Request {
            token_age: data.timestamp.elapsed(),
            // Mã compositor cấp khi mở app từ menu ứng dụng (`launch_app`).
            from_compositor: data.client_id.is_none(),
            since_tray_click: self.tray_clicked.map(|(at, _)| at.elapsed()),
            tray_app: self.tray_clicked.and_then(|(_, pid)| self.is_tray_app(pid?, data, surface)),
            newer_than_keyboard_enter: serial
                .as_ref()
                .is_some_and(|(s, k)| k.last_enter().is_some_and(|last| s.is_no_older_than(&last))),
            serial: serial.map(|(s, _)| s.into()),
            layer_press: self.layer_press.map(Into::into),
        };
        activation::decide(&request)
    }

    /// Lần xin này có phải của app có biểu tượng vừa bấm ở khay (tiến trình `tray`) không
    /// (`activation::is_tray_app`).
    fn is_tray_app(&self, tray: u32, data: &XdgActivationTokenData, surface: &WlSurface) -> Option<bool> {
        let handle = self.display_handle.backend_handle();
        let pid = |client: ClientId| handle.get_client_credentials(client).ok().map(|c| c.pid as u32);
        // Lấy danh sách trước rồi mới hỏi từng app: `with_all_clients` giữ khoá trong lúc chạy.
        let mut clients = Vec::new();
        handle.with_all_clients(|client| clients.push(client));
        let asking = [client_pid(surface, &self.display_handle), data.client_id.clone().and_then(pid)];
        let parent = |pid: u32| activation::stat_ppid(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?);
        let tray_has_window =
            self.desks.windows().any(|(_, w)| w.toplevel().and_then(|t| client_pid(t.wl_surface(), &self.display_handle)) == Some(tray));
        activation::is_tray_app(tray, asking, clients.into_iter().filter_map(pid), tray_has_window, parent)
    }

    /// Đưa cửa sổ ra trước: sang desktop chứa nó, hiện lại nếu đang thu nhỏ, chọn nó. Cửa sổ ở lớp
    /// nổi thì hiện trên mọi desktop, chỉ cần chọn.
    pub fn activate_window(&mut self, id: WinId) {
        if self.lock.active() || self.desks.window(id).is_none() {
            return;
        }
        if let Some(desk) = self.desks.desk_of(id) {
            self.desks.desk = desk;
        }
        self.desks.focus(id);
        self.arrange();
    }

    pub(crate) fn window_app_id(&self, id: WinId) -> String {
        self.desks.window(id).and_then(|w| w.toplevel()).map(toplevel_app_id).unwrap_or_default()
    }

    /// Mở app từ menu ứng dụng (lệnh chạy qua `sh -c`), kèm mã kích hoạt để app đưa được cửa sổ của
    /// nó ra trước. App đang có cửa sổ thì theo dõi thêm (xem `launch_settled`).
    pub fn launch_app(&mut self, command: &str, app_ids: Vec<String>) {
        let token = self.xdg_activation_state.create_external_token(None).0.as_str().to_string();
        let mut cmd = crate::domain::apps::launch_process(command, &token, std::env::var_os("HOME"));
        let command = command.to_owned();
        // Tên file .desktop là tên đầu tiên.
        let pack = app_ids.first().cloned().unwrap_or_default();
        let job = self.launcher.run(Box::new(move |spawner| match spawner.spawn(&mut cmd) {
            Ok(pid) => {
                // Đọc trước file của app (máy dùng ổ cứng quay).
                crate::services::prefetch::notify(pid, &pack);
                // Trình duyệt, app Electron hỏi kho khoá lúc khởi động: giữ nó sẵn sàng trả lời.
                crate::services::secret_warm::kick();
            }
            Err(e) => eprintln!("Không chạy được {command}: {e}"),
        }));
        let before: HashSet<WinId> = self.desks.windows().map(|(id, _)| *id).collect();
        if !before.iter().any(|&id| app_matches(&self.window_app_id(id), &app_ids)) {
            return; // app chưa có cửa sổ nào: cứ để nó mở như thường
        }
        let started = Instant::now();
        let watch = self.loop_handle.insert_source(Timer::from_duration(LAUNCH_CHECK_EVERY), move |_, _, data| {
            if data.state.launch_settled(job, &app_ids, &before, started) {
                TimeoutAction::Drop
            } else {
                TimeoutAction::ToDuration(LAUNCH_CHECK_EVERY)
            }
        });
        if watch.is_err() {
            eprintln!("Không theo dõi được app vừa mở.");
        }
    }

    /// Xem app vừa mở (việc `job`) đã mở cửa sổ mới chưa. Chưa mà tiến trình đã thoát (app
    /// chỉ chạy một bản đã giao việc cho bản đang chạy) thì đưa cửa sổ đang có ra trước. Trả về
    /// `true` khi xong việc theo dõi.
    fn launch_settled(&mut self, job: JobId, ids: &[String], before: &HashSet<WinId>, started: Instant) -> bool {
        let opened_new = self.desks.windows().any(|(id, _)| !before.contains(id) && app_matches(&self.window_app_id(*id), ids));
        if opened_new {
            return true;
        }
        let state = self.launcher.state(job);
        if state == JobState::Failed {
            return true;
        }
        if state == JobState::Exited {
            // Cửa sổ mở sớm nhất của app (thường là cửa sổ chính).
            let target = before
                .iter()
                .copied()
                .filter(|&id| self.desks.window(id).is_some() && app_matches(&self.window_app_id(id), ids))
                .min();
            if let Some(id) = target {
                self.activate_window(id);
            }
            return true;
        }
        started.elapsed() >= LAUNCH_WAIT
    }

    /// Bấm biểu tượng của app ở khay: đưa cửa sổ của tiến trình `pid` ra trước (cửa sổ mở sớm nhất).
    /// App X11 (chạy qua xwayland-satellite) không khớp được theo tiến trình nên bỏ qua.
    pub fn focus_pid(&mut self, pid: u32) {
        let target = self
            .desks
            .windows()
            .filter(|(_, w)| {
                w.toplevel().and_then(|t| client_pid(t.wl_surface(), &self.display_handle)) == Some(pid)
            })
            .map(|(id, _)| *id)
            .min();
        if let Some(id) = target {
            self.activate_window(id);
        }
    }
}
