//! Đọc trước các file lúc vào phiên (`tre-prefetch`), cho máy có ổ cứng quay.
//!
//! Lần khởi động đầu vào phiên chậm vì đĩa còn nguội: compositor, thanh bar, app tự khởi động, font…
//! mỗi thứ đọc vài chục file rải khắp đĩa, ổ quay mất ~10–20 ms seek cho mỗi lần nhảy. Còn lúc màn đăng
//! nhập chờ gõ mật khẩu thì đĩa rảnh. tre-prefetch ghi lại phiên đã đọc những gì, lần khởi động sau đọc
//! trước các thứ đó trong lúc màn đăng nhập chờ, theo thứ tự trên đĩa (đầu đọc đi một chiều) và ở mức
//! ưu tiên đọc đĩa thấp nhất (không làm chậm việc khác). Vào phiên là mọi thứ đã nằm sẵn trong RAM.
//!
//! ```sh
//! tre-prefetch boot [--now] [--window GIÂY]
//!                        # dịch vụ tre-prefetch.service chạy lúc màn đăng nhập lên: có gói thì đọc trước,
//!                        # cùng lúc ghi lại phiên này và lưu luôn nếu gói đã khác với đĩa (`refresh_reason`);
//!                        # chưa có gói thì ghi; sau đó đọc trước gói của các app hay mở; ổ không quay
//!                        # (SSD) thì không làm gì. --now, --window như `record` (để thử tay)
//! tre-prefetch record [--now] [--window GIÂY]   # ghi tới GIÂY (90) giây sau khi vào phiên
//! tre-prefetch replay    # đọc trước theo gói
//! tre-prefetch apps      # dịch vụ đọc trước theo từng app (tre-prefetch-apps.socket, xem apps.rs)
//! tre-prefetch launch PID APP   # báo dịch vụ đó: app APP vừa mở ở tiến trình PID (compositor tự báo)
//! tre-prefetch status    # xem gói (lúc vào phiên và của từng app) và lần đọc trước gần nhất
//! tre-prefetch forget [APP|--apps]   # xoá gói lúc vào phiên (hay gói của APP, mọi gói app)
//! ```
//!
//! Gói ở /var/lib/tre/prefetch/pack, gói app ở /var/lib/tre/prefetch/apps/APP (chỉ root đọc được: có
//! đường dẫn file trong thư mục nhà).

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod pack;
mod system;
#[cfg(target_os = "linux")]
mod apps;
#[cfg(target_os = "linux")]
mod record;
#[cfg(target_os = "linux")]
mod replay;

use std::time::Duration;
#[cfg(target_os = "linux")]
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};

