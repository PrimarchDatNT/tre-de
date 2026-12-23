//! Khi nào vẽ khung kế tiếp của một màn hình: màn hình còn thay đổi chưa vẽ lúc vừa hiện khung (vblank),
//! thì đợi một lúc rồi mới vẽ, để app kịp gửi khung mới (độ trễ thấp hơn), nhưng vẫn phải chừa đủ thời
//! gian dựng cảnh và để GPU vẽ xong trước vblank kế tiếp.
//!
//! Trước đây đợi cố định 60% chu kỳ (như anvil): ở 60 Hz còn 6,7 ms, ở 100 Hz chỉ còn 4 ms và khung
//! nào dựng cảnh quá ~2 ms (app vẽ bằng CPU như Konsole, compositor phải chép ảnh lên GPU) là lỡ nhịp.
//! Giờ chừa ít nhất `MIN_BUDGET`, và nhiều hơn nếu gần đây có lần dựng cảnh lâu (đỉnh giảm dần,
//! nửa đi sau mỗi `HALF_LIFE`): 60 Hz vẫn đợi 10 ms như cũ, 100 Hz đợi 4 ms, 144 Hz gần như vẽ ngay.
//!
//! Thời gian dựng cảnh gồm cả chép ảnh của app vẽ bằng CPU lên GPU (đầu lần vẽ). Phần GPU vẽ sau khi CPU
//! xong đo bằng fence của khung (`record_gpu`), cũng giữ đỉnh: chừa đỉnh đó cộng `FLIP_MARGIN`. Ngoài
//! đỉnh giảm dần, còn chừa cho lần GPU lâu nhất trong `GPU_HOLD` vừa qua (tới `GPU_HOLD_MAX`): khung GPU
//! chậm là lúc compositor phải chờ lệnh vẽ đang chạy của app (GPU không ngắt được lệnh vẽ dở, context ưu
//! tiên cao chỉ chen được hàng chờ), và các lần đó đến thành cụm cách nhau vài giây, lâu hơn một
//! `HALF_LIFE`.
//! Chưa đo khung nào thì chừa `GPU_MARGIN` như cũ. Driver không xuất được fence thì Smithay chờ GPU xong
//! ngay trong lần dựng cảnh (glFinish): phần GPU nằm trong thời gian dựng, GPU đo ra bằng 0.
//! Màn 4K, app gửi cả cửa sổ: chép ảnh 4–6 ms, GPU 1–2 ms, nên một khoản cố định là không đủ.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Thời gian chừa tối thiểu từ lúc bắt đầu vẽ tới vblank.
pub const MIN_BUDGET: Duration = Duration::from_millis(6);
/// Sau khi CPU dựng cảnh xong: GPU vẽ và đưa khung lên (đo ở 100 Hz: CPU xong muộn hơn ~8 ms sau
/// vblank, tức còn dưới ~2 ms, là lỡ). Dùng khi chưa đo được GPU.
pub const GPU_MARGIN: Duration = Duration::from_millis(3);
/// Từ lúc GPU vẽ xong tới hạn chót để kernel kịp lật khung ở vblank kế tiếp, cộng độ trễ của vòng sự
/// kiện khi báo fence đã xong (số đo GPU hơi dài hơn thật).
pub const FLIP_MARGIN: Duration = Duration::from_millis(1);
/// Không đợi quá phần này của chu kỳ (giữ như cũ ở 60 Hz).
const MAX_DELAY: f64 = 0.6;
/// Đỉnh thời gian dựng cảnh giảm một nửa sau mỗi chừng này.
const HALF_LIFE: Duration = Duration::from_secs(1);
/// Chừa cho lần GPU lâu nhất trong chừng này vừa qua. 17-12-2026, màn 4K 60 Hz: 20 lần lỡ nhịp (dựng cảnh dưới
/// 2 ms, GPU xong sau 5,6–9 ms) đến thành cụm, cách lần trước 0,5–17 s: giữ 10 s thì 12 lần đã được chừa
/// chỗ. Giá: sau một khung GPU chậm, 60 Hz vẽ sớm hơn 3–5 ms (trễ hơn chừng đó) trong lúc giữ.
const GPU_HOLD: Duration = Duration::from_secs(10);
/// Chỉ giữ phần GPU tới chừng này; phần vượt giảm dần như phần CPU. Khung GPU lâu hơn (chờ khoá buffer
/// GPU, nạp lại từ swap: 84–172 ms) thì vẽ sớm hơn cũng không kịp, giữ nó 10 s chỉ làm mọi khung vẽ ngay
/// sau vblank.
const GPU_HOLD_MAX: Duration = Duration::from_millis(10);

