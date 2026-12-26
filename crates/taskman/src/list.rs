//! Danh sách tiến trình đang hiện: thứ tự sắp xếp, dòng đang chọn và cuộn. Phần thuần, test được
//! trên mọi hệ điều hành.
//!
//! Dòng đang chọn gắn với một tiến trình (pid + lúc bắt đầu), không với vị trí: danh sách đọc lại
//! mỗi giây và sắp xếp lại theo RAM/CPU, tiến trình đang chọn đổi chỗ thì vệt chọn đi theo nó, để
//! Del / End task không bao giờ trúng tiến trình khác. Tiến trình đang chọn thoát thì không còn gì
//! được chọn (Del không làm gì) tới khi người dùng chọn lại: không tự chuyển sang tiến trình bên
//! cạnh, vì người đang bấm Del liên tục chờ tiến trình cũ thoát sẽ kết thúc nhầm tiến trình đó.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::draw::Sort;
use crate::proc::{Proc, Row};

/// Một nấc bánh xe chuột cuộn chừng này dòng.
pub const ROWS_PER_NOTCH: f64 = 3.0;

#[derive(Debug)]
pub struct List {
    pub rows: Vec<Row>,
    /// Chỉ số của dòng đang chọn trong `rows`. Không có gì được chọn (`sel_key` trống) thì là chỗ
    /// của tiến trình vừa thoát, để phím lên / xuống chọn dòng ngay trên / dưới chỗ đó.
    sel: usize,
    /// Tiến trình đang chọn: (pid, lúc bắt đầu).
    sel_key: Option<(i32, u64)>,
    /// Chưa từng chọn gì: lần đầu danh sách có tiến trình thì chọn dòng đầu.
    fresh: bool,
    /// Dòng đầu tiên đang hiện.
    pub scroll: usize,
    pub sort: Sort,
}

fn key(r: &Row) -> (i32, u64) {
    (r.proc.pid, r.proc.start)
}

/// Sắp giảm dần theo cột `sort`. Nhiều tiến trình bằng nhau (cùng 0%, cùng không có swap): giữa chúng
/// thì cái nào nhiều RAM hơn lên trước, rồi pid lớn hơn (mới hơn).
fn sort_rows(rows: &mut [Row], sort: Sort) {
    let gpu = |r: &Row| r.gpu.map_or((-1.0, 0), |g| (g.busy.unwrap_or(0.0), g.mem_kb));
    rows.sort_by(|a, b| {
        let first = match sort {
            Sort::Ram => std::cmp::Ordering::Equal,
            Sort::Cpu => b.cpu.total_cmp(&a.cpu),
            Sort::Swap => b.proc.swap_kb.cmp(&a.proc.swap_kb),
            Sort::Disk => b.disk().total_cmp(&a.disk()),
            Sort::Gpu => {
                let (ga, gb) = (gpu(a), gpu(b));
                gb.0.total_cmp(&ga.0).then(gb.1.cmp(&ga.1))
            }
        };
        first.then(b.proc.rss_kb.cmp(&a.proc.rss_kb)).then(b.proc.pid.cmp(&a.proc.pid))
    });
}

impl List {
    pub fn new(sort: Sort) -> Self {
        Self { rows: Vec::new(), sel: 0, sel_key: None, fresh: true, scroll: 0, sort }
    }

    /// Tiến trình đang chọn.
    pub fn selected(&self) -> Option<&Proc> {
        self.selected_row().map(|r| &r.proc)
    }

    pub fn selected_row(&self) -> Option<&Row> {
        self.sel_key.and_then(|_| self.rows.get(self.sel))
    }

    /// Chỉ số của dòng đang chọn trong `rows` (không có gì được chọn: `None`).
    pub fn selected_index(&self) -> Option<usize> {
        self.selected().map(|_| self.sel)
    }

    /// (pid, lúc bắt đầu) của `visible` dòng đang hiện, từ trên xuống.
    pub fn visible_keys(&self, visible: usize) -> Vec<(i32, u64)> {
        self.rows.iter().skip(self.scroll).take(visible).map(key).collect()
    }

    /// Thay bằng kết quả đọc /proc mới (tiến trình và tốc độ của nó). Vệt chọn đi theo tiến trình
    /// đang chọn; tiến trình đó đã thoát thì bỏ chọn. Đang thấy dòng chọn thì cuộn theo để vẫn
    /// thấy; người dùng đã cuộn bánh xe đi chỗ khác thì giữ nguyên chỗ đang xem. Trả về `true` nếu
    /// tiến trình đang chọn đổi (kể cả thành không chọn gì).
    pub fn replace(&mut self, mut rows: Vec<Row>, visible: usize) -> bool {
        let follow = self.sel_key.is_some() && self.sel_visible(visible);
        sort_rows(&mut rows, self.sort);
        self.rows = rows;
        self.reselect(follow, visible)
    }