const STATE_DIR: &str = "/var/lib/tre/prefetch";
const PACK: &str = "/var/lib/tre/prefetch/pack";
const LAST_REPLAY: &str = "/var/lib/tre/prefetch/last-replay";
/// Cỡ gói (byte) ở lần ghi nguội gần nhất, tức lần ghi lúc khởi động mà không đọc trước; 0: chưa có lần
/// nào. Chỉ lần ghi nguội ghi file này, nên lần sửa cuối của nó là lúc ghi nguội.
const COLD_BYTES: &str = "/var/lib/tre/prefetch/cold-bytes";
/// Gói lớn hơn mốc nguội chừng này lần thì ghi lại nguội, không đọc trước. Ghi cùng lúc với đọc trước
/// gói cũ, file đọc bằng `read()` (trang ngoài mọi vùng ánh xạ) không phân biệt được trang phiên đọc với
/// trang do đọc trước nạp (`mincore` thấy cả hai), nên đoạn thừa của gói cũ được ghi lại mãi và gói chỉ
/// phình. Lần ghi nguội cho cỡ thật, làm mốc.
#[cfg(target_os = "linux")]
const COLD_GROWTH: f64 = 1.25;
/// Hai lần ghi nguội cách nhau ít nhất chừng này. Lần ghi nguội là một lần vào phiên chậm (không có đọc
/// trước), mà gói lớn hơn mốc chưa chắc là đoạn thừa: phiên nào mở gì thì gói có đó. Trên lapHP, Hermes
/// (~330 MB) tự chạy ở giây 120, đăng nhập quanh lúc đó thì gói 598–630 MB, đăng nhập ở giây 480 thì 284
/// MB: tới 0.64.11 cứ hai lần bật máy lại một lần không được đọc trước.
#[cfg(target_os = "linux")]
const COLD_EVERY: Duration = Duration::from_secs(7 * 24 * 3600);
/// Gói cũ hơn chừng này thì ghi lại dù vẫn khớp với đĩa (thói quen, app tự khởi động đổi dần).
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Gói của app: lúc đọc trước mà quá chừng này số file, hay số byte của gói, đã đổi (app được cập nhật)
/// thì lần mở sau ghi lại (`replay::Report::too_stale`).
const MAX_STALE: f64 = 0.25;
const WINDOW: Duration = Duration::from_secs(90);
/// Lúc khởi động, giai đoạn này của gói lúc vào phiên (file cần từ 30 giây sau khi vào phiên) được đọc
/// sau gói của các app hay mở: người dùng mở app quen thuộc ngay khi vào phiên (lapHP: Brave ở giây
/// thứ 43 sau khi đăng nhập), còn đĩa quay chỉ đọc được 7–13 MB/s.
const LATE_PHASE: u8 = 3;
const GIVE_UP: Duration = Duration::from_secs(20 * 60);

const USAGE: &str =
    "Cách dùng: tre-prefetch boot [--now] [--window GIÂY] | record [--now] [--window GIÂY] | replay | apps | launch PID APP | status | forget [APP|--apps]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("status" | "forget" | "-h" | "--help")) {
        // Lệnh in ra màn hình: ống bị đóng (`tre-prefetch status | head`) thì thoát lặng lẽ như lệnh
        // shell khác, thay vì panic vì không in được. Các dịch vụ giữ cách mặc định của Rust (bỏ qua
        // SIGPIPE): ghi vào socket đã đóng thì chỉ trả lỗi.
        // An toàn: chỉ đặt lại cách xử lý một tín hiệu, trước khi có luồng nào khác.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    let code = match args.first().map(String::as_str) {
        Some("boot") => boot(&args[1..]),
        Some("record") => record_cmd(&args[1..]),
        Some("replay") => replay_cmd(),
        Some("apps") => apps_cmd(),
        Some("launch") => launch_cmd(&args[1..]),
        Some("status") => status(),
        Some("forget") => forget(&args[1..]),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code);
}