/// Thời gian dựng cảnh gần đây của một màn hình.
#[derive(Debug, Default, Clone)]
pub struct Pacing {
    /// Lần dựng cảnh (CPU, gồm chép ảnh) lâu nhất gần đây.
    cpu: Peak,
    /// GPU vẽ xong lâu nhất sau khi CPU xong, gần đây; chưa ghi lần nào thì chưa đo được.
    gpu: Peak,
    /// Phần tới `GPU_HOLD_MAX` của lần GPU lâu nhất trong `GPU_HOLD` vừa qua.
    gpu_held: WindowMax,
}

/// Giá trị lớn nhất gần đây, giảm một nửa sau mỗi [`HALF_LIFE`].
#[derive(Debug, Default, Clone)]
struct Peak {
    value: Duration,
    at: Option<Instant>,
}

impl Peak {
    fn at(&self, now: Instant) -> Duration {
        let Some(at) = self.at else { return Duration::ZERO };
        let halves = now.saturating_duration_since(at).as_secs_f64() / HALF_LIFE.as_secs_f64();
        self.value.mul_f64(0.5f64.powf(halves))
    }

    fn record(&mut self, v: Duration, now: Instant) {
        self.value = self.at(now).max(v);
        self.at = Some(now);
    }
}

/// Giá trị lớn nhất trong `GPU_HOLD` vừa qua: hàng (lúc ghi, giá trị) giá trị giảm dần, nên phần tử đầu
/// còn trong hạn là lớn nhất. Giá trị mới bỏ mọi phần tử không lớn hơn nó ở cuối hàng.
#[derive(Debug, Default, Clone)]
struct WindowMax(VecDeque<(Instant, Duration)>);

impl WindowMax {
    fn record(&mut self, v: Duration, now: Instant) {
        while self.0.front().is_some_and(|(t, _)| now.saturating_duration_since(*t) >= GPU_HOLD) {
            self.0.pop_front();
        }
        while self.0.back().is_some_and(|(_, old)| *old <= v) {
            self.0.pop_back();
        }
        self.0.push_back((now, v));
    }

    fn at(&self, now: Instant) -> Duration {
        self.0.iter().find(|(t, _)| now.saturating_duration_since(*t) < GPU_HOLD).map_or(Duration::ZERO, |(_, v)| *v)
    }
}

impl Pacing {
    /// Ghi một lần dựng cảnh mất `busy` (CPU, gồm chép ảnh), xong lúc `now`.
    pub fn record(&mut self, busy: Duration, now: Instant) {
        self.cpu.record(busy, now);
    }

    /// Ghi một khung GPU vẽ xong `tail` sau khi CPU dựng cảnh xong (biết lúc `now`).
    pub fn record_gpu(&mut self, tail: Duration, now: Instant) {
        self.gpu.record(tail, now);
        self.gpu_held.record(tail.min(GPU_HOLD_MAX), now);
    }

    /// Đỉnh thời gian dựng cảnh tính tới lúc `now` (đã giảm theo thời gian).
    pub fn peak_at(&self, now: Instant) -> Duration {
        self.cpu.at(now)
    }

    /// Thời gian chừa cho GPU và lật khung sau khi CPU xong.
    fn gpu_margin(&self, now: Instant) -> Duration {
        if self.gpu.at.is_some() { self.gpu.at(now).max(self.gpu_held.at(now)) + FLIP_MARGIN } else { GPU_MARGIN }
    }

    /// Đợi bao lâu sau vblank rồi mới vẽ khung kế tiếp, ở chu kỳ làm mới `frame`.
    pub fn delay(&self, frame: Duration, now: Instant) -> Duration {
        let budget = (self.peak_at(now) + self.gpu_margin(now)).max(MIN_BUDGET);
        frame.saturating_sub(budget).min(frame.mul_f64(MAX_DELAY))
    }
}

