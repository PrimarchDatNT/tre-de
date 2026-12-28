//! Buffer GPU của app nào được giữ trong RAM (`services::gpu_hold` làm phần chạm kernel). Máy thiếu
//! RAM thì driver i915 đẩy buffer của app ra zram, và lần dựng cảnh sau chính luồng vẽ phải nạp lại
//! chúng trong lệnh vẽ.
//!
//! Chỉ giữ buffer sống được [`RIPE`] (đang kéo cỡ cửa sổ thì buffer chết trước đó), tổng không quá trần,
//! ưu tiên buffer đang giữ mà app còn gửi ([`STICKY`]), rồi buffer gửi gần nhất.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

/// Buffer sống từng này mới đáng giữ; cũng là nhịp quét khi còn buffer chưa đủ tuổi.
pub const RIPE: Duration = Duration::from_secs(1);
/// Nhịp quét khi chỉ còn chờ buffer app đã huỷ được thả hẳn (bề mặt còn đang hiện nó).
pub const DYING_CHECK: Duration = Duration::from_secs(5);
/// Buffer đang giữ mà được gửi trong chừng này thì không bị buffer khác đẩy ra: không thì khi vượt trần, các
/// buffer xoay vòng của cùng một cửa sổ thay nhau rớt, giữ rồi trả mỗi giây.
pub const STICKY: Duration = Duration::from_secs(5);

/// Trần tổng số byte được giữ: 1/32 RAM, không quá 1 GB.
pub fn budget(ram_bytes: u64) -> u64 {
    (ram_bytes / 32).min(1 << 30)
}

struct Entry {
    /// Tên của buffer với tiến trình giữ.
    id: u64,
    bytes: u64,
    born: Instant,
    sent: Instant,
    held: bool,
    /// `false`: không giữ được loại buffer này, không tính vào trần; chỉ nhớ để khỏi xét lại mỗi khung.
    holdable: bool,
    /// wl_buffer đã bị huỷ.
    dying: bool,
    /// Lần quét trước không còn chỗ dưới trần: app gửi lại thì phải quét.
    squeezed: bool,
}

/// Việc phải làm sau một lần quét.
pub struct Sweep<K> {
    pub hold: Vec<(u64, K)>,
    /// Trả trước khi giữ thêm, để không vượt trần.
    pub release: Vec<u64>,
    /// Bao lâu nữa quét lại; `None`: thôi, chờ buffer mới hay buffer bị huỷ.
    pub again: Option<Duration>,
}

pub struct Table<K> {
    budget: u64,
    next_id: u64,
    entries: HashMap<K, Entry>,
}

impl<K: Clone + Eq + Hash> Table<K> {
    pub fn new(budget: u64) -> Self {
        Table { budget, next_id: 0, entries: HashMap::new() }
    }

    /// App gửi buffer `key`; `bytes` chỉ được gọi khi là buffer mới, `None`: không giữ được. `true`: cần hẹn
    /// lần quét (buffer mới, hay buffer đã bị đẩy khỏi trần nay được dùng lại).
    pub fn seen(&mut self, key: K, bytes: impl FnOnce() -> Option<u64>, now: Instant) -> bool {
        if let Some(e) = self.entries.get_mut(&key) {
            e.sent = now;
            return std::mem::take(&mut e.squeezed);
        }
        self.next_id += 1;
        let bytes = bytes();
        let entry = Entry { id: self.next_id, bytes: bytes.unwrap_or(0), born: now, sent: now, held: false, holdable: bytes.is_some(), dying: false, squeezed: false };
        self.entries.insert(key, entry);
        bytes.is_some()
    }

    /// Lệnh giữ `id` không tới được người giữ: coi như chưa giữ, lần quét sau xin lại.
    pub fn unsent(&mut self, id: u64) {
        if let Some(e) = self.entries.values_mut().find(|e| e.id == id) {
            e.held = false;
        }
    }

    /// Người giữ đã mất: không còn buffer nào đang được giữ.
    pub fn forget_held(&mut self) {
        self.entries.values_mut().for_each(|e| e.held = false);
    }

