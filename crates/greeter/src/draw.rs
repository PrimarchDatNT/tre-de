//! Vẽ màn hình đăng nhập lên một ảnh bằng CPU. Dùng chung cho bản chạy thật và bản xem trước PNG.
//! Toạ độ tính bằng pixel logic, nhân `scale` khi vẽ.
//!
//! Bố cục giống màn khoá, thêm biểu tượng TRE ở trên cùng: đồng hồ lớn và ngày ở giữa, bên dưới là
//! chữ cái đầu của tên trong một vòng tròn, tên người dùng (có nút đổi người khi máy có nhiều tài
//! khoản), ô mật khẩu (mỗi ký tự một chấm), dòng trạng thái. Góc dưới bên trái là phiên sẽ mở (bấm để đổi), góc dưới bên phải là nút
//! khởi động lại và tắt máy (bấm hai lần mới chạy).
//!
//! Nền và màu biểu tượng đổi được trong `/etc/tre/greeter.conf` ([`GreeterLook`]); tô màu biểu tượng thì nó to
//! hơn, cùng khối đăng nhập nằm giữa màn hình.

use textrender::{Canvas, Renderer};
use ui_kit::palette::{accent, DIM, FG, HOVER, MUTED, on_accent, PAGE, RAISE, RED, YELLOW};
use ui_kit::{GreeterLook, Painter, Region, fonts, logo, lucide};

const FIELD_W: f32 = 300.0;
const FIELD_H: f32 = 44.0;
const DOT: f32 = 8.0;
const DOT_PITCH: f32 = 14.0;
const AVATAR: f32 = 64.0;
const LOGO: f32 = 56.0;
/// Từ đáy biểu tượng tới đỉnh khối đồng hồ.
const LOGO_GAP: f32 = 28.0;
/// Biểu tượng khi cấu hình tô màu cho nó.
const BIG_LOGO: f32 = 96.0;
const BIG_LOGO_GAP: f32 = 40.0;
/// Từ đỉnh khối đồng hồ tới đáy ô mật khẩu.
const BLOCK: f32 = 288.0;
/// Chừa dưới ô mật khẩu cho dòng trạng thái và dòng Caps Lock.
const NOTES: f32 = 60.0;
/// Cách mép màn hình của các nút ở hai góc dưới.
const EDGE: f32 = 24.0;
/// Cao của nút phiên và nút nguồn.
const BUTTON: f32 = 36.0;

/// Trạng thái ô mật khẩu.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Chưa gõ gì.
    Idle,
    Typing,
    /// Đang đăng nhập (khi sai, PAM cố ý chờ vài giây), kèm lời PAM nói trong lúc đó nếu có (máy
    /// quét vân tay: "Place your finger on the fingerprint reader").
    Checking(Option<String>),
    /// Gợi ý, chưa làm gì ("Press Enter again to log in without a password").
    Hint(String),
    /// Sai mật khẩu, lần thứ `attempts`, kèm lời PAM nếu có.
    Wrong { attempts: u32, message: Option<String> },
    /// Lỗi khác (greetd, mở phiên, tắt máy…).
    Problem(String),
    /// Đang làm việc khác ("Shutting down…").
    Note(String),
}

/// Việc của nút nguồn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Restart,
    ShutDown,
}

/// Chỗ bấm được.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    PrevUser,
    NextUser,
    Session,
    Power(Power),
}

/// Những gì cần để vẽ một khung hình.
pub struct View<'a> {
    pub time: &'a str,
    pub date: &'a str,
    /// Tên hiện ra của người dùng đang chọn.
    pub name: &'a str,
    /// Máy có nhiều tài khoản: hiện nút đổi người.
    pub many_users: bool,
    /// Tên phiên sẽ mở.
    pub session: &'a str,
    pub many_sessions: bool,
    /// Số ký tự đã gõ. Bản thân mật khẩu không bao giờ đi vào phần vẽ.
    pub typed: usize,
    pub status: &'a Status,
    pub caps_lock: bool,
    /// Chỗ đang rê chuột.
    pub hover: Option<Hit>,
    /// Nút nguồn đang chờ bấm lần hai.
    pub confirm: Option<Power>,
    pub look: GreeterLook,
}

