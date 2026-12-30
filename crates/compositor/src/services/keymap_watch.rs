#![cfg(target_os = "linux")]
//! Nạp lại phím tắt (`bind.`) ngay khi lưu file cấu hình. Luồng riêng chờ inotify, đọc file và dựng
//! bảng phím; vòng sự kiện chính chỉ nhận bảng mới rồi gán. Các thiết lập khác vẫn đọc lúc vào phiên.
//!
//! Theo dõi thư mục chứ không theo file: trình soạn thảo (và `config::save_value`) thay file bằng đổi
//! tên, theo dõi file thì mất dấu sau lần đầu.

use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use smithay::reexports::calloop::channel::{self, Event};
use smithay::reexports::rustix::event::{PollFd, PollFlags, Timespec, poll};
use smithay::reexports::rustix::fs::inotify;
use smithay::reexports::rustix::io::Errno;

use crate::domain::config::{Bind, Config};
use crate::domain::input::Mod;
use crate::input::keymap::Keymap;
use crate::services::notify::notify;
use crate::state::Comp;

const FILE: &str = "config";
/// Im chừng này thì coi một loạt sự kiện đã xong.
const QUIET: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 100_000_000,
};

pub fn start(state: &mut Comp) {
    let Some(dir) = platform::xdg::app_config_dir() else {
        return;
    };
    let (tx, rx) = channel::channel::<Keymap>();
    let source = state.loop_handle.insert_source(rx, |event, _, data| {
        if let Event::Msg(keymap) = event {
            data.state.keymap = keymap;
        }
    });
    if source.is_err() {
        eprintln!("Không tự nạp lại được phím tắt (lỗi vòng sự kiện).");
        return;
    }
    let (mod_key, binds) = (state.mod_key, state.config.binds.clone());
    let spawned = std::thread::Builder::new()
        .name("keymap-watch".into())
        .spawn(move || {
            // Chưa có thư mục thì tạo, để file cấu hình tạo sau đó cũng được nạp.
            let watch = std::fs::create_dir_all(&dir).and_then(|()| Watch::new(&dir));
            let path = dir.join(FILE);
            let ended = watch.and_then(|w| {
                w.run(mod_key, binds, |keymap, warnings| {
                    for w in &warnings {
                        eprintln!("{}: {w}", path.display());
                    }
                    if tx.send(keymap).is_err() {
                        return false;
                    }
                    if !warnings.is_empty() {
                        let s = if warnings.len() == 1 { "" } else { "s" };
                        let summary = format!("TRE config: {} line{s} ignored", warnings.len());
                        notify("input-keyboard", &summary, &warnings.join("\n"), None);
                    }
                    true
                })
            });
            if let Err(e) = ended {
                eprintln!("Thôi tự nạp lại phím tắt ({}): {e}", dir.display());
            }
        });
    if let Err(e) = spawned {
        eprintln!("Không chạy được luồng nạp lại phím tắt: {e}");
    }
}

struct Watch {
    fd: OwnedFd,
    file: PathBuf,
}

impl Watch {
    /// Bắt đầu theo dõi: thay đổi từ lúc này trở đi không bị sót.
    fn new(dir: &Path) -> io::Result<Self> {
        let fd = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
        inotify::add_watch(
            &fd,
            dir,
            inotify::WatchFlags::CLOSE_WRITE | inotify::WatchFlags::MOVED_TO,
        )?;
        Ok(Self {
            fd,
            file: dir.join(FILE),
        })
    }

