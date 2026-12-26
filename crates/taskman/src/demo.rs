//! Dữ liệu mẫu cho bản xem trước (`--preview`) và test vẽ: máy rảnh (`idle`), và máy đứng vì ổ đĩa như
//! vụ 26-12-2026 (`busy`: CPU rảnh mà "full" của I/O 56%, swap 12 GB), cùng vài lúc chọn tiến trình
//! (`confirm`: hỏi lại trước khi kết thúc `tre`; `waydroid`: chọn một tiến trình Android; `refuse`: chọn
//! tiến trình của root).

use crate::draw::{Action, Button, Sort, Tone};
use crate::kill::{self, Decision, Me, Plan, Target};
use crate::proc::{Gpu, Mem, Proc, Row, Tag, Waydroid};
use crate::sys::{DiskRate, GpuStat, History, Pressure, Psi, Stats};

/// Mọi trạng thái `--state` có.
pub const STATES: [&str; 5] = ["idle", "busy", "confirm", "waydroid", "refuse"];

/// uid của người dùng trong mẫu (như máy thật: người dùng đầu tiên, trùng uid `system` của Android).
pub const ME_UID: u32 = 1000;

pub struct Demo {
    pub stats: Stats,
    pub history: History,
    pub rows: Vec<Row>,
    pub sel: Option<usize>,
    pub sort: Sort,
    pub status: Option<(String, Tone)>,
    pub hint: Option<String>,
    pub button: Button,
    pub action: Action,
}

const MB: u64 = 1024;
const GB: u64 = 1024 * 1024;
const MBS: f64 = 1024.0 * 1024.0;

fn row(pid: i32, comm: &str, state: char, rss_kb: u64, cpu: f32) -> Row {
    Row { proc: Proc { start: pid as u64, uids: Some((ME_UID, ME_UID)), ..Proc::new(pid, comm, state, rss_kb) }, cpu, io: Some((0.0, 0.0)), gpu: None }
}

/// Tiến trình của người khác: không đọc được /proc/<pid>/io.
fn theirs(mut r: Row, uid: u32, note: &str) -> Row {
    r.proc.uids = Some((uid, uid));
    r.proc.note = note.into();
    r.io = None;
    r
}

fn tagged(mut r: Row, tag: Tag, note: &str) -> Row {
    r.proc.tag = tag;
    r.proc.note = note.into();
    r
}

/// Một chuỗi 60 mẫu từ hàm `f(giây trước, 0 là mới nhất)`.
fn series(f: impl Fn(f32) -> f32) -> crate::sys::Series {
    (0..crate::sys::HISTORY).rev().map(|ago| f(ago as f32).max(0.0)).collect()
}

fn wave(ago: f32, base: f32, amp: f32, speed: f32) -> f32 {
    base + amp * (ago * speed).sin()
}

