//! Khoá màn hình khi logind bảo: tín hiệu `Lock` của phiên (`org.freedesktop.login1.Session`) trên
//! system bus. `loginctl lock-session`, công cụ của GNOME / XFCE (xflock4, light-locker-command), hook
//! trước khi ngủ máy… đều khoá màn hình bằng cách này. Nhận được thì làm đúng như Super+L
//! (`Comp::spawn_locker`).
//!
//! Một luồng riêng (zbus blocking) chờ tín hiệu, rồi báo vòng sự kiện chính qua kênh calloop. Chỉ chạy
//! khi compositor chạy thẳng trên phần cứng trong một phiên của logind.

use smithay::reexports::calloop::LoopHandle;
use smithay::reexports::calloop::channel::{self, Event, Sender};
use zbus::blocking::{Connection, MessageIterator};

use crate::state::LoopData;

const LOGIN1: &str = "org.freedesktop.login1";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

/// Việc logind bảo phiên làm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Lock,
}

/// Bắt đầu nghe; mỗi lần logind bảo khoá thì mở màn khoá trên vòng sự kiện chính.
pub fn start(handle: &LoopHandle<'static, LoopData>) {
    let (tx, rx) = channel::channel::<Request>();
    let inserted = handle.insert_source(rx, |event, _, data| {
        if let Event::Msg(Request::Lock) = event {
            eprintln!("logind bảo khoá màn hình (loginctl lock-session…).");
            data.state.spawn_locker();
        }
    });
    if inserted.is_err() {
        eprintln!("Không nghe được logind (lỗi vòng sự kiện): loginctl lock-session sẽ không khoá màn hình.");
        return;
    }
    let spawned = std::thread::Builder::new().name("logind-lock".into()).spawn(move || {
        if let Err(e) = listen(&tx) {
            eprintln!("Không nghe được tín hiệu khoá của logind: {e}");
        }
    });
    if let Err(e) = spawned {
        eprintln!("Không chạy được luồng nghe logind: {e}");
    }
}

/// Tìm phiên của compositor (theo PID, không được thì theo `XDG_SESSION_ID`), rồi chờ tín hiệu của nó.
fn listen(tx: &Sender<Request>) -> zbus::Result<()> {
    let conn = Connection::system()?;
    let session = session_path(&conn)?;
    let rule = match_rule(&session);
    let messages = MessageIterator::for_match_rule(rule.as_str(), &conn, Some(8))?;
    for msg in messages {
        if let Some(request) = request_of(&msg?, &session)
            && tx.send(request).is_err()
        {
            break; // compositor đã thoát
        }
    }
    Ok(())
}

/// Đường dẫn đối tượng phiên của logind chứa tiến trình này.
fn session_path(conn: &Connection) -> zbus::Result<String> {
    let by_pid = conn.call_method(Some(LOGIN1), MANAGER_PATH, Some(MANAGER), "GetSessionByPID", &(std::process::id()));
    let reply = match (by_pid, std::env::var("XDG_SESSION_ID")) {
        (Ok(reply), _) => reply,
        (Err(_), Ok(id)) => conn.call_method(Some(LOGIN1), MANAGER_PATH, Some(MANAGER), "GetSession", &(id.as_str()))?,
        (Err(e), Err(_)) => return Err(e),
    };
    let path: zbus::zvariant::OwnedObjectPath = reply.body().deserialize()?;
    Ok(path.to_string())
}

/// Luật lọc tín hiệu `Lock` của đúng phiên `session`.
fn match_rule(session: &str) -> String {
    format!("type='signal',sender='{LOGIN1}',interface='{SESSION}',member='Lock',path='{session}'")
}

/// Tín hiệu `msg` có phải logind bảo phiên `session` khoá không.
fn request_of(msg: &zbus::Message, session: &str) -> Option<Request> {
    let header = msg.header();
    let ours = header.path().is_some_and(|p| p.as_str() == session);
    let lock = header.interface().is_some_and(|i| i.as_str() == SESSION) && header.member().is_some_and(|m| m.as_str() == "Lock");
    (msg.message_type() == zbus::message::Type::Signal && ours && lock).then_some(Request::Lock)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(path: &str, member: &str) -> zbus::Message {
        zbus::Message::signal(path, SESSION, member).unwrap().build(&()).unwrap()
    }

    #[test]
    fn lock_signal_of_our_session_locks() {
        let ours = "/org/freedesktop/login1/session/_32";
        assert_eq!(request_of(&signal(ours, "Lock"), ours), Some(Request::Lock));
        assert_eq!(request_of(&signal(ours, "Unlock"), ours), None);
        assert_eq!(request_of(&signal("/org/freedesktop/login1/session/_33", "Lock"), ours), None, "phiên khác");
        let rule = match_rule(ours);
        assert!(rule.contains("member='Lock'") && rule.contains(&format!("path='{ours}'")));
    }
}