    /// Mỗi khi các dòng `bind.` (hay các dòng sai của file) khác lần trước, dựng bảng phím mới đưa cho
    /// `send` cùng mọi cảnh báo; `send` trả `false` thì thôi. File đọc không được (đang bị thay, đã xoá)
    /// thì giữ bảng cũ. `binds`: các dòng đã dùng lúc vào phiên.
    fn run(
        self,
        mod_key: Mod,
        binds: Vec<Bind>,
        mut send: impl FnMut(Keymap, Vec<String>) -> bool,
    ) -> io::Result<()> {
        let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
        let mut events = inotify::Reader::new(&self.fd, &mut buf);
        // Cảnh báo của lần đọc trước; `None`: cảnh báo lúc vào phiên, đã ghi log.
        let mut last: (Vec<Bind>, Option<Vec<String>>) = (binds, None);
        loop {
            // Đọc trước khi chờ: file có thể đã đổi giữa lúc vào phiên và lúc bắt đầu theo dõi.
            if let Ok(text) = std::fs::read_to_string(&self.file) {
                let (config, mut warnings) = Config::parse(&text);
                let same = config.binds == last.0 && last.1.as_ref().is_none_or(|w| *w == warnings);
                last = (config.binds, Some(warnings.clone()));
                if !same {
                    let (keymap, more) = Keymap::new(&last.0, mod_key);
                    warnings.extend(more);
                    if !send(keymap, warnings) {
                        return Ok(());
                    }
                }
            } else {
                // Chưa có file: lúc tạo ra mà có dòng sai thì phải báo.
                last.1.get_or_insert_default();
            }
            self.wait(&mut events)?;
        }
    }

    /// Chờ tới khi file cấu hình được ghi xong hay được thay, và loạt sự kiện đó đã ngớt.
    fn wait(&self, events: &mut inotify::Reader<'_, &OwnedFd>) -> io::Result<()> {
        let mut changed = false;
        loop {
            match poll(
                &mut [PollFd::new(&self.fd, PollFlags::IN)],
                changed.then_some(&QUIET),
            ) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
            loop {
                match events.next() {
                    Ok(e) if e.events().contains(inotify::ReadFlags::IGNORED) => {
                        return Err(io::Error::other("thư mục cấu hình không còn"));
                    }
                    Ok(e) => {
                        changed |= e.events().contains(inotify::ReadFlags::QUEUE_OVERFLOW)
                            || e.file_name()
                                .is_some_and(|n| n.to_bytes() == FILE.as_bytes());
                    }
                    Err(Errno::AGAIN) => break,
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use smithay::input::keyboard::keysyms;

    use super::*;
    use crate::input::keys::{Action, KeyCombo};

    #[test]
    fn reloads_on_save_only_when_binds_change() {
        let dir = std::env::temp_dir().join(format!("tre-keymap-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        let watch = Watch::new(&dir).unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            watch.run(Mod::Super, Vec::new(), |map, warnings| {
                tx.send((map, warnings)).is_ok()
            })
        });
        let super_g = KeyCombo {
            sym: keysyms::KEY_g,
            latin: Some(keysyms::KEY_g),
            held: true,
            ..Default::default()
        };
        let next = || {
            let (map, warnings) = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("không có bảng phím mới");
            (map.classify(&super_g, false), warnings.len())
        };
        let replace = |text: &str| {
            let tmp = dir.join("config.new");
            std::fs::write(&tmp, text).unwrap();
            std::fs::rename(&tmp, &file).unwrap();
        };
        replace("bind.Super+G = zoom\n");
        assert_eq!(next(), (Some(Action::Zoom), 0), "thay bằng đổi tên");
        std::fs::write(&file, "bind.Super+G = lock\nbind.b = zoom\n").unwrap();
        assert_eq!(next(), (Some(Action::Lock), 1), "ghi đè");
        std::fs::write(&file, "bind.Super+G = lock\nbind.b = zoom\nbar = hidden\n").unwrap();
        assert!(
            rx.recv_timeout(Duration::from_millis(400)).is_err(),
            "dòng khác đổi thì không gửi"
        );
        std::fs::remove_file(&file).unwrap();
        replace("bar = shown\n");
        assert_eq!(next(), (None, 0), "bỏ hết dòng bind");
        replace("bar = shown\nbind.Super+G zoom\n");
        assert_eq!(next(), (None, 1), "thiếu dấu = cũng phải báo");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
