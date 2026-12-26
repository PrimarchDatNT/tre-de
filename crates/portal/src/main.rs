//! `tre-portal`: hộp chọn tệp của phiên TRE, cổng `org.freedesktop.impl.portal.FileChooser` cho
//! xdg-desktop-portal (tên `org.freedesktop.impl.portal.desktop.tre`, D-Bus tự chạy khi cần).
//!
//! Mỗi lời gọi Open / Save / Save Files: chạy `tre-filemanager --file-dialog` (một tiến trình mỗi hộp
//! thoại) nếu máy có bản tre-filemanager có hộp thoại; không có, hay nó lỗi, thì chuyển nguyên lời gọi
//! sang cổng của KDE (không có thì GTK). xdg-desktop-portal không tự đổi sang cổng khác khi cổng
//! được chọn hỏng, nên chính cổng này phải luôn trả lời được: máy chưa cài tre-filemanager (laptop HP)
//! vẫn có hộp chọn tệp của KDE như trước.
//!
//! Frontend đóng yêu cầu (app thoát, hay huỷ hộp thoại) qua `org.freedesktop.impl.portal.Request.Close`
//! ở đường dẫn `handle`: tắt tre-filemanager, hay chuyển Close sang cổng đang giữ hộp thoại.
//!
//! Cùng tên đó còn có cổng `org.freedesktop.impl.portal.Settings` (`settings`): ba khoá chữ cho app GTK
//! khi máy còn chạy desktop khác.

mod mime;
mod picker;
mod settings;
mod spec;

use std::collections::HashMap;

use futures_lite::future;
use zbus::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};

use spec::{Kind, Options};

const NAME: &str = "org.freedesktop.impl.portal.desktop.tre";
const PATH: &str = "/org/freedesktop/portal/desktop";
const FILE_CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.impl.portal.Request";
/// Cổng nhận lời gọi khi không dùng tre-filemanager, theo thứ tự.
const FALLBACKS: &[&str] = &["org.freedesktop.impl.portal.desktop.kde", "org.freedesktop.impl.portal.desktop.gtk"];

/// Mã trả lời của portal: 0 đã chọn, 1 người dùng huỷ, 2 lỗi / bị đóng.
const OK: u32 = 0;
const CANCELLED: u32 = 1;
const OTHER: u32 = 2;

type Reply = (u32, HashMap<String, OwnedValue>);

struct FileChooser;

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    async fn open_file(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
        #[zbus(connection)] conn: &Connection,
    ) -> Reply {
        serve(conn, Kind::OpenFile, handle, app_id, parent_window, title, options).await
    }

    async fn save_file(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
        #[zbus(connection)] conn: &Connection,
    ) -> Reply {
        serve(conn, Kind::SaveFile, handle, app_id, parent_window, title, options).await
    }

    async fn save_files(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
        #[zbus(connection)] conn: &Connection,
    ) -> Reply {
        serve(conn, Kind::SaveFiles, handle, app_id, parent_window, title, options).await
    }
}

/// Đối tượng `Request` của một hộp thoại đang mở: frontend gọi Close thì báo qua kênh.
struct Request {
    close: async_channel::Sender<()>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    async fn close(&self) {
        let _ = self.close.try_send(());
    }
}

async fn serve(conn: &Connection, kind: Kind, handle: OwnedObjectPath, app_id: String, parent: String, title: String, options: Options) -> Reply {
    let (tx, close) = async_channel::bounded(1);
    let server = conn.object_server();
    let registered = server.at(&handle, Request { close: tx }).await.unwrap_or(false);
    let reply = choose(conn, kind, &handle, &app_id, &parent, &title, options, &close).await;
    if registered {
        let _ = server.remove::<Request, _>(&handle).await;
    }
    reply
}

#[allow(clippy::too_many_arguments)]
async fn choose(
    conn: &Connection,
    kind: Kind,
    handle: &ObjectPath<'_>,
    app_id: &str,
    parent: &str,
    title: &str,
    options: Options,
    close: &async_channel::Receiver<()>,
) -> Reply {
    if let Some(exe) = picker::find() {
        let (request, filters) = spec::request(kind, title, parent, &options, mime::system());
        let env = picker::session_env(conn).await;
        match picker::run(&exe, &request, &env, close).await {
            Ok(picker::Outcome::Chosen(answer)) => return (OK, spec::results(answer, &filters)),
            Ok(picker::Outcome::Cancelled) => return (CANCELLED, HashMap::new()),
            Ok(picker::Outcome::Closed) => return (OTHER, HashMap::new()),
            Err(e) => eprintln!("tre-portal: {e}; dùng hộp chọn tệp của KDE"),
        }
    }
    forward(conn, kind, handle, app_id, parent, title, options, close).await
}

/// Chuyển nguyên lời gọi sang cổng khác (KDE, không có thì GTK), cùng `handle`: Close của frontend tới
/// đây thì chuyển tiếp tới cổng đó.
#[allow(clippy::too_many_arguments)]
async fn forward(
    conn: &Connection,
    kind: Kind,
    handle: &ObjectPath<'_>,
    app_id: &str,
    parent: &str,
    title: &str,
    options: Options,
    close: &async_channel::Receiver<()>,
) -> Reply {
    for backend in FALLBACKS {
        let call = async {
            let reply = conn.call_method(Some(*backend), PATH, Some(FILE_CHOOSER), kind.method(), &(handle, app_id, parent, title, &options)).await;
            Some(reply)
        };
        let closed = async {
            if close.recv().await.is_err() {
                future::pending::<()>().await;
            }
            None
        };
        match future::or(call, closed).await {
            None => {
                let _ = conn.call_method(Some(*backend), handle, Some(REQUEST), "Close", &()).await;
                return (OTHER, HashMap::new());
            }
            Some(Ok(msg)) => return msg.body().deserialize::<Reply>().unwrap_or_else(|_| (OTHER, HashMap::new())),
            Some(Err(zbus::Error::MethodError(name, ..))) if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" => continue,
            Some(Err(e)) => {
                eprintln!("tre-portal: {backend} lỗi: {e}");
                return (OTHER, HashMap::new());
            }
        }
    }
    eprintln!("tre-portal: không có tre-filemanager, cũng không có cổng KDE hay GTK để hiện hộp chọn tệp");
    (OTHER, HashMap::new())
}

fn main() {
    let serve = || -> zbus::Result<zbus::blocking::Connection> {
        // Dựng đối tượng trước rồi mới giữ tên, để lời gọi tới ngay sau đó không bị mất.
        zbus::blocking::connection::Builder::session()?.serve_at(PATH, FileChooser)?.serve_at(PATH, settings::Settings)?.name(NAME)?.build()
    };
    match serve() {
        // Kết nối tự phục vụ lời gọi trên luồng của nó (mỗi lời gọi một tác vụ: nhiều hộp thoại cùng lúc).
        // Ở đây chỉ chờ tới khi phải thoát: mất tên (bản khác giành lấy), hay bus đóng (hết phiên), không
        // ở lại chạy không.
        Ok(conn) => {
            let rule = "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameLost'";
            match zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(4)) {
                Ok(mut lost) => {
                    let _ = lost.next();
                }
                Err(e) => {
                    eprintln!("tre-portal: không theo dõi được bus: {e}");
                    loop {
                        std::thread::park();
                    }
                }
            }
        }
        Err(e) => {
            eprintln!("tre-portal: không giữ được tên {NAME} trên D-Bus: {e}");
            std::process::exit(1);
        }
    }
}
