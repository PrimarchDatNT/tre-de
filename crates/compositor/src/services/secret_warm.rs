//! Giữ kho khoá (Secret Service, trên KDE là ksecretd) sẵn sàng trả lời lúc app cần khoá.
//!
//! Brave/Chrome chỉ chờ kho khoá 3 giây (`kMethodCallTimeout` trong
//! components/os_crypt/async/browser/freedesktop_secret_key_provider.cc). Quá 3 giây thì nó coi như
//! không có khoá "v11", không đọc được cookie cũ, người dùng bị đăng xuất khỏi mọi trang. Vụ lapHP
//! 15-12-2026 23:28: vừa mở khoá màn hình, mở Telegram và web app Brave cùng lúc trên ổ cứng quay,
//! Brave hỏi khoá lúc ~23:28:54 và ksecretd không trả lời kịp. ksecretd ngồi không suốt phiên nên
//! trang nhớ của nó dễ bị đẩy ra khỏi RAM; lúc cần thì phải đọc lại từ ổ đĩa đang bận.
//!
//! Sau khi vào phiên, sau khi mở khoá màn hình và sau mỗi lần mở app từ menu ứng dụng, luồng này
//! hỏi kho khoá vài giây một lần trong `WINDOW` (đúng các lời gọi Chromium dùng: mở phiên "plain",
//! tìm mục theo schema của Chromium, đóng phiên; không đọc khoá nào). Trả lời chậm thì ghi vào log
//! phiên để đối chiếu khi lại có người mất đăng nhập.

use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;

/// Hỏi lại sau chừng này.
const PERIOD: Duration = Duration::from_secs(2);
/// Giữ nóng chừng này sau lần báo cuối: app chậm nhất trên lapHP hỏi khoá ~51 giây sau khi mở.
const WINDOW: Duration = Duration::from_secs(90);
/// Trả lời lâu hơn chừng này thì ghi log.
const SLOW: Duration = Duration::from_millis(500);
/// Mỗi lời gọi chờ nhiều nhất chừng này (lâu hơn Chromium nhiều, để đo được kho khoá chậm cỡ nào).
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

const SERVICE: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
const SESSION_IFACE: &str = "org.freedesktop.Secret.Session";
/// Schema Chromium ghi khoá "Safe Storage" (Brave, Chrome, Chromium, app Electron dùng chung).
const CHROMIUM_SCHEMA: &str = "chrome_libsecret_os_crypt_password_v2";

static KICKS: OnceLock<Sender<()>> = OnceLock::new();

/// Mở luồng giữ nóng và giữ nóng ngay (vừa vào phiên). Gọi sau mọi lần đặt biến môi trường: zbus
/// chạy thêm luồng.
pub fn start() {
    let (tx, rx) = mpsc::channel();
    if KICKS.set(tx).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new().name("secret-warm".into()).spawn(move || run(rx));
    if let Err(e) = spawned {
        eprintln!("Không chạy được luồng giữ nóng kho khoá: {e}");
        return;
    }
    kick();
}

/// Sắp có app hỏi khoá (mở khoá màn hình, vừa mở app): giữ nóng thêm `WINDOW`. Không chờ gì.
pub fn kick() {
    if let Some(tx) = KICKS.get() {
        let _ = tx.send(());
    }
}

/// Lúc nào hỏi kho khoá: mỗi `PERIOD` cho tới `WINDOW` sau lần báo cuối.
#[derive(Debug, Default)]
struct Schedule {
    until: Option<Instant>,
    next: Option<Instant>,
}

impl Schedule {
    /// Đang nghỉ thì hỏi ngay (lần hỏi sau đã qua); đang giữ nóng thì giữ nhịp cũ, không hỏi dồn khi
    /// mở vài app liền nhau.
    fn kick(&mut self, now: Instant) {
        self.until = Some(now + WINDOW);
        self.next.get_or_insert(now);
    }

    /// Còn bao lâu tới lần hỏi sau; `None` = hết việc, ngủ tới lần báo sau.
    fn wait(&self, now: Instant) -> Option<Duration> {
        let next = self.next?;
        (next <= self.until?).then(|| next.saturating_duration_since(now))
    }

    /// Vừa hỏi xong lúc `now`.
    fn asked(&mut self, now: Instant) {
        self.next = Some(now + PERIOD);
    }

    /// Thôi giữ nóng tới lần báo sau.
    fn stop(&mut self) {
        self.until = None;
    }
}

