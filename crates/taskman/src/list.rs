//! Danh sách tiến trình đang hiện: thứ tự sắp xếp, dòng đang chọn và cuộn. Phần thuần, test được
//! trên mọi hệ điều hành.
//!
//! Dòng đang chọn gắn với một tiến trình (pid + lúc bắt đầu), không với vị trí: danh sách đọc lại
//! mỗi giây và sắp xếp lại theo RAM/CPU, tiến trình đang chọn đổi chỗ thì vệt chọn đi theo nó, để
//! Del / End task không bao giờ trúng tiến trình khác.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::draw::Sort;
use crate::proc::Proc;

/// Một nấc bánh xe chuột cuộn chừng này dòng.
pub const ROWS_PER_NOTCH: f64 = 3.0;

#[derive(Debug)]
pub struct List {
    pub procs: Vec<Proc>,
    /// %CPU của từng tiến trình, cùng thứ tự `procs`.
    pub cpu: Vec<f32>,
    /// Chỉ số của dòng đang chọn trong `procs`.
    pub sel: usize,
    /// Tiến trình đang chọn: (pid, lúc bắt đầu).
    sel_key: Option<(i32, u64)>,
    /// Dòng đầu tiên đang hiện.
    pub scroll: usize,
    pub sort: Sort,
}

fn key(p: &Proc) -> (i32, u64) {
    (p.pid, p.start)
}

fn sort_rows(rows: &mut [(Proc, f32)], sort: Sort) {
    match sort {
        Sort::Ram => rows.sort_by(|a, b| b.0.rss_kb.cmp(&a.0.rss_kb).then(b.0.pid.cmp(&a.0.pid))),
        // Nhiều tiến trình cùng 0%: giữa chúng thì cái nào nhiều RAM hơn lên trước.
        Sort::Cpu => rows.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.rss_kb.cmp(&a.0.rss_kb)).then(b.0.pid.cmp(&a.0.pid))),
    }
}

impl List {
    pub fn new(sort: Sort) -> Self {
        Self { procs: Vec::new(), cpu: Vec::new(), sel: 0, sel_key: None, scroll: 0, sort }
    }

    /// Tiến trình đang chọn.
    pub fn selected(&self) -> Option<&Proc> {
        self.procs.get(self.sel)
    }

    /// Thay bằng kết quả đọc /proc mới (tiến trình và %CPU của nó). Vệt chọn đi theo tiến trình
    /// đang chọn; tiến trình đó đã thoát thì chọn tiến trình đứng ở đúng chỗ nó (cuối danh sách
    /// thì dòng trên). Đang thấy dòng chọn thì cuộn theo để vẫn thấy; người dùng đã cuộn bánh xe đi
    /// chỗ khác thì giữ nguyên chỗ đang xem. Trả về `true` nếu vệt chọn sang tiến trình khác.
    pub fn replace(&mut self, mut rows: Vec<(Proc, f32)>, visible: usize) -> bool {
        let follow = self.sel_visible(visible);
        sort_rows(&mut rows, self.sort);
        (self.procs, self.cpu) = rows.into_iter().unzip();
        self.reselect(follow, visible)
    }

    /// Đổi cách sắp xếp, sắp lại danh sách đang có (không đọc lại /proc: %CPU vẫn đi cùng tiến
    /// trình của nó), về đầu danh sách. Vệt chọn vẫn ở tiến trình đang chọn.
    pub fn set_sort(&mut self, sort: Sort, visible: usize) {
        if sort == self.sort {
            return;
        }
        self.sort = sort;
        let mut rows: Vec<(Proc, f32)> = std::mem::take(&mut self.procs).into_iter().zip(std::mem::take(&mut self.cpu)).collect();
        sort_rows(&mut rows, sort);
        (self.procs, self.cpu) = rows.into_iter().unzip();
        self.reselect(false, visible);
        self.scroll = 0;
    }

    /// Chọn dòng `index` (kẹp vào danh sách) và cuộn để thấy nó. Trả về `true` nếu đổi sang tiến
    /// trình khác.
    pub fn select(&mut self, index: usize, visible: usize) -> bool {
        if self.procs.is_empty() {
            return false;
        }
        let before = self.sel_key;
        self.sel = index.min(self.procs.len() - 1);
        self.sel_key = self.selected().map(key);
        self.follow(visible);
        self.sel_key != before
    }

    /// Dời vệt chọn `delta` dòng (âm: lên trên), dừng ở hai đầu.
    pub fn move_by(&mut self, delta: isize, visible: usize) -> bool {
        self.select(self.sel.saturating_add_signed(delta), visible)
    }

    /// Bấm vào dòng thứ `row` đang hiện. Chỗ trống dưới cuối danh sách thì không chọn gì.
    pub fn select_row(&mut self, row: usize, visible: usize) -> bool {
        let index = self.scroll + row;
        index < self.procs.len() && self.select(index, visible)
    }