pub fn demo(state: &str) -> Demo {
    let busy = matches!(state, "busy" | "confirm");
    let stats = if busy { busy_stats() } else { idle_stats() };
    let history = if busy { busy_history() } else { idle_history() };
    let mut rows = vec![
        row(60830, "tre", 'R', 210 * MB, if busy { 6.0 } else { 1.2 }),
        {
            let mut r = row(4012, "brave", if busy { 'D' } else { 'S' }, 3100 * MB, if busy { 3.1 } else { 0.4 });
            r.gpu = Some(Gpu { busy: None, mem_kb: 181 * MB });
            r.proc.swap_kb = if busy { 2100 * MB } else { 0 };
            r.io = Some(if busy { (9.0 * MBS, 0.2 * MBS) } else { (0.0, 4096.0) });
            r
        },
        {
            let mut r = row(4013, "brave", 'S', 900 * MB, 0.3);
            r.proc.swap_kb = if busy { 640 * MB } else { 0 };
            r
        },
        {
            let mut r = row(4090, "telegram-desktop", 'S', 640 * MB, 0.2);
            r.gpu = Some(Gpu { busy: None, mem_kb: 64 * MB });
            r.proc.swap_kb = if busy { 410 * MB } else { 0 };
            r
        },
        {
            let mut r = row(3679, "rustc", 'R', 1400 * MB, if busy { 8.0 } else { 0.0 });
            r.io = Some(if busy { (0.5 * MBS, 41.0 * MBS) } else { (0.0, 0.0) });
            r
        },
        row(3701, "cargo", 'S', 40 * MB, 0.0),
        {
            let mut r = row(3750, "tre-bar", 'S', 120 * MB, 0.4);
            r.proc.swap_kb = if busy { 90 * MB } else { 0 };
            r
        },
        {
            let mut r = row(3811, "zed-editor", 'S', 355 * MB, 0.6);
            r.gpu = Some(Gpu { busy: None, mem_kb: 39 * MB });
            r
        },
        tagged(row(4100, "waydroid", 'S', 38 * MB, 0.0), Tag::Waydroid(Waydroid::Session), "python3 · Waydroid"),
        theirs(tagged(row(4060, "waydroid", 'S', 31 * MB, 0.0), Tag::Waydroid(Waydroid::Host), "python3 · Waydroid"), 0, "python3 · Waydroid · root"),
        tagged(row(5980, "surfaceflinger", 'S', 46 * MB, 1.1), Tag::Waydroid(Waydroid::Android), "Waydroid"),
        tagged(row(6011, "system_server", 'S', 230 * MB, 0.8), Tag::Waydroid(Waydroid::Android), "Waydroid"),
        theirs(tagged(row(6230, "droid.systemui", 'S', 160 * MB, 0.3), Tag::Waydroid(Waydroid::Android), ""), 10057, "Waydroid · uid 10057"),
        theirs(row(412, "systemd-journald", 'S', 48 * MB, 0.1), 0, "root"),
        row(3802, "zsh", 'S', 9 * MB, 0.0),
    ];
    if busy {
        let mut ld = row(3900, "ld", 'D', 2200 * MB, 2.0);
        ld.io = Some((24.0 * MBS, 6.0 * MBS));
        rows.push(ld);
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.proc.rss_kb));
    let find = |name: &str| rows.iter().position(|r| r.proc.comm == name);
    let sel = match state {
        "confirm" => find("tre"),
        "waydroid" => find("system_server"),
        "refuse" => find("systemd-journald"),
        _ => Some(1),
    };
    let session = rows.iter().find(|r| r.proc.tag == Tag::Waydroid(Waydroid::Session)).map(|r| Target { pid: r.proc.pid, start: r.proc.start, name: r.proc.comm.clone() });
    let selected = sel.and_then(|i| rows.get(i)).map(|r| r.proc.clone());
    let owner = |p: &Proc| match p.uids.map(|u| u.0) {
        Some(0) => "root".to_string(),
        Some(ME_UID) => "datnt".into(),
        Some(uid) => format!("uid {uid}"),
        None => "?".into(),
    };
    let (plan, hint) = selected.as_ref().map_or((Plan::End, None), |p| kill::plan(p, ME_UID, &owner(p), session));
    let action = if matches!(plan, Plan::StopWaydroid { .. }) { Action::StopWaydroid } else { Action::EndTask };
    let me = Me { pid: 0, parent: selected.as_ref().filter(|p| p.comm == "tre").map(|p| p.pid) };
    let mut confirm = kill::Confirm::default();
    let now = std::time::Instant::now();
    let status = match (state, &selected) {
        ("confirm", Some(p)) => match confirm.request(p.pid, &p.comm, me, now) {
            Decision::Ask(msg) => Some((msg, Tone::Warn)),
            _ => None,
        },
        ("busy", _) => Some((kill::ending("ld", 3900), Tone::Info)),
        _ => None,
    };
    let button: Button = confirm.button(selected.as_ref().map(|p| p.pid), matches!(plan, Plan::Refuse(_)), me, now);
    Demo { stats, history, rows, sel, sort: Sort::Ram, status, hint, button, action }
}

