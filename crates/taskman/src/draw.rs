//! Vẽ cửa sổ quản lý tiến trình bằng CPU, theo phần như Compose (xem CLAUDE.md của repo): [`compose`] dựng
//! state thành danh sách [`Part`] (props + vùng, chưa vẽ gì), `ui_kit::retained::Frame` chỉ vẽ lại phần có
//! props đổi hay chỗ rê chuột đổi câu trả lời. Dùng chung cho bản chạy thật và bản xem trước PNG
//! (`--preview`). Toạ độ tính bằng pixel logic.
//!
//! Bố cục, từ trên xuống:
//! - câu kết luận: máy đang chậm vì đâu (xem `sys::verdict`), tô vàng / đỏ khi có chuyện;
//! - năm thẻ CPU, Memory, Swap, Disk, GPU: số lúc này, biểu đồ 60 giây, chi tiết (từng lõi, bộ nhớ
//!   đệm, swap vào / ra, từng ổ, tần số GPU);
//! - ba ô áp lực (PSI) của CPU, bộ nhớ, ổ đĩa: phần thời gian các tác vụ bị chặn chờ thứ đó;
//! - danh sách tiến trình, bấm đầu cột để sắp theo CPU, RAM, Swap, ổ đĩa, GPU;
//! - tiến trình đang chọn, dòng trạng thái và nút End task (Stop Waydroid khi chọn một phần của Waydroid).
//!
//! Dấu cột đang sắp xếp vẽ bằng hình (font giao diện có thể không có mũi tên, tam giác).

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use textrender::{Canvas, Renderer, Rgb};
use ui_kit::fonts;
use ui_kit::lucide;
use ui_kit::palette::{DIM, FG, HOVER, LINE, MUTED, RED, ROW_HOVER, SELECTED, SURFACE, TILE, TRACK, YELLOW, accent, on_accent, on_color};
use ui_kit::retained::{Damage, Node, NodePainter, Rect};

use crate::proc::{Gpu, Row};
use crate::sys::{self, HISTORY, History, Series, Stats, level, pct, rate, size};

pub const WIDTH: f32 = 980.0;
pub const HEIGHT: f32 = 680.0;
/// Chiều cao một dòng tiến trình.
pub const ROW_H: f32 = 26.0;
const PAD: f32 = 14.0;
const GAP: f32 = 10.0;
/// Tên tiến trình bắt đầu từ đây (sau cột trạng thái).
const NAME_X: f32 = PAD + 24.0;

const BANNER: Rect = Rect::new(PAD, 10.0, WIDTH - 2.0 * PAD, 34.0);
const CARD_Y: f32 = 54.0;
const CARD_H: f32 = 128.0;
const PSI_Y: f32 = CARD_Y + CARD_H + GAP;
const PSI_H: f32 = 56.0;
const HEAD_Y: f32 = PSI_Y + PSI_H + 10.0;
const HEAD_H: f32 = 26.0;
const LIST_Y: f32 = HEAD_Y + HEAD_H;
const FOOT_H: f32 = 34.0;
const BUTTON_W: f32 = 150.0;

/// Mép phải của các cột số (thẳng với đầu cột), và bề rộng của chúng.
const GPU_R: f32 = WIDTH - PAD - 8.0;
const GPU_W: f32 = 92.0;
const WRITE_R: f32 = GPU_R - GPU_W - 8.0;
const COL_W: f32 = 70.0;
const READ_R: f32 = WRITE_R - COL_W - 8.0;
const SWAP_R: f32 = READ_R - COL_W - 8.0;
const RAM_R: f32 = SWAP_R - COL_W - 8.0;
const CPU_W: f32 = 54.0;
const CPU_R: f32 = RAM_R - COL_W - 8.0;
/// Tên và chữ phụ kết thúc trước đây.
const NAME_END: f32 = CPU_R - CPU_W - 12.0;

/// Sắp xếp danh sách theo cột nào (bấm đầu cột để đổi). Mọi cột đều giảm dần.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// Dùng nhiều RAM nhất lên đầu (mặc định).
    Ram,
    Cpu,
    /// Nhiều swap nhất (VmSwap).
    Swap,
    /// Đọc + ghi ổ nhiều nhất.
    Disk,
    /// Bận GPU nhất, rồi nhiều bộ nhớ GPU nhất.
    Gpu,
}

/// Loại câu (quyết định màu): thường, đáng chú ý, xấu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Thông báo thường.
    Info,
    /// Cảnh báo, chờ xác nhận.
    Warn,
    /// Không làm được, máy đang tệ.
    Error,
}

/// Trạng thái nút End task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Ready,
    /// Không có gì để kết thúc (danh sách trống, chính cửa sổ này, tiến trình của người khác).
    Disabled,
    /// Đang chờ bấm lần hai cho tiến trình quan trọng: nút màu đỏ.
    Confirm,
}

/// Nút làm gì: kết thúc tiến trình, hay dừng cả Waydroid (xem `kill::Plan`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    EndTask,
    StopWaydroid,
}

/// Chỗ bấm trong cửa sổ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Sort(Sort),
    /// Dòng thứ `n` đang hiện (từ 0).
    Row(usize),
    Kill,
}

/// Những gì cần để dựng một khung hình.
pub struct View<'a> {
    pub stats: &'a Stats,
    pub history: &'a History,
    /// Mọi dòng, đã sắp xếp.
    pub rows: &'a [Row],
    /// Dòng đang chọn (chỉ số trong `rows`); `None`: không có gì được chọn.
    pub sel: Option<usize>,
    /// Dòng đầu tiên đang hiện (cuộn).
    pub scroll: usize,
    pub sort: Sort,
    /// Kết quả lần bấm vừa rồi (kết thúc, cảnh báo); có thì thay cho `hint`.
    pub status: Option<(&'a str, Tone)>,
    /// Câu ngắn về tiến trình đang chọn ("Runs as root…"); không có thì là phím tắt.
    pub hint: Option<&'a str>,
    pub button: Button,
    pub action: Action,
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

/// Số dòng danh sách vừa cửa sổ cao `height` pixel logic.
pub fn rows_for(height: f32) -> usize {
    ((foot_y(height) - 8.0 - LIST_Y) / ROW_H).floor().max(1.0) as usize
}

fn foot_y(height: f32) -> f32 {
    height - PAD - FOOT_H
}

/// Một đường trên biểu đồ: các mẫu (0…1, mới nhất bên phải), màu theo mức.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub values: Vec<f32>,
    pub tone: Tone,
    /// Đường chính (nét đậm, tô đậm) hay đường phụ vẽ nhạt bên dưới (như `some` dưới `full` của PSI).
    pub strong: bool,
}