/// Lúc khởi động: không có gói (hay tới lúc ghi nguội lại, `needs_cold_record`) thì ghi nguội; có gói
/// thì đọc trước và ghi lại cùng lúc nếu gói khác đĩa hay cũ (`refresh_reason`), lần ghi ấm đó không
/// đổi mốc nguội. Chạy tay (`--now`) thì máy đã ấm: không lần ghi nào là nguội.
#[cfg(target_os = "linux")]
fn boot(args: &[String]) -> i32 {
    let Some((now, window)) = record_args(args) else { return 2 };
    if !system::root_is_rotational() {
        println!("Ổ chứa / không phải ổ quay: không cần đọc trước.");
        return 0;
    }
    let Some((entries, age)) = load_pack() else {
        let code = run_record(now, window, now);
        preload_favorites();
        return code;
    };
    let pack_bytes: u64 = entries.iter().map(|e| e.bytes()).sum();
    match load_cold() {
        // Gói chưa từng ghi nguội (có từ trước 0.64.2, hay ghi tay): cỡ của nó không làm mốc được. Vẫn đọc
        // trước như thường, tính từ bây giờ đủ `COLD_EVERY` thì ghi nguội một lần.
        None => save_cold_bytes(0),
        Some((cold, since)) if needs_cold_record(pack_bytes, cold, since) => {
            println!(
                "Gói {:.1} MB, mốc ghi nguội {:.1} MB ({} trước): không đọc trước, ghi lại nguội.",
                mb(pack_bytes),
                mb(cold),
                ago(since)
            );
            let code = run_record(now, window, now);
            preload_favorites();
            return code;
        }
        Some(_) => {}
    }
    // Ghi lại phiên này ngay từ bây giờ, cùng lúc đọc trước (trước khi màn hình đăng nhập mở file):
    // gói mà khác với đĩa thì lưu luôn bản ghi này. Trước đây gói cũ chỉ bị xoá, lần khởi động sau mới
    // ghi, mà lần đó không có gì để đọc trước: sau một lần cập nhật máy có hai lần vào phiên chậm (lapHP:
    // thanh bar 3,5 rồi 3,9 giây sau khi compositor chạy; có gói mới thì 1,0 giây).
    let stop = Arc::new(AtomicBool::new(false));
    let opts = record_options(now, window, stop.clone());
    let recorder = std::thread::Builder::new().name("record".into()).spawn(move || {
        set_io_priority(true);
        record::record(&opts)
    });
    if let Err(e) = &recorder {
        println!("Không ghi được cùng lúc với đọc trước: {e}");
    }
    let report = replay_pack(&entries);
    save_last_replay(&report);
    let Ok(recorder) = recorder else { return 0 };
    match refresh_reason(&report, age) {
        None => {
            stop.store(true, Ordering::Relaxed);
            let _ = recorder.join();
            println!("Gói khớp với đĩa: giữ nguyên, không ghi lại.");
            0
        }
        Some(why) => {
            println!("{why}: ghi lại gói ngay lần khởi động này, tới {} giây sau khi vào phiên.", window.as_secs());
            match recorder.join() {
                Ok(Ok(entries)) => save_recording(entries, true),
                Ok(Err(e)) => {
                    println!("{e} Giữ gói cũ.");
                    1
                }
                Err(_) => {
                    println!("Luồng ghi dừng vì lỗi: giữ gói cũ.");
                    1
                }
            }
        }
    }
}

/// Đọc trước theo gói lúc vào phiên: phần của màn hình đăng nhập, phần cần trong 30 giây đầu sau khi
/// vào phiên, gói của các app hay mở, rồi phần còn lại. Thôi khi máy thiếu RAM.
#[cfg(target_os = "linux")]
fn replay_pack(entries: &[pack::Entry]) -> replay::Report {
    let (greeter, rest): (Vec<pack::Entry>, Vec<pack::Entry>) = entries.iter().cloned().partition(|e| e.phase == pack::GREETER);
    let (early, late): (Vec<pack::Entry>, Vec<pack::Entry>) = rest.into_iter().partition(|e| e.phase < LATE_PHASE);
    // Màn hình đăng nhập đang chờ đúng các file này (driver đồ hoạ): đọc ở mức ưu tiên thường như
    // chính nó đọc. Ở mức thấp nhất thì phải nhường đĩa cho các dịch vụ đang khởi động: trên
    // lapHP phần này không làm màn đăng nhập nạp driver nhanh hơn (9,4 giây thành 9,0).
    set_io_priority(false);
    let mut report = replay::replay(&greeter);
    log_replay(Some("màn hình đăng nhập"), &report);
    set_io_priority(true);
    if !report.short_of_memory {
        let part = replay::replay(&early);
        log_replay(Some("tới 30 giây sau khi vào phiên"), &part);
        report.add(part);
    }
    if !report.short_of_memory {
        preload_favorites();
        set_io_priority(true);
        let part = replay::replay(&late);
        log_replay(Some("từ 30 giây sau khi vào phiên"), &part);
        report.add(part);
    }
    report
}

