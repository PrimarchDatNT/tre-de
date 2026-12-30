#![cfg(target_os = "linux")]
//! Làm việc của phím tắt (`keys::Action`): đổi desktop, chuyển cửa sổ, mở terminal, chụp màn hình…

use layout::Policy;

use crate::input::keys::Action;
use crate::ports::{ProcessLauncher, Spawner};
use crate::state::Comp;
use crate::state::desks::Desk;

/// Chụp màn hình: mở Spectacle (trình chụp màn hình của KDE) với tham số `args` (`-r` vùng, `-f` cả
/// màn hình, `-a` cửa sổ đang chọn); Spectacle chụp qua dịch vụ D-Bus của compositor
/// (`services::screenshot`). Máy không có Spectacle (Debian cài GNOME) thì TRE tự chụp và lưu PNG
/// (`services::screenshot::save`).
fn screenshot(launcher: &mut dyn ProcessLauncher, args: &'static [&'static str]) {
    launcher.run(Box::new(move |spawner| {
        if !platform::path::program_exists("spectacle") {
            crate::services::screenshot::save(args);
        } else if let Err(e) = spawner.spawn(std::process::Command::new("spectacle").args(args)) {
            eprintln!("Không mở được spectacle: {e}");
        }
    }));
}

/// Mở terminal: `terminal =` trong cấu hình (`configured`), biến `TERMINAL`, terminal mặc định của
/// KDE, rồi tre-term, konsole, ghostty, foot… (xem `domain::apps`). Lệnh có thể kèm tham số.
///
/// Báo tre-prefetch như app mở từ menu (`services::prefetch`), tên gói là tên chương trình
/// (`tre-term`, cùng tên file .desktop của nó): gói gồm cả shell và những gì shell nạp lúc mở (tiến
/// trình con của terminal), lần sau đọc trước, và lúc khởi động đọc sẵn nếu hay mở. Trên lapHP zsh
/// (manjaro-zsh-config, zoxide, fzf) mất 0,7–1,0 giây khi file còn nguội, 0,1 giây khi đã trong RAM;
/// trước 0.44.0 terminal mở bằng phím tắt không bao giờ có gói.
pub fn spawn_terminal(launcher: &mut dyn ProcessLauncher, configured: Option<&str>) {
    let configured = configured.map(str::to_owned);
    launcher.run(Box::new(move |spawner| {
        let Some((_pid, _program)) = open_terminal(spawner, configured.as_deref(), &[]) else { return };
        #[cfg(target_os = "linux")]
        crate::services::prefetch::notify(_pid, program_name(&_program));
    }));
}

/// Mở terminal (như `spawn_terminal`) với thêm tham số `extra`, ví dụ `-e sh -c lệnh` để chạy một
/// app dòng lệnh.
pub fn spawn_terminal_with(launcher: &mut dyn ProcessLauncher, configured: Option<&str>, extra: &[&str]) {
    let configured = configured.map(str::to_owned);
    let extra: Vec<String> = extra.iter().map(|a| a.to_string()).collect();
    launcher.run(Box::new(move |spawner| {
        let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
        open_terminal(spawner, configured.as_deref(), &extra);
    }));
}

/// Mở terminal; trả về mã tiến trình và chương trình đã mở. Đọc kdeglobals, tìm trong PATH: chỉ gọi
/// trong một việc của [`ProcessLauncher`].
fn open_terminal(spawner: &mut dyn Spawner, configured: Option<&str>, extra: &[&str]) -> Option<(u32, String)> {
    let kde = platform::xdg::kdeglobals()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| crate::domain::apps::kde_terminal(&t));
    let env = std::env::var("TERMINAL").ok();
    let fallbacks = crate::domain::apps::fallback_terminals(platform::distro::family(), &platform::host::installed());
    let candidates = crate::domain::apps::terminal_candidates(configured, env.as_deref(), kde.as_deref(), &fallbacks);
    let opened = spawn_first_terminal(spawner, &candidates, extra, platform::path::program_exists);
    if opened.is_none() {
        eprintln!("Không mở được terminal nào. Đặt `terminal = …` trong cấu hình hoặc cài tre-term/konsole.");
    }
    opened
}