/// Các ô của một dòng tiến trình, đã định dạng.
#[derive(Clone, Debug, PartialEq)]
pub struct Cells {
    pub state: char,
    pub name: String,
    pub note: String,
    /// CPU, RAM, Swap, Read, Write, GPU. Ô `None`: không đọc được (vẽ "–" mờ).
    pub values: [Option<String>; 6],
}

/// Một phần của cửa sổ: mang mọi thứ hàm vẽ của nó đọc (trừ tỉ lệ, màu nhấn, chỗ rê chuột), vẽ trong
/// vùng của nó (xem `put`).
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// Câu kết luận trên cùng (xem `sys::verdict`).
    Banner(sys::Verdict),
    /// Nền một thẻ.
    Card,
    /// Đầu thẻ: biểu tượng, tên, chi tiết bên phải; số lớn và chữ phụ sau nó.
    CardHead { icon: &'static str, label: &'static str, detail: String, value: String, tone: Option<Tone>, sub: String },
    /// Biểu đồ 60 giây.
    Graph(Vec<Line>),
    /// %CPU từng lõi (cột đứng).
    Cores(Vec<f32>),
    /// Thanh bộ nhớ: phần đang dùng, phần bộ nhớ đệm (tỉ lệ của tổng).
    MemBar { used: f32, cache: f32 },
    /// Một dòng chữ nhỏ ở đáy thẻ.
    Note { text: String, color: Rgb },
    /// Đầu một ô áp lực: tên, số chữ mờ bên phải tên (`some` của bộ nhớ, ổ đĩa), số lớn, chữ phụ.
    PsiHead { label: &'static str, aside: String, value: String, tone: Option<Tone>, sub: String },
    /// Chữ "Name" và số tiến trình.
    NameHead(usize),
    /// Đầu cột bấm để sắp xếp: các chữ (mép phải), cột đang sắp hay không.
    Head { sort: Sort, labels: Vec<(&'static str, f32)>, active: bool },
    /// Dòng thứ `slot` đang hiện; `cells` trống là chỗ trống dưới cuối danh sách (`empty`: danh sách trống).
    Row { slot: usize, cells: Option<Cells>, selected: bool, empty: bool },
    /// Tiến trình đang chọn và dòng dưới nó (kết quả, gợi ý; `tone` `None` là gợi ý mờ).
    Selected { title: String, line: String, tone: Option<Tone> },
    Button { state: Button, action: Action },
}

/// Props của một node: phần và vùng của nó (hàm vẽ đọc cả hai).
pub type Props = (Rect, Part);

/// Cửa sổ đã vẽ: ảnh và các phần trên nó.
pub type Drawn = ui_kit::retained::Frame<Props, Hit>;

fn put(c: &mut Vec<Node<Props>>, x: f32, y: f32, w: f32, h: f32, part: Part) {
    let rect = Rect::new(x, y, w, h);
    c.push(Node { rect, props: (rect, part) });
}

fn card_w() -> f32 {
    (WIDTH - 2.0 * PAD - 4.0 * GAP) / 5.0
}

fn psi_w() -> f32 {
    (WIDTH - 2.0 * PAD - 2.0 * GAP) / 3.0
}

/// Mẫu của `s` chia cho `max` (kẹp 0…1).
fn norm(s: &Series, max: f32) -> Vec<f32> {
    s.iter().map(|v| if max > 0.0 { (v / max).clamp(0.0, 1.0) } else { 0.0 }).collect()
}

fn line(s: &Series, max: f32, tone: Tone) -> Line {
    Line { values: norm(s, max), tone, strong: true }
}

/// Thẻ thứ `i` (0…4): nền, đầu, biểu đồ, rồi các phần ở đáy.
#[allow(clippy::too_many_arguments)]
fn card(c: &mut Vec<Node<Props>>, i: usize, head: Part, graph: Vec<Line>, foot: Vec<Part>) {
    let w = card_w();
    let x = PAD + i as f32 * (w + GAP);
    put(c, x, CARD_Y, w, CARD_H, Part::Card);
    put(c, x, CARD_Y, w, 54.0, head);
    put(c, x + 12.0, CARD_Y + 58.0, w - 24.0, 34.0, Part::Graph(graph));
    let mut y = CARD_Y + 96.0;
    for part in foot {
        let h = match part {
            Part::Cores(_) => 26.0,
            Part::MemBar { .. } => 10.0,
            _ => 14.0,
        };
        put(c, x + 12.0, y, w - 24.0, h, part);
        y += h;
    }
}

fn note(text: impl Into<String>) -> Part {
    Part::Note { text: text.into(), color: MUTED }
}

fn cpu_card(c: &mut Vec<Node<Props>>, s: &Stats, h: &History) {
    let busy = s.cpu.map(|x| x.0);
    let tone = busy.map(|b| level(b, 70.0, 90.0));
    let sub = match (s.cpu, s.load) {
        (Some((_, iowait)), _) if iowait >= 5.0 => format!("iowait {iowait:.0}%"),
        (_, Some(load)) => format!("load {load:.1}"),
        _ => String::new(),
    };
    let head = Part::CardHead {
        icon: lucide::CPU,
        label: "CPU",
        detail: format!("{} threads", s.threads),
        value: busy.map_or("–".into(), |b| format!("{b:.0}%")),
        tone: tone.filter(|t| *t != Tone::Info),
        sub,
    };
    card(c, 0, head, vec![line(&h.cpu, 100.0, tone.unwrap_or(Tone::Info))], vec![Part::Cores(s.cores.clone())]);
}

fn mem_card(c: &mut Vec<Node<Props>>, s: &Stats, h: &History) {
    let m = &s.mem;
    let used = m.total_kb.saturating_sub(m.avail_kb);
    let tone = if m.avail_kb < m.total_kb / 8 {
        Tone::Error
    } else if m.avail_kb < m.total_kb / 4 {
        Tone::Warn
    } else {
        Tone::Info
    };
    let frac = |kb: u64| if m.total_kb == 0 { 0.0 } else { (kb as f64 / m.total_kb as f64) as f32 };
    let head = Part::CardHead {
        icon: lucide::MEMORY_STICK,
        label: "Memory",
        detail: format!("of {}", size(m.total_kb)),
        value: size(used),
        tone: Some(tone).filter(|t| *t != Tone::Info),
        sub: format!("{:.0}%", pct(used, m.total_kb)),
    };
    let foot = vec![
        Part::MemBar { used: frac(used), cache: frac(m.avail_kb.saturating_sub(m.free_kb)) },
        note(format!("avail {} · cache {}", size(m.avail_kb), size(m.cache_kb))),
    ];
    card(c, 1, head, vec![line(&h.mem, 100.0, tone)], foot);
}

fn swap_card(c: &mut Vec<Node<Props>>, s: &Stats, h: &History) {
    let m = &s.mem;
    if m.swap_total_kb == 0 {
        let head = Part::CardHead { icon: lucide::LAYERS_2, label: "Swap", detail: String::new(), value: "Off".into(), tone: None, sub: String::new() };
        card(c, 2, head, Vec::new(), vec![note("No swap on this machine"), note("")]);
        return;
    }
    let io = s.swap_io.map(|(i, o)| i + o);
    let mb = 1024.0 * 1024.0;
    let tone = match io {
        Some(v) if v >= 10.0 * mb => Tone::Error,
        Some(v) if v >= mb => Tone::Warn,
        _ if m.swap_used_kb * 2 >= m.swap_total_kb => Tone::Warn,
        _ => Tone::Info,
    };
    let head = Part::CardHead {
        icon: lucide::LAYERS_2,
        label: "Swap",
        detail: format!("of {}", size(m.swap_total_kb)),
        value: size(m.swap_used_kb),
        tone: Some(tone).filter(|t| *t != Tone::Info),
        sub: format!("{:.0}%", pct(m.swap_used_kb, m.swap_total_kb)),
    };
    // Trục của biểu đồ: lớn nhất trong 60 giây, ít nhất 1 MB/s (không thì vài KB/s đã kín biểu đồ).
    let max = h.swap_io.iter().copied().fold(mb as f32, f32::max);
    let traffic = s.swap_io.map_or("in – · out –".into(), |(i, o)| format!("in {} · out {}", rate(i), rate(o)));
    let top = s.top_swap.as_ref().map_or(String::new(), |(name, kb)| format!("most: {name} {}", size(*kb)));
    card(c, 2, head, vec![line(&h.swap_io, max, tone)], vec![note(traffic), note(top)]);
}

fn disk_card(c: &mut Vec<Node<Props>>, s: &Stats, h: &History) {
    let Some(d) = s.busiest() else {
        let head = Part::CardHead { icon: lucide::HARD_DRIVE, label: "Disk", detail: String::new(), value: "–".into(), tone: None, sub: String::new() };
        card(c, 3, head, Vec::new(), vec![note("Measuring..."), note("")]);
        return;
    };
    let tone = level(d.busy, 60.0, 90.0);
    let head = Part::CardHead {
        icon: lucide::HARD_DRIVE,
        label: "Disk",
        detail: format!("{}{}", d.name, if d.rotational { " · HDD" } else { "" }),
        value: format!("{:.0}%", d.busy),
        tone: Some(tone).filter(|t| *t != Tone::Info),
        sub: "busy".into(),
    };
    let (r, w) = s.disk_total();
    let second = if s.disks.len() > 1 {
        s.disks.iter().map(|d| format!("{} {:.0}%", d.name, d.busy)).collect::<Vec<_>>().join(" · ")
    } else {
        s.majflt.map_or(String::new(), |f| format!("{f:.0} page-ins/s"))
    };
    card(c, 3, head, vec![line(&h.disk, 100.0, tone)], vec![note(format!("read {} · write {}", rate(r), rate(w))), note(second)]);
}

fn gpu_card(c: &mut Vec<Node<Props>>, s: &Stats, h: &History) {
    let g = &s.gpu;
    let tone = g.active.map_or(Tone::Info, |a| level(a, 80.0, 95.0));
    let head = Part::CardHead {
        icon: lucide::GPU,
        label: "GPU",
        detail: g.driver.clone().unwrap_or_default(),
        value: g.active.map_or("n/a".into(), |a| format!("{a:.0}%")),
        tone: Some(tone).filter(|t| *t != Tone::Info),
        sub: if g.active.is_some() { "active".into() } else { String::new() },
    };
    let freq = match (g.mhz, &g.driver) {
        (Some((cur, max)), _) => format!("{cur} / {max} MHz"),
        (None, None) => "No GPU found".into(),
        (None, Some(_)) if g.active.is_none() => "Driver gives no usage counters".into(),
        (None, Some(_)) => String::new(),
    };
    let mem = match (g.vram, g.apps_kb) {
        (Some((used, total)), _) => format!("VRAM {} / {}", size(used), size(total)),
        (None, Some(kb)) => format!("{} in your apps", size(kb)),
        (None, None) => "app memory: not readable".into(),
    };
    card(c, 4, head, vec![line(&h.gpu, 100.0, tone)], vec![note(freq), note(mem)]);
}

/// Ba ô áp lực (PSI): phần trăm thời gian 10 giây qua có tác vụ bị chặn chờ CPU, bộ nhớ, ổ đĩa.
fn psi_row(c: &mut Vec<Node<Props>>, s: &Stats, h: &History) {
    let w = psi_w();
    // (tên, (số lớn, some) lúc này, ngưỡng vàng / đỏ, đường chính, đường phụ)
    type Cell<'a> = (&'static str, Option<(f32, f32)>, (f32, f32), &'a Series, &'a Series);
    let cells: [Cell; 3] = [
        ("CPU stall", s.psi.map(|p| (p.cpu.some, p.cpu.some)), (20.0, 50.0), &h.cpu_some, &h.cpu_some),
        ("Memory stall", s.psi.map(|p| (p.memory.full, p.memory.some)), (5.0, 10.0), &h.mem_full, &h.mem_some),
        ("Disk I/O stall", s.psi.map(|p| (p.io.full, p.io.some)), (10.0, 20.0), &h.io_full, &h.io_some),
    ];
    for (i, (label, now, (warn, bad), strong, light)) in cells.into_iter().enumerate() {
        let x = PAD + i as f32 * (w + GAP);
        put(c, x, PSI_Y, w, PSI_H, Part::Card);
        let (value, tone, aside, sub) = match now {
            None => ("n/a".into(), None, String::new(), "kernel has no PSI".into()),
            Some((v, _)) if i == 0 => (format!("{v:.0}%"), Some(level(v, warn, bad)), String::new(), "waiting for a CPU".into()),
            Some((full, some)) => (format!("{full:.0}%"), Some(level(full, warn, bad)), format!("some {some:.0}%"), "every app stalled".into()),
        };
        let tone_now = tone.unwrap_or(Tone::Info);
        let gw = 100.0;
        put(c, x, PSI_Y, w - gw - 18.0, PSI_H, Part::PsiHead { label, aside, value, tone: tone.filter(|t| *t != Tone::Info), sub });
        let mut lines = vec![line(strong, 100.0, tone_now)];
        if i > 0 {
            lines.insert(0, Line { strong: false, ..line(light, 100.0, tone_now) });
        }
        put(c, x + w - gw - 12.0, PSI_Y + 9.0, gw, PSI_H - 18.0, Part::Graph(lines));
    }
}

/// %CPU: một chữ số lẻ dưới 10% (thấy được tiến trình 0,3%), số tròn từ 10%.
fn cpu_text(v: f32) -> String {
    if v < 9.95 { format!("{v:.1}%") } else { format!("{v:.0}%") }
}

/// Các ô của một dòng.
fn cells(r: &Row) -> Cells {
    let p = &r.proc;
    let blank = |show: bool, text: String| if show { text } else { String::new() };
    let io = |v: Option<f64>| v.map(|b| blank(b >= 512.0, rate(b)));
    // Client GPU không giữ gì (renderer của Brave mở /dev/dri mà không vẽ) thì để trống.
    let gpu = Some(match r.gpu {
        Some(Gpu { busy: Some(b), mem_kb }) if b >= 0.5 => format!("{b:.0}% · {}", size(mem_kb)),
        Some(Gpu { mem_kb, .. }) if mem_kb >= 1024 => size(mem_kb),
        _ => String::new(),
    });
    Cells {
        state: p.state,
        name: p.comm.clone(),
        note: p.note.clone(),
        values: [
            Some(cpu_text(r.cpu)),
            Some(size(p.rss_kb)),
            Some(blank(p.swap_kb > 0, size(p.swap_kb))),
            io(r.io.map(|x| x.0)),
            io(r.io.map(|x| x.1)),
            gpu,
        ],
    }
}

/// Dựng cửa sổ cao `height` từ state thành danh sách phần (chưa vẽ gì). Số phần không đổi theo dữ
/// liệu (dòng trống vẫn là một phần), để `Frame` so được theo vị trí.
pub fn compose(v: &View, height: f32) -> Vec<Node<Props>> {
    let mut c = Vec::with_capacity(64);
    put(&mut c, BANNER.x, BANNER.y, BANNER.w, BANNER.h, Part::Banner(sys::verdict(v.stats)));

    cpu_card(&mut c, v.stats, v.history);
    mem_card(&mut c, v.stats, v.history);
    swap_card(&mut c, v.stats, v.history);
    disk_card(&mut c, v.stats, v.history);
    gpu_card(&mut c, v.stats, v.history);
    psi_row(&mut c, v.stats, v.history);

    // Đầu cột. Vùng của chữ "Name" tới đầu cột CPU.
    put(&mut c, PAD, HEAD_Y, NAME_END - PAD, HEAD_H, Part::NameHead(v.rows.len()));
    // (cột, các chữ và mép phải của chúng, mép trái, mép phải)
    type HeadCell = (Sort, Vec<(&'static str, f32)>, f32, f32);
    let heads: [HeadCell; 5] = [
        (Sort::Cpu, vec![("CPU", CPU_R)], CPU_R - CPU_W, CPU_R),
        (Sort::Ram, vec![("RAM", RAM_R)], RAM_R - COL_W, RAM_R),
        (Sort::Swap, vec![("Swap", SWAP_R)], SWAP_R - COL_W, SWAP_R),
        (Sort::Disk, vec![("Read", READ_R), ("Write", WRITE_R)], READ_R - COL_W, WRITE_R),
        (Sort::Gpu, vec![("GPU", GPU_R)], GPU_R - GPU_W, GPU_R),
    ];
    for (sort, labels, x0, x1) in heads {
        // Vùng gồm cả tam giác bên trái chữ và nền khi rê chuột.
        put(&mut c, x0 - 4.0, HEAD_Y, x1 - x0 + 12.0, HEAD_H, Part::Head { sort, labels, active: v.sort == sort });
    }

    // Các dòng: luôn đủ số dòng vừa cửa sổ.
    let rows = rows_for(height);
    for slot in 0..rows {
        let i = v.scroll + slot;
        let cells = v.rows.get(i).map(cells);
        let empty = slot == 0 && v.rows.is_empty();
        put(&mut c, PAD, LIST_Y + slot as f32 * ROW_H, WIDTH - 2.0 * PAD, ROW_H, Part::Row { slot, cells, selected: v.sel == Some(i), empty });
    }

    // Đáy: tiến trình đang chọn, dòng trạng thái / gợi ý, nút.
    let fy = foot_y(height);
    let title = v.sel.and_then(|i| v.rows.get(i)).map(|r| format!("{} (pid {})", r.proc.comm, r.proc.pid)).unwrap_or_default();
    let (line, tone) = match (v.status, v.hint) {
        (Some((text, tone)), _) => (text.to_string(), Some(tone)),
        (None, Some(hint)) => (hint.to_string(), None),
        (None, None) => ("Del end task · F5 refresh · Esc close · click a column to sort".into(), None),
    };
    put(&mut c, PAD, fy, WIDTH - 2.0 * PAD - BUTTON_W - 12.0, FOOT_H, Part::Selected { title, line, tone });
    put(&mut c, WIDTH - PAD - BUTTON_W, fy, BUTTON_W, FOOT_H, Part::Button { state: v.button, action: v.action });
    c
}

fn tone_color(t: Tone) -> Rgb {
    match t {
        Tone::Info => accent(),
        Tone::Warn => YELLOW,
        Tone::Error => RED,
    }
}

/// Màu chữ của dòng trạng thái.
fn status_color(t: Tone) -> Rgb {
    match t {
        Tone::Info => MUTED,
        Tone::Warn => YELLOW,
        Tone::Error => RED,
    }
}

/// `a` phủ lên `b` với độ đậm `t` (0…1).
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 * t + b[i] as f32 * (1.0 - t)).round() as u8)
}