fn run(kicks: Receiver<()>) {
    let mut conn = None;
    let mut schedule = Schedule::default();
    // Đã ghi "không có kho khoá" (ghi một lần cho tới khi nó có lại).
    let mut said_missing = false;
    loop {
        let got = match schedule.wait(Instant::now()) {
            None => kicks.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(wait) => kicks.recv_timeout(wait),
        };
        match got {
            Ok(()) => {
                schedule.kick(Instant::now());
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let started = Instant::now();
        match ask(&mut conn) {
            Ok(()) => {
                said_missing = false;
                let took = started.elapsed();
                if took >= SLOW {
                    eprintln!("Kho khoá (Secret Service) trả lời chậm: {} ms.", took.as_millis());
                }
            }
            Err(Missing) => {
                // Chưa có (ksecretd do PAM chạy có thể lên sau compositor) hay không dùng: thôi tới lần
                // báo sau, đừng thôi hẳn cả phiên.
                if !said_missing {
                    eprintln!("Không có kho khoá (Secret Service) trên D-Bus: thôi giữ nóng tới lần mở khoá màn hình hay mở app sau.");
                    said_missing = true;
                }
                schedule.stop();
                continue;
            }
            Err(Failed(e)) => {
                eprintln!("Hỏi kho khoá (Secret Service) không được sau {} ms: {e}", started.elapsed().as_millis());
                conn = None;
            }
        }
        schedule.asked(Instant::now());
    }
}

enum AskError {
    /// Không có dịch vụ nào cho org.freedesktop.secrets.
    Missing,
    Failed(zbus::Error),
}
use AskError::{Failed, Missing};


/// Mở phiên "plain", tìm mục theo schema của Chromium, đóng phiên: như Chromium làm trước khi đọc
/// khoá, chỉ không đọc khoá.
fn ask(conn: &mut Option<Connection>) -> Result<(), AskError> {
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    if conn.is_none() {
        let built = zbus::blocking::connection::Builder::session().and_then(|b| b.method_timeout(CALL_TIMEOUT).build());
        *conn = Some(built.map_err(Failed)?);
    }
    let Some(c) = conn.as_ref() else { return Ok(()) };
    let reply = call(c, SERVICE_PATH, SERVICE_IFACE, "OpenSession", &("plain", Value::from("")))?;
    let (_, session): (OwnedValue, OwnedObjectPath) = reply.body().deserialize().map_err(Failed)?;
    let attrs = std::collections::HashMap::from([("xdg:schema", CHROMIUM_SCHEMA)]);
    let searched = call(c, SERVICE_PATH, SERVICE_IFACE, "SearchItems", &(attrs,));
    let closed = call(c, session.as_str(), SESSION_IFACE, "Close", &());
    searched?;
    closed.map(|_| ())
}

fn call<B>(c: &Connection, path: &str, iface: &str, method: &str, body: &B) -> Result<zbus::Message, AskError>
where
    B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
{
    c.call_method(Some(SERVICE), path, Some(iface), method, body).map_err(|e| match &e {
        zbus::Error::MethodError(name, _, _) if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" => Missing,
        _ => Failed(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_every_period_until_window_after_last_kick() {
        let t0 = Instant::now();
        let mut s = Schedule::default();
        assert_eq!(s.wait(t0), None, "chưa báo thì không hỏi");
        s.kick(t0);
        assert_eq!(s.wait(t0), Some(Duration::ZERO), "báo thì hỏi ngay");
        s.asked(t0);
        assert_eq!(s.wait(t0), Some(PERIOD));
        // báo lại ngay sau khi vừa hỏi (mở vài app liền nhau): không hỏi dồn
        s.kick(t0 + Duration::from_millis(100));
        assert_eq!(s.wait(t0 + Duration::from_millis(100)), Some(PERIOD - Duration::from_millis(100)));
        // hỏi đều tới hết `WINDOW` kể từ lần báo cuối, rồi thôi
        let last_kick = t0 + Duration::from_millis(100);
        let mut now = t0;
        let mut asks = 1;
        while let Some(wait) = s.wait(now) {
            now += wait;
            s.asked(now);
            asks += 1;
        }
        assert!(now <= last_kick + WINDOW && now + PERIOD > last_kick + WINDOW, "{:?}", now - t0);
        assert_eq!(asks, (WINDOW.as_millis() / PERIOD.as_millis()) as usize + 1);
        // báo sau khi đã thôi: hỏi ngay
        let later = now + Duration::from_secs(600);
        s.kick(later);
        assert_eq!(s.wait(later), Some(Duration::ZERO));
    }

    #[test]
    fn missing_service_stops_until_the_next_kick() {
        let t0 = Instant::now();
        let mut s = Schedule::default();
        s.kick(t0);
        s.stop();
        assert_eq!(s.wait(t0), None, "thôi tới lần báo sau");
        let later = t0 + Duration::from_secs(5);
        s.kick(later);
        assert_eq!(s.wait(later), Some(Duration::ZERO), "báo lại thì hỏi ngay");
    }

    /// Hỏi kho khoá thật của phiên đang chạy (cần D-Bus phiên): `cargo test -p compositor --bin
    /// compositor -- secret_warm --ignored --nocapture`.
    #[test]
    #[ignore]
    fn asks_the_running_secret_service() {
        let mut conn = None;
        for i in 0..3 {
            let t = Instant::now();
            let r = ask(&mut conn);
            println!("lần {i}: {} ms, {}", t.elapsed().as_millis(), match &r {
                Ok(()) => "được".to_string(),
                Err(Missing) => "không có kho khoá".to_string(),
                Err(Failed(e)) => format!("lỗi: {e}"),
            });
            assert!(r.is_ok());
        }
    }
}