    /// Cuộn `delta` dòng (dương: xuống dưới), không dời vệt chọn. Trả về `true` nếu có cuộn.
    pub fn scroll_by(&mut self, delta: i64, visible: usize) -> bool {
        let max = self.procs.len().saturating_sub(visible) as i64;
        let next = (self.scroll as i64 + delta).clamp(0, max) as usize;
        let moved = next != self.scroll;
        self.scroll = next;
        moved
    }

    fn sel_visible(&self, visible: usize) -> bool {
        self.sel >= self.scroll && self.sel < self.scroll + visible
    }

    /// Tìm lại tiến trình đang chọn sau khi danh sách đổi.
    fn reselect(&mut self, follow: bool, visible: usize) -> bool {
        let before = self.sel_key;
        let found = before.and_then(|k| self.procs.iter().position(|p| key(p) == k));
        self.sel = found.unwrap_or_else(|| self.sel.min(self.procs.len().saturating_sub(1)));
        self.sel_key = self.selected().map(key);
        if follow {
            self.follow(visible);
        }
        self.scroll = self.scroll.min(self.procs.len().saturating_sub(visible));
        self.sel_key != before
    }

    /// Cuộn ít nhất có thể để thấy dòng đang chọn.
    fn follow(&mut self, visible: usize) {
        let visible = visible.max(1);
        if self.sel < self.scroll {
            self.scroll = self.sel;
        } else if self.sel >= self.scroll + visible {
            self.scroll = self.sel + 1 - visible;
        }
    }
}

/// Gom các lần cuộn của bánh xe / bàn di chuột thành từng dòng trọn vẹn.
#[derive(Debug, Default)]
pub struct Wheel {
    acc: f64,
}

impl Wheel {
    /// Thêm một lần cuộn dọc theo các trường của sctk (`AxisScroll`): `value120` (120 là một nấc,
    /// compositor mới), `discrete` (số nấc, compositor cũ), `absolute` (pixel, bàn di chuột).
    /// `row_h`: chiều cao một dòng (pixel logic) để bàn di chuột cuộn đúng theo ngón tay. Trả về số
    /// dòng cần cuộn (dương: xuống dưới), phần lẻ giữ lại cho lần sau.
    pub fn add(&mut self, value120: i32, discrete: i32, absolute: f64, row_h: f64) -> i64 {
        self.acc += if value120 != 0 {
            value120 as f64 / 120.0 * ROWS_PER_NOTCH
        } else if discrete != 0 {
            discrete as f64 * ROWS_PER_NOTCH
        } else {
            absolute / row_h
        };
        let rows = self.acc.trunc();
        self.acc -= rows;
        rows as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: i32, rss_kb: u64) -> Proc {
        Proc { pid, comm: format!("p{pid}"), state: 'S', rss_kb, ticks: 0, start: pid as u64 * 10 }
    }

    fn rows(list: &[(i32, u64, f32)]) -> Vec<(Proc, f32)> {
        list.iter().map(|&(pid, rss, cpu)| (p(pid, rss), cpu)).collect()
    }

    fn pids(l: &List) -> Vec<i32> {
        l.procs.iter().map(|p| p.pid).collect()
    }

    #[test]
    fn selection_follows_the_process_when_the_order_changes() {
        let mut l = List::new(Sort::Ram);
        l.replace(rows(&[(1, 300, 0.0), (2, 200, 0.0), (3, 100, 0.0)]), 10);
        l.select(1, 10);
        assert_eq!(l.selected().unwrap().pid, 2);
        // Tiến trình 3 phình lên đứng đầu: vệt chọn vẫn ở tiến trình 2 (giờ ở dòng 2).
        let changed = l.replace(rows(&[(1, 300, 0.0), (2, 200, 0.0), (3, 900, 0.0)]), 10);
        assert_eq!(pids(&l), [3, 1, 2]);
        assert_eq!((l.sel, l.selected().unwrap().pid, changed), (2, 2, false));
    }

    #[test]
    fn a_reused_pid_is_another_process() {
        let mut l = List::new(Sort::Ram);
        l.replace(rows(&[(1, 300, 0.0), (2, 200, 0.0)]), 10);
        l.select(1, 10);
        let mut new = rows(&[(1, 300, 0.0), (2, 200, 0.0)]);
        new[1].0.start = 999; // pid 2 đã chết, pid được cấp lại cho tiến trình mới
        assert!(l.replace(new, 10), "không coi là cùng tiến trình");
    }

    #[test]
    fn a_vanished_selection_moves_to_the_neighbour() {
        let mut l = List::new(Sort::Ram);
        l.replace(rows(&[(1, 400, 0.0), (2, 300, 0.0), (3, 200, 0.0), (4, 100, 0.0)]), 10);
        l.select(1, 10);
        assert!(l.replace(rows(&[(1, 400, 0.0), (3, 200, 0.0), (4, 100, 0.0)]), 10));
        assert_eq!((l.sel, l.selected().unwrap().pid), (1, 3), "dòng kề dưới, cùng vị trí");
        l.select(2, 10);
        assert!(l.replace(rows(&[(1, 400, 0.0), (3, 200, 0.0)]), 10));
        assert_eq!((l.sel, l.selected().unwrap().pid), (1, 3), "dòng cuối biến mất: dòng trên");
        assert!(l.replace(Vec::new(), 10));
        assert_eq!((l.sel, l.selected()), (0, None));
        l.replace(rows(&[(5, 1, 0.0)]), 10);
        assert_eq!(l.selected().unwrap().pid, 5, "danh sách trống rồi có lại: chọn dòng đầu");
    }