/// Tam giác nhỏ chĩa xuống (dấu cột đang sắp xếp), rộng `w` cao `h`, góc trên bên trái ở (x, y).
fn triangle_down(p: &mut NodePainter<Hit>, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
    p.polygon(&[(x, y, 0.0), (x + w, y, 0.0), (x + w / 2.0, y + h, 0.0)], color);
}

/// Biểu đồ trong `r`: mẫu mới nhất ở mép phải, [`HISTORY`] mẫu kín bề rộng; đường phụ tô nhạt trước.
fn graph(p: &mut NodePainter<Hit>, r: Rect, lines: &[Line]) {
    const T: f32 = 1.5;
    p.round_rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, LINE);
    let dx = r.w / (HISTORY - 1) as f32;
    let (top, bottom) = (r.y + 1.0, r.y + r.h - 1.0);
    for l in lines {
        let n = l.values.len();
        if n < 2 {
            continue;
        }
        let x0 = r.x + r.w - (n - 1) as f32 * dx;
        let pts: Vec<(f32, f32)> = l.values.iter().enumerate().map(|(i, v)| (x0 + i as f32 * dx, top + (1.0 - v) * (bottom - top - T))).collect();
        let color = tone_color(l.tone);
        let fill = mix(color, TILE, if l.strong { 0.32 } else { 0.14 });
        let mut area: Vec<(f32, f32, f32)> = pts.iter().map(|&(x, y)| (x, y, 0.0)).collect();
        area.push((r.x + r.w, bottom, 0.0));
        area.push((x0, bottom, 0.0));
        p.polygon(&area, fill);
        if l.strong {
            let mut band: Vec<(f32, f32, f32)> = pts.iter().map(|&(x, y)| (x, y, 0.0)).collect();
            band.extend(pts.iter().rev().map(|&(x, y)| (x, y + T, 0.0)));
            p.polygon(&band, color);
        }
    }
}