    /// Đổi cách sắp xếp, sắp lại danh sách đang có (không đọc lại /proc: số đo vẫn đi cùng tiến
    /// trình của nó), về đầu danh sách. Vệt chọn vẫn ở tiến trình đang chọn.
    pub fn set_sort(&mut self, sort: Sort, visible: usize) {
        if sort == self.sort {
            return;
        }
        self.sort = sort;
        sort_rows(&mut self.rows, sort);
        self.reselect(false, visible);
        self.scroll = 0;
    }

    /// Chọn dòng `index` (kẹp vào danh sách) và cuộn để thấy nó. Trả về `true` nếu đổi sang tiến
    /// trình khác.
    pub fn select(&mut self, index: usize, visible: usize) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let before = self.sel_key;
        self.sel = index.min(self.rows.len() - 1);
        self.sel_key = self.rows.get(self.sel).map(key);
        self.fresh = false;
        self.follow(visible);
        self.sel_key != before
    }

    /// Chọn tiến trình `k` (pid, lúc bắt đầu) nếu nó còn trong danh sách.
    pub fn select_key(&mut self, k: (i32, u64), visible: usize) -> bool {
        self.rows.iter().position(|p| key(p) == k).is_some_and(|i| self.select(i, visible))
    }

    /// Dời vệt chọn `delta` dòng (âm: lên trên), dừng ở hai đầu. Không có gì được chọn (tiến
    /// trình đang chọn vừa thoát, `sel` là chỗ của nó) thì tính từ khe nó để lại: xuống một dòng
    /// là dòng ngay dưới khe, lên một dòng là dòng ngay trên.
    pub fn move_by(&mut self, delta: isize, visible: usize) -> bool {
        let index = if self.sel_key.is_none() && delta > 0 {
            self.sel.saturating_add(delta.unsigned_abs()).saturating_sub(1)
        } else {
            self.sel.saturating_add_signed(delta)
        };
        self.select(index, visible)
    }

    /// Bấm vào dòng thứ `row` đang hiện. Chỗ trống dưới cuối danh sách thì không chọn gì.
    pub fn select_row(&mut self, row: usize, visible: usize) -> bool {
        let index = self.scroll + row;
        index < self.rows.len() && self.select(index, visible)
    }

    /// Cuộn `delta` dòng (dương: xuống dưới), không dời vệt chọn. Trả về `true` nếu có cuộn.
    pub fn scroll_by(&mut self, delta: i64, visible: usize) -> bool {
        let max = self.rows.len().saturating_sub(visible) as i64;
        let next = (self.scroll as i64 + delta).clamp(0, max) as usize;
        let moved = next != self.scroll;
        self.scroll = next;
        moved
    }

    fn sel_visible(&self, visible: usize) -> bool {
        self.sel >= self.scroll && self.sel < self.scroll + visible
    }

    /// Tìm lại tiến trình đang chọn sau khi danh sách đổi; nó đã thoát thì bỏ chọn (giữ chỗ của nó
    /// trong `sel` cho phím lên / xuống).
    fn reselect(&mut self, follow: bool, visible: usize) -> bool {
        let before = self.sel_key;
        match before.and_then(|k| self.rows.iter().position(|p| key(p) == k)) {
            Some(i) => self.sel = i,
            None if self.fresh && !self.rows.is_empty() => {
                self.sel = 0;
                self.sel_key = self.rows.first().map(key);
                self.fresh = false;
            }
            None => {
                self.sel = self.sel.min(self.rows.len());
                self.sel_key = None;
            }
        }
        if follow {
            self.follow(visible);
        }
        self.scroll = self.scroll.min(self.rows.len().saturating_sub(visible));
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
        Proc { start: pid as u64 * 10, ..Proc::new(pid, &format!("p{pid}"), 'S', rss_kb) }
    }

    fn rows(list: &[(i32, u64, f32)]) -> Vec<Row> {
        list.iter().map(|&(pid, rss, cpu)| Row::new(p(pid, rss), cpu)).collect()
    }

    fn pids(l: &List) -> Vec<i32> {
        l.rows.iter().map(|r| r.proc.pid).collect()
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
        new[1].proc.start = 999; // pid 2 đã chết, pid được cấp lại cho tiến trình mới
        assert!(l.replace(new, 10), "không coi là cùng tiến trình");
    }

    #[test]
    fn the_first_list_selects_its_top_row() {
        let mut l = List::new(Sort::Ram);
        assert!(!l.replace(Vec::new(), 10), "chưa có gì để chọn");
        assert_eq!(l.selected(), None);
        assert!(l.replace(rows(&[(1, 400, 0.0), (2, 300, 0.0)]), 10));
        assert_eq!((l.selected_index(), l.selected().unwrap().pid), (Some(0), 1));
    }

    #[test]
    fn a_vanished_selection_is_cleared_not_moved_to_the_neighbour() {
        let mut l = List::new(Sort::Ram);
        l.replace(rows(&[(1, 400, 0.0), (2, 300, 0.0), (3, 200, 0.0), (4, 100, 0.0)]), 10);
        l.select(1, 10);
        assert!(l.replace(rows(&[(1, 400, 0.0), (3, 200, 0.0), (4, 100, 0.0)]), 10), "đổi thành không chọn gì");
        assert_eq!((l.selected(), l.selected_index()), (None, None), "Del không được trúng tiến trình 3");
        assert!(!l.replace(rows(&[(1, 400, 0.0), (3, 200, 0.0), (4, 100, 0.0)]), 10), "đọc lại: vẫn không chọn gì");
        assert_eq!(l.selected(), None);
        // Phím xuống: dòng ngay dưới chỗ tiến trình 2 đã đứng; phím lên: dòng ngay trên.
        assert!(l.move_by(1, 10));
        assert_eq!(l.selected().unwrap().pid, 3);
        l.select(1, 10);
        l.replace(rows(&[(1, 400, 0.0), (4, 100, 0.0)]), 10);
        assert!(l.move_by(-1, 10));
        assert_eq!(l.selected().unwrap().pid, 1);
        // Dòng cuối biến mất rồi danh sách trống: không chọn gì, có lại cũng không tự chọn.
        l.select(1, 10);
        assert!(l.replace(rows(&[(1, 400, 0.0)]), 10));
        assert_eq!(l.selected(), None);
        assert!(l.move_by(1, 10), "khe ở cuối: xuống chọn dòng cuối");
        assert_eq!(l.selected().unwrap().pid, 1);
        assert!(l.replace(Vec::new(), 10));
        assert!(!l.replace(rows(&[(5, 1, 0.0)]), 10));
        assert_eq!(l.selected(), None, "danh sách trống rồi có lại: chờ người dùng chọn");
        assert!(l.select_row(0, 10));
        assert_eq!(l.selected().unwrap().pid, 5);
    }

    #[test]
    fn select_by_key_finds_the_process_wherever_it_is_now() {
        let mut l = List::new(Sort::Ram);
        l.replace(rows(&[(1, 300, 0.0), (2, 200, 0.0), (3, 100, 0.0)]), 10);
        l.select(1, 10);
        let drawn = l.visible_keys(10);
        assert_eq!(drawn.iter().map(|k| k.0).collect::<Vec<_>>(), [1, 2, 3]);
        // Danh sách sắp lại: dòng 0 giờ là tiến trình 3, người dùng nhắm tiến trình 1 đã thấy ở đó.
        l.replace(rows(&[(1, 300, 0.0), (2, 200, 0.0), (3, 900, 0.0)]), 10);
        assert!(l.select_key(drawn[0], 10));
        assert_eq!(l.selected().unwrap().pid, 1);
        assert!(!l.select_key((7, 70), 10), "đã thoát: không chọn gì khác");
        assert_eq!(l.selected().unwrap().pid, 1);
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
        assert_eq!(l.rows.iter().map(|r| r.cpu).collect::<Vec<_>>(), [50.0, 5.0, 0.0]);
        assert_eq!((l.sel, l.selected().unwrap().pid, l.scroll), (1, 1, 0));
        l.set_sort(Sort::Ram, 10);
        assert_eq!(pids(&l), [1, 2, 3]);
        assert_eq!(l.rows.iter().map(|r| r.cpu).collect::<Vec<_>>(), [5.0, 50.0, 0.0]);
    }

    #[test]
    fn swap_disk_and_gpu_sorts_put_unknowns_last() {
        use crate::proc::Gpu;
        let mut r = rows(&[(1, 100, 0.0), (2, 300, 0.0), (3, 200, 0.0), (4, 50, 0.0)]);
        r[0].proc.swap_kb = 900;
        r[2].proc.swap_kb = 10;
        r[0].io = Some((0.0, 0.0));
        r[2].io = Some((5.0, 1.0));
        r[3].io = Some((0.0, 1.0));
        r[0].gpu = Some(Gpu { busy: None, mem_kb: 4000 });
        r[3].gpu = Some(Gpu { busy: Some(12.0), mem_kb: 10 });
        let mut l = List::new(Sort::Swap);
        l.replace(r.clone(), 10);
        assert_eq!(pids(&l), [1, 3, 2, 4], "không có swap: theo RAM");
        l.set_sort(Sort::Disk, 10);
        assert_eq!(pids(&l), [3, 4, 1, 2], "không đọc được (người khác): cuối");
        l.set_sort(Sort::Gpu, 10);
        assert_eq!(pids(&l), [4, 1, 2, 3], "có %bận trước, rồi bộ nhớ GPU, không dùng GPU: cuối");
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