pub struct Fonts {
    light: Renderer,
    regular: Renderer,
    /// Font đơn cách (chữ số và dấu ":" rộng bằng nhau): đồng hồ cần khép dấu ":" lại.
    mono: bool,
}

impl Fonts {
    /// Như màn khoá: font chung của KDE (tài khoản greeter thường không có), không thì Google Sans,
    /// RobotoMono Nerd Font, rồi một font đơn cách thường gặp.
    pub fn load() -> Option<Self> {
        let pair = fonts::load_pair((400.0, 400.0), fonts::NERD_LIGHT)?;
        Some(Self { light: pair.second, regular: pair.first, mono: pair.source.monospaced() })
    }
}

/// Chữ cái đầu (viết hoa) của tên, cho vòng tròn thay ảnh đại diện.
pub fn initial(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

/// Dòng gợi ý phím ở đáy màn hình.
pub fn hint(many_users: bool, many_sessions: bool) -> String {
    let mut s = String::from("Enter to log in");
    if many_users {
        s.push_str(" · Up/Down: user");
    }
    if many_sessions {
        s.push_str(" · F3: session");
    }
    s
}

/// Dòng trạng thái dưới ô mật khẩu và màu của nó.
fn status_line(status: &Status) -> Option<(String, textrender::Rgb)> {
    match status {
        Status::Checking(None) => Some(("Logging in…".into(), MUTED)),
        Status::Checking(Some(text)) => Some((text.clone(), MUTED)),
        Status::Hint(text) => Some((text.clone(), MUTED)),
        Status::Wrong { attempts, message } => {
            let text = message.clone().unwrap_or_else(|| "Wrong password".into());
            Some((if *attempts > 1 { format!("{text} · attempt {attempts}") } else { text }, RED))
        }
        Status::Problem(text) => Some((text.clone(), RED)),
        Status::Note(text) => Some((text.clone(), MUTED)),
        Status::Idle | Status::Typing => None,
    }
}

/// Đỉnh khối đồng hồ, và biểu tượng phía trên nó: đỉnh, cạnh (`None`: màn hình thấp quá thì bỏ, giữ chỗ cho ô
/// mật khẩu) trên màn hình cao `h`. `tinted`: biểu tượng (to nếu đủ chỗ) và khối đăng nhập thành một nhóm nằm
/// giữa màn hình, nhích lên khi dòng trạng thái sắp chạm các nút ở đáy.
fn layout(h: f32, tinted: bool) -> (f32, Option<(f32, f32)>) {
    if tinted {
        for (size, gap) in [(BIG_LOGO, BIG_LOGO_GAP), (LOGO, LOGO_GAP)] {
            let group = size + gap + BLOCK;
            let y = ((h - group) / 2.0).min(h - EDGE - BUTTON - NOTES - group).floor();
            if y >= 16.0 {
                return (y + size + gap, Some((y, size)));
            }
        }
    }
    // Khối giữa cao chừng 360 px, đặt lệch lên trên một chút cho cân mắt.
    let top = (h / 2.0 - 215.0).max(16.0);
    (top, (top >= LOGO + LOGO_GAP + 16.0).then_some((top - LOGO_GAP - LOGO, LOGO)))
}

/// Vẽ màn hình rộng `width` × cao `height` pixel logic ở tỉ lệ `scale`; trả về ảnh và các chỗ bấm
/// được (pixel logic).
pub fn draw(fonts: &mut Fonts, v: &View, width: u32, height: u32, scale: f32) -> (Canvas, Vec<Region<Hit>>) {
    let w_px = (width as f32 * scale).round() as u32;
    let h_px = (height as f32 * scale).round() as u32;
    let mut canvas = Canvas::new(w_px, h_px, v.look.background.unwrap_or(PAGE));
    let mut p = Painter::new(&mut canvas, scale);
    let mut regions = Vec::new();
    let Fonts { light, regular, mono } = fonts;
    let (w, h) = (width as f32, height as f32);
    let cx = w / 2.0;
    let hovered = |hit: Hit| v.hover == Some(hit);

    let (top, logo) = layout(h, v.look.logo.is_some());
    if let Some((y, size)) = logo {
        logo::draw(&mut p, cx - size / 2.0, y, size, v.look.logo);
    }
    let clock_base = top + 64.0;
    p.clock(light, v.time, 88.0, cx, clock_base, *mono, FG);
    let date_base = clock_base + 36.0;
    p.centered_at(regular, v.date, 15.0, cx, date_base, MUTED);

    // Vòng tròn chữ cái đầu.
    let ay = date_base + 34.0;
    p.round_rect(cx - AVATAR / 2.0, ay, AVATAR, AVATAR, AVATAR / 2.0, accent());
    p.centered(regular, &initial(v.name), 28.0, cx, ay + AVATAR / 2.0, on_accent());

    // Tên, hai bên là nút đổi người (máy có nhiều tài khoản).
    let name_cy = ay + AVATAR + 24.0;
    let name = p.fit(regular, v.name, 17.0, FIELD_W - 72.0);
    let name_w = p.measure(regular, &name, 17.0);
    p.centered(regular, &name, 17.0, cx, name_cy, FG);
    if v.many_users {
        for (hit, icon, x) in [
            (Hit::PrevUser, lucide::CHEVRON_LEFT, cx - name_w / 2.0 - 34.0),
            (Hit::NextUser, lucide::CHEVRON_RIGHT, cx + name_w / 2.0 + 6.0),
        ] {
            if hovered(hit) {
                p.round_rect(x, name_cy - 14.0, 28.0, 28.0, 14.0, HOVER);
            }
            p.centered(regular, icon, 15.0, x + 14.0, name_cy, if hovered(hit) { FG } else { DIM });
            regions.push(Region::rect(x, name_cy - 14.0, 28.0, 28.0, hit));
        }
    }

    // Ô mật khẩu.
    let fx = cx - FIELD_W / 2.0;
    let fy = name_cy + 22.0;
    p.round_rect(fx, fy, FIELD_W, FIELD_H, 10.0, RAISE);
    let icon_base = p.mid(regular, 14.0, fy + FIELD_H / 2.0);
    p.text(regular, lucide::LOCK, 14.0, fx + 16.0, icon_base, DIM);
    let checking = matches!(v.status, Status::Checking(_));
    if v.typed == 0 && !checking {
        let base = p.mid(regular, 13.0, fy + FIELD_H / 2.0);
        p.centered_at(regular, "Password", 13.0, cx, base, DIM);
    } else {
        let room = ((FIELD_W - 2.0 * 44.0 + (DOT_PITCH - DOT)) / DOT_PITCH).floor() as usize;
        let n = v.typed.min(room).max(1);
        let total = n as f32 * DOT_PITCH - (DOT_PITCH - DOT);
        let color = if checking { DIM } else { FG };
        let dy = fy + (FIELD_H - DOT) / 2.0;
        for i in 0..n {
            p.round_rect(cx - total / 2.0 + i as f32 * DOT_PITCH, dy, DOT, DOT, DOT / 2.0, color);
        }
    }
    // Vạch dưới ô: xanh khi đang gõ, đỏ khi sai, xám khi đang đăng nhập.
    let line = match v.status {
        Status::Idle | Status::Hint(_) => None,
        Status::Typing => Some(accent()),
        Status::Checking(_) | Status::Note(_) => Some(DIM),
        Status::Wrong { .. } | Status::Problem(_) => Some(RED),
    };
    if let Some(color) = line {
        p.round_rect(fx + 10.0, fy + FIELD_H - 2.0, FIELD_W - 20.0, 2.0, 1.0, color);
    }

    // Dòng trạng thái.
    let mut base = fy + FIELD_H + 28.0;
    if let Some((text, color)) = status_line(v.status) {
        let text = p.fit(regular, &text, 13.0, (w - 2.0 * EDGE).min(560.0));
        p.centered_at(regular, &text, 13.0, cx, base, color);
        base += 22.0;
    }
    if v.caps_lock {
        p.centered_at(regular, "Caps Lock is on", 13.0, cx, base, YELLOW);
    }

    // Góc dưới bên trái: phiên sẽ mở.
    let by = h - EDGE - BUTTON;
    let bcy = by + BUTTON / 2.0;
    let session = p.fit(regular, v.session, 13.0, (w / 2.0 - 2.0 * EDGE - 90.0).max(60.0));
    let icon_w = p.measure(regular, lucide::MONITOR, 14.0);
    let text_w = p.measure(regular, &session, 13.0);
    let arrow_w = if v.many_sessions { 8.0 + p.measure(regular, lucide::CHEVRON_RIGHT, 13.0) } else { 0.0 };
    let pill_w = 14.0 + icon_w + 8.0 + text_w + arrow_w + 16.0;
    let pill_bg = if v.many_sessions && hovered(Hit::Session) { HOVER } else { RAISE };
    p.round_rect(EDGE, by, pill_w, BUTTON, BUTTON / 2.0, pill_bg);
    let mut x = EDGE + 14.0;
    x += p.text_mid(regular, lucide::MONITOR, 14.0, x, bcy, DIM) + 8.0;
    x += p.text_mid(regular, &session, 13.0, x, bcy, FG);
    if v.many_sessions {
        p.text_mid(regular, lucide::CHEVRON_RIGHT, 13.0, x + 8.0, bcy, DIM);
        regions.push(Region::rect(EDGE, by, pill_w, BUTTON, Hit::Session));
    }

    // Góc dưới bên phải: tắt máy, khởi động lại. Bấm một lần thì nút đỏ lên hỏi lại.
    let mut right = w - EDGE;
    for (power, icon, ask) in [(Power::ShutDown, lucide::POWER, "Shut down?"), (Power::Restart, lucide::ROTATE_CW, "Restart?")] {
        let hit = Hit::Power(power);
        let confirming = v.confirm == Some(power);
        let bw = if confirming { 14.0 + p.measure(regular, icon, 14.0) + 8.0 + p.measure(regular, ask, 13.0) + 16.0 } else { BUTTON };
        let bx = right - bw;
        let bg = if confirming { RED } else if hovered(hit) { HOVER } else { RAISE };
        p.round_rect(bx, by, bw, BUTTON, BUTTON / 2.0, bg);
        if confirming {
            let tx = bx + 14.0 + p.text_mid(regular, icon, 14.0, bx + 14.0, bcy, FG) + 8.0;
            p.text_mid(regular, ask, 13.0, tx, bcy, FG);
        } else {
            p.centered(regular, icon, 15.0, bx + BUTTON / 2.0, bcy, if hovered(hit) { FG } else { MUTED });
        }
        regions.push(Region::rect(bx, by, bw, BUTTON, hit));
        right = bx - 8.0;
    }

    // Gợi ý phím, giữa đáy màn hình (màn hình hẹp thì bỏ cho khỏi đè lên các nút).
    let hint = hint(v.many_users, v.many_sessions);
    let hint_w = p.measure(regular, &hint, 12.0);
    if hint_w / 2.0 < cx - (EDGE + pill_w + 16.0) && cx + hint_w / 2.0 < right - 8.0 {
        p.centered(regular, &hint, 12.0, cx, bcy, DIM);
    }
    (canvas, regions)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: GreeterLook = GreeterLook { background: Some([8; 3]), logo: Some([255; 3]) };

    #[test]
    fn default_layout_is_unchanged() {
        assert_eq!(layout(768.0, false), (169.0, Some((85.0, 56.0))));
        assert_eq!(layout(1080.0, false), (325.0, Some((241.0, 56.0))));
        assert_eq!(layout(600.0, false), (85.0, None), "thấp quá thì bỏ biểu tượng");
        assert_eq!(layout(400.0, false), (16.0, None));
    }

    #[test]
    fn tinted_logo_and_login_block_share_the_middle() {
        assert_eq!(layout(768.0, true), (308.0, Some((172.0, 96.0))));
        for h in 400..2200 {
            let h = h as f32;
            let (top, logo) = layout(h, true);
            let Some((y, size)) = logo else {
                assert!(h < 508.0, "cao {h} còn chỗ cho biểu tượng");
                assert_eq!((top, logo), layout(h, false));
                continue;
            };
            assert!(y >= 16.0 && y + size + LOGO_GAP <= top, "cao {h}: biểu tượng chạm đồng hồ");
            assert!(top + BLOCK + NOTES <= h - EDGE - BUTTON, "cao {h}: dòng trạng thái chạm nút ở đáy");
        }
    }

    /// Màn HP (tỉ lệ 1 và 1,5) và màn 1920×1080: nền đúng màu cấu hình, biểu tượng trắng ở giữa, quanh nó trống.
    #[test]
    fn configured_look_on_screen() {
        let Some(mut fonts) = Fonts::load() else {
            eprintln!("Bỏ qua: không có font để vẽ.");
            return;
        };
        let status = Status::Wrong { attempts: 2, message: None };
        let view = View {
            time: "23:48",
            date: "Saturday, December 26",
            name: "datnt",
            many_users: true,
            session: "TRE",
            many_sessions: true,
            typed: 0,
            status: &status,
            caps_lock: true,
            hover: None,
            confirm: None,
            look: DARK,
        };
        for (w, h, scale, want) in [(1366, 768, 1.0, 96.0), (911, 512, 1.5, 56.0), (1920, 1080, 1.0, 96.0), (1280, 720, 1.5, 96.0)] {
            let at = format!("{w}×{h} tỉ lệ {scale}");
            let (canvas, _) = draw(&mut fonts, &view, w, h, scale);
            let px = |x: usize, y: usize| <[u8; 3]>::try_from(&canvas.pixels[(y * canvas.width as usize + x) * 3..][..3]).unwrap();
            let (right, bottom) = (canvas.width as usize - 1, canvas.height as usize - 1);
            assert_eq!([px(0, 0), px(right, 0), px(0, bottom), px(right, bottom)], [[8; 3]; 4], "nền, {at}");

            let (top, logo) = layout(h as f32, true);
            let (y, size) = logo.expect("có biểu tượng");
            assert_eq!(size, want, "{at}");
            // Từ trên xuống: biểu tượng, một khoảng trống, rồi đồng hồ.
            let drawn = |y: usize| (0..=right).filter(|&x| px(x, y) != [8; 3]).collect::<Vec<_>>();
            let first = (0..=bottom).find(|&y| !drawn(y).is_empty()).unwrap();
            assert_eq!(first, (y * scale).round() as usize, "đỉnh biểu tượng, {at}");
            let middle = first + (size * scale / 8.0) as usize;
            let row = drawn(middle);
            assert!((row.len() as f32 - size * scale).abs() <= 2.0, "bề ngang {}, {at}", row.len());
            assert!((row[0] + row[row.len() - 1]).abs_diff(right) <= 2, "không ở giữa: {}…{}, {at}", row[0], row[row.len() - 1]);
            assert_eq!(px(right / 2, middle), [255; 3], "biểu tượng trắng, {at}");
            // Nét chữ số nhô lên trên `top` chừng 1 px.
            let (end, clock) = (((y + size) * scale).ceil() as usize, ((top - 4.0) * scale) as usize);
            assert!((end + 1..clock).all(|y| drawn(y).is_empty()), "biểu tượng dính đồng hồ, {at}");
            assert!(!drawn((clock + (32.0 * scale) as usize).min(bottom)).is_empty(), "đồng hồ, {at}");
        }
    }

    #[test]
    fn initials() {
        assert_eq!(initial("đức Anh"), "Đ");
        assert_eq!(initial("  (khách)"), "K");
        assert_eq!(initial(""), "?");
    }

    #[test]
    fn hints() {
        assert_eq!(hint(false, false), "Enter to log in");
        assert_eq!(hint(true, true), "Enter to log in · Up/Down: user · F3: session");
    }

    #[test]
    fn status_lines() {
        assert_eq!(status_line(&Status::Idle), None);
        assert_eq!(status_line(&Status::Wrong { attempts: 1, message: None }).unwrap().0, "Wrong password");
        assert_eq!(status_line(&Status::Wrong { attempts: 3, message: None }).unwrap().0, "Wrong password · attempt 3");
        let locked = Status::Wrong { attempts: 4, message: Some("The account is locked".into()) };
        assert_eq!(status_line(&locked).unwrap().0, "The account is locked · attempt 4");
        assert_eq!(status_line(&Status::Checking(None)).unwrap().0, "Logging in…");
        let finger = Status::Checking(Some("Place your finger on the fingerprint reader".into()));
        assert_eq!(status_line(&finger).unwrap().0, "Place your finger on the fingerprint reader");
    }
}
