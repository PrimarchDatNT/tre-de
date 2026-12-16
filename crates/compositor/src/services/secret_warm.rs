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
//!
//! Lúc thiếu RAM thì giữ nóng liên tục, không chờ ai báo: luồng đọc áp lực RAM mỗi `PERIOD`, từ
//! `PRESSURE` trở lên thì giữ nóng tới `PRESSURE_HOLD` sau lần cuối áp lực còn cao. Mở Brave bằng đường
//! khác (lối tắt, terminal, app khác mở link) giữa lúc đó cũng gặp kho khoá đang nóng. Đợt ép tải 10
//! (16-12-2026, lapHP): giữ nóng đủ chuỗi mỗi 2 s thì cả chuỗi 10–74 ms dưới tải, bỏ lạnh 3 phút thì
//! lời gọi lâu nhất 1,5–10,7 s.

use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;

use crate::domain::stall;

/// Hỏi lại sau chừng này.
const PERIOD: Duration = Duration::from_secs(2);
/// Giữ nóng chừng này sau lần báo cuối: app chậm nhất trên lapHP hỏi khoá ~51 giây sau khi mở.
const WINDOW: Duration = Duration::from_secs(90);
/// Áp lực RAM ("some avg10" của /proc/pressure/memory, %) từ chừng này trở lên thì giữ nóng liên tục.
/// Đợt ép tải 9, 10 trên lapHP: áp lực lên xuống liên tục; với ngưỡng 1% khoảng lặng dài nhất giữa hai
/// lần vượt ngưỡng là 49 s và 87 s, ngưỡng 2–10% thì có khoảng lặng 113–143 s.
const PRESSURE: f32 = 1.0;
/// Giữ nóng chừng này sau lần cuối áp lực RAM còn cao. Áp lực gần 0 chưa chắc là hết bị dọn: đợt 10,
/// RAM trống tụt từ 5,9 xuống 1,4 GB trong lúc áp lực dưới 1%.
const PRESSURE_HOLD: Duration = Duration::from_secs(300);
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

/// Lúc nào hỏi kho khoá: mỗi `PERIOD` cho tới `WINDOW` sau lần báo cuối, hay `PRESSURE_HOLD` sau lần
/// cuối thấy thiếu RAM.
#[derive(Debug, Default)]
struct Schedule {
    until: Option<Instant>,
    next: Option<Instant>,
    /// Giữ nóng vì thiếu RAM tới lúc này.
    pressured: Option<Instant>,
}

impl Schedule {
    /// Giữ nóng ít nhất `hold` kể từ `now`, không rút ngắn khoảng đang có. Đang nghỉ thì hỏi ngay (lần
    /// hỏi sau đã qua); đang giữ nóng thì giữ nhịp cũ, không hỏi dồn khi mở vài app liền nhau.
    fn kick(&mut self, now: Instant, hold: Duration) {
        let until = now + hold;
        self.until = Some(self.until.map_or(until, |u| u.max(until)));
        self.next.get_or_insert(now);
    }