/// Mở terminal đầu tiên trong `candidates` có trên máy (`exists`) và mở được: mã tiến trình và
/// chương trình.
fn spawn_first_terminal(
    spawner: &mut dyn Spawner,
    candidates: &[String],
    extra: &[&str],
    exists: impl Fn(&str) -> bool,
) -> Option<(u32, String)> {
    for cand in candidates {
        let Some((prog, args)) = crate::domain::apps::terminal_command(cand) else { continue };
        if !exists(&prog) {
            continue;
        }
        let extra = crate::domain::apps::exec_args(&prog, extra);
        if let Ok(pid) = spawner.spawn(std::process::Command::new(&prog).args(&args).args(&extra)) {
            return Some((pid, prog));
        }
    }
    None
}

/// Tên chương trình bỏ đường dẫn: tên gói đọc trước của terminal, app id của lệnh `run`.
fn program_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

impl Comp {
    /// Trình quản lý tiến trình (Ctrl+Shift+Esc): cửa sổ đang mở (kể cả đang thu nhỏ hay đang treo) thì
    /// đưa ra trước, không thì bảo bản đang chạy chờ hiện cửa sổ (`services::taskman`).
    pub fn open_taskman(&mut self) {
        let open = self.desks.windows().map(|(id, _)| *id).find(|&id| self.window_app_id(id) == "tre-taskman");
        match open {
            Some(id) => self.activate_window(id),
            None => self.taskman.show(&mut *self.launcher),
        }
    }