    #[test]
    fn scroll_keeps_the_selection_in_view() {
        let mut l = List::new(Sort::Ram);
        let many: Vec<(i32, u64, f32)> = (1..=20).map(|i| (i, 1000 - i as u64, 0.0)).collect();
        l.replace(rows(&many), 5);
        l.select(7, 5);
        assert_eq!(l.scroll, 3, "dòng 7 là dòng cuối đang hiện");
        // Tiến trình đang chọn (pid 8) tụt xuống cuối danh sách: cuộn theo nó.
        let mut moved = many.clone();
        moved[7].1 = 1;
        l.replace(rows(&moved), 5);
        assert_eq!((l.sel, l.scroll), (19, 15));
        l.move_by(-100, 5);
        assert_eq!((l.sel, l.scroll), (0, 0), "dừng ở đầu");
        l.move_by(100, 5);
        assert_eq!((l.sel, l.scroll), (19, 15), "dừng ở cuối");
    }

    #[test]
    fn wheel_scroll_is_clamped_and_leaves_the_selection_alone() {
        let mut l = List::new(Sort::Ram);
        let many: Vec<(i32, u64, f32)> = (1..=20).map(|i| (i, 1000 - i as u64, 0.0)).collect();
        l.replace(rows(&many), 5);
        assert!(l.scroll_by(3, 5));
        assert_eq!((l.scroll, l.sel), (3, 0));
        assert!(l.scroll_by(100, 5));
        assert_eq!(l.scroll, 15, "không cuộn quá dòng cuối");
        assert!(!l.scroll_by(1, 5));
        assert!(l.scroll_by(-100, 5));
        assert_eq!(l.scroll, 0);
        // Đã cuộn khỏi dòng chọn: đọc lại /proc không kéo về.
        l.scroll_by(10, 5);
        l.replace(rows(&many), 5);
        assert_eq!(l.scroll, 10);
        // Danh sách ngắn lại: cuộn không vượt quá cuối.
        l.replace(rows(&many[..8]), 5);
        assert_eq!(l.scroll, 3);
    }

    #[test]
    fn clicking_below_the_list_selects_nothing() {
        let mut l = List::new(Sort::Ram);
        l.replace(rows(&[(1, 300, 0.0), (2, 200, 0.0)]), 10);
        assert!(l.select_row(1, 10));
        assert!(!l.select_row(5, 10));
        assert_eq!(l.selected().unwrap().pid, 2);
        assert!(!l.select_row(1, 10), "bấm lại đúng dòng đang chọn: không đổi");
    }

    #[test]
    fn changing_the_sort_keeps_cpu_with_its_process() {
        let mut l = List::new(Sort::Ram);
        l.replace(rows(&[(1, 300, 5.0), (2, 200, 50.0), (3, 100, 0.0)]), 10);
        l.select(0, 10);
        l.set_sort(Sort::Cpu, 10);
        assert_eq!(pids(&l), [2, 1, 3]);
        assert_eq!(l.cpu, [50.0, 5.0, 0.0]);
        assert_eq!((l.sel, l.selected().unwrap().pid, l.scroll), (1, 1, 0));
        l.set_sort(Sort::Ram, 10);
        assert_eq!(pids(&l), [1, 2, 3]);
        assert_eq!(l.cpu, [5.0, 50.0, 0.0]);
    }

    #[test]
    fn cpu_sort_breaks_ties_by_memory() {
        let mut l = List::new(Sort::Cpu);
        l.replace(rows(&[(1, 100, 0.0), (2, 300, 0.0), (3, 200, 7.0)]), 10);
        assert_eq!(pids(&l), [3, 2, 1]);
    }

    #[test]
    fn wheel_turns_notches_and_pixels_into_rows() {
        let mut w = Wheel::default();
        assert_eq!(w.add(120, 1, 15.0, 26.0), 3, "value120 thắng discrete và absolute");
        assert_eq!(w.add(-120, 0, -15.0, 26.0), -3);
        assert_eq!(w.add(0, 1, 15.0, 26.0), 3, "compositor cũ: discrete");
        assert_eq!(w.add(60, 0, 0.0, 26.0), 1, "nửa nấc chuột cuộn mịn: 1,5 dòng");
        assert_eq!(w.add(60, 0, 0.0, 26.0), 2, "phần lẻ được giữ lại");
        assert_eq!(w.add(0, 0, 13.0, 26.0), 0, "bàn di chuột: nửa dòng chưa cuộn");
        assert_eq!(w.add(0, 0, 13.0, 26.0), 1);
    }
}
