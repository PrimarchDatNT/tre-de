//! Vẽ cửa sổ quản lý tiến trình lên một ảnh bằng CPU. Dùng chung cho bản chạy thật và bản xem
//! trước PNG (--preview). Toạ độ tính bằng pixel logic, nhân `scale` khi vẽ. Bố cục: dòng bộ nhớ
//! trên cùng, đầu cột (bấm để sắp xếp), danh sách tiến trình, nút End task dưới cùng.
//!
//! Chữ trên cửa sổ chỉ dùng ký tự Latin thường: font giao diện là font chung của KDE (ví dụ Noto
//! Sans), không có mũi tên hay tam giác (↑ ↓ ▾ thành ô trống). Dấu cột đang sắp xếp vẽ bằng hình.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use textrender::{Canvas, Renderer, Rgb};
use ui_kit::Painter;
use ui_kit::fonts;
use ui_kit::lucide;
use ui_kit::palette::{accent, on_accent, on_color, DIM, FG, MUTED, RED, SURFACE, TRACK, YELLOW};

use crate::proc::{Mem, Proc};

pub const WIDTH: f32 = 680.0;
pub const HEIGHT: f32 = 520.0;
/// Chiều cao một dòng tiến trình.
pub const ROW_H: f32 = 26.0;
const PAD: f32 = 14.0;
/// Tên tiến trình bắt đầu từ đây (sau cột trạng thái).
const NAME_X: f32 = PAD + 24.0;

/// Sắp xếp danh sách theo cột nào (bấm đầu cột để đổi).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// Dùng nhiều RAM nhất lên đầu (mặc định).
    Ram,
    /// Dùng nhiều CPU nhất lên đầu.
    Cpu,
}

/// Loại câu trên dòng trạng thái (quyết định màu chữ).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Thông báo thường.
    Info,
    /// Cảnh báo, chờ xác nhận.
    Warn,
    /// Không làm được.
    Error,
}

/// Trạng thái nút End task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Ready,
    /// Không có gì để kết thúc (danh sách trống, hay đang chọn chính cửa sổ này).
    Disabled,
    /// Đang chờ bấm lần hai cho tiến trình quan trọng: nút màu đỏ.
    Confirm,
}

/// Chỗ bấm trong cửa sổ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    SortCpu,
    SortRam,
    /// Dòng thứ `n` đang hiện (từ 0).
    Row(usize),
    Kill,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn right(&self) -> f32 {
        self.x + self.w
    }
}

/// Bố cục cho `rows` dòng danh sách.
pub struct Layout {
    /// Đầu cột CPU (bấm sắp xếp theo CPU). Số của cột căn phải theo mép phải của nó.
    pub cpu_head: Rect,
    /// Đầu cột RAM (bấm sắp xếp theo RAM). Số của cột căn phải theo mép phải của nó.
    pub ram_head: Rect,
    pub rows: Vec<Rect>,
    /// Nút End task.
    pub kill: Rect,
    /// Chiều cao cả cửa sổ (đổi theo số dòng cho vừa).
    #[cfg_attr(not(test), allow(dead_code))]
    pub height: f32,
}

/// Số dòng danh sách vừa cửa sổ cao `height` pixel logic.
pub fn rows_for(height: f32) -> usize {
    ((height - 160.0) / ROW_H).floor().max(1.0) as usize
}

pub fn layout(rows: usize) -> Layout {
    let head_y = 78.0;
    let mut rows_v = Vec::with_capacity(rows);
    for i in 0..rows {
        rows_v.push(Rect { x: PAD, y: head_y + i as f32 * ROW_H, w: WIDTH - 2.0 * PAD, h: ROW_H });
    }
    let foot_y = head_y + rows as f32 * ROW_H + 10.0;
    // Cột số cách mép phải của vệt chọn 8 pixel.
    let ram_head = Rect { x: WIDTH - PAD - 8.0 - 62.0, y: 50.0, w: 62.0, h: 26.0 };
    Layout {
        cpu_head: Rect { x: ram_head.x - 6.0 - 62.0, y: 50.0, w: 62.0, h: 26.0 },
        ram_head,
        rows: rows_v,
        kill: Rect { x: WIDTH - PAD - 110.0, y: foot_y, w: 110.0, h: 34.0 },
        height: foot_y + 34.0 + PAD,
    }
}

/// Bấm ở (x, y) trúng gì.
pub fn hit(l: &Layout, x: f32, y: f32) -> Option<Hit> {
    if l.cpu_head.contains(x, y) {
        return Some(Hit::SortCpu);
    }
    if l.ram_head.contains(x, y) {
        return Some(Hit::SortRam);
    }
    if l.kill.contains(x, y) {
        return Some(Hit::Kill);
    }
    l.rows.iter().position(|r| r.contains(x, y)).map(Hit::Row)
}