    /// wl_buffer của `key` bị huỷ. `true` nếu có trong bảng (cần hẹn lần quét).
    pub fn destroyed(&mut self, key: &K) -> bool {
        self.entries.get_mut(key).map(|e| e.dying = true).is_some()
    }

    /// `gone`: không còn ai dùng buffer này nữa.
    pub fn sweep(&mut self, now: Instant, gone: impl Fn(&K) -> bool) -> Sweep<K> {
        let (mut hold, mut release) = (Vec::new(), Vec::new());
        self.entries.retain(|key, e| {
            let gone = gone(key);
            if gone && e.held {
                release.push(e.id);
            }
            !gone
        });
        let young = |e: &Entry| e.holdable && now.saturating_duration_since(e.born) < RIPE;
        let sticky = |e: &Entry| e.held && now.saturating_duration_since(e.sent) < STICKY;
        let mut ripe: Vec<_> = self.entries.iter_mut().filter(|(_, e)| e.holdable && !young(e)).collect();
        ripe.sort_by_key(|(_, e)| Reverse((sticky(e), e.sent, e.id)));
        let mut used = 0;
        for (key, e) in ripe {
            let fits = e.bytes <= self.budget - used;
            if fits {
                used += e.bytes;
                if !e.held {
                    hold.push((e.id, key.clone()));
                }
            } else if e.held {
                release.push(e.id);
            }
            e.held = fits;
            e.squeezed = !fits && e.bytes <= self.budget;
        }
        let again = if self.entries.values().any(young) {
            Some(RIPE)
        } else {
            self.entries.values().any(|e| e.dying).then_some(DYING_CHECK)
        };
        Sweep { hold, release, again }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);
    const MS: Duration = Duration::from_millis(1);

    fn held(s: &Sweep<u32>) -> Vec<u32> {
        let mut keys: Vec<u32> = s.hold.iter().map(|h| h.1).collect();
        keys.sort();
        keys
    }

    #[test]
    fn only_buffers_that_live_a_second_are_held_once_and_released_once() {
        let t = Instant::now();
        let mut table = Table::new(100);
        assert!(table.seen(1, || Some(10), t));
        assert!(!table.seen(1, || panic!("chỉ tính cỡ của buffer mới"), t));
        assert!(table.seen(2, || Some(10), t));
        let s = table.sweep(t + SEC - MS, |_| false);
        assert!(s.hold.is_empty() && s.release.is_empty());
        assert_eq!(s.again, Some(RIPE));
        // Buffer 2 chết khi chưa đủ tuổi: không giữ, không phải trả.
        let s = table.sweep(t + SEC, |&k| k == 2);
        assert_eq!(held(&s), [1]);
        assert_eq!((s.release.len(), s.again), (0, None), "không còn gì để chờ thì không hẹn");
        let id = s.hold[0].0;
        let s = table.sweep(t + 2 * SEC, |_| false);
        assert!(s.hold.is_empty() && s.release.is_empty(), "đang giữ rồi thì thôi");
        assert!(table.destroyed(&1));
        assert!(!table.destroyed(&2), "không còn trong bảng");
        let s = table.sweep(t + 3 * SEC, |_| false);
        assert_eq!((s.release.len(), s.again), (0, Some(DYING_CHECK)), "huỷ rồi mà bề mặt còn giữ");
        let s = table.sweep(t + 8 * SEC, |_| true);
        assert_eq!((s.release, s.again), (vec![id], None));
        assert!(table.sweep(t + 9 * SEC, |_| true).release.is_empty());
    }