/// %CPU từng lõi: mỗi lõi một cột đứng, tô từ đáy.
fn cores(p: &mut NodePainter<Hit>, r: Rect, values: &[f32]) {
    let n = values.len();
    if n == 0 {
        return;
    }
    let gap = if n > 16 { 1.0 } else { 2.0 };
    let w = ((r.w - gap * (n - 1) as f32) / n as f32).max(1.0);
    let (y, h) = (r.y + 4.0, r.h - 6.0);
    for (i, v) in values.iter().enumerate() {
        let x = r.x + i as f32 * (w + gap);
        p.round_rect(x, y, w, h, 2.0, TRACK);
        let fill = h * (v / 100.0).clamp(0.0, 1.0);
        if fill >= 0.5 {
            p.round_rect(x, y + h - fill, w, fill, 2.0, tone_color(level(*v, 70.0, 90.0)));
        }
    }
}

fn draw_part(fonts: &mut Fonts, p: &mut NodePainter<Hit>, (rect, part): &Props) {
    let rect = *rect;
    let r = &mut fonts.regular;
    let b = &mut fonts.bold;
    let Rect { x, y, w, h } = rect;
    match part {
        Part::Banner(sys::Verdict { tone, head, detail }) => {
            let bg = match tone {
                Tone::Info => TILE,
                Tone::Warn => mix(YELLOW, SURFACE, 0.16),
                Tone::Error => mix(RED, SURFACE, 0.22),
            };
            p.round_rect(x, y, w, h, 10.0, bg);
            let (icon, color) = match tone {
                Tone::Info => (lucide::CHECK_CIRCLE, accent()),
                t => (lucide::ALERT_TRIANGLE, status_color(*t)),
            };
            let cy = y + h / 2.0;
            p.centered(r, icon, 16.0, x + 20.0, cy, color);
            let head = p.fit(b, head, 13.0, w - 50.0);
            let hw = p.text_mid(b, &head, 13.0, x + 36.0, cy, FG);
            let room = w - 50.0 - hw - 14.0;
            if !detail.is_empty() && room > 40.0 {
                let detail = p.fit(r, detail, 12.5, room);
                p.text_mid(r, &detail, 12.5, x + 36.0 + hw + 10.0, cy, FG);
            }
        }
        Part::Card => p.round_rect(x, y, w, h, 12.0, TILE),
        Part::CardHead { icon, label, detail, value, tone, sub } => {
            p.centered(r, icon, 14.0, x + 19.0, y + 16.0, MUTED);
            p.text_mid(b, label, 12.0, x + 31.0, y + 16.0, MUTED);
            let detail = p.fit(r, detail, 11.0, w - 100.0);
            p.right(r, &detail, 11.0, x + w - 12.0, y + 16.0, DIM);
            let color = tone.map_or(FG, status_color);
            let vw = p.text_mid(b, value, 20.0, x + 12.0, y + 41.0, color);
            let sub = p.fit(r, sub, 11.5, w - 30.0 - vw);
            p.text_mid(r, &sub, 11.5, x + 18.0 + vw, y + 43.0, MUTED);
        }
        Part::Graph(lines) => graph(p, rect, lines),
        Part::Cores(values) => cores(p, rect, values),
        Part::MemBar { used, cache } => {
            let (by, bh) = (y + 2.0, 6.0);
            p.round_rect(x, by, w, bh, 3.0, TRACK);
            let cache_w = w * (used + cache).clamp(0.0, 1.0);
            if cache_w >= 1.0 {
                p.round_rect(x, by, cache_w, bh, 3.0, mix(accent(), TILE, 0.4));
            }
            let used_w = w * used.clamp(0.0, 1.0);
            if used_w >= 1.0 {
                p.round_rect(x, by, used_w, bh, 3.0, accent());
            }
        }
        Part::Note { text, color } => {
            let text = p.fit(r, text, 11.0, w);
            p.text_mid(r, &text, 11.0, x, y + h / 2.0, *color);
        }
        Part::PsiHead { label, aside, value, tone, sub } => {
            p.centered(r, lucide::GAUGE, 14.0, x + 19.0, y + 15.0, MUTED);
            p.text_mid(b, label, 12.0, x + 31.0, y + 15.0, MUTED);
            p.right(r, aside, 11.0, x + w - 6.0, y + 15.0, DIM);
            let color = tone.map_or(FG, status_color);
            let vw = p.text_mid(b, value, 17.0, x + 12.0, y + 38.0, color);
            let sub = p.fit(r, sub, 11.5, w - 24.0 - vw);
            p.text_mid(r, &sub, 11.5, x + 18.0 + vw, y + 39.0, MUTED);
        }
        Part::NameHead(count) => {
            let nw = p.text_mid(b, "Name", 12.0, NAME_X, y + h / 2.0, MUTED);
            p.text_mid(r, &format!("{count} processes"), 11.0, NAME_X + nw + 8.0, y + h / 2.0, DIM);
        }
        Part::Head { sort, labels, active } => {
            let hovered = p.hovered(Hit::Sort(*sort));
            if hovered {
                p.round_rect(x, y + 2.0, w, h - 4.0, 6.0, HOVER);
            }
            let color = if *active { accent() } else if hovered { FG } else { MUTED };
            let cy = y + h / 2.0;
            let mut first_x = f32::MAX;
            for (label, right) in labels {
                let lw = p.measure(b, label, 12.0);
                p.text_mid(b, label, 12.0, right - lw, cy, color);
                first_x = first_x.min(right - lw);
            }
            if *active {
                triangle_down(p, first_x - 12.0, cy - 2.0, 7.0, 4.0, color);
            }
            p.region(x, y, w, h, Hit::Sort(*sort));
        }
        Part::Row { slot, cells, selected, empty } => {
            let hit = Hit::Row(*slot);
            let hovered = p.hovered(hit);
            p.region(x, y, w, h, hit);
            let cy = y + h / 2.0;
            if *empty {
                p.text_mid(r, "No processes", 13.0, NAME_X, cy, MUTED);
            }
            let Some(cells) = cells else { return };
            if *selected {
                p.round_rect(x, y, w, h, 6.0, SELECTED);
            } else if hovered {
                p.round_rect(x, y, w, h, 6.0, ROW_HOVER);
            }
            let state_color = match cells.state {
                'D' => RED,      // chờ đĩa: đúng cái làm máy "đơ đặc"
                'R' => accent(), // đang chạy
                _ => DIM,
            };
            p.text_mid(r, &cells.state.to_string(), 12.0, PAD + 2.0, cy, state_color);
            let text_color = if *selected { FG } else { MUTED };
            let name = p.fit(b, &cells.name, 13.0, NAME_END - NAME_X);
            let nw = p.text_mid(b, &name, 13.0, NAME_X, cy, text_color);
            let room = NAME_END - NAME_X - nw - 8.0;
            if !cells.note.is_empty() && room > 24.0 {
                let note = p.fit(r, &cells.note, 11.0, room);
                p.text_mid(r, &note, 11.0, NAME_X + nw + 8.0, cy + 0.5, DIM);
            }
            let rights = [CPU_R, RAM_R, SWAP_R, READ_R, WRITE_R, GPU_R];
            for (value, right) in cells.values.iter().zip(rights) {
                match value {
                    Some(v) => p.right(r, v, 12.0, right, cy, text_color),
                    None => p.right(r, "–", 12.0, right, cy, DIM),
                }
            }
        }
        Part::Selected { title, line, tone } => {
            let title = p.fit(r, title, 12.0, w);
            let title_cy = if title.is_empty() { y + h / 2.0 } else { y + 9.0 };
            p.text_mid(r, &title, 12.0, x, title_cy, FG);
            let line = p.fit(r, line, 11.5, w);
            let color = tone.map_or(DIM, status_color);
            p.text_mid(r, &line, 11.5, x, if title.is_empty() { y + h / 2.0 } else { y + 26.0 }, color);
        }
        Part::Button { state, action } => {
            let hovered = p.hovered(Hit::Kill);
            let (bg, fg) = match state {
                Button::Ready => (accent(), on_accent()),
                Button::Disabled => (TRACK, DIM),
                Button::Confirm => (RED, on_color(RED)),
            };
            let bg = if hovered && *state != Button::Disabled { mix(FG, bg, 0.14) } else { bg };
            p.round_rect(x, y, w, h, 8.0, bg);
            let (icon, label) = match action {
                Action::EndTask => (lucide::POWER, "End task"),
                Action::StopWaydroid => (lucide::SQUARE_STOP, "Stop Waydroid"),
            };
            let lw = p.measure(b, label, 12.5);
            let x0 = x + (w - lw - 22.0) / 2.0;
            p.centered(b, icon, 14.0, x0 + 7.0, y + h / 2.0, fg);
            p.text_mid(b, label, 12.5, x0 + 22.0, y + h / 2.0, fg);
            p.region(x, y, w, h, Hit::Kill);
        }
    }
}