/// Những gì cần để vẽ một khung hình. `cpu`: %CPU của từng tiến trình (cùng thứ tự `procs`),
/// do `app` tính giữa hai lần đọc /proc.
pub struct View<'a> {
    pub mem: &'a Mem,
    pub procs: &'a [Proc],
    pub cpu: &'a [f32],
    /// Dòng đang chọn (chỉ số trong `procs`); `None`: không có gì được chọn.
    pub sel: Option<usize>,
    /// Dòng đầu tiên đang hiện (cuộn).
    pub scroll: usize,
    pub sort: Sort,
    /// Dòng trạng thái dưới danh sách (kết quả End task, cảnh báo).
    pub status: Option<(&'a str, Tone)>,
    pub button: Button,
}

pub struct Fonts {
    regular: Renderer,
    bold: Renderer,
}

impl Fonts {
    pub fn load() -> Option<Self> {
        let pair = fonts::load_pair((400.0, 700.0), fonts::NERD_LIGHT)?;
        Some(Self { regular: pair.first, bold: pair.second })
    }
}

const KB_PER_GB: f64 = 1024.0 * 1024.0;

fn gib(kb: u64) -> String {
    if kb >= 1024 * 1024 {
        format!("{:.1} GB", kb as f64 / KB_PER_GB)
    } else {
        format!("{} MB", kb / 1024)
    }
}

/// "đã dùng / tổng" chung một đơn vị (theo tổng).
fn used_of(used_kb: u64, total_kb: u64) -> String {
    if total_kb >= 1024 * 1024 {
        format!("{:.1} / {:.1} GB", used_kb as f64 / KB_PER_GB, total_kb as f64 / KB_PER_GB)
    } else {
        format!("{} / {} MB", used_kb / 1024, total_kb / 1024)
    }
}

/// Dòng bộ nhớ trên cùng: đang dùng (tổng trừ phần còn dùng được) / tổng, phần trăm, và swap
/// (máy không có swap thì bỏ). Ví dụ "Memory 7.3 / 7.6 GB (96%) · Swap 8.1 / 15.0 GB".
pub fn mem_label(m: &Mem) -> String {
    let used = m.total_kb.saturating_sub(m.avail_kb);
    let pct = (used * 100).checked_div(m.total_kb).unwrap_or(0);
    let mut s = format!("Memory {} ({pct}%)", used_of(used, m.total_kb));
    if m.swap_total_kb > 0 {
        s += &format!(" · Swap {}", used_of(m.swap_used_kb, m.swap_total_kb));
    }
    s
}

/// Còn dùng được dưới 1/8 bộ nhớ: dòng bộ nhớ tô đỏ.
pub fn mem_low(m: &Mem) -> bool {
    m.avail_kb < m.total_kb / 8
}

fn tone_color(t: Tone) -> Rgb {
    match t {
        Tone::Info => MUTED,
        Tone::Warn => YELLOW,
        Tone::Error => RED,
    }
}

/// Tam giác nhỏ chĩa xuống (dấu cột đang sắp xếp), rộng `w` cao `h`, góc trên bên trái ở (x, y)
/// (pixel logic). Mép mịn: mỗi pixel lấy 4×4 điểm mẫu.
fn triangle_down(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, scale: f32, color: Rgb) {
    const N: u32 = 4;
    let (x0, y0) = ((x * scale).round(), (y * scale).round());
    let (w, h) = ((w * scale).round().max(1.0), (h * scale).round().max(1.0));
    let cx = x0 + w / 2.0;
    let (px0, py0) = (x0.max(0.0) as u32, y0.max(0.0) as u32);
    let (px1, py1) = (((x0 + w).ceil().max(0.0) as u32).min(c.width), ((y0 + h).ceil().max(0.0) as u32).min(c.height));
    for py in py0..py1 {
        for px in px0..px1 {
            let mut hits = 0;
            for sy in 0..N {
                for sx in 0..N {
                    let sxp = px as f32 + (sx as f32 + 0.5) / N as f32;
                    let syp = py as f32 + (sy as f32 + 0.5) / N as f32;
                    // 0 ở cạnh trên (rộng nhất), 1 ở đỉnh dưới.
                    let t = (syp - y0) / h;
                    if (0.0..=1.0).contains(&t) && (sxp - cx).abs() <= w / 2.0 * (1.0 - t) {
                        hits += 1;
                    }
                }
            }
            if hits == 0 {
                continue;
            }
            let a = hits as f32 / (N * N) as f32;
            let o = ((py * c.width + px) * 3) as usize;
            for ch in 0..3 {
                c.pixels[o + ch] = (c.pixels[o + ch] as f32 * (1.0 - a) + color[ch] as f32 * a).round() as u8;
            }
        }
    }
}

