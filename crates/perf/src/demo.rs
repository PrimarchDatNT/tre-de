//! Dữ liệu giả cho `tre-perf --preview` (xem cách vẽ mà không cần phiên TRE đang chạy): 40 giây ở
//! 60 Hz. Đầu tiên một video 60 khung/giây (thỉnh thoảng lỡ nhịp), rồi máy rảnh (chỉ di chuột), rồi
//! Slack vẽ ~27 lần/giây và trình duyệt cuộn trang một lúc; giữa lúc chạy video ổ đĩa đọc dồn một đợt
//! (33–35 s). Số ngẫu nhiên cố định, ảnh lần nào cũng giống.

use ipc::{Trace, TraceCommit, TraceFrame, TraceWindow};

use crate::model::Timeline;
use crate::system::{Cpu, Disk, Gpu, Memory, Point};

const REFRESH: f64 = 1.0 / 60.0;
pub const END: f64 = 40.0;

/// Số ngẫu nhiên giả trong [0, 1) (LCG).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

pub fn timeline() -> Timeline {
    let mut rng = Rng(7);
    let mut frames = Vec::new();
    let mut commits = Vec::new();
    let (mut seq, mut cseq) = (0u64, 0u64);
    let mut commit = |t: f64, window: u64, commits: &mut Vec<TraceCommit>| {
        cseq += 1;
        commits.push(TraceCommit { seq: cseq, t, window });
    };
    let mut last_vblank: Option<usize> = None;
    let mut skipped_at: Option<usize> = None;
    let ticks = (END / REFRESH) as usize;
    let mut slack_next = 22.0;
    for i in 0..ticks {
        let t = i as f64 * REFRESH;
        let video = t < 15.0;
        let scrolling = (26.0..30.5).contains(&t);
        let slack = t >= 22.0;
        let idle_move = (15.0..22.0).contains(&t) && rng.next() < 0.08;
        // Lỡ nhịp: thỉnh thoảng bỏ một nhịp khi đang vẽ liên tục.
        let skip = (video || scrolling) && rng.next() < 0.012;
        if skip {
            skipped_at = Some(i);
        }
        let mut damaged = (video || scrolling || idle_move) && !skip;
        if video && !skip {
            commit(t - 0.004, 1, &mut commits);
        }
        if scrolling && !skip {
            commit(t - 0.006, 3, &mut commits);
        }
        while slack && slack_next <= t {
            commit(slack_next, 2, &mut commits);
            slack_next += 0.037;
            damaged = true;
        }
        if (15.0..22.0).contains(&t) && rng.next() < 0.01 {
            commit(t - 0.002, 4, &mut commits);
        }
        if !damaged {
            continue;
        }
        seq += 1;
        let start = t + 0.004 + rng.next() * 0.002;
        // Liên tục như compositor tính: khung ngay nhịp trước, hoặc nhịp trước bị lỡ khi đang chạy
        // video / cuộn. Slack vẽ ~27 lần/giây nên khung của nó thường là "sau lúc rảnh".
        let continuous = !idle_move && last_vblank.is_some_and(|v| v + 1 == i || (v + 2 == i && skipped_at == Some(i - 1)));
        let interval = continuous.then(|| (i - last_vblank.unwrap()) as f64 * REFRESH * 1000.0 + (rng.next() - 0.5) * 0.2);
        let missed = interval.map_or(0, |iv| if iv > REFRESH * 1500.0 { (iv / (REFRESH * 1000.0)).round() as u32 - 1 } else { 0 });
        let spike = rng.next() < 0.004;
        // Lần vẽ lâu: app vẽ bằng CPU gửi cả cửa sổ, compositor chép ~8 MB lên GPU.
        let import_ms = if spike { 4.0 + rng.next() as f32 * 2.0 } else { 0.05 * rng.next() as f32 };
        frames.push(TraceFrame {
            seq,
            output: 0,
            t: start,
            refresh_ms: (REFRESH * 1000.0) as f32,
            render_ms: import_ms + if spike { 1.0 + rng.next() as f32 * 1.0 } else { 0.25 + rng.next() as f32 * 0.8 },
            import_ms,
            upload_kb: if spike { 8100 } else { (rng.next() * 40.0) as u32 },
            gpu_ms: Some(if spike { 1.2 + rng.next() as f32 } else { 0.2 + rng.next() as f32 * 0.4 }),
            queued: true,
            direct: false,
            cursor_plane: !idle_move || rng.next() < 0.5,
            elements: 3 + (rng.next() * 5.0) as u32,
            latency_ms: Some(((i as f64 + 1.0) * REFRESH - start) as f32 * 1000.0),
            interval_ms: interval.map(|v| v as f32),
            missed,
        });
        last_vblank = Some(i);
    }
    // Màn hình thứ hai, gần như không đổi gì.
    for j in 0..20u64 {
        seq += 1;
        frames.push(TraceFrame { seq, output: 1, t: j as f64 * 2.0 + 0.5, refresh_ms: 16.67, render_ms: 0.4, queued: true, elements: 2, latency_ms: Some(9.0), ..Default::default() });
    }
    frames.sort_by(|a, b| a.t.total_cmp(&b.t));
    for (i, f) in frames.iter_mut().enumerate() {
        f.seq = i as u64 + 1;
    }
    let window = |id, app_id: &str, pid| TraceWindow { id, app_id: app_id.into(), pid: Some(pid) };
    let mut tl = Timeline::default();
    tl.apply(Trace {
        now: END,
        outputs: vec!["HDMI-A-1".into(), "eDP-1".into()],
        frames,
        commits,
        windows: vec![window(1, "mpv", 2101), window(2, "slack", 3812), window(3, "brave-browser", 4410), window(4, "org.kde.konsole", 1650)],
        more: false,
    });
    for p in system(&mut rng) {
        tl.system.push_point(p);
    }
    tl
}