/// Lý do ghi lại gói lúc vào phiên ngay lần khởi động này (`None`: giữ gói): gói đã ghi quá `MAX_AGE`,
/// hay có file đã đổi hoặc không còn. Không chờ tới khi đổi nhiều: chương trình được cập nhật thì chính
/// nó cần đọc lúc vào phiên (tre-desktop trên lapHP: 35 MB, 6% gói, gồm `tre` và `tre-bar`), mà ghi lại
/// không tốn gì thêm vì đang ghi sẵn. Trên lapHP gần như lần khởi động nào cũng có file đổi (cơ sở dữ
/// liệu, file trạng thái), nên gói luôn theo lần vào phiên gần nhất. Gói ghi lúc đĩa đang được đọc trước
/// thì đúng với file ánh xạ (trang không ai chạm tới bị bỏ, record.rs) nhưng file đọc bằng `read()` giữ cả
/// đoạn thừa do đọc trước nạp: nên gói phình quá `COLD_GROWTH` lần mốc nguội thì `boot` ghi nguội thay vì
/// đọc trước, nhiều nhất một lần mỗi `COLD_EVERY`.
#[cfg(target_os = "linux")]
fn refresh_reason(report: &replay::Report, age: Duration) -> Option<String> {
    if age >= MAX_AGE {
        return Some(format!("Gói đã ghi {} trước", ago(age)));
    }
    report.changed().then(|| format!("Gói khác với đĩa ({})", report.stale_text()))
}

/// Sau phần đầu của gói lúc vào phiên (hay sau khi ghi gói): đọc trước gói của các app hay mở
/// (`apps::favorites`), app hay mở nhất trước, vẫn ở mức ưu tiên đọc đĩa thấp nhất. Gói lúc vào phiên chỉ có những gì được đọc trong 90 giây đầu
/// của lần ghi; app mở muộn hơn ở lần đó (Brave mở ở giây 330) thì lần mở sau khi khởi động vẫn đọc
/// nguội cả gói của nó, đúng lúc người dùng chờ. Tổng cộng với gói lúc vào phiên không quá
/// `max_bytes()`; thôi khi RAM không đủ (`replay`).
#[cfg(target_os = "linux")]
fn preload_favorites() {
    let boot: u64 = load_pack().map_or(0, |(entries, _)| entries.iter().map(pack::Entry::bytes).sum());
    let mut budget = max_bytes().saturating_sub(boot);
    for (app, entries, score) in apps::favorites(unix_now()) {
        let n = pack::fitting(&entries, budget);
        if n == 0 {
            println!("{app}: gói lớn hơn phần còn lại ({:.0} MB): không đọc trước lúc khởi động.", mb(budget));
            continue;
        }
        set_io_priority(true);
        let r = replay::replay(&entries[..n]);
        budget = budget.saturating_sub(r.bytes);
        println!(
            "{app} (hay mở, điểm {score:.1}): đọc trước {} file, {:.1} MB trong {:.1} giây.{}",
            r.files,
            mb(r.bytes),
            r.secs,
            r.notes_text()
        );
        if r.short_of_memory {
            break;
        }
    }
}

#[cfg(target_os = "linux")]
fn record_cmd(args: &[String]) -> i32 {
    let Some((now, window)) = record_args(args) else { return 2 };
    // Gọi tay lúc máy đã chạy: bộ nhớ đệm có sẵn nhiều thứ phiên không đọc, cỡ gói không làm mốc được.
    run_record(now, window, true)
}

