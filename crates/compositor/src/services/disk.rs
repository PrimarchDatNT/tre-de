//! Ghi file trên luồng `disk`: ghi một file nhỏ lúc ổ đang nghẽn cũng mất hàng trăm ms (journal của ext4,
//! `balance_dirty_pages`), không được là luồng vẽ. Các lần ghi chạy lần lượt theo thứ tự gọi.

use std::io;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use crate::domain::displays::{self, Saved};

enum Message {
    Write(String, Box<dyn FnOnce() -> io::Result<()> + Send>),
    Flush(Sender<()>),
}

fn run(message: Message) {
    match message {
        Message::Write(what, write) => {
            if let Err(e) = write() {
                eprintln!("Không ghi được {what}: {e}");
            }
        }
        Message::Flush(done) => {
            let _ = done.send(());
        }
    }
}

fn send(message: Message) {
    static QUEUE: OnceLock<Sender<Message>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = channel::<Message>();
        if let Err(e) = std::thread::Builder::new().name("disk".into()).spawn(move || rx.into_iter().for_each(run)) {
            eprintln!("Không mở được luồng ghi file: {e}");
        }
        tx
    });
    // Không có luồng (rx đã bỏ) thì ghi luôn ở đây.
    if let Err(unsent) = queue.send(message) {
        run(unsent.0);
    }
}

/// Xếp một lần ghi; lỗi ghi ra log, `what` là thứ đang ghi.
pub fn write(what: impl Into<String>, write: impl FnOnce() -> io::Result<()> + Send + 'static) {
    send(Message::Write(what.into(), Box::new(write)));
}

/// Đặt `key = value` trong `~/.config/tre/config` (`domain::config::save_value`).
pub fn save_setting(what: &str, key: &'static str, value: String) {
    write(format!("{what} vào cấu hình"), move || crate::domain::config::save_value(key, &value));
}

/// Chờ các lần ghi đã xếp xong, tối đa `wait`; `false` nếu chưa xong.
pub fn flush(wait: Duration) -> bool {
    let (done, finished) = channel();
    send(Message::Flush(done));
    finished.recv_timeout(wait).is_ok()
}

/// `outputs.json`: nạp lúc mở, sau đó mọi lần đọc lấy bản trong RAM (đọc ngay sau khi ghi không ra bản cũ).
pub struct SavedOutputs {
    list: Vec<Saved>,
    path: Option<PathBuf>,
}

impl SavedOutputs {
    pub fn load() -> Self {
        Self { list: displays::load_saved(), path: displays::saved_path() }
    }

    pub fn get(&self) -> &[Saved] {
        &self.list
    }

    pub fn set(&mut self, list: Vec<Saved>) {
        self.list = list.clone();
        let Some(path) = self.path.clone() else {
            eprintln!("Không nhớ được thiết lập màn hình: không biết thư mục cấu hình (thiếu HOME).");
            return;
        };
        write(format!("thiết lập màn hình vào {}", path.display()), move || displays::store_saved(&path, &list));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_wait_their_turn_off_the_caller_and_reads_see_the_new_list() {
        let dir = std::env::temp_dir().join(format!("tre-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outputs.json");
        let (release, gate) = channel::<()>();
        // "Ổ đang nghẽn": lần ghi đầu đứng tới khi được thả.
        write("thử", move || {
            let _ = gate.recv_timeout(Duration::from_secs(10));
            Ok(())
        });
        let mut saved = SavedOutputs { list: Vec::new(), path: Some(path.clone()) };
        let mut list = Vec::new();
        displays::remember(&mut list, "id-1", "Màn", None, Some(1.5));
        saved.set(list.clone());
        assert_eq!(saved.get(), list, "đọc ngay sau khi ghi");
        assert!(!path.exists(), "chưa tới lượt ghi");
        assert!(!flush(Duration::from_millis(50)));
        release.send(()).unwrap();
        assert!(flush(Duration::from_secs(5)));
        assert_eq!(displays::parse(&std::fs::read_to_string(&path).unwrap()), list);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