fn px_size(width: u32, height: u32, scale: f32) -> (u32, u32) {
    ((width as f32 * scale).round() as u32, (height as f32 * scale).round() as u32)
}

/// Vẽ cả cửa sổ `width` × `height` pixel logic ở tỉ lệ `scale`, chuột ở `hover`.
pub fn draw(fonts: &mut Fonts, v: &View, (width, height): (u32, u32), scale: f32, hover: Option<Hit>) -> Drawn {
    Drawn::new(compose(v, height as f32), px_size(width, height, scale), scale, SURFACE, hover, |p, props| draw_part(fonts, p, props))
}

/// Đưa cửa sổ đang hiện `drawn` về state `v`: chỉ vẽ lại phần đổi.
pub fn update(fonts: &mut Fonts, drawn: &mut Drawn, v: &View, (width, height): (u32, u32), scale: f32, hover: Option<Hit>) -> Damage {
    drawn.update(compose(v, height as f32), px_size(width, height, scale), scale, hover, |p, props| draw_part(fonts, p, props))
}

/// Ảnh RGB của cả cửa sổ, cho bản xem trước.
pub fn preview(fonts: &mut Fonts, v: &View, size: (u32, u32), scale: f32, hover: Option<Hit>) -> Canvas {
    draw(fonts, v, size, scale, hover).canvas
}