/// `[--now] [--window GIÂY]` của `boot` và `record`: coi như phiên bắt đầu ngay lúc này, ghi tới chừng
/// này giây sau khi vào phiên. Sai thì báo lỗi, trả về `None`.
#[cfg(target_os = "linux")]
fn record_args(args: &[String]) -> Option<(bool, Duration)> {
    let mut now = false;
    let mut window = WINDOW;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--now" => now = true,
            "--window" => match it.next().and_then(|v| v.parse().ok()) {
                Some(secs) => window = Duration::from_secs(secs),
                None => {
                    eprintln!("--window cần số giây");
                    return None;
                }
            },
            other => {
                eprintln!("Không hiểu tham số: {other}\n{USAGE}");
                return None;
            }
        }
    }
    Some((now, window))
}

#[cfg(target_os = "linux")]
fn replay_cmd() -> i32 {
    match load_pack() {
        Some((entries, _)) => {
            run_replay(&entries);
            0
        }
        None => {
            eprintln!("Chưa có gói đọc trước ({PACK}).");
            1
        }
    }
}

/// Ghi rồi lưu gói. `warm`: xem `save_recording`.
#[cfg(target_os = "linux")]
fn run_record(now: bool, window: Duration, warm: bool) -> i32 {
    set_io_priority(true);
    println!("Ghi lại các file được đọc tới {} giây sau khi vào phiên.", window.as_secs());
    match record::record(&record_options(now, window, Arc::default())) {
        Ok(entries) => save_recording(entries, warm),
        Err(e) => {
            println!("{e}");
            1
        }
    }
}

#[cfg(target_os = "linux")]
fn record_options(now: bool, window: Duration, stop: Arc<AtomicBool>) -> record::Options {
    record::Options { now, window, give_up: GIVE_UP, skip_dir: STATE_DIR.into(), stop }
}

/// Lưu bản ghi thành gói lúc vào phiên (giới hạn ở `max_bytes()`). Không thấy file nào thì không lưu.
/// `warm`: ghi cùng lúc với đọc trước gói cũ, hay gọi tay lúc máy đã chạy: không cập nhật mốc nguội.
#[cfg(target_os = "linux")]
fn save_recording(mut entries: Vec<pack::Entry>, warm: bool) -> i32 {
    if entries.is_empty() {
        println!("Không thấy file nào được đọc: không ghi gói.");
        return 1;
    }
    let before = entries.len();
    pack::cap(&mut entries, max_bytes());
    if entries.len() < before {
        println!("Gói giới hạn ở {} MB: bỏ {} file cần tới muộn nhất.", max_bytes() >> 20, before - entries.len());
    }
    if let Err(e) = save_pack_at(std::path::Path::new(STATE_DIR), std::path::Path::new(PACK), &entries) {
        println!("Không ghi được {PACK}: {e}");
        return 1;
    }
    let bytes: u64 = entries.iter().map(|e| e.bytes()).sum();
    if !warm {
        save_cold_bytes(bytes);
    }
    println!("Đã ghi {} file, {:.1} MB. Lần khởi động sau sẽ đọc trước.", entries.len(), mb(bytes));
    0
}

#[cfg(target_os = "linux")]
fn run_replay(entries: &[pack::Entry]) -> replay::Report {
    set_io_priority(true);
    let r = replay::replay(entries);
    log_replay(None, &r);
    save_last_replay(&r);
    r
}

/// Dòng báo cáo một lần đọc trước gói lúc vào phiên (`part`: phần nào của gói).
#[cfg(target_os = "linux")]
fn log_replay(part: Option<&str>, r: &replay::Report) {
    println!(
        "Đã đọc trước{} {} file, {:.1} MB trong {:.1} giây ({}).{}",
        part.map_or(String::new(), |p| format!(" ({p})")),
        r.files,
        mb(r.bytes),
        r.secs,
        r.stale_text(),
        r.notes_text()
    );
}

/// Ghi lần đọc trước gói lúc vào phiên cho `status`.
#[cfg(target_os = "linux")]
fn save_last_replay(r: &replay::Report) {
    let line = format!("{}\t{}\t{}\t{}\t{}\t{:.2}\n", unix_now(), r.files, r.stale, r.missing, r.bytes, r.secs);
    let _ = std::fs::write(LAST_REPLAY, line);
}