/// Màn hình đang vẽ liên tục: khung trước hiện chưa tới một chu kỳ (`since_vblank`). Lần vẽ lúc này bắt đầu sát vblank
/// ([`Pacing::delay`]), việc nặng không báo trước (ảnh đầu tiên của một bảng lớn, 3–9 ms) là lỡ nhịp. Màn hình đang
/// yên thì không có nhịp nào để lỡ: làm luôn cho hiện sớm nhất.
pub fn steady(since_vblank: Option<Duration>, frame: Duration) -> bool {
    since_vblank.is_some_and(|t| t < frame)
}

/// Trong một nhịp nghỉ ([`Rest`]), các lần vẽ không đổi gì đã tốn chừng này thì thôi vẽ sớm. Bình thường mỗi lần
/// 0,06–0,17 ms và mỗi nhịp có 1–4 cụm commit (7 trace phiên thật, 12-2026) nên không chạm tới. Phải có mức trần:
/// app bị che kín mà vẽ không chờ báo vẽ commit liên tục, lần nào cũng ra cảnh không đổi. Tính theo thời gian chứ
/// không theo số lần: app đó vẽ bằng CPU thì mỗi lần còn chép ảnh cả cửa sổ (4K: 4–6 ms).
const EARLY_BUDGET: Duration = Duration::from_millis(1);

/// Nghỉ tới vblank ước tính kế tiếp ([`until_vblank`]) sau một lần vẽ không đổi gì trên màn hình.
///
/// App gửi yêu cầu nào compositor cũng xét lại cảnh, phần lớn là việc vặt (huỷ frame callback, nhận
/// presentation-time…) nên không có gì đổi. Trước 0.64.10 lần vẽ kế tiếp luôn chờ trọn một chu kỳ, khung thật app
/// gửi trong lúc đó chờ theo và hiện trễ một nhịp: 38–49% số khung khi Brave vẽ liên tục (trace 22-12-2026).
#[derive(Debug, Default)]
pub struct Rest {
    spent: Duration,
}

impl Rest {
    /// Một lần vẽ không đổi gì (lần mở đầu nhịp nghỉ, hay lần vẽ sớm) mất `busy`, gồm chép ảnh.
    pub fn spend(&mut self, busy: Duration) {
        self.spent += busy;
    }

    /// Có thay đổi trong lúc nghỉ: có vẽ ngay không, hay để hết nhịp nghỉ. `sure`: thay đổi thật (app gửi khung mới,
    /// phím, chuột, xếp lại cửa sổ), không phải yêu cầu vặt của app.
    pub fn wake(&self, sure: bool) -> bool {
        sure && self.spent < EARLY_BUDGET
    }
}