/// Đầu cột: chữ căn phải theo mép phải của `head` (thẳng với số bên dưới); cột đang sắp xếp có
/// tam giác chĩa xuống bên trái chữ.
fn column_head(p: &mut Painter, b: &mut Renderer, label: &str, head: Rect, active: bool) {
    let cy = head.y + 12.0;
    let color = if active { accent() } else { MUTED };
    let w = p.measure(b, label, 12.0);
    let x = head.right() - w;
    p.text_mid(b, label, 12.0, x, cy, color);
    if active {
        let scale = p.scale;
        triangle_down(p.canvas, x - 5.0 - 7.0, cy - 2.0, 7.0, 4.0, scale, color);
    }
}

/// Vẽ cửa sổ `width` × `height` pixel logic ở tỉ lệ `scale`. `rows` dòng hiện được, bớt đi nếu
/// danh sách ngắn hơn cửa sổ.
pub fn draw(fonts: &mut Fonts, v: &View, width: u32, height: u32, scale: f32) -> Canvas {
    let rows = rows_for(height as f32);
    let l = layout(rows);
    let mut canvas = Canvas::new((width as f32 * scale).round() as u32, (height as f32 * scale).round() as u32, SURFACE);
    let mut p = Painter::new(&mut canvas, scale);
    let r = &mut fonts.regular;
    let b = &mut fonts.bold;
    let w = width as f32;

    // Dòng bộ nhớ trên cùng: thứ cần thấy ngay lúc máy tràn swap.
    let mem_color = if mem_low(v.mem) { RED } else { FG };
    p.text_mid(b, "Task Manager", 15.0, PAD, 18.0, FG);
    p.right(r, &mem_label(v.mem), 13.0, w - PAD, 18.0, mem_color);
    p.text_mid(r, "Up/Down select · Del end task · F5 refresh · Esc close", 11.5, PAD, 42.0, MUTED);

    // Đầu cột.
    column_head(&mut p, b, "CPU", l.cpu_head, v.sort == Sort::Cpu);
    column_head(&mut p, b, "RAM", l.ram_head, v.sort == Sort::Ram);
    p.text_mid(b, "Name", 12.0, PAD, l.cpu_head.y + 12.0, MUTED);

    // Các dòng tiến trình.
    let shown = v.procs.iter().skip(v.scroll).take(rows);
    for (i, proc) in shown.enumerate() {
        let row = l.rows[i];
        let cy = row.y + row.h / 2.0;
        let sel = v.sel == Some(v.scroll + i);
        if sel {
            p.round_rect(row.x, row.y, row.w, row.h, 6.0, TRACK);
        }
        let state_color = match proc.state {
            'D' => RED,      // chờ đĩa: đúng cái làm máy "đơ đặc"
            'R' => accent(), // đang chạy
            _ => DIM,
        };
        p.text_mid(r, &proc.state.to_string(), 12.0, PAD + 2.0, cy, state_color);
        let name = p.fit(b, &proc.comm, 13.0, l.cpu_head.x - 16.0 - NAME_X);
        let text_color = if sel { FG } else { MUTED };
        p.text_mid(b, &name, 13.0, NAME_X, cy, text_color);
        let cpu = format!("{:.0}%", v.cpu.get(v.scroll + i).copied().unwrap_or(0.0));
        p.right(r, &cpu, 12.0, l.cpu_head.right(), cy, text_color);
        p.right(r, &gib(proc.rss_kb), 12.0, l.ram_head.right(), cy, text_color);
    }
    if v.procs.is_empty() {
        p.text_mid(r, "No processes", 13.0, NAME_X, l.rows[0].y + ROW_H / 2.0, MUTED);
    }

    // Nút End task.
    let (bg, fg) = match v.button {
        Button::Ready => (accent(), on_accent()),
        Button::Disabled => (TRACK, DIM),
        Button::Confirm => (RED, on_color(RED)),
    };
    p.round_rect(l.kill.x, l.kill.y, l.kill.w, l.kill.h, 8.0, bg);
    p.centered(b, lucide::POWER, 14.0, l.kill.x + 22.0, l.kill.y + 17.0, fg);
    p.centered(b, "End task", 12.5, l.kill.x + l.kill.w / 2.0 + 8.0, l.kill.y + 17.0, fg);

    // Bên trái nút: tiến trình đang chọn, dưới nó dòng trạng thái (nếu có).
    let max = l.kill.x - 12.0 - PAD;
    let sel_name = v.sel.and_then(|i| v.procs.get(i)).map(|p| format!("{} (pid {})", p.comm, p.pid)).unwrap_or_default();
    let name_cy = if v.status.is_some() { l.kill.y + 9.0 } else { l.kill.y + 17.0 };
    let sel_name = p.fit(r, &sel_name, 11.5, max);
    p.text_mid(r, &sel_name, 11.5, PAD, name_cy, FG);
    if let Some((text, tone)) = v.status {
        let text = p.fit(r, text, 11.5, max);
        p.text_mid(r, &text, 11.5, PAD, l.kill.y + 26.0, tone_color(tone));
    }
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_find_their_targets() {
        let l = layout(10);
        assert_eq!(hit(&l, l.cpu_head.x + 2.0, l.cpu_head.y + 2.0), Some(Hit::SortCpu));
        assert_eq!(hit(&l, l.ram_head.x + 2.0, l.ram_head.y + 2.0), Some(Hit::SortRam));
        assert_eq!(hit(&l, l.rows[3].x + 5.0, l.rows[3].y + 5.0), Some(Hit::Row(3)));
        assert_eq!(hit(&l, l.kill.x + 5.0, l.kill.y + 5.0), Some(Hit::Kill));
        assert_eq!(hit(&l, 2.0, 2.0), None);
        // khe giữa hai dòng không trúng dòng nào
        assert_eq!(hit(&l, l.rows[0].x + 5.0, l.rows[0].y - 1.0), None);
    }

    #[test]
    fn layout_grows_with_the_row_count() {
        assert_eq!(layout(5).rows.len(), 5);
        assert!(layout(12).height > layout(5).height);
    }

    #[test]
    fn columns_stay_inside_the_window_and_apart() {
        let l = layout(rows_for(HEIGHT));
        assert!(l.cpu_head.right() <= l.ram_head.x, "hai đầu cột không chồng nhau");
        assert!(l.ram_head.right() <= WIDTH - PAD);
        assert!(l.height <= HEIGHT, "vừa cửa sổ cỡ cố định");
    }

    #[test]
    fn memory_numbers_read_naturally() {
        assert_eq!(gib(1024 * 1024 * 4), "4.0 GB");
        assert_eq!(gib(512 * 1024), "512 MB");
        assert_eq!(gib(10 * 1024 * 1024 + 200 * 1024), "10.2 GB");
    }

    #[test]
    fn memory_label_shows_what_is_used() {
        let busy = Mem { total_kb: 8_000_000, avail_kb: 300_000, swap_total_kb: 15_700_000, swap_used_kb: 8_500_000 };
        assert_eq!(mem_label(&busy), "Memory 7.3 / 7.6 GB (96%) · Swap 8.1 / 15.0 GB");
        assert!(mem_low(&busy));
        let idle = Mem { total_kb: 8_000_000, avail_kb: 4_500_000, swap_total_kb: 0, swap_used_kb: 0 };
        assert_eq!(mem_label(&idle), "Memory 3.3 / 7.6 GB (43%)", "không có swap thì bỏ phần swap");
        assert!(!mem_low(&idle));
        let small = Mem { total_kb: 900 * 1024, avail_kb: 100 * 1024, swap_total_kb: 512 * 1024, swap_used_kb: 0 };
        assert_eq!(mem_label(&small), "Memory 800 / 900 MB (88%) · Swap 0 / 512 MB");
        assert_eq!(mem_label(&Mem::default()), "Memory 0 / 0 MB (0%)", "chưa đọc được /proc/meminfo: không chia cho 0");
        assert!(!mem_low(&Mem::default()));
    }

    #[test]
    fn sort_marker_is_a_triangle_pointing_down() {
        let bg = [0, 0, 0];
        let fg = [200, 100, 50];
        let mut c = Canvas::new(20, 20, bg);
        triangle_down(&mut c, 2.0, 2.0, 10.0, 6.0, 1.0, fg);
        let px = |c: &Canvas, x: u32, y: u32| {
            let o = ((y * c.width + x) * 3) as usize;
            [c.pixels[o], c.pixels[o + 1], c.pixels[o + 2]]
        };
        assert_eq!(px(&c, 7, 2), fg, "giữa cạnh trên: đặc");
        assert_eq!(px(&c, 2, 7), bg, "góc dưới trái của khung: trống");
        assert_eq!(px(&c, 11, 7), bg, "góc dưới phải của khung: trống");
        assert!(px(&c, 7, 7)[0] < fg[0] && px(&c, 7, 7)[0] > 0, "đỉnh dưới nhọn: chỉ phủ một phần");
        assert_eq!(px(&c, 7, 9), bg, "không vẽ ra ngoài");
        // Sát mép ảnh: không panic.
        triangle_down(&mut c, 17.0, 17.0, 10.0, 6.0, 1.0, fg);
        triangle_down(&mut c, -5.0, -5.0, 10.0, 6.0, 1.0, fg);
    }

    #[test]
    fn rows_fill_the_window() {
        assert_eq!(rows_for(HEIGHT), 13);
        assert_eq!(rows_for(100.0), 1, "ít nhất một dòng");
    }
}