fn idle_stats() -> Stats {
    Stats {
        cpu: Some((7.0, 0.5)),
        cores: vec![9.0, 4.0, 12.0, 3.0],
        threads: 4,
        load: Some(0.62),
        mem: Mem { total_kb: 7_800 * MB, avail_kb: 4_400 * MB, free_kb: 2_300 * MB, cache_kb: 2_400 * MB, swap_total_kb: 16_000 * MB, swap_used_kb: 0 },
        swap_io: Some((0.0, 0.0)),
        majflt: Some(2.0),
        disks: vec![DiskRate { name: "sda".into(), rotational: true, busy: 2.0, read: 40.0 * 1024.0, write: 120.0 * 1024.0 }],
        gpu: GpuStat { driver: Some("i915".into()), active: Some(6.0), mhz: Some((650, 1300)), apps_kb: Some(312 * MB), vram: None },
        psi: Some(Psi { cpu: Pressure { some: 1.2, full: 0.0 }, memory: Pressure { some: 0.0, full: 0.0 }, io: Pressure { some: 0.8, full: 0.3 } }),
        top_swap: None,
    }
}

fn busy_stats() -> Stats {
    Stats {
        cpu: Some((12.0, 41.0)),
        cores: vec![18.0, 9.0, 14.0, 7.0],
        threads: 4,
        load: Some(14.8),
        mem: Mem { total_kb: 7_800 * MB, avail_kb: 380 * MB, free_kb: 110 * MB, cache_kb: 520 * MB, swap_total_kb: 16_000 * MB, swap_used_kb: 12 * GB },
        swap_io: Some((30.0 * MBS, 6.0 * MBS)),
        majflt: Some(5400.0),
        disks: vec![DiskRate { name: "sda".into(), rotational: true, busy: 98.0, read: 31.0 * MBS, write: 48.0 * MBS }],
        gpu: GpuStat { driver: Some("i915".into()), active: Some(34.0), mhz: Some((650, 1300)), apps_kb: Some(312 * MB), vram: None },
        psi: Some(Psi { cpu: Pressure { some: 8.0, full: 0.0 }, memory: Pressure { some: 20.0, full: 14.0 }, io: Pressure { some: 70.0, full: 56.0 } }),
        top_swap: Some(("brave".into(), 2100 * MB)),
    }
}

fn idle_history() -> History {
    History {
        cpu: series(|t| wave(t, 8.0, 5.0, 0.4)),
        mem: series(|t| wave(t, 43.0, 1.0, 0.1)),
        swap_io: series(|_| 0.0),
        disk: series(|t| wave(t, 3.0, 3.0, 0.7)),
        gpu: series(|t| wave(t, 6.0, 4.0, 0.9)),
        cpu_some: series(|t| wave(t, 1.5, 1.0, 0.5)),
        mem_some: series(|_| 0.0),
        mem_full: series(|_| 0.0),
        io_some: series(|t| wave(t, 1.0, 1.0, 0.6)),
        io_full: series(|t| wave(t, 0.3, 0.3, 0.6)),
    }
}

/// Ổ đĩa nghẽn dần trong 30 giây cuối.
fn busy_history() -> History {
    let ramp = |t: f32, from: f32, to: f32| if t > 30.0 { from } else { to - (to - from) * t / 30.0 };
    History {
        cpu: series(|t| wave(t, 12.0, 6.0, 0.5)),
        mem: series(|t| ramp(t, 70.0, 95.0)),
        swap_io: series(|t| ramp(t, 0.0, 36.0 * MBS as f32) + wave(t, 0.0, 3.0 * MBS as f32, 0.8)),
        disk: series(|t| ramp(t, 20.0, 98.0)),
        gpu: series(|t| wave(t, 30.0, 10.0, 0.6)),
        cpu_some: series(|t| wave(t, 8.0, 3.0, 0.4)),
        mem_some: series(|t| ramp(t, 2.0, 20.0)),
        mem_full: series(|t| ramp(t, 0.0, 14.0)),
        io_some: series(|t| ramp(t, 10.0, 70.0)),
        io_full: series(|t| ramp(t, 2.0, 56.0)),
    }
}
