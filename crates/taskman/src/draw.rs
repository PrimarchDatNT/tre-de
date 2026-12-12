//! Vẽ cửa sổ quản lý tiến trình lên một ảnh bằng CPU. Dùng chung cho bản chạy thật và bản xem
//! trước PNG (--preview). Toạ độ tính bằng pixel logic, nhân `scale` khi vẽ. Bố cục: dòng bộ nhớ
//! trên cùng, đầu cột (bấm để sắp xếp), danh sách tiến trình, nút End task dưới cùng.

use textrender::{Canvas, Renderer};
use ui_kit::Painter;
use ui_kit::fonts;
use ui_kit::lucide;
use ui_kit::palette::{accent, on_accent, DIM, FG, MUTED, RED, SURFACE, TRACK};

use crate::proc::{Mem, Proc};

pub const WIDTH: f32 = 680.0;
pub const HEIGHT: f32 = 520.0;
/// Chiều cao một dòng tiến trình.
pub const ROW_H: f32 = 26.0;
const PAD: f32 = 14.0;

/// Sắp xếp danh sách theo cột nào (bấm đầu cột để đổi).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// Dùng nhiều RAM nhất lên đầu (mặc định).
    Ram,
    /// Dùng nhiều CPU nhất lên đầu.
    Cpu,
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
}

/// Bố cục cho `rows` dòng danh sách.
pub struct Layout {
    /// Đầu cột CPU (bấm sắp xếp theo CPU).
    pub cpu_head: Rect,
    /// Đầu cột RAM (bấm sắp xếp theo RAM).
    pub ram_head: Rect,
    pub rows: Vec<Rect>,
    /// Nút End task.
    pub kill: Rect,
    /// Chiều cao cả cửa sổ (đổi theo số dòng cho vừa).
    #[cfg_attr(not(test), allow(dead_code))]
    pub height: f32,
}