/// Còn bao lâu tới vblank kế tiếp, tính từ lần hiện khung cách đây `since`, chu kỳ `frame`. Chưa hiện khung nào thì
/// trọn một chu kỳ.
pub fn until_vblank(since: Option<Duration>, frame: Duration) -> Duration {
    let Some(since) = since.filter(|_| !frame.is_zero()) else { return frame };
    frame - Duration::from_nanos((since.as_nanos() % frame.as_nanos()) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ60: Duration = Duration::from_nanos(16_666_667);
    const HZ100: Duration = Duration::from_millis(10);
    const HZ144: Duration = Duration::from_nanos(6_944_444);

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1000.0
    }

    #[test]
    fn quiet_screens_wait_less_at_high_refresh() {
        let p = Pacing::default();
        let now = Instant::now();
        assert!((ms(p.delay(HZ60, now)) - 10.0).abs() < 0.01, "60 Hz giữ như cũ (60%)");
        assert!((ms(p.delay(HZ100, now)) - 4.0).abs() < 0.01, "100 Hz chừa 6 ms");
        assert!(ms(p.delay(HZ144, now)) < 1.0, "144 Hz gần như vẽ ngay");
        assert_eq!(p.delay(Duration::from_millis(4), now), Duration::ZERO, "240 Hz: vẽ ngay");
    }

    #[test]
    fn a_slow_frame_makes_the_next_ones_start_earlier_for_a_while() {
        let mut p = Pacing::default();
        let t0 = Instant::now();
        p.record(Duration::from_micros(300), t0);
        assert!((ms(p.delay(HZ100, t0)) - 4.0).abs() < 0.01, "dựng nhanh: chừa tối thiểu");
        p.record(Duration::from_millis(6), t0);
        assert!((ms(p.delay(HZ100, t0)) - 1.0).abs() < 0.01, "vừa dựng 6 ms: chừa 6 + 3 ms");
        // Đỉnh giảm một nửa sau 1 giây (3 ms + 3 ms = 6 ms chừa), lần dựng nhanh không xoá ngay đỉnh.
        let t1 = t0 + Duration::from_secs(1);
        p.record(Duration::from_micros(300), t1);
        assert!((ms(p.peak_at(t1)) - 3.0).abs() < 0.01);
        assert!((ms(p.delay(HZ100, t1)) - 4.0).abs() < 0.01);
        let t2 = t1 + Duration::from_secs(3);
        assert!(ms(p.peak_at(t2)) < 0.5, "vài giây sau thì đỉnh gần như hết");
        // 60 Hz: dựng 6 ms vẫn còn đủ chỗ, không đợi ít hơn mức cũ là bao.
        let mut q = Pacing::default();
        q.record(Duration::from_millis(6), t0);
        assert!((ms(q.delay(HZ60, t0)) - 7.67).abs() < 0.01);
    }

    #[test]
    fn measured_gpu_time_replaces_the_fixed_margin() {
        let t0 = Instant::now();
        // GPU nhanh: chừa GPU + 1 ms thay vì 3 ms; ở 60 Hz vẫn bị chặn ở 60% chu kỳ, 100 Hz vẫn tối thiểu 6 ms.
        let mut p = Pacing::default();
        p.record(Duration::from_millis(1), t0);
        p.record_gpu(Duration::from_micros(500), t0);
        assert!((ms(p.delay(HZ60, t0)) - 10.0).abs() < 0.01);
        assert!((ms(p.delay(HZ100, t0)) - 4.0).abs() < 0.01);
        // 4K, app gửi cả cửa sổ: chép ảnh 5 ms + dựng 1 ms, GPU 2 ms: chừa 6 + 2 + 1 = 9 ms.
        let mut q = Pacing::default();
        q.record(Duration::from_millis(6), t0);
        q.record_gpu(Duration::from_millis(2), t0);
        assert!((ms(q.delay(HZ60, t0)) - 7.67).abs() < 0.01, "{}", ms(q.delay(HZ60, t0)));
        // Một khung GPU chậm (5 ms) kéo lùi lần vẽ, giữ `GPU_HOLD` rồi giảm dần như phần CPU.
        q.record_gpu(Duration::from_millis(5), t0);
        assert!((ms(q.delay(HZ60, t0)) - 4.67).abs() < 0.01);
        let t2 = t0 + GPU_HOLD + Duration::from_secs(3);
        assert!(ms(q.delay(HZ60, t2)) > 8.0, "hết lúc giữ vài giây thì gần như về mức thường");
    }

    #[test]
    fn a_new_panel_waits_a_frame_only_while_the_screen_is_moving() {
        // Trace 23-12-2026: bảng gộp 14 MB tới 10 ms sau vblank, chép 7,8 ms + GPU 4,2 ms là quá vblank kế tiếp.
        assert!(steady(Some(Duration::from_millis(10)), HZ60));
        // Màn hình đứng yên, chưa hiện khung nào: chép và vẽ ngay.
        assert!(!steady(Some(Duration::from_millis(40)), HZ60));
        assert!(!steady(None, HZ60));
        // Cùng 12 ms sau khung trước: 60 Hz còn trong nhịp, 100 Hz thì đã nghỉ.
        assert!(steady(Some(Duration::from_millis(12)), HZ60) && !steady(Some(Duration::from_millis(12)), HZ100));
    }

    #[test]
    fn a_real_frame_does_not_wait_out_the_rest() {
        let mut r = Rest::default();
        // Lần xét cảnh thường, rồi 4 cụm commit không đổi gì (nhiều nhất từng thấy trong một nhịp).
        for _ in 0..5 {
            r.spend(Duration::from_micros(170));
            assert!(!r.wake(false), "yêu cầu vặt của app: chờ hết nhịp nghỉ");
            assert!(r.wake(true), "app gửi khung mới: vẽ ngay");
        }
        // App bị che kín vẽ không nghỉ: có mức trần.
        r.spend(Duration::from_micros(170));
        assert!(!r.wake(true));
    }

    #[test]
    fn a_covered_app_uploading_whole_windows_gets_one_render_per_rest() {
        // Lần vẽ mở đầu nhịp nghỉ đã chép ảnh 4K 5 ms mà không đổi gì: không chép thêm lần nào trong nhịp đó.
        let mut r = Rest::default();
        r.spend(Duration::from_millis(5));
        assert!(!r.wake(true));
    }

    #[test]
    fn the_rest_ends_at_the_next_vblank() {
        let after = |us| ms(until_vblank(Some(Duration::from_micros(us)), HZ60));
        assert!((after(1_700) - 14.97).abs() < 0.01);
        // Màn hình đứng yên đã lâu: vẫn theo nhịp vblank, không quá một chu kỳ và không bao giờ bằng 0.
        assert!((after(16_667 * 10 + 6_000) - 10.66).abs() < 0.01, "{}", after(16_667 * 10 + 6_000));
        assert_eq!(until_vblank(Some(HZ100 * 3), HZ100), HZ100);
        assert_eq!(until_vblank(None, HZ60), HZ60, "chưa hiện khung nào");
        assert_eq!(until_vblank(Some(HZ60), Duration::ZERO), Duration::ZERO, "không chia cho 0");
    }

    #[test]
    fn a_slow_gpu_frame_is_remembered_through_the_next_cluster() {
        // 17-12-2026: GPU xong sau 7 ms (chờ lệnh vẽ của app), lần lỡ kế tiếp 1–17 s sau.
        let t0 = Instant::now();
        let mut p = Pacing::default();
        p.record(Duration::from_millis(1), t0);
        p.record_gpu(Duration::from_millis(7), t0);
        let early = ms(p.delay(HZ60, t0));
        assert!((early - 7.67).abs() < 0.01, "{early}");
        // Mỗi khung sau đó GPU xong ngay: không xoá đỉnh, cũng không kéo dài lúc giữ.
        for i in 1..=500 {
            p.record_gpu(Duration::ZERO, t0 + Duration::from_millis(16 * i));
        }
        let t5 = t0 + Duration::from_secs(5);
        assert!((ms(p.gpu_margin(t5)) - 8.0).abs() < 0.01, "5 giây sau vẫn chừa chỗ cho GPU 7 ms + 1 ms");
        assert!(ms(p.delay(HZ60, t5)) < 8.7, "60 Hz vẫn vẽ sớm hơn mức thường 10 ms");
        assert!(p.gpu_held.0.len() < 3, "khung nhanh không chất thêm vào hàng");
        let after = t0 + GPU_HOLD + Duration::from_secs(1);
        assert!(ms(p.gpu_margin(after)) < 1.1, "hết lúc giữ thì thôi chừa");
        // Phần CPU không giữ: đỉnh dựng cảnh vẫn giảm ngay.
        assert!((ms(p.peak_at(t0 + Duration::from_secs(1))) - 0.5).abs() < 0.01);
    }

    #[test]
    fn a_gpu_outlier_beyond_a_frame_is_not_held() {
        // Một lần chờ 150 ms (khoá buffer GPU): giảm dần như trước, chỉ 10 ms đầu được giữ.
        let t0 = Instant::now();
        let mut p = Pacing::default();
        p.record_gpu(Duration::from_millis(150), t0);
        assert_eq!(p.delay(HZ60, t0), Duration::ZERO);
        // 5 giây sau phần vượt đã giảm còn 4,7 ms: chừa 10 + 1 ms, không phải 150 ms.
        let t5 = t0 + Duration::from_secs(5);
        assert!((ms(p.delay(HZ60, t5)) - 5.67).abs() < 0.01, "{}", ms(p.delay(HZ60, t5)));
        assert!(ms(p.gpu_margin(t0 + GPU_HOLD + Duration::from_secs(1))) < 1.1);
    }

    #[test]
    fn each_slow_gpu_frame_restarts_the_hold() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        // Khung chậm kém đỉnh một chút vẫn được giữ đủ 10 s kể từ nó.
        let mut p = Pacing::default();
        p.record_gpu(Duration::from_millis(7), t0);
        p.record_gpu(Duration::from_micros(6900), t0 + s(9));
        assert!(ms(p.gpu_margin(t0 + s(15))) > 7.8, "{}", ms(p.gpu_margin(t0 + s(15))));
        // Lần chờ 150 ms không che khung 7 ms đến sau nó.
        let mut q = Pacing::default();
        q.record_gpu(Duration::from_millis(150), t0);
        let later = t0 + Duration::from_millis(10_500);
        q.record_gpu(Duration::from_millis(7), later);
        assert!(ms(q.gpu_margin(later + s(2))) > 7.9, "{}", ms(q.gpu_margin(later + s(2))));
    }
}