    /// Lúc `now` đang thiếu RAM: giữ nóng tới `PRESSURE_HOLD` sau đó. `true` = đợt thiếu RAM mới.
    fn pressure(&mut self, now: Instant) -> bool {
        let new = self.pressured.is_none_or(|u| u < now);
        self.pressured = Some(now + PRESSURE_HOLD);
        self.kick(now, PRESSURE_HOLD);
        new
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
}

fn run(kicks: Receiver<()>) {
    let mut conn = None;
    let mut schedule = Schedule::default();
    let mut said = Said::default();
    // Lần đọc áp lực RAM trước.
    let mut checked: Option<Instant> = None;
    loop {
        let now = Instant::now();
        if checked.is_none_or(|t| now.duration_since(t) >= PERIOD) {
            checked = Some(now);
            let pressure = std::fs::read_to_string("/proc/pressure/memory").ok().and_then(|t| stall::memory_pressure(&t));
            if let Some(p) = pressure.filter(|p| *p >= PRESSURE)
                && schedule.pressure(now)
            {
                eprintln!(
                    "Áp lực RAM {p:.0}%: giữ nóng kho khoá (Secret Service) tới {} phút sau khi áp lực xuống dưới {PRESSURE:.0}%.",
                    PRESSURE_HOLD.as_secs() / 60
                );
            }
        }
        // Nghỉ thì vẫn thức mỗi `PERIOD` để đọc áp lực RAM.
        let wait = schedule.wait(now).map_or(PERIOD, |w| w.min(PERIOD));
        if !wait.is_zero() {
            match kicks.recv_timeout(wait) {
                Ok(()) => schedule.kick(Instant::now(), WINDOW),
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            continue;
        }
        let started = Instant::now();
        match ask(&mut conn) {
            Ok(slowest) => {
                said = Said::default();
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
                // Chưa có: ksecretd do PAM chạy cùng lúc với compositor nên lúc vào phiên thường chưa kịp
                // nhận tên trên D-Bus (lapHP 16-12-2026: lần hỏi đầu luôn gặp cảnh này). Cứ hỏi tiếp theo
                // nhịp cũ; máy không có kho khoá thì mỗi lần hỏi chỉ là một câu trả lời lỗi của bus.
                if said.first(true) {
                    eprintln!("Chưa có kho khoá (Secret Service) trên D-Bus: hỏi lại sau {} s.", PERIOD.as_secs());
                }
            }
            Err(Failed(e)) => {
                if said.first(false) {
                    eprintln!(
                        "Hỏi kho khoá (Secret Service) không được sau {} ms: {e} (lỗi sau đó chỉ ghi lại khi đã hỏi được).",
                        started.elapsed().as_millis()
                    );
                }
                conn = None;
            }
        }
        schedule.asked(Instant::now());
    }
}

/// Kiểu lỗi đã ghi log từ lần hỏi được gần nhất. Mỗi kiểu ghi một lần: kho khoá lỗi mãi thì log phiên
/// không thêm một dòng mỗi `PERIOD`, mà máy rảnh có thể nằm trên ngưỡng `PRESSURE` hàng giờ (desktop
/// 16-12-2026: áp lực RAM lúc rảnh 0–7%).
#[derive(Debug, Default)]
struct Said {
    missing: bool,
    failed: bool,
}

impl Said {
    /// Có ghi lỗi này không (`missing`: không có kho khoá, còn lại là hỏi lỗi): chỉ lần đầu của mỗi kiểu.
    fn first(&mut self, missing: bool) -> bool {
        let said = if missing { &mut self.missing } else { &mut self.failed };
        !std::mem::replace(said, true)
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
        s.kick(t0, WINDOW);
        assert_eq!(s.wait(t0), Some(Duration::ZERO), "báo thì hỏi ngay");
        s.asked(t0);
        assert_eq!(s.wait(t0), Some(PERIOD));
        // báo lại ngay sau khi vừa hỏi (mở vài app liền nhau): không hỏi dồn
        s.kick(t0 + Duration::from_millis(100), WINDOW);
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
        s.kick(later, WINDOW);
        assert_eq!(s.wait(later), Some(Duration::ZERO));
    }

    #[test]
    fn keeps_asking_while_memory_is_short_and_a_launch_does_not_cut_it_short() {
        let t0 = Instant::now();
        let mut s = Schedule::default();
        assert!(s.pressure(t0), "đợt thiếu RAM đầu tiên");
        assert_eq!(s.wait(t0), Some(Duration::ZERO), "thiếu RAM thì hỏi ngay");
        s.asked(t0);
        // còn thiếu RAM: vẫn đợt cũ, giữ nhịp cũ
        let t1 = t0 + Duration::from_secs(60);
        assert!(!s.pressure(t1));
        // mở app giữa lúc đó: chỉ cần `WINDOW` nhưng không được rút ngắn `PRESSURE_HOLD`
        s.kick(t1 + Duration::from_secs(1), WINDOW);
        let mut now = t0;
        while let Some(wait) = s.wait(now) {
            now += wait;
            s.asked(now);
        }
        assert!(now <= t1 + PRESSURE_HOLD && now + PERIOD > t1 + PRESSURE_HOLD, "{:?}", now - t0);
        // thiếu RAM lại sau khi đã thôi: đợt mới, hỏi ngay
        let later = now + Duration::from_secs(30);
        assert!(s.pressure(later));
        assert_eq!(s.wait(later), Some(Duration::ZERO));
    }

    #[test]
    fn each_kind_of_error_is_logged_once_until_the_keyring_answers() {
        let mut said = Said::default();
        assert!(said.first(false), "lỗi đầu tiên: ghi");
        assert!(!said.first(false), "cùng lỗi ở lần hỏi sau: không ghi");
        assert!(said.first(true), "kiểu lỗi khác: ghi");
        assert!(!said.first(true));
        said = Said::default(); // hỏi được
        assert!(said.first(false), "lỗi sau khi đã hỏi được: ghi lại");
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