    #[test]
    fn over_budget_the_least_recently_sent_is_dropped_and_comes_back_when_sent() {
        let t = Instant::now();
        let mut table = Table::new(20);
        for k in 1..=3 {
            table.seen(k, || Some(10), t + k * MS);
        }
        let s = table.sweep(t + 2 * SEC, |_| false);
        assert_eq!(held(&s), [2, 3]);
        let second = s.hold.iter().find(|h| h.1 == 2).unwrap().0;
        assert!(!table.seen(3, || Some(0), t + 7 * SEC), "đang giữ: khỏi quét");
        assert!(table.seen(1, || Some(0), t + 8 * SEC), "bị đẩy ra mà dùng lại: phải quét");
        assert!(!table.seen(1, || Some(0), t + 8 * SEC), "đã xin quét rồi");
        let s = table.sweep(t + 9 * SEC, |_| false);
        assert_eq!(held(&s), [1]);
        assert_eq!(s.release, [second]);
    }

    #[test]
    fn two_rotating_windows_over_budget_do_not_swap_until_one_stops_sending() {
        let t = Instant::now();
        // Mỗi cửa sổ 3 buffer 10 byte, trần 40: không đủ cho cả hai.
        let mut table = Table::new(40);
        let (a, b) = ([1, 2, 3], [4, 5, 6]);
        let mut frame = 0;
        let mut second = |table: &mut Table<u32>, windows: &[[u32; 3]]| {
            for _ in 0..6 {
                for window in windows {
                    table.seen(window[frame % 3], || Some(10), t + frame as u32 * 160 * MS);
                }
                frame += 1;
            }
            table.sweep(t + frame as u32 * 160 * MS, |_| false)
        };
        second(&mut table, &[a, b]);
        assert_eq!(second(&mut table, &[a, b]).hold.len(), 4);
        for _ in 0..10 {
            let s = second(&mut table, &[a, b]);
            assert!(s.hold.is_empty() && s.release.is_empty(), "không đổi qua lại");
        }
        // Cửa sổ có nhiều buffer đang giữ hơn ngừng vẽ: chưa quá 5 giây thì giữ nguyên, quá thì nhường.
        for _ in 0..4 {
            assert!(second(&mut table, &[b]).release.is_empty());
        }
        let mut gained = second(&mut table, &[b]).hold.len();
        gained += second(&mut table, &[b]).hold.len();
        assert_eq!(gained, 1, "cả 3 buffer của cửa sổ còn vẽ được giữ (2 đã giữ sẵn)");
    }

    #[test]
    fn a_buffer_that_cannot_be_held_takes_no_budget() {
        let t = Instant::now();
        let mut table = Table::new(10);
        assert!(!table.seen(1, || None, t + MS), "không cần quét");
        table.seen(2, || Some(10), t);
        assert!(!table.seen(1, || panic!("đã nhớ"), t + 2 * MS));
        let s = table.sweep(t + 2 * SEC, |_| false);
        assert_eq!((held(&s), s.again), (vec![2], None));
    }

    #[test]
    fn a_lost_or_unsent_hold_is_asked_for_again() {
        let t = Instant::now();
        let mut table = Table::new(100);
        table.seen(1, || Some(10), t);
        table.seen(2, || Some(10), t + MS);
        let s = table.sweep(t + 2 * SEC, |_| false);
        table.unsent(s.hold[0].0);
        assert_eq!(table.sweep(t + 3 * SEC, |_| false).hold.len(), 1);
        table.forget_held();
        let s = table.sweep(t + 4 * SEC, |_| false);
        assert_eq!((held(&s), s.release.len()), (vec![1, 2], 0));
    }

    #[test]
    fn a_buffer_larger_than_the_budget_does_not_block_smaller_ones() {
        let t = Instant::now();
        let mut table = Table::new(20);
        table.seen(1, || Some(20), t);
        table.seen(2, || Some(21), t + MS);
        assert_eq!(held(&table.sweep(t + 2 * SEC, |_| false)), [1]);
        assert!(!table.seen(2, || Some(0), t + 3 * SEC), "quét cũng không giữ được");
    }

    #[test]
    fn budget_grows_with_ram_up_to_a_gigabyte() {
        assert_eq!(budget(8 << 30), 256 << 20);
        assert_eq!(budget(32 << 30), 1 << 30);
        assert_eq!(budget(64 << 30), 1 << 30);
    }
}
