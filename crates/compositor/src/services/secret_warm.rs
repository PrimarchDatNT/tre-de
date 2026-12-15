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
//! hỏi kho khoá vài giây một lần trong `WINDOW`, bằng đúng chuỗi lời gọi Chromium dùng (`ask`). Trả
//! lời chậm thì ghi vào log phiên, kèm lời gọi lâu nhất, để đối chiếu khi lại có người mất đăng nhập.
//!
//! Phải đủ cả chuỗi: mỗi lời gọi chạy phần code và dữ liệu riêng của ksecretd. Đợt ép tải 9 trên lapHP
//! (16-12-2026): chỉ giữ nóng OpenSession, SearchItems, Close mỗi 2 s thì ReadAlias của lần hỏi kiểu
//! Chromium ngay sau đó vẫn mất 8 s; bỏ lạnh 3 phút thì 2,4–5,6 s.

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
const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
const SESSION_IFACE: &str = "org.freedesktop.Secret.Session";
const PROPERTIES_IFACE: &str = "org.freedesktop.DBus.Properties";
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
            Ok(slowest) => {
                said_missing = false;
                let took = started.elapsed();
                if took >= SLOW {
                    eprintln!(
                        "Kho khoá (Secret Service) trả lời chậm: {} ms, lâu nhất {} {} ms (Brave chỉ chờ mỗi lời gọi 3 s).",
                        took.as_millis(),
                        slowest.method,
                        slowest.took.as_millis()
                    );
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


/// Lời gọi lâu nhất của một lần hỏi.
#[derive(Clone, Copy, Debug, Default)]
struct Slowest {
    method: &'static str,
    took: Duration,
    /// Số lời gọi đã làm (đủ chuỗi là 9).
    calls: u8,
}

/// Hỏi kho khoá đúng như Chromium lúc khởi động (`freedesktop_secret_key_provider.cc`): ReadAlias
/// "default", Get Label của kho đó, Unlock kho, OpenSession "plain", SearchItems trong kho, Unlock mục,
/// GetSecrets, Close. Khác Chromium:
/// - hỏi thêm Locked và thôi nếu kho đang khoá: không bao giờ gọi Prompt (hộp thoại mở khoá);
/// - không có kho mặc định hay không có mục nào thì thôi, không tạo gì;
/// - tìm theo schema Chromium (Brave, Chrome, app Electron) thay vì tên một app;
/// - câu trả lời của GetSecrets (có khoá trong đó) bị bỏ ngay, không đọc ra.
fn ask(conn: &mut Option<Connection>) -> Result<Slowest, AskError> {
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    if conn.is_none() {
        let built = zbus::blocking::connection::Builder::session().and_then(|b| b.method_timeout(CALL_TIMEOUT).build());
        *conn = Some(built.map_err(Failed)?);
    }
    let Some(c) = conn.as_ref() else { return Ok(Slowest::default()) };
    let mut a = Asker { c, slowest: Slowest::default() };
    let collection: OwnedObjectPath = a.call(SERVICE_PATH, SERVICE_IFACE, "ReadAlias", &("default",))?.body().deserialize().map_err(Failed)?;
    if collection.as_str() == "/" {
        return Ok(a.slowest);
    }
    let path = collection.as_str();
    a.call(path, PROPERTIES_IFACE, "Get", &(COLLECTION_IFACE, "Label"))?;
    let locked: OwnedValue = a.call(path, PROPERTIES_IFACE, "Get", &(COLLECTION_IFACE, "Locked"))?.body().deserialize().map_err(Failed)?;
    if bool::try_from(locked).unwrap_or(true) {
        return Ok(a.slowest);
    }
    a.call(SERVICE_PATH, SERVICE_IFACE, "Unlock", &(vec![collection.clone()],))?;
    let reply = a.call(SERVICE_PATH, SERVICE_IFACE, "OpenSession", &("plain", Value::from("")))?;
    let (_, session): (OwnedValue, OwnedObjectPath) = reply.body().deserialize().map_err(Failed)?;
    let attrs = std::collections::HashMap::from([("xdg:schema", CHROMIUM_SCHEMA)]);
    let read: Result<(), AskError> = (|| {
        let items: Vec<OwnedObjectPath> = a.call(path, COLLECTION_IFACE, "SearchItems", &(attrs,))?.body().deserialize().map_err(Failed)?;
        let Some(item) = items.into_iter().next() else { return Ok(()) };
        a.call(SERVICE_PATH, SERVICE_IFACE, "Unlock", &(vec![item.clone()],))?;
        // Khoá nằm trong câu trả lời: bỏ ngay, không đọc.
        a.call(SERVICE_PATH, SERVICE_IFACE, "GetSecrets", &(vec![item], session.clone()))?;
        Ok(())
    })();
    let closed = a.call(session.as_str(), SESSION_IFACE, "Close", &());
    read?;
    closed?;
    Ok(a.slowest)
}

/// Gọi kho khoá và nhớ lời gọi lâu nhất.
struct Asker<'a> {
    c: &'a Connection,
    slowest: Slowest,
}

impl Asker<'_> {
    fn call<B>(&mut self, path: &str, iface: &str, method: &'static str, body: &B) -> Result<zbus::Message, AskError>
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
    {
        let started = Instant::now();
        let reply = self.c.call_method(Some(SERVICE), path, Some(iface), method, body);
        let took = started.elapsed();
        self.slowest.calls += 1;
        if took > self.slowest.took {
            self.slowest = Slowest { method, took, ..self.slowest };
        }
        reply.map_err(|e| match &e {
            zbus::Error::MethodError(name, _, _) if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" => Missing,
            _ => Failed(e),
        })
    }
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
                Ok(slowest) => format!("được, {} lời gọi, lâu nhất {} {} µs", slowest.calls, slowest.method, slowest.took.as_micros()),
                Err(Missing) => "không có kho khoá".to_string(),
                Err(Failed(e)) => format!("lỗi: {e}"),
            });
            assert!(r.is_ok());
        }
    }
}