pub fn layout(rows: usize) -> Layout {
    let head_y = 78.0;
    let mut rows_v = Vec::with_capacity(rows);
    for i in 0..rows {
        rows_v.push(Rect { x: PAD, y: head_y + i as f32 * ROW_H, w: WIDTH - 2.0 * PAD, h: ROW_H });
    }
    let foot_y = head_y + rows as f32 * ROW_H + 10.0;
    Layout {
        cpu_head: Rect { x: WIDTH - PAD - 150.0, y: 50.0, w: 70.0, h: 26.0 },
        ram_head: Rect { x: WIDTH - PAD - 80.0, y: 50.0, w: 66.0, h: 26.0 },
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
    /// Dòng đang chọn (chỉ số trong `procs`).
    pub sel: usize,
    /// Dòng đầu tiên đang hiện (cuộn).
    pub scroll: usize,
    pub sort: Sort,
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

fn gib(kb: u64) -> String {
    if kb >= 1024 * 1024 {
        format!("{:.1} GB", kb as f32 / 1024.0 / 1024.0)
    } else {
        format!("{} MB", kb / 1024)
    }
}

/// Vẽ cửa sổ `width` × `height` pixel logic ở tỉ lệ `scale`. `rows` dòng hiện được, bớt đi nếu
/// danh sách ngắn hơn cửa sổ.
pub fn draw(fonts: &mut Fonts, v: &View, width: u32, height: u32, scale: f32) -> Canvas {
    let rows = ((height as f32 - 160.0) / ROW_H).floor().max(1.0) as usize;
    let l = layout(rows);
    let mut canvas = Canvas::new((width as f32 * scale).round() as u32, (height as f32 * scale).round() as u32, SURFACE);
    let mut p = Painter::new(&mut canvas, scale);
    let r = &mut fonts.regular;
    let b = &mut fonts.bold;
    let (w, _) = (width as f32, height as f32);

    // Dòng bộ nhớ trên cùng: thứ cần thấy ngay lúc máy tràn swap.
    let ram = format!("RAM {} / {} · Swap {} / {}", gib(v.mem.avail_kb), gib(v.mem.total_kb), gib(v.mem.swap_used_kb), gib(v.mem.swap_total_kb));
    let mem_color = if v.mem.avail_kb < v.mem.total_kb / 8 { RED } else { FG };
    p.text_mid(b, "Task manager", 15.0, PAD, 18.0, FG);
    p.right(r, &ram, 13.0, w - PAD, 18.0, mem_color);
    p.text_mid(r, "↑↓ chọn · Del kết thúc · F5 đọc lại · Esc đóng", 11.5, PAD, 42.0, MUTED);

    // Đầu cột.
    let cpu_label = if v.sort == Sort::Cpu { "▾ CPU" } else { "CPU" };
    let ram_label = if v.sort == Sort::Ram { "▾ RAM" } else { "RAM" };
    p.centered(b, cpu_label, 12.0, l.cpu_head.x + l.cpu_head.w / 2.0, l.cpu_head.y + 12.0, if v.sort == Sort::Cpu { accent() } else { MUTED });
    p.centered(b, ram_label, 12.0, l.ram_head.x + l.ram_head.w / 2.0, l.ram_head.y + 12.0, if v.sort == Sort::Ram { accent() } else { MUTED });
    p.text_mid(b, "Name", 12.0, PAD, l.cpu_head.y + 12.0, MUTED);

    // Các dòng tiến trình.
    let shown = v.procs.iter().skip(v.scroll).take(rows);
    for (i, proc) in shown.enumerate() {
        let row = l.rows[i];
        let cy = row.y + row.h / 2.0;
        let sel = v.scroll + i == v.sel;
        if sel {
            p.round_rect(row.x, row.y, row.w, row.h, 6.0, TRACK);
        }
        let state_color = match proc.state {
            'D' => RED,      // chờ đĩa: đúng cái làm máy "đơ đặc"
            'R' => accent(), // đang chạy
            _ => DIM,
        };
        p.text_mid(r, &proc.state.to_string(), 12.0, PAD + 2.0, cy, state_color);
        let name = p.fit(b, &proc.comm, 13.0, l.ram_head.x - 130.0);
        let name_color = if sel { FG } else { MUTED };
        p.text_mid(b, &name, 13.0, PAD + 24.0, cy, name_color);
        let cpu = format!("{:.0}%", v.cpu.get(v.scroll + i).copied().unwrap_or(0.0));
        p.right(r, &cpu, 12.0, l.cpu_head.x + l.cpu_head.w + 10.0, cy, if sel { FG } else { MUTED });
        let ram = gib(proc.rss_kb);
        p.right(r, &ram, 12.0, l.ram_head.x + l.ram_head.w + 10.0, cy, if sel { FG } else { MUTED });
    }
    if v.procs.is_empty() {
        p.text_mid(r, "Không có tiến trình nào", 13.0, PAD + 24.0, l.rows[0].y + ROW_H / 2.0, MUTED);
    }

    // Nút End task + dòng phím.
    p.round_rect(l.kill.x, l.kill.y, l.kill.w, l.kill.h, 8.0, accent());
    p.centered(b, lucide::POWER, 14.0, l.kill.x + 22.0, l.kill.y + 17.0, on_accent());
    p.centered(b, "End task", 12.5, l.kill.x + l.kill.w / 2.0 + 8.0, l.kill.y + 17.0, on_accent());
    let sel_name = v.procs.get(v.sel).map(|p| format!("{} (pid {})", p.comm, p.pid)).unwrap_or_default();
    p.text_mid(r, &sel_name, 11.5, PAD, l.kill.y + 17.0, FG);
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
    fn memory_numbers_read_naturally() {
        assert_eq!(gib(1024 * 1024 * 4), "4.0 GB");
        assert_eq!(gib(512 * 1024), "512 MB");
        assert_eq!(gib(10 * 1024 * 1024 + 200 * 1024), "10.2 GB");
    }
}