// Bố cục: cột GPU trong cửa sổ, thẻ, ô áp lực, đầu cột không chồng nhau.
const _: () = assert!(GPU_R <= WIDTH - PAD);
const _: () = assert!(CARD_Y + CARD_H < PSI_Y && PSI_Y + PSI_H < HEAD_Y);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{self, Demo, STATES};
    use ui_kit::retained::PixelRect;

    const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];
    const SIZE: (u32, u32) = (WIDTH as u32, HEIGHT as u32);

    fn view<'a>(d: &'a Demo, scroll: usize, sort: Sort) -> View<'a> {
        View {
            stats: &d.stats,
            history: &d.history,
            rows: &d.rows,
            sel: d.sel,
            scroll,
            sort,
            status: d.status.as_ref().map(|(s, t)| (s.as_str(), *t)),
            hint: d.hint.as_deref(),
            button: d.button,
            action: d.action,
        }
    }

    /// Mỗi phần chỉ vẽ trong vùng của nó (vẽ tràn thì vẽ lại phần đó để lại vết trên phần bên cạnh), ở
    /// mọi trạng thái, mọi chỗ rê chuột, mọi tỉ lệ.
    #[test]
    fn parts_draw_inside_their_rect() {
        let Some(mut fonts) = Fonts::load() else { return };
        const MAGENTA: Rgb = [255, 0, 255];
        for state in STATES {
            let d = demo::demo(state);
            for node in compose(&view(&d, 0, Sort::Ram), HEIGHT) {
                // Chỉ phần bấm được mới đổi theo chuột.
                let hovers = match &node.props.1 {
                    Part::Head { sort, .. } => vec![None, Some(Hit::Sort(*sort))],
                    Part::Row { slot, .. } => vec![None, Some(Hit::Row(*slot))],
                    Part::Button { .. } => vec![None, Some(Hit::Kill)],
                    _ => vec![None],
                };
                for scale in [1.0, 1.5, 2.0] {
                    for hover in hovers.iter().copied() {
                        let (w, h) = (SIZE.0 as f32 * scale, SIZE.1 as f32 * scale);
                        let mut canvas = Canvas::new(w as u32, h as u32, MAGENTA);
                        draw_part(&mut fonts, &mut NodePainter::new(&mut canvas, scale, hover), &node.props);
                        let inside = PixelRect::cover(node.rect, scale, canvas.width, canvas.height);
                        for (i, px) in canvas.pixels.as_chunks::<3>().0.iter().enumerate() {
                            let (x, y) = ((i as u32 % canvas.width) as i32, (i as u32 / canvas.width) as i32);
                            assert!(*px == MAGENTA || inside.contains(x, y), "{state}: {:?} vẽ ra ngoài vùng ở ({x}, {y}), tỉ lệ {scale}", node.props.1);
                        }
                    }
                }
            }
        }
    }

    /// Số phần không đổi theo dữ liệu: đọc lại mỗi giây không bao giờ phải vẽ lại cả cửa sổ.
    #[test]
    fn the_number_of_parts_never_depends_on_the_data() {
        let counts: Vec<usize> = STATES.iter().map(|s| compose(&view(&demo::demo(s), 0, Sort::Ram), HEIGHT).len()).collect();
        assert!(counts.windows(2).all(|w| w[0] == w[1]), "{counts:?}");
        let mut empty = demo::demo("idle");
        empty.rows.clear();
        empty.sel = None;
        assert_eq!(compose(&view(&empty, 0, Sort::Ram), HEIGHT).len(), counts[0], "danh sách trống");
        empty.stats = Stats::default();
        empty.history = History::default();
        assert_eq!(compose(&view(&empty, 0, Sort::Ram), HEIGHT).len(), counts[0], "lần đọc đầu, chưa có số nào");
    }

    /// Vẽ lại phần đổi lên ảnh cũ ra đúng từng điểm ảnh như vẽ cả (cả vùng bấm): đọc lại số liệu, đổi
    /// dòng chọn, cuộn, đổi cột sắp xếp, rê chuột, câu trạng thái, ở mọi tỉ lệ.
    #[test]
    fn update_matches_full_draw() {
        let Some(mut fonts) = Fonts::load() else { return };
        let mut moved = demo::demo("idle");
        moved.sel = Some(4);
        moved.rows[2].cpu = 37.0;
        moved.stats.cores[1] = 88.0;
        let mut first_read = demo::demo("idle");
        first_read.stats = Stats { mem: first_read.stats.mem, threads: 4, ..Stats::default() };
        first_read.history = History::default();
        let demos: Vec<Demo> = STATES.iter().map(|s| demo::demo(s)).chain([moved, first_read]).collect();
        // (demo, cuộn, sắp xếp, chuột)
        let steps: Vec<(usize, usize, Sort, Option<Hit>)> = vec![
            (0, 0, Sort::Ram, None),
            (0, 0, Sort::Ram, Some(Hit::Row(2))),
            (0, 0, Sort::Ram, Some(Hit::Row(3))),
            (5, 0, Sort::Ram, Some(Hit::Row(3))),
            (1, 0, Sort::Ram, Some(Hit::Kill)),
            (1, 2, Sort::Ram, Some(Hit::Sort(Sort::Disk))),
            (1, 2, Sort::Disk, Some(Hit::Sort(Sort::Disk))),
            (3, 0, Sort::Disk, None),
            (4, 0, Sort::Gpu, Some(Hit::Kill)),
            (2, 0, Sort::Swap, Some(Hit::Row(0))),
            (6, 0, Sort::Swap, None),
            (0, 0, Sort::Ram, None),
        ];
        for scale in SCALES {
            let (d, scroll, sort, hover) = steps[0];
            let mut drawn = draw(&mut fonts, &view(&demos[d], scroll, sort), SIZE, scale, hover);
            for &(d, scroll, sort, hover) in &steps[1..] {
                let v = view(&demos[d], scroll, sort);
                let damage = update(&mut fonts, &mut drawn, &v, SIZE, scale, hover);
                assert!(damage != Damage::Full, "vẽ lại cả cửa sổ ở bước {d}/{scroll}/{sort:?}/{hover:?}");
                let full = draw(&mut fonts, &v, SIZE, scale, hover);
                assert!(drawn.canvas.pixels == full.canvas.pixels, "tỉ lệ {scale}, bước {d}/{scroll}/{sort:?}/{hover:?}");
                assert_eq!(drawn.regions(), full.regions());
            }
        }
    }

    /// Rê chuột từ dòng này sang dòng kia chỉ vẽ lại hai dòng; rê trên chữ không bấm được thì không vẽ gì.
    #[test]
    fn hover_redraws_only_what_it_touches() {
        let Some(mut fonts) = Fonts::load() else { return };
        let d = demo::demo("idle");
        let v = view(&d, 0, Sort::Ram);
        let mut drawn = draw(&mut fonts, &v, SIZE, 1.0, None);
        let rects = |damage: Damage| match damage {
            Damage::Rects(r) => r.len(),
            other => panic!("{other:?}"),
        };
        assert_eq!(rects(update(&mut fonts, &mut drawn, &v, SIZE, 1.0, Some(Hit::Row(2)))), 1);
        assert_eq!(rects(update(&mut fonts, &mut drawn, &v, SIZE, 1.0, Some(Hit::Row(3)))), 2);
        assert_eq!(rects(update(&mut fonts, &mut drawn, &v, SIZE, 1.0, Some(Hit::Kill))), 2);
        assert_eq!(update(&mut fonts, &mut drawn, &v, SIZE, 1.0, Some(Hit::Kill)), Damage::None, "không có gì đổi");
    }

    /// Bấm vào đâu thì trúng đó: mọi đầu cột, mọi dòng, nút.
    #[test]
    fn clicks_find_their_targets() {
        let Some(mut fonts) = Fonts::load() else { return };
        let d = demo::demo("idle");
        let regions = draw(&mut fonts, &view(&d, 0, Sort::Ram), SIZE, 1.0, None).regions();
        let at = |x: f32, y: f32| ui_kit::hit_test(&regions, x, y);
        assert_eq!(at(CPU_R - 5.0, HEAD_Y + 10.0), Some(Hit::Sort(Sort::Cpu)));
        assert_eq!(at(RAM_R - 5.0, HEAD_Y + 10.0), Some(Hit::Sort(Sort::Ram)));
        assert_eq!(at(SWAP_R - 5.0, HEAD_Y + 10.0), Some(Hit::Sort(Sort::Swap)));
        assert_eq!(at(READ_R - 5.0, HEAD_Y + 10.0), Some(Hit::Sort(Sort::Disk)));
        assert_eq!(at(WRITE_R - 5.0, HEAD_Y + 10.0), Some(Hit::Sort(Sort::Disk)));
        assert_eq!(at(GPU_R - 5.0, HEAD_Y + 10.0), Some(Hit::Sort(Sort::Gpu)));
        for i in 0..rows_for(HEIGHT) {
            assert_eq!(at(NAME_X + 5.0, LIST_Y + i as f32 * ROW_H + 5.0), Some(Hit::Row(i)));
        }
        assert_eq!(at(WIDTH - PAD - 10.0, foot_y(HEIGHT) + 10.0), Some(Hit::Kill));
        assert_eq!(at(PAD + 20.0, CARD_Y + 20.0), None, "thẻ không bấm được");
    }

    #[test]
    fn layout_fits_the_window() {
        assert_eq!(rows_for(HEIGHT), 13);
        assert_eq!(rows_for(100.0), 1, "ít nhất một dòng");
        assert!(LIST_Y + rows_for(HEIGHT) as f32 * ROW_H <= foot_y(HEIGHT), "dòng cuối không đè lên nút");
        let lefts = [CPU_R - CPU_W, RAM_R - COL_W, SWAP_R - COL_W, READ_R - COL_W, WRITE_R - COL_W, GPU_R - GPU_W];
        let rights = [CPU_R, RAM_R, SWAP_R, READ_R, WRITE_R, GPU_R];
        assert!(NAME_END < lefts[0], "tên không đè lên cột CPU");
        assert!(rights.iter().zip(&lefts[1..]).all(|(r, l)| r < l), "các cột số không chồng nhau");
    }

    #[test]
    fn cpu_text_shows_small_values() {
        assert_eq!(cpu_text(0.34), "0.3%");
        assert_eq!(cpu_text(9.96), "10%");
        assert_eq!(cpu_text(55.0), "55%");
    }
}