/// Số liệu máy mỗi 0,25 giây theo cùng câu chuyện: video, đợt đọc ổ đĩa, rảnh, Slack, cuộn trang.
fn system(rng: &mut Rng) -> Vec<Point> {
    const DT: f64 = 0.25;
    (1..=(END / DT) as usize)
        .map(|i| {
            let t = i as f64 * DT;
            let mut jitter = |v: f32, by: f32| (v + (rng.next() as f32 - 0.5) * by).max(0.0);
            let reading = (33.0..35.0).contains(&t);
            let (cpu, core, gpu) = match t {
                t if t < 15.0 => (14.0, 42.0, 38.0),
                t if t < 22.0 => (3.0, 12.0, 3.0),
                t if (26.0..30.5).contains(&t) => (28.0, 81.0, 46.0),
                _ => (9.0, 30.0, 12.0),
            };
            Point {
                t,
                dt: DT,
                cpu: Some(Cpu { busy: jitter(cpu, 4.0), iowait: if reading { jitter(6.0, 3.0) } else { jitter(0.3, 0.4) }, core_max: jitter(core, 12.0) }),
                mem: Some(Memory {
                    used_mb: 13_300.0 + (t as f32 * 9.0) + if reading { 380.0 } else { 0.0 },
                    total_mb: 31_855.0,
                    swap_used_mb: 96.0,
                    swap_in_mbs: Some(if reading { jitter(2.0, 2.0) } else { 0.0 }),
                    swap_out_mbs: Some(0.0),
                    stall: Some(if reading { jitter(4.0, 3.0) } else { 0.0 }),
                }),
                disk: Some(Disk {
                    busy: if reading { jitter(86.0, 10.0) } else { jitter(1.0, 2.0) },
                    busiest: "sdc".into(),
                    read_mbs: if reading { jitter(140.0, 30.0) } else { jitter(0.1, 0.2) },
                    write_mbs: jitter(0.4, 0.6),
                }),
                gpu: Some(Gpu { busy: jitter(gpu, 8.0), mhz: Some(if gpu > 20.0 { 1100 } else { 350 }) }),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_has_every_kind_of_frame() {
        let tl = timeline();
        let all = tl.summary(0, 0.0, END);
        assert!(all.missed > 0, "có lỡ nhịp");
        assert!(tl.frames.iter().any(|f| f.queued && f.interval_ms.is_none()), "có khung sau lúc rảnh");
        let apps = tl.apps(END - 30.0, END, 100);
        assert_eq!(apps[0].name, "slack", "Slack vẽ nhiều nhất trong 30 giây cuối");
        assert!(tl.summary(1, 0.0, END).presented == 20);
        assert!(tl.frames.iter().zip(tl.frames.iter().skip(1)).all(|(a, b)| a.seq < b.seq));
    }
}
