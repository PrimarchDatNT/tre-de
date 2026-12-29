#![cfg(target_os = "linux")]
//! Máy chủ IPC cho thanh bar (giao thức trong crate `ipc`): gửi trạng thái mỗi khi có thay đổi,
//! nhận lệnh khi người dùng bấm trên bar.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

use ipc::{Command, State, WindowInfo};
use layout::WinId;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{EventLoop, Interest, Mode as LoopMode, PostAction};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;

use crate::state::LoopData;
use crate::state::desks::Desk;
use crate::state::Comp;
use crate::state::surface::{client_pid, toplevel_app_id};

#[derive(Default)]
pub struct Ipc {
    pub path: Option<PathBuf>,
    clients: Vec<Client>,
    next_client: u64,
    /// Tin trạng thái gửi gần nhất, để khỏi gửi lại khi không có gì đổi.
    last: String,
}

/// Phần chưa gửi được cho một client tối đa chừng này byte; hơn thì ngắt nó (nó không đọc nữa).
const PENDING_MAX: usize = 4 << 20;

struct Client {
    id: u64,
    stream: UnixStream,
    out: Outbox,
    /// Đang chờ socket ghi được (đã đăng ký vào vòng lặp sự kiện).
    armed: bool,
    /// Client đã đóng đầu gửi của nó: chỉ còn gửi nốt phần đang chờ rồi bỏ.
    closed: bool,
}

/// Phần chưa gửi được, giữ đúng thứ tự: socket không chặn, luồng chính không bao giờ chờ client.
#[derive(Default)]
struct Outbox(VecDeque<u8>);

impl Outbox {
    fn send(&mut self, to: &mut impl Write, data: &[u8]) -> std::io::Result<()> {
        self.0.extend(data);
        self.flush(to)?;
        if self.0.len() > PENDING_MAX {
            return Err(std::io::Error::other("client không đọc"));
        }
        Ok(())
    }

    /// Ghi tới khi hết hoặc socket đầy.
    fn flush(&mut self, to: &mut impl Write) -> std::io::Result<()> {
        while !self.0.is_empty() {
            match to.write(self.0.as_slices().0) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => drop(self.0.drain(..n)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        if self.0.is_empty() {
            self.0 = VecDeque::new(); // trả lại bộ nhớ của một lần trả lời lớn
        }
        Ok(())
    }
}

impl Client {
    /// Gửi (hoặc xếp hàng) `line`; `false`: bỏ client. Quá [`PENDING_MAX`] thì đóng hẳn kết nối, để nó biết
    /// mà nối lại; lỗi khác thì đầu đọc tự thấy.
    fn send(&mut self, line: &[u8]) -> bool {
        match self.out.send(&mut &self.stream, line) {
            Ok(()) => true,
            Err(e) => {
                if e.kind() == ErrorKind::Other {
                    eprintln!("IPC: ngắt một client không đọc (hơn {} MB đang chờ).", PENDING_MAX >> 20);
                    let _ = self.stream.shutdown(std::net::Shutdown::Both);
                }
                false
            }
        }
    }
}

/// Mở socket IPC cho phiên Wayland `socket_name` và đăng ký vào vòng lặp sự kiện.
pub fn init(event_loop: &mut EventLoop<'static, LoopData>, state: &mut Comp) -> std::io::Result<PathBuf> {
    let path = ipc::socket_path(&state.socket_name.to_string_lossy());
    let _ = std::fs::remove_file(&path); // socket cũ của một phiên đã sập
    let listener = UnixListener::bind(&path)?;
    listener.set_nonblocking(true)?;
    event_loop
        .handle()
        .insert_source(Generic::new(listener, Interest::READ, LoopMode::Level), |_, listener, data| {
            loop {
                match listener.as_ref().accept() {
                    Ok((stream, _)) => data.state.add_ipc_client(stream),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) => {
                        eprintln!("IPC: không nhận được kết nối: {e}");
                        break;
                    }
                }
            }
            Ok(PostAction::Continue)
        })
        .map_err(|e| e.error)?;
    state.ipc.path = Some(path.clone());
    Ok(path)
}

impl Ipc {
    fn send(&mut self, to: Option<u64>, line: &[u8]) {
        self.clients.retain_mut(|c| match to {
            Some(id) if c.id != id => true,
            None if c.closed => true,
            _ => c.send(line),
        });
    }