    pub fn run_action(&mut self, action: Action) {
        let out = self.usable_rect();
        match action {
            Action::Desk(d) => {
                self.desks.set_desk(d);
                // Xếp trước (bar nhận desktop mới), rồi mới bảo bar hiện viên nhỏ ghi desktop đó.
                self.arrange();
                self.send_toggle(ipc::BarSurface::Desktops);
                return;
            }
            Action::ToggleBar => {
                self.toggle_bar();
                return;
            }
            Action::Terminal => spawn_terminal(&mut *self.launcher, self.config.terminal.as_deref()),
            // Như bấm nó trong menu ứng dụng; app id là tên file .desktop.
            Action::Files => self.launch_app("tre-filemanager", vec!["tre-filemanager".into()]),
            Action::Taskman => {
                self.open_taskman();
                return;
            }
            Action::Screenshot(args) => screenshot(&mut *self.launcher, args),
            Action::Close => {
                // Chỉ xin app đóng; cửa sổ bị bỏ khỏi bố cục khi app thật sự huỷ nó.
                if let Some(t) = self.desks.focused().and_then(|id| self.desks.window(id)).and_then(|w| w.toplevel()) {
                    t.send_close();
                }
            }
            Action::Move => {
                if let Some(id) = self.desks.focused() {
                    let next = self.desks.desk_of(id).unwrap_or(self.desks.desk).next();
                    self.move_window(id, next);
                }
            }
            Action::MoveTo(desk) => {
                if let Some(id) = self.desks.focused() {
                    self.move_window(id, desk);
                }
            }
            Action::MoveToScreen => {
                self.move_focused_to_other_screen();
                return;
            }
            Action::Shove(dir) => {
                if let Some(id) = self.desks.focused().filter(|&id| self.desks.is_floating(id)) {
                    // Xếp trên màn hình đang chứa cửa sổ (màn hình phụ, hay lớp nổi ở màn hình khác).
                    let area = self.float_area_of(id);
                    if let Some(f) = self.desks.float_of_mut(id) {
                        let next = layout::Snap::step(f.snap(id), dir);
                        f.set_snap(id, next, area);
                    }
                } else if !self.desks.swap_dir(dir, out) {
                    return;
                }
            }
            Action::Resize(dir) => {
                if !self.desks.resize_dir(dir, out) {
                    return;
                }
            }
            Action::Zoom => {
                // Cửa sổ tự do đang chọn (Desktop 3, màn hình phụ): phóng to / thôi trên màn hình của nó.
                let free = self.desks.focused().filter(|&id| {
                    self.desks.side_of(id).is_some() || (self.desks.desk == Desk::Three && self.desks.floating.contains(id))
                });
                if let Some(id) = free {
                    let area = self.float_area_of(id);
                    if let Some(f) = self.desks.float_of_mut(id) {
                        let on = !f.is_maximized(id);
                        f.set_maximized(id, on, area);
                    }
                } else if self.desks.desk == Desk::Two {
                    let on = self.desks.zoomed().is_none();
                    if !self.desks.set_zoom(on) {
                        return;
                    }
                } else {
                    return;
                }
            }
            Action::Arrow(dir) => self.desks.arrow(dir, out),
            Action::Switch(step) => self.desks.switch(step),
            Action::Equalize => self.desks.tree.equalize(),
            Action::TogglePolicy => {
                self.desks.policy = match self.desks.policy {
                    Policy::Smart => Policy::MasterStack,
                    Policy::MasterStack => Policy::Smart,
                };
            }
            Action::DisplayMode => {
                // Super+P chỉ mở (hoặc làm mới) cửa sổ chọn chế độ của thanh bar; đổi chế độ là
                // việc của cửa sổ đó (bấm nút, hay bấm Super+P tiếp lúc cửa sổ đang mở: bar gửi
                // lệnh cycle_mode).
                self.send_toggle(ipc::BarSurface::DisplayPicker);
                return;
            }
            Action::Lock => {
                self.spawn_locker();
                return;
            }
            Action::ScreenOff => {
                self.screen_off();
                return;
            }
            Action::Wake => {
                self.wake_screens("bấm phím");
                return;
            }
            Action::Scale(step) => {
                self.change_scale(step); // tự xếp lại mọi thứ
                return;
            }
            Action::Quit => self.loop_signal.stop(),
            Action::VtSwitch(vt) => {
                self.backend.change_vt(vt);
                return;
            }
            Action::Media(press) => {
                self.send_key(press);
                return;
            }
            Action::Clipboard => {
                self.send_toggle(ipc::BarSurface::Clipboard);
                return;
            }
            // Như mở app từ menu. Lệnh không còn (file cấu hình vừa đổi) thì thôi.
            Action::Run(i) => {
                if let Some(cmd) = self.keymap.command(i).map(str::to_owned) {
                    let program = program_name(cmd.split_whitespace().next().unwrap_or_default()).to_string();
                    self.launch_app(&cmd, vec![program]);
                }
            }
        }
        self.arrange();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fake::FakeLauncher;

    #[test]
    fn first_installed_terminal_is_opened() {
        let mut fake = FakeLauncher::default();
        let candidates: Vec<String> = ["kitty", "konsole", "foot"].map(String::from).into();
        let installed = |p: &str| p != "kitty";
        let (_, program) = spawn_first_terminal(&mut fake, &candidates, &["-e", "htop"], installed).unwrap();
        assert_eq!(program, "konsole");
        assert_eq!(fake.spawned.len(), 1);
        assert_eq!(fake.spawned[0].program, "konsole");
        assert_eq!(fake.spawned[0].args, ["--hide-menubar", "--hide-toolbars", "-e", "htop"]);
        // Mở lỗi thì thử terminal sau.
        let mut fake = FakeLauncher::default();
        fake.missing.insert("konsole".into());
        assert!(spawn_first_terminal(&mut fake, &candidates, &[], installed).is_some());
        assert_eq!(fake.spawned[0].program, "foot");
        assert!(spawn_first_terminal(&mut FakeLauncher::default(), &candidates, &[], |_| false).is_none());
        // GNOME Terminal chạy lệnh sau `--`.
        let mut fake = FakeLauncher::default();
        let gnome: Vec<String> = vec!["gnome-terminal".into()];
        spawn_first_terminal(&mut fake, &gnome, &["-e", "htop"], |_| true).unwrap();
        assert_eq!(fake.spawned[0].args, ["--", "htop"]);
    }

    #[test]
    fn terminal_is_looked_up_and_opened_inside_the_job() {
        // Luồng chính chỉ xếp việc: việc chưa chạy thì chưa đọc gì, chưa mở gì.
        let mut fake = FakeLauncher { hold: true, ..Default::default() };
        spawn_terminal(&mut fake, Some("sh"));
        assert!(fake.spawned.is_empty());
        fake.run_held();
        assert_eq!(fake.spawned[0].program, "sh");
    }

    #[test]
    fn terminal_prefetch_pack_is_named_after_the_program() {
        assert_eq!(program_name("tre-term"), "tre-term");
        assert_eq!(program_name("/usr/bin/foot"), "foot");
    }
}
