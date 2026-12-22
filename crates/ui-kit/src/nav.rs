//! Đi bằng bàn phím giữa các vùng bấm: mũi tên đi theo vị trí trên màn hình (như d-pad), Tab đi theo
//! nhóm. Làm việc trên danh sách [`Region`] mà lần vẽ gần nhất đã ghi, nên bố cục đổi thì đường đi đổi
//! theo, không phải khai riêng thứ tự.

use crate::Region;

/// Hướng của một phím mũi tên.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Khoảng [lo, hi) của vùng dọc theo hướng đi, và theo chiều ngang của hướng đi. Hướng ngược (trái, lên)
/// thì đổi dấu, để "đi tới" luôn là tăng.
fn spans<H>(r: &Region<H>, dir: Dir) -> ((f32, f32), (f32, f32)) {
    match dir {
        Dir::Right => ((r.x0, r.x1), (r.y0, r.y1)),
        Dir::Left => ((-r.x1, -r.x0), (r.y0, r.y1)),
        Dir::Down => ((r.y0, r.y1), (r.x0, r.x1)),
        Dir::Up => ((-r.y1, -r.y0), (r.x0, r.x1)),
    }
}

/// Vùng kế tiếp từ `from` theo hướng `dir`: gần nhất phía trước, ưu tiên vùng cùng hàng (cùng cột) với
/// `from`. `None` khi hết đường, để nơi gọi quyết định sang khung khác hay đứng yên.
pub fn step<H: Copy>(regions: &[Region<H>], from: &Region<H>, dir: Dir) -> Option<H> {
    let ((_, front), (lo, hi)) = spans(from, dir);
    let mid = (lo + hi) / 2.0;
    let mut best: Option<((bool, f32, f32), H)> = None;
    for r in regions {
        let ((back, _), (rlo, rhi)) = spans(r, dir);
        // Phía trước hẳn (cho chạm mép nhau một chút, vùng bấm hay rộng hơn hình).
        let gap = back - front;
        if gap < -4.0 {
            continue;
        }
        let overlaps = rlo < hi && rhi > lo;
        // Vùng nằm gọn trong bề ngang của `from` (từ thanh trượt xuống hàng nút): tính từ đầu hàng, không
        // từ giữa.
        let cross = if rlo >= lo && rhi <= hi { rlo - lo } else { ((rlo + rhi) / 2.0 - mid).abs() };
        // Không cùng hàng thì khoảng lệch tính nặng gấp đôi, xếp sau mọi vùng cùng hàng.
        let score = if overlaps { (false, gap, cross) } else { (true, gap + 2.0 * cross, cross) };
        if best.as_ref().is_none_or(|(b, _)| score.partial_cmp(b).is_some_and(|o| o.is_lt())) {
            best = Some((score, r.hit));
        }
    }
    best.map(|(_, hit)| hit)
}

/// Vùng gần toạ độ `at` nhất theo chiều dọc (`vertical`) hay ngang: chỗ vào một khung khi đi ngang từ
/// khung bên cạnh.
pub fn nearest<H: Copy>(regions: &[Region<H>], at: f32, vertical: bool) -> Option<H> {
    let distance = |r: &Region<H>| {
        let (lo, hi) = if vertical { (r.y0, r.y1) } else { (r.x0, r.x1) };
        (at - (lo + hi) / 2.0).abs()
    };
    regions.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))).map(|r| r.hit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lưới như bảng điều khiển: hai cột ô, một ô rộng cạnh một ô vuông, một thanh hết bề ngang, hàng nút.
    fn grid() -> Vec<Region<&'static str>> {
        vec![
            Region::rect(14.0, 14.0, 161.0, 58.0, "wifi"),
            Region::rect(185.0, 14.0, 161.0, 58.0, "bt"),
            Region::rect(14.0, 82.0, 161.0, 58.0, "night"),
            Region::rect(185.0, 82.0, 161.0, 58.0, "clip"),
            Region::rect(14.0, 150.0, 264.0, 58.0, "display"),
            Region::rect(288.0, 150.0, 58.0, 58.0, "accent"),
            Region::rect(40.0, 220.0, 260.0, 32.0, "volume"),
            Region::rect(14.0, 300.0, 40.0, 40.0, "lock"),
            Region::rect(306.0, 300.0, 40.0, 40.0, "off"),
        ]
    }

    fn go(from: &str, dir: Dir) -> Option<&'static str> {
        let g = grid();
        let at = *g.iter().find(|r| r.hit == from).unwrap();
        step(&g, &at, dir)
    }

    #[test]
    fn arrows_follow_the_layout() {
        assert_eq!(go("wifi", Dir::Right), Some("bt"));
        assert_eq!(go("bt", Dir::Left), Some("wifi"));
        assert_eq!(go("wifi", Dir::Down), Some("night"));
        assert_eq!(go("clip", Dir::Up), Some("bt"), "cùng cột, không nhảy chéo");
        assert_eq!(go("night", Dir::Down), Some("display"));
        assert_eq!(go("display", Dir::Right), Some("accent"));
        assert_eq!(go("accent", Dir::Down), Some("volume"));
        assert_eq!(go("accent", Dir::Up), Some("clip"));
        assert_eq!(go("volume", Dir::Down), Some("lock"), "không nút nào ở giữa: nút gần nhất");
        assert_eq!(go("off", Dir::Up), Some("accent"), "nút tắt máy nằm ngoài thanh trượt nên lên thẳng ô Accent");
    }

    #[test]
    fn edges_return_nothing() {
        assert_eq!(go("wifi", Dir::Left), None);
        assert_eq!(go("wifi", Dir::Up), None);
        assert_eq!(go("off", Dir::Down), None);
        assert_eq!(go("bt", Dir::Right), None);
    }

    /// Từ mọi vùng đi được tới mọi vùng khác chỉ bằng mũi tên.
    #[test]
    fn every_region_is_reachable() {
        let g = grid();
        for start in &g {
            let mut seen = vec![start.hit];
            let mut i = 0;
            while i < seen.len() {
                for dir in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
                    if let Some(hit) = go(seen[i], dir)
                        && !seen.contains(&hit)
                    {
                        seen.push(hit);
                    }
                }
                i += 1;
            }
            assert_eq!(seen.len(), g.len(), "từ {}: {seen:?}", start.hit);
        }
    }

    #[test]
    fn nearest_enters_at_the_same_height() {
        let g = grid();
        assert_eq!(nearest(&g, 236.0, true), Some("volume"));
        assert_eq!(nearest(&g, -50.0, true), Some("wifi"));
        assert_eq!(nearest::<u8>(&[], 0.0, true), None);
    }
}