    /// Client `id` đã đóng đầu gửi. Script làm vậy rồi chờ đọc câu trả lời (socat): còn phần chưa gửi
    /// thì gửi nốt rồi mới bỏ.
    fn hang_up(&mut self, id: u64) {
        self.clients.retain_mut(|c| {
            c.closed |= c.id == id;
            c.id != id || !c.out.0.is_empty()
        });
    }

    /// Socket của client `id` ghi được: gửi tiếp.
    fn writable(&mut self, id: u64) -> PostAction {
        let Some(i) = self.clients.iter().position(|c| c.id == id) else { return PostAction::Remove };
        let c = &mut self.clients[i];
        match c.out.flush(&mut &c.stream) {
            Ok(()) if !c.out.0.is_empty() => return PostAction::Continue,
            Ok(()) if !c.closed => c.armed = false,
            _ => drop(self.clients.remove(i)),
        }
        PostAction::Remove
    }
}

impl Comp {
    fn add_ipc_client(&mut self, stream: UnixStream) {
        if stream.set_nonblocking(true).is_err() {
            return;
        }
        let Ok(mut writer) = stream.try_clone() else { return };
        let id = self.ipc.next_client;
        self.ipc.next_client += 1;
        // Gửi ngay trạng thái hiện tại cho bar vừa kết nối. Client đã đóng thì ghi lỗi: script gửi một
        // lệnh rồi đóng ngay, trước khi trạng thái tới (`greeting_fails_but_command_is_read`). Lệnh nó
        // đã gửi vẫn nằm chờ trong socket nên vẫn đọc và làm; chỉ không gửi gì cho nó nữa. Trước đây
        // bỏ luôn kết nối: lệnh mất mà không báo gì, trông y như lúc màn hình đang khoá.
        // Lỗi khác (đầy bộ đệm…) thì bỏ kết nối như cũ: bar thấy mất kết nối sẽ nối lại, thay vì
        // còn nối mà không bao giờ nhận trạng thái.
        let greeting = ipc::encode(&self.ipc_state());
        let mut out = Outbox::default();
        match out.send(&mut writer, greeting.as_bytes()) {
            Ok(()) => self.ipc.clients.push(Client { id, stream: writer, out, armed: false, closed: false }),
            Err(e) if matches!(e.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset) => {}
            Err(_) => return,
        }
        self.ipc_arm();

        let mut lines = ipc::LineBuffer::default();
        let source = Generic::new(stream, Interest::READ, LoopMode::Level);
        let inserted = self.loop_handle.insert_source(source, move |_, stream, data| {
            let mut buf = [0u8; 4096];
            loop {
                let mut reader: &UnixStream = stream.as_ref();
                match reader.read(&mut buf) {
                    Ok(0) => {
                        data.state.ipc.hang_up(id);
                        return Ok(PostAction::Remove);
                    }
                    Ok(n) => {
                        let mut redraw = false;
                        for line in lines.push(&buf[..n]) {
                            match ipc::decode::<Command>(&line) {
                                // Hỏi số liệu: trả riêng cho người hỏi, không vẽ lại (khỏi làm lệch số liệu).
                                Some(Command::Stats { seconds, frames }) => data.state.reply_stats(id, seconds, frames),
                                Some(Command::Trace { frame, commit }) => data.state.reply_trace(id, frame, commit),
                                // Màn hình: trả lời riêng người hỏi (`tre --output`, state::displays).
                                Some(Command::Outputs) => {
                                    let outputs = data.state.outputs_info();
                                    data.state.reply(id, ipc::encode(&ipc::OutputsReply { outputs }));
                                }
                                Some(Command::ConfigureOutput { name, mode, scale }) => {
                                    let configure = data.state.configure_output(name.as_deref(), mode.as_deref(), scale.as_deref());
                                    data.state.reply(id, ipc::encode(&ipc::ConfigureReply { configure }));
                                }
                                Some(Command::ConfirmOutput) => {
                                    let configure = data.state.confirm_output();
                                    data.state.reply(id, ipc::encode(&ipc::ConfigureReply { configure }));
                                }
                                Some(Command::RevertOutput) => {
                                    let configure = data.state.revert_output_now();
                                    data.state.reply(id, ipc::encode(&ipc::ConfigureReply { configure }));
                                }
                                Some(Command::SetPrimary { name }) => {
                                    let configure = data.state.set_primary(&name);
                                    data.state.reply(id, ipc::encode(&ipc::ConfigureReply { configure }));
                                }
                                Some(Command::SetMirror { mirror }) => {
                                    let configure = data.state.set_mirror(mirror);
                                    data.state.reply(id, ipc::encode(&ipc::ConfigureReply { configure }));
                                }
                                Some(Command::SetOutputOn { name, on }) => {
                                    let configure = data.state.set_output_on(&name, on);
                                    data.state.reply(id, ipc::encode(&ipc::ConfigureReply { configure }));
                                }
                                Some(Command::SetMode { mode }) => {
                                    let configure = data.state.set_display_mode(&mode);
                                    data.state.reply(id, ipc::encode(&ipc::ConfigureReply { configure }));
                                }
                                Some(Command::CycleMode) => {
                                    let configure = data.state.cycle_display_mode();
                                    data.state.reply(id, ipc::encode(&ipc::ConfigureReply { configure }));
                                }
                                Some(cmd) => {
                                    data.state.run_command(cmd);
                                    redraw = true;
                                }
                                None => eprintln!("IPC: bỏ qua tin không hiểu: {line}"),
                            }
                        }
                        if redraw {
                            data.state.queue_redraw();
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(PostAction::Continue),
                    Err(_) => {
                        data.state.ipc.clients.retain(|c| c.id != id);
                        return Ok(PostAction::Remove);
                    }
                }
            }
        });
        if inserted.is_err() {
            self.ipc.clients.retain(|c| c.id != id);
        }
    }

    /// Gửi một dòng cho client `to`, hay mọi client (`None`).
    fn ipc_send(&mut self, to: Option<u64>, line: &str) {
        self.ipc.send(to, line.as_bytes());
        self.ipc_arm();
    }

    /// Client còn phần chưa gửi: chờ socket của nó ghi được rồi gửi tiếp.
    fn ipc_arm(&mut self) {
        let handle = self.loop_handle.clone();
        self.ipc.clients.retain_mut(|c| {
            if c.armed || c.out.0.is_empty() {
                return true;
            }
            let id = c.id;
            c.armed = c.stream.try_clone().is_ok_and(|fd| {
                let source = Generic::new(fd, Interest::WRITE, LoopMode::Level);
                handle.insert_source(source, move |_, _, data| Ok(data.state.ipc.writable(id))).is_ok()
            });
            c.armed
        });
    }

    /// Trả số liệu hiệu năng cho client `id` (lệnh `stats`, xem `domain::stats`).
    fn reply_stats(&mut self, id: u64, seconds: u32, frames: u32) {
        let app = |win: u64| {
            let toplevel = self.desks.window(win)?.toplevel()?.clone();
            let pid = client_pid(toplevel.wl_surface(), &self.display_handle);
            Some((toplevel_app_id(&toplevel), pid))
        };
        let stats = self.stats.report(std::time::Instant::now(), seconds, frames.min(2048), app);
        self.reply(id, ipc::encode(&ipc::StatsReply { stats }));
    }

    /// Trả khung hình và lần app vẽ mới cho client `id` (lệnh `trace` của `tre-perf`).
    fn reply_trace(&mut self, id: u64, since_frame: u64, since_commit: u64) {
        let app = |win: u64| {
            let toplevel = self.desks.window(win)?.toplevel()?.clone();
            let pid = client_pid(toplevel.wl_surface(), &self.display_handle);
            Some((toplevel_app_id(&toplevel), pid))
        };
        let trace = self.stats.trace(std::time::Instant::now(), since_frame, since_commit, app);
        self.reply(id, ipc::encode(&ipc::TraceReply { trace }));
    }

    /// Gửi tin trả lời (một dòng đã mã hoá) cho riêng client `id`.
    fn reply(&mut self, id: u64, line: String) {
        self.ipc_send(Some(id), &line);
    }

    /// Trạng thái gửi cho thanh bar.
    pub fn ipc_state(&self) -> State {
        let info = |id: WinId, desk: u8| {
            let toplevel = self.desks.window(id).and_then(|w| w.toplevel().cloned());
            let pid = toplevel.as_ref().and_then(|t| client_pid(t.wl_surface(), &self.display_handle));
            let (title, app_id) = toplevel
                .as_ref()
                .map(|t| {
                    with_states(t.wl_surface(), |states| {
                        states
                            .data_map
                            .get::<XdgToplevelSurfaceData>()
                            .map(|d| {
                                let d = d.lock().expect("khoá dữ liệu toplevel");
                                (d.title.clone().unwrap_or_default(), d.app_id.clone().unwrap_or_default())
                            })
                            .unwrap_or_default()
                    })
                })
                .unwrap_or_default();
            let minimized = self.desks.float_of(id).is_some_and(|f| f.is_minimized(id));
            WindowInfo { id, title, app_id, desk, minimized, floating: self.ignores_desks(id), pid, screen: None }
        };
        let mut windows: Vec<WindowInfo> = self.desks.tabs.list().iter().map(|&id| info(id, 1)).collect();
        windows.extend(self.desks.tree.windows().into_iter().map(|id| info(id, 2)));
        windows.extend(self.desks.floating.list().into_iter().map(|id| info(id, 3)));
        // Cửa sổ của màn hình phụ không thuộc desktop nào: bar hiện thành nhóm riêng.
        for (id, screen) in self.desks.side_windows() {
            windows.push(WindowInfo { desk: 0, screen: Some(screen), ..info(id, 0) });
        }
        // Cửa sổ ở lớp nổi hiện trên mọi desktop: báo thuộc desktop đang xem để bar luôn có tab
        // của nó (bấm để hiện lại khi đã thu nhỏ).
        let desk = self.desks.desk.number();
        windows.extend(self.desks.popups.list().into_iter().map(|id| info(id, desk)));
        State {
            desk: self.desks.desk.number(),
            windows,
            focused: self.desks.focused(),
            night_light: self.night.info(),
            accent: ui_kit::palette::hex(ui_kit::palette::accent()),
            desktop_tabs: self.config.desktop_tabs,
            bar_hidden: self.bar_hidden(),
        }
    }

    /// Báo mọi bar: mở/đóng một phần giao diện (menu ứng dụng).
    pub fn send_toggle(&mut self, surface: ipc::BarSurface) {
        self.ipc_send(None, &ipc::encode(&ipc::Toggle { toggle: surface }));
    }

    /// Báo mọi bar: vừa bấm (hoặc đang giữ) một phím âm lượng / độ sáng.
    pub fn send_key(&mut self, press: ipc::KeyPress) {
        self.ipc_send(None, &ipc::encode(&press));
    }

    /// Gửi trạng thái cho mọi bar đang kết nối, nếu có thay đổi. Bar nào không nhận được thì bỏ.
    pub fn broadcast(&mut self) {
        let line = ipc::encode(&self.ipc_state());
        if line == self.ipc.last {
            return;
        }
        self.ipc_send(None, &line);
        self.ipc.last = line;
    }

    fn run_command(&mut self, cmd: Command) {
        // Đang khoá thì không làm gì theo lệnh từ bên ngoài (bar cũng không hiện lúc này), trừ tắt màn
        // hình: không lộ gì, và script tắt màn hình chạy được cả khi màn khoá đang hiện.
        if self.lock.active() && cmd != Command::ScreenOff {
            return;
        }
        match cmd {
            Command::Desk { desk } => self.desks.set_desk(Desk::from_number(desk).unwrap_or(self.desks.desk)),
            // Bảng gộp liệt kê cửa sổ của mọi desktop: sang luôn desktop của nó.
            Command::Activate { id } => {
                self.activate_window(id);
                // Người dùng chọn đích danh cửa sổ này: cửa sổ toàn màn hình đang che nó thì thôi toàn màn
                // hình (có thể có vài cái chồng nhau). Mỗi vòng bớt một cái.
                while let Some(cover) = self.desks.covered_by(id).and_then(|c| self.desks.window(c)?.toplevel().cloned()) {
                    self.set_fullscreen(&cover, false);
                }
                return;
            }
            Command::Close { id } => {
                if let Some(t) = self.desks.window(id).and_then(|w| w.toplevel()) {
                    t.send_close();
                }
            }
            Command::MoveWindow { id, desk } => {
                if let (Some(desk), true) = (Desk::from_number(desk), self.desks.window(id).is_some()) {
                    self.move_window(id, desk);
                }
            }
            Command::Minimize { id } => {
                self.desks.minimize(id);
            }
            Command::Terminal => crate::input::actions::spawn_terminal(&mut *self.launcher, self.config.terminal.as_deref()),
            Command::Taskman => {
                self.open_taskman();
                return;
            }
            Command::FocusPid { pid } => self.focus_pid(pid),
            Command::TrayClicked { pid } => {
                self.tray_clicked = Some((std::time::Instant::now(), pid));
                return;
            }
            Command::NightLight { on } => {
                self.night_set_enabled(on);
                return;
            }
            Command::NightTemperature { kelvin } => {
                self.night_set_temperature(kelvin);
                return;
            }
            Command::SetAccent { color } => {
                self.set_accent(&color);
                return;
            }
            Command::SetDesktopTabs { style } => {
                self.set_desktop_tabs(style);
                return;
            }
            // Trả lời ngay ở chỗ đọc lệnh (cần biết ai hỏi), xem `reply_stats`, `reply`.
            Command::Stats { .. }
            | Command::Trace { .. }
            | Command::Outputs
            | Command::ConfigureOutput { .. }
            | Command::ConfirmOutput
            | Command::RevertOutput
            | Command::SetPrimary { .. }
            | Command::SetMirror { .. }
            | Command::SetOutputOn { .. }
            | Command::SetMode { .. }
            | Command::CycleMode => {}
            Command::Launch { command, terminal, app_ids } => {
                if terminal {
                    crate::input::actions::spawn_terminal_with(&mut *self.launcher, self.config.terminal.as_deref(), &["-e", "sh", "-c", &command]);
                } else {
                    // Kèm mã kích hoạt; app chỉ chạy một bản đang mở thì đưa cửa sổ của nó ra trước
                    // (`state::launch`). Konsole vẫn gọn như Super+Enter (apps::launch_command).
                    self.launch_app(&command, app_ids);
                }
            }
            Command::Lock => {
                self.spawn_locker();
                return;
            }
            Command::ScreenOff => {
                self.screen_off();
                return;
            }
            Command::Quit => {
                eprintln!("Thoát phiên theo yêu cầu từ thanh bar.");
                self.loop_signal.stop();
                return;
            }
        }
        self.arrange();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;

    use smithay::reexports::calloop::PostAction;

    use super::{Client, Ipc, Outbox, PENDING_MAX};

    fn client(id: u64) -> (Client, UnixStream) {
        let (server, peer) = UnixStream::pair().unwrap();
        server.set_nonblocking(true).unwrap();
        peer.set_nonblocking(true).unwrap();
        (Client { id, stream: server, out: Outbox::default(), armed: false, closed: false }, peer)
    }

    fn drain(peer: &mut UnixStream, into: &mut Vec<u8>) {
        let mut buf = [0; 64 * 1024];
        while let Ok(n @ 1..) = peer.read(&mut buf) {
            into.extend_from_slice(&buf[..n]);
        }
    }

    /// Trả lời lớn hơn bộ đệm socket: luồng chính không chờ, phần còn lại gửi sau, tin sau xếp sau, kể cả
    /// khi client đã đóng đầu gửi của nó.
    #[test]
    fn a_slow_reader_gets_everything_later_and_in_order() {
        let (slow, mut peer) = client(1);
        let mut ipc = Ipc { clients: vec![slow], ..Default::default() };
        let big: Vec<u8> = (0..2 << 20).map(|i| (i % 251) as u8).collect();
        let started = std::time::Instant::now();
        ipc.send(Some(1), &big);
        ipc.send(None, b"sau\n");
        assert!(started.elapsed() < std::time::Duration::from_millis(500), "không chờ client");
        assert!(!ipc.clients[0].out.0.is_empty());
        ipc.hang_up(1);
        assert_eq!(ipc.clients.len(), 1, "còn phần chưa gửi: chưa bỏ");
        ipc.send(None, b"tin trang thai\n"); // đã đóng đầu gửi: không nhận tin mới
        let mut got = Vec::new();
        while ipc.writable(1) == PostAction::Continue {
            drain(&mut peer, &mut got);
        }
        drain(&mut peer, &mut got);
        assert_eq!(got.len(), big.len() + 4);
        assert!(got.starts_with(&big) && got.ends_with(b"sau\n"));
        assert!(ipc.clients.is_empty(), "gửi hết thì bỏ");
    }

    #[test]
    fn a_client_that_never_reads_is_cut_off() {
        let (stuck, mut peer) = client(1);
        let mut ipc = Ipc { clients: vec![stuck], ..Default::default() };
        let chunk = vec![b'a'; 1 << 20];
        for _ in 0..(PENDING_MAX >> 20) {
            ipc.send(None, &chunk);
            assert_eq!(ipc.clients.len(), 1, "chưa quá 4 MB");
        }
        ipc.send(None, &chunk);
        ipc.send(None, &chunk);
        assert!(ipc.clients.is_empty());
        // Kết nối đóng hẳn: đọc hết phần đã gửi thì gặp hết dữ liệu.
        peer.set_nonblocking(false).unwrap();
        peer.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
        assert!(peer.read_to_end(&mut Vec::new()).is_ok());
    }

    /// Điều `add_ipc_client` dựa vào: client gửi một lệnh rồi đóng ngay thì compositor ghi trạng thái
    /// cho nó bị lỗi, nhưng lệnh nó đã gửi vẫn đọc được, rồi mới tới hết dữ liệu.
    #[test]
    fn greeting_fails_but_command_is_read() {
        let (server, mut client) = UnixStream::pair().unwrap();
        client.write_all(ipc::encode(&ipc::Command::Terminal).as_bytes()).unwrap();
        // `shutdown` chứ không chỉ đóng: test khác đang mở chương trình con đúng lúc này thì tiến trình con
        // giữ một bản sao của socket (tới lúc exec), và ghi vẫn được dù bên này đã đóng.
        client.shutdown(Shutdown::Both).unwrap();
        drop(client);
        let mut writer = server.try_clone().unwrap();
        let err = writer.write_all(b"{\"desk\":1}\n").expect_err("ghi cho client đã đóng phải lỗi");
        assert_eq!(err.kind(), ErrorKind::BrokenPipe);
        let mut got = String::new();
        (&server).read_to_string(&mut got).unwrap();
        let mut lines = ipc::LineBuffer::default();
        let cmds: Vec<_> = lines.push(got.as_bytes()).iter().filter_map(|l| ipc::decode::<ipc::Command>(l)).collect();
        assert_eq!(cmds, [ipc::Command::Terminal]);
    }
}