#[cfg(target_os = "linux")]
fn apps_cmd() -> i32 {
    apps::serve()
}

#[cfg(target_os = "linux")]
fn launch_cmd(args: &[String]) -> i32 {
    let (Some(pid), Some(app), None) = (args.first().and_then(|p| p.parse().ok()), args.get(1), args.get(2)) else {
        eprintln!("{USAGE}");
        return 2;
    };
    match apps::send(pid, app) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn boot(_: &[String]) -> i32 {
    eprintln!("tre-prefetch chỉ chạy trên Linux.");
    1
}
#[cfg(not(target_os = "linux"))]
fn record_cmd(_: &[String]) -> i32 {
    boot(&[])
}
#[cfg(not(target_os = "linux"))]
fn replay_cmd() -> i32 {
    boot(&[])
}
#[cfg(not(target_os = "linux"))]
fn apps_cmd() -> i32 {
    boot(&[])
}
#[cfg(not(target_os = "linux"))]
fn launch_cmd(_: &[String]) -> i32 {
    boot(&[])
}

fn status() -> i32 {
    match load_pack() {
        None => println!("Chưa có gói đọc trước: lần khởi động sau (ổ quay) sẽ ghi."),
        Some((entries, age)) => {
            println!("Gói {PACK}, ghi {} trước.", ago(age));
            let names = ["màn hình đăng nhập", "khác, tới 10 giây sau khi vào phiên", "10–30 giây", "30 giây trở đi"];
            for (phase, name) in (0..pack::PHASES).zip(names) {
                let list: Vec<&pack::Entry> = entries.iter().filter(|e| e.phase == phase).collect();
                let bytes: u64 = list.iter().map(|e| e.bytes()).sum();
                println!("  {name}: {} file, {:.1} MB", list.len(), mb(bytes));
            }
            let days = COLD_EVERY.as_secs() / 86400;
            match load_cold() {
                Some((0, since)) => println!("Chưa ghi nguội lần nào: đủ {days} ngày thì ghi (đã {}).", ago(since)),
                Some((cold, since)) => {
                    let total: u64 = entries.iter().map(|e| e.bytes()).sum();
                    println!(
                        "Mốc ghi nguội {:.1} MB, {} trước; gói bằng {:.2} lần (quá {COLD_GROWTH} và đủ {days} ngày thì ghi lại nguội).",
                        mb(cold),
                        ago(since),
                        total as f64 / cold as f64
                    );
                }
                None => {}
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let packs = apps::packs();
        if !packs.is_empty() {
            println!("Gói của từng app ({}):", apps::DIR);
        }
        for (name, entries, age) in packs {
            let bytes: u64 = entries.iter().map(|e| e.bytes()).sum();
            println!("  {name}: {} file, {:.1} MB, ghi {} trước", entries.len(), mb(bytes), ago(age));
        }
        let favorites: Vec<String> =
            apps::favorites(unix_now()).into_iter().map(|(name, _, score)| format!("{name} (điểm {score:.1})")).collect();
        if !favorites.is_empty() {
            println!("Đọc trước lúc khởi động, sau phần đầu của gói lúc vào phiên (app hay mở): {}", favorites.join(", "));
        }
    }
    if let Ok(line) = std::fs::read_to_string(LAST_REPLAY) {
        let f: Vec<&str> = line.trim().split('\t').collect();
        if let [at, files, stale, missing, bytes, secs] = f[..] {
            let age = at.parse::<u64>().ok().map(|t| Duration::from_secs(unix_now().saturating_sub(t)));
            println!(
                "Lần đọc trước gần nhất ({} trước): {files} file, {:.1} MB trong {secs} giây; {stale} file đã đổi, {missing} file không còn.",
                age.map_or("?".into(), ago),
                mb(bytes.parse().unwrap_or(0))
            );
        }
    }
    0
}

/// `forget`: gói lúc vào phiên; `forget APP`: gói của app đó; `forget --apps`: mọi gói app.
fn forget(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        None => {
            let _ = std::fs::remove_file(COLD_BYTES);
            remove(std::path::Path::new(PACK), "Đã xoá gói: lần khởi động sau ghi lại.")
        }
        #[cfg(target_os = "linux")]
        Some("--apps") => {
            let mut code = 0;
            for (name, _, _) in apps::packs() {
                code |= remove(&std::path::Path::new(apps::DIR).join(&name), &format!("Đã xoá gói của {name}."));
            }
            code
        }
        #[cfg(target_os = "linux")]
        Some(app) if apps::valid_app(app) && args.len() == 1 => {
            remove(&std::path::Path::new(apps::DIR).join(app), &format!("Đã xoá gói của {app}: lần mở sau ghi lại."))
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn remove(path: &std::path::Path, done: &str) -> i32 {
    match std::fs::remove_file(path) {
        Ok(()) => {
            println!("{done}");
            0
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("Chưa có gói {}.", path.display());
            0
        }
        Err(e) => {
            eprintln!("Không xoá được {}: {e}", path.display());
            1
        }
    }
}

/// Tới lúc ghi nguội lại: gói `pack_bytes` lớn hơn `COLD_GROWTH` lần mốc `cold` (0, chưa có mốc thật: luôn
/// lớn hơn), và lần ghi nguội trước đã `since`, đủ `COLD_EVERY`.
#[cfg(target_os = "linux")]
fn needs_cold_record(pack_bytes: u64, cold: u64, since: Duration) -> bool {
    since >= COLD_EVERY && pack_bytes as f64 > cold as f64 * COLD_GROWTH
}

/// Mốc nguội (`COLD_BYTES`) và tuổi của nó.
fn load_cold() -> Option<(u64, Duration)> {
    let bytes = std::fs::read_to_string(COLD_BYTES).ok()?.trim().parse().ok()?;
    let since = std::fs::metadata(COLD_BYTES).ok()?.modified().ok()?.elapsed().unwrap_or_default();
    Some((bytes, since))
}

#[cfg(target_os = "linux")]
fn save_cold_bytes(bytes: u64) {
    if let Err(e) = write_private(std::path::Path::new(STATE_DIR), std::path::Path::new(COLD_BYTES), &format!("{bytes}\n")) {
        println!("Không ghi được {COLD_BYTES}: {e}");
    }
}

/// Gói lúc vào phiên và tuổi của nó.
fn load_pack() -> Option<(Vec<pack::Entry>, Duration)> {
    load_pack_at(std::path::Path::new(PACK))
}

/// Gói ở `path` và tuổi của nó.
fn load_pack_at(path: &std::path::Path) -> Option<(Vec<pack::Entry>, Duration)> {
    let text = std::fs::read_to_string(path).ok()?;
    let age = std::fs::metadata(path).ok()?.modified().ok()?.elapsed().unwrap_or_default();
    Some((pack::parse(&text)?, age))
}

/// Ghi gói vào `path` trong thư mục `dir` (ghi ra file tạm `.TÊN.tmp` rồi đổi tên), chỉ root đọc được.
#[cfg(target_os = "linux")]
fn save_pack_at(dir: &std::path::Path, path: &std::path::Path, entries: &[pack::Entry]) -> std::io::Result<()> {
    let note = format!("ghi lúc {} (giây unix)", unix_now());
    write_private(dir, path, &pack::to_text(entries, &note))
}

/// Ghi `text` vào `path` trong thư mục `dir` (ghi ra file tạm `.TÊN.tmp` rồi đổi tên), chỉ root đọc được.
#[cfg(target_os = "linux")]
fn write_private(dir: &std::path::Path, path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    // /var/lib/tre mở như mọi thư mục của systemd, chỉ thư mục của gói là riêng của root.
    if let Some(parent) = std::path::Path::new(STATE_DIR).parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(STATE_DIR)?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.tmp"));
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    std::io::Write::write_all(&mut f, text.as_bytes())?;
    std::fs::rename(&tmp, path)
}

/// Gói lớn nhất: một phần tư RAM, không quá 1,5 GB.
#[cfg(target_os = "linux")]
fn max_bytes() -> u64 {
    // An toàn: chỉ hỏi con số.
    let ram = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) as u64 * libc::sysconf(libc::_SC_PAGESIZE) as u64 };
    (ram / 4).clamp(64 << 20, 1536 << 20)
}

/// Mức ưu tiên đọc đĩa của luồng đang chạy: `idle` thì lớp "idle" (chỉ đọc khi không ai khác cần
/// đĩa: lúc vào phiên, lúc ghi), không thì lớp thường, mức giữa (đọc trước cho app người dùng vừa mở).
#[cfg(target_os = "linux")]
fn set_io_priority(idle: bool) {
    const IOPRIO_WHO_PROCESS: libc::c_long = 1;
    const IOPRIO_IDLE: libc::c_long = 3 << 13;
    const IOPRIO_BEST_EFFORT_4: libc::c_long = (2 << 13) | 4;
    let prio = if idle { IOPRIO_IDLE } else { IOPRIO_BEST_EFFORT_4 };
    // An toàn: chỉ đổi mức ưu tiên đọc đĩa của chính luồng này (who = 0).
    unsafe { libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0 as libc::c_long, prio) };
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 20) as f64
}

fn ago(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..120 => format!("{s} giây"),
        120..7200 => format!("{} phút", s / 60),
        7200..172_800 => format!("{} giờ", s / 3600),
        _ => format!("{} ngày", s / 86400),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_pack_grown_past_the_cold_baseline_is_recorded_cold() {
        assert!(!needs_cold_record(500 << 20, 400 << 20, COLD_EVERY), "đúng 1,25 lần: chưa");
        assert!(needs_cold_record((500 << 20) + 1, 400 << 20, COLD_EVERY));
        assert!(!needs_cold_record(100 << 20, 400 << 20, COLD_EVERY), "gói nhỏ đi: không");
        assert!(needs_cold_record(100 << 20, 0, COLD_EVERY), "chưa có mốc thật: đủ hạn thì ghi nguội một lần");
    }

    #[test]
    fn a_boot_soon_after_a_cold_recording_still_preloads() {
        // lapHP 22-12: ghi nguội 284,2 MB, lần khởi động sau gói 629,9 MB (Hermes chạy trong lúc ghi).
        assert!(!needs_cold_record(630 << 20, 284 << 20, Duration::from_secs(600)));
        assert!(!needs_cold_record(630 << 20, 0, COLD_EVERY - Duration::from_secs(1)));
    }

    #[test]
    fn the_boot_pack_is_rerecorded_at_once_when_it_differs_from_disk_or_is_old() {
        let fresh = Duration::from_secs(3600);
        let same = replay::Report { files: 8000, bytes: 573 << 20, ..Default::default() };
        assert_eq!(refresh_reason(&same, fresh), None);
        // Sau khi cài tre-desktop mới: tre và tre-bar đổi.
        let updated = replay::Report { stale: 2, stale_bytes: 18 << 20, ..Default::default() };
        assert_eq!(refresh_reason(&updated, fresh).as_deref(), Some("Gói khác với đĩa (2 file đã đổi (18.0 MB, vẫn đọc), 0 file không còn)"));
        let gone = replay::Report { missing: 1, skipped_bytes: 4096, ..Default::default() };
        assert!(refresh_reason(&gone, fresh).is_some());
        assert_eq!(refresh_reason(&same, MAX_AGE).as_deref(), Some("Gói đã ghi 30 ngày trước"));
    }
}
