//! Đường đi của bàn phím trong trung tâm điều khiển: chỗ nào dừng được, mũi tên và Tab đi tới đâu, phím
//! cách làm gì. Mọi thứ suy từ danh sách vùng bấm của lần vẽ gần nhất, nên nút mới thêm vào trang nào thì
//! đi tới được ngay, không phải khai thứ tự.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use ui_kit::nav::{self, Dir};

use super::panel::{PRegion, Page, PanelHit, Ui};
use crate::model::tray::TrayItem;

/// Nút nhỏ nằm trong một ô, một dòng khác: có phím riêng (phím cách, Delete, →), mũi tên bỏ qua.
fn is_stop(hit: PanelHit) -> bool {
    !matches!(
        hit,
        PanelHit::WifiToggle | PanelHit::BtToggle | PanelHit::NightToggle | PanelHit::Mute | PanelHit::ClipItem(_) | PanelHit::WindowClose(_)
    ) && !is_row_button(hit)
}

/// Nút trên một dòng của trang Clipboard (danh sách đó tự đi bằng ↑ ↓).
pub fn is_row_button(hit: PanelHit) -> bool {
    matches!(hit, PanelHit::ClipStar(_) | PanelHit::ClipQr(_) | PanelHit::ClipEdit(_) | PanelHit::ClipDelete(_))
}

/// Khối mà Tab nhảy qua lại: Tab đi từng khối, mũi tên đi từng nút.
fn block(hit: PanelHit) -> u8 {
    use PanelHit::*;
    match hit {
        Back | Switch | Scan | ClipClear => HEADER,
        WifiOpen | WifiToggle | BtOpen | BtToggle | NightOpen | NightToggle | ClipOpen | DisplayOpen | AccentOpen => 1,
        Volume | Mute | Brightness => 2,
        MediaPrev | MediaPlayPause | MediaNext => 3,
        TrayItem(_) => 4,
        MonthPrev | MonthNext | MonthToday => 5,
        Power(_) => 6,
        AccentPreset(_) => 7,
        AccentField | AccentApply => 8,
        DesktopTabs(_) => 9,
        DisplayKeep | DisplayRevert => 10,
        DisplayMode(_) => 11,
        ClipShowAll | ClipShowStarred => 12,
        // Mỗi màn hình của trang Display một khối.
        DisplayOn(i, _) | DisplayPrimary(i) | DisplayScale(i, _) | DisplayRate(i, _) | DisplayResolution(i, ..) => 20 + i as u8,
        _ => 13,
    }
}

const HEADER: u8 = 0;

/// Các chỗ dừng, theo thứ tự vẽ. Ô có nhiều vùng cùng việc thì lấy vùng lớn nhất.
fn stops(regions: &[PRegion]) -> Vec<PRegion> {
    let area = |r: &PRegion| (r.x1 - r.x0) * (r.y1 - r.y0);
    let mut out: Vec<PRegion> = Vec::new();
    for r in regions.iter().filter(|r| is_stop(r.hit)) {
        match out.iter_mut().find(|o| o.hit == r.hit) {
            Some(o) if area(o) < area(r) => *o = *r,
            Some(_) => {}
            None => out.push(*r),
        }
    }
    out
}

/// Các khối theo thứ tự vẽ, và nút bàn phím vào khối đó: nút đầu tiên, trừ khối có nút chính đứng sau nút
/// huỷ (Save, Keep): Enter ngay sau Tab phải là việc chính.
fn blocks(regions: &[PRegion]) -> Vec<(u8, PanelHit)> {
    let mut out: Vec<(u8, PanelHit)> = Vec::new();
    for hit in stops(regions).iter().map(|r| r.hit) {
        match out.iter_mut().find(|(b, _)| *b == block(hit)) {
            Some(entry) if matches!(hit, PanelHit::ClipEditSave | PanelHit::DisplayKeep) => entry.1 = hit,
            Some(_) => {}
            None => out.push((block(hit), hit)),
        }
    }
    out
}

/// Vùng của chỗ đang chọn, nếu nó còn trên bảng.
pub fn region(regions: &[PRegion], hit: PanelHit) -> Option<PRegion> {
    let area = |r: &&PRegion| (r.x1 - r.x0) * (r.y1 - r.y0);
    regions.iter().filter(|r| r.hit == hit).max_by(|a, b| area(a).total_cmp(&area(b))).copied()
}

/// Chỗ bàn phím vào trang: nút đầu tiên của nội dung; trang chưa có gì thì công tắc, nút tìm ở đầu trang,
/// cuối cùng mới tới nút quay lại.
pub fn first(regions: &[PRegion]) -> Option<PanelHit> {
    if let Some((_, hit)) = blocks(regions).into_iter().find(|(b, _)| *b != HEADER) {
        return Some(hit);
    }
    let header: Vec<PanelHit> = stops(regions).iter().map(|r| r.hit).collect();
    let find = |f: &dyn Fn(PanelHit) -> bool| header.iter().copied().find(|h| f(*h));
    find(&|h| h == PanelHit::Switch).or_else(|| find(&|h| h != PanelHit::Back)).or_else(|| find(&|_| true))
}

/// Mũi tên từ `from`; `None`: hết đường theo hướng đó.
pub fn arrow(regions: &[PRegion], from: PanelHit, dir: Dir) -> Option<PanelHit> {
    let at = region(regions, from)?;
    let others: Vec<PRegion> = stops(regions).into_iter().filter(|r| r.hit != from).collect();
    nav::step(&others, &at, dir)
}

/// Tab (hay Shift+Tab khi `back`) từ `from`: nút đầu của khối kế; `None`: hết bảng. Chưa chọn chỗ nào thì
/// vào nội dung trang ([`first`]), hay khối cuối khi đi ngược.
pub fn tab(regions: &[PRegion], from: Option<PanelHit>, back: bool) -> Option<PanelHit> {
    let blocks = blocks(regions);
    let Some(from) = from else {
        return if back { blocks.last().map(|b| b.1) } else { first(regions) };
    };
    let i = blocks.iter().position(|(b, _)| *b == block(from))?;
    let next = if back { i.checked_sub(1)? } else { i + 1 };
    blocks.get(next).map(|b| b.1)
}

/// Chỗ vào bảng khi đi ngang từ danh sách app: nút ngoài cùng bên trái ngang tầm `y` nhất (`y`: pixel logic
/// của bảng).
pub fn enter(regions: &[PRegion], y: f32) -> Option<PanelHit> {
    let stops = stops(regions);
    let content: Vec<PRegion> = stops.iter().filter(|r| block(r.hit) != HEADER).copied().collect();
    let list = if content.is_empty() { &stops } else { &content };
    // Bỏ các nút có nút khác nằm bên trái cùng hàng.
    let leftmost: Vec<PRegion> = list.iter().filter(|r| !list.iter().any(|o| o.x1 <= r.x0 + 1.0 && o.y0 < r.y1 && o.y1 > r.y0)).copied().collect();
    nav::nearest(&leftmost, y, true)
}

/// Chỗ thay cho nút ở `at` vừa biến mất: nút gần chỗ đó nhất (đóng một cửa sổ thì sang cửa sổ vừa dồn lên).
/// Nút trên dòng clipboard thì chỉ thay bằng nút trên dòng: xoá mục cuối thì sang nút xoá của mục trên nó.
pub fn replacement(regions: &[PRegion], at: &PRegion) -> Option<PanelHit> {
    let near = if is_row_button(at.hit) { regions.iter().filter(|r| is_row_button(r.hit)).copied().collect() } else { stops(regions) };
    let centre = |r: &PRegion| ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0);
    let (x, y) = centre(at);
    let distance = |r: &PRegion| {
        let (rx, ry) = centre(r);
        (rx - x).hypot(ry - y)
    };
    near.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))).map(|r| r.hit)
}

/// Nút mà Enter (hay phím cách khi `space`) bấm ở `hit`; phím cách bật / tắt tại chỗ, không mở trang.
/// Thanh trượt không bấm được như nút (bấm là kéo mức tới chỗ bấm): chỉ thanh âm lượng có việc là tắt tiếng.
pub fn press(hit: PanelHit, space: bool) -> Option<PanelHit> {
    Some(match hit {
        PanelHit::Volume => PanelHit::Mute,
        _ if is_slider(hit) => return None,
        PanelHit::WifiOpen if space => PanelHit::WifiToggle,
        PanelHit::BtOpen if space => PanelHit::BtToggle,
        PanelHit::NightOpen if space => PanelHit::NightToggle,
        other => other,
    })
}

/// Phím Delete ở `hit` (trang Windows: đóng cửa sổ đó).
pub fn delete(hit: PanelHit) -> Option<PanelHit> {
    match hit {
        PanelHit::Window(id) => Some(PanelHit::WindowClose(id)),
        _ => None,
    }
}

/// Thanh trượt: ← → đổi mức chứ không đi chỗ khác.
pub fn is_slider(hit: PanelHit) -> bool {
    matches!(hit, PanelHit::Volume | PanelHit::Brightness | PanelHit::NightTemp)
}

/// Ô ở trang chính đã mở trang này: lùi về thì chọn lại đúng ô đó.
pub fn origin(ui: &Ui, tray: &[TrayItem]) -> Option<PanelHit> {
    match ui.page {
        Page::Wifi => Some(PanelHit::WifiOpen),
        Page::Bluetooth => Some(PanelHit::BtOpen),
        Page::NightLight => Some(PanelHit::NightOpen),
        Page::Clipboard => Some(PanelHit::ClipOpen),
        Page::Display => Some(PanelHit::DisplayOpen),
        Page::Accent => Some(PanelHit::AccentOpen),
        Page::Tray => tray.iter().position(|t| Some(&t.key) == ui.tray_key.as_ref()).map(PanelHit::TrayItem),
        Page::Main | Page::Windows | Page::TabMenu | Page::Calendar => None,
    }
}

/// ← → giữa các nút trên dòng `item` của trang Clipboard; từ dòng đó (`from` là `None`) → vào nút đầu.
/// `None`: về lại dòng.
pub fn row_button(regions: &[PRegion], from: Option<PanelHit>, item: usize, dir: Dir) -> Option<PanelHit> {
    use PanelHit::{ClipDelete, ClipEdit, ClipQr, ClipStar};
    let on_row = |h: PanelHit| is_row_button(h) && matches!(h, ClipStar(i) | ClipQr(i) | ClipEdit(i) | ClipDelete(i) if i == item);
    let mut row: Vec<&PRegion> = regions.iter().filter(|r| on_row(r.hit)).collect();
    row.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let at = from.and_then(|f| row.iter().position(|r| r.hit == f));
    let next = match (at, dir) {
        (None, Dir::Right) => 0,
        (Some(i), Dir::Right) => (i + 1).min(row.len() - 1),
        (Some(i), Dir::Left) => i.checked_sub(1)?,
        _ => return None,
    };
    row.get(next).map(|r| r.hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::bar::Fonts;
    use crate::ui::panel::{self, Power, sample::{PAGES, Sample}};

    fn regions(fonts: &mut Fonts, page: &str) -> Vec<PRegion> {
        let sample = Sample::new(page);
        let composed = sample.compose(fonts, chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(), 1.0);
        panel::draw_frame(fonts, composed, 1.0, sample.ui.pointer()).regions()
    }

    /// Mọi nút của mọi trang tới được bằng bàn phím, từ chỗ vào trang: dừng ở đó, hay là phím phụ của một
    /// chỗ dừng (phím cách, Delete), hay nút trên dòng clipboard.
    #[test]
    fn every_button_is_reachable() {
        let Some(mut fonts) = Fonts::load() else { return };
        for page in PAGES {
            let regions = regions(&mut fonts, page);
            let Some(start) = first(&regions) else {
                assert!(regions.iter().all(|r| !is_stop(r.hit)), "trang {page}: có nút mà không có chỗ vào");
                continue;
            };
            let mut seen = vec![start];
            let mut i = 0;
            while i < seen.len() {
                let from = seen[i];
                let mut next: Vec<PanelHit> = [Dir::Left, Dir::Right, Dir::Up, Dir::Down]
                    .into_iter()
                    .filter(|d| !(is_slider(from) && matches!(d, Dir::Left | Dir::Right)))
                    .filter_map(|d| arrow(&regions, from, d))
                    .collect();
                next.extend([tab(&regions, Some(from), false), tab(&regions, Some(from), true)].into_iter().flatten());
                for hit in next {
                    if !seen.contains(&hit) {
                        seen.push(hit);
                    }
                }
                i += 1;
            }
            for r in &regions {
                let known = seen.contains(&r.hit)
                    || seen.iter().any(|h| press(*h, true) == Some(r.hit) || delete(*h) == Some(r.hit))
                    || is_row_button(r.hit)
                    || matches!(r.hit, PanelHit::ClipItem(_));
                assert!(known, "trang {page}: không tới được {:?}", r.hit);
            }
        }
    }

    #[test]
    fn enter_and_space_on_sliders_and_tiles() {
        use PanelHit::*;
        for space in [false, true] {
            assert_eq!(press(Volume, space), Some(Mute));
            assert_eq!(press(Brightness, space), None);
            assert_eq!(press(NightTemp, space), None);
            assert_eq!(press(Network(1), space), Some(Network(1)));
        }
        assert_eq!(press(WifiOpen, false), Some(WifiOpen));
        assert_eq!(press(WifiOpen, true), Some(WifiToggle));
    }

    #[test]
    fn arrows_walk_the_tiles() {
        let Some(mut fonts) = Fonts::load() else { return };
        let r = regions(&mut fonts, "hub");
        assert_eq!(first(&r), Some(PanelHit::WifiOpen));
        assert_eq!(arrow(&r, PanelHit::WifiOpen, Dir::Right), Some(PanelHit::BtOpen));
        assert_eq!(arrow(&r, PanelHit::BtOpen, Dir::Down), Some(PanelHit::ClipOpen));
        assert_eq!(arrow(&r, PanelHit::NightOpen, Dir::Down), Some(PanelHit::DisplayOpen));
        assert_eq!(arrow(&r, PanelHit::DisplayOpen, Dir::Down), Some(PanelHit::Volume));
        assert_eq!(arrow(&r, PanelHit::Volume, Dir::Down), Some(PanelHit::Brightness));
        assert_eq!(arrow(&r, PanelHit::WifiOpen, Dir::Left), None, "hết bảng: sang danh sách app");
        assert_eq!(arrow(&r, PanelHit::WifiOpen, Dir::Up), None, "hết bảng: lên đầu bảng gộp");
        assert_eq!(arrow(&r, PanelHit::Power(Power::Lock), Dir::Right), Some(PanelHit::Power(Power::ScreenOff)));
    }

    #[test]
    fn tab_jumps_between_blocks() {
        let Some(mut fonts) = Fonts::load() else { return };
        let r = regions(&mut fonts, "hub");
        let mut at = tab(&r, None, false);
        let mut path = Vec::new();
        while let Some(hit) = at {
            path.push(hit);
            at = tab(&r, Some(hit), false);
        }
        let want = [PanelHit::WifiOpen, PanelHit::Volume, PanelHit::MediaPrev, PanelHit::TrayItem(0), PanelHit::Power(Power::Lock)];
        assert_eq!(path, want);
        assert_eq!(tab(&r, None, true), Some(PanelHit::Power(Power::Lock)), "Shift+Tab vào từ cuối bảng");
        assert_eq!(tab(&r, Some(PanelHit::Brightness), true), Some(PanelHit::WifiOpen));
        // Trang con: vào thẳng nội dung; Shift+Tab mới lên đầu trang.
        let r = regions(&mut fonts, "bt");
        let start = tab(&r, None, false).unwrap();
        assert!(matches!(start, PanelHit::Device(_)), "{start:?}");
        assert_eq!(tab(&r, Some(start), true), Some(PanelHit::Back));
    }

    #[test]
    fn the_main_button_comes_before_cancel() {
        let Some(mut fonts) = Fonts::load() else { return };
        for (page, main, other) in
            [("clipboard-edit", PanelHit::ClipEditSave, PanelHit::ClipEditCancel), ("display-keep", PanelHit::DisplayKeep, PanelHit::DisplayRevert)]
        {
            let r = regions(&mut fonts, page);
            assert_eq!(first(&r), Some(main), "{page}");
            assert_eq!(tab(&r, None, false), Some(main), "{page}");
            assert_eq!(arrow(&r, main, Dir::Left), Some(other), "{page}");
        }
    }

    #[test]
    fn entering_from_the_app_list_keeps_the_height() {
        let Some(mut fonts) = Fonts::load() else { return };
        let r = regions(&mut fonts, "hub");
        assert_eq!(enter(&r, 0.0), Some(PanelHit::WifiOpen));
        assert_eq!(enter(&r, 110.0), Some(PanelHit::NightOpen), "không vào ô Clipboard: nó ở cột bên phải");
        assert_eq!(enter(&r, 236.0), Some(PanelHit::Volume));
        assert_eq!(enter(&r, 9000.0), Some(PanelHit::Power(Power::Lock)));
        assert_eq!(enter(&[], 10.0), None);
    }

    /// Đóng một cửa sổ, tắt một màn hình bằng phím: khung chọn ở lại đúng chỗ đó.
    #[test]
    fn a_vanished_button_is_replaced_in_place() {
        let Some(mut fonts) = Fonts::load() else { return };
        let r = regions(&mut fonts, "windows");
        let windows: Vec<PRegion> = r.iter().filter(|r| matches!(r.hit, PanelHit::Window(_))).copied().collect();
        assert!(windows.len() > 2);
        let rest: Vec<PRegion> = r.iter().filter(|r| r.hit != windows[1].hit).copied().collect();
        let near = replacement(&rest, &windows[1]).unwrap();
        assert!(near == windows[0].hit || near == windows[2].hit, "{near:?}");
        assert_eq!(replacement(&[], &windows[1]), None);
        // Xoá mục clipboard cuối: nút xoá của dòng trên, không nhảy sang nút lọc.
        let r = regions(&mut fonts, "clipboard");
        let delete = *r.iter().find(|r| matches!(r.hit, PanelHit::ClipDelete(_))).unwrap();
        let gone = PRegion { hit: PanelHit::ClipDelete(99), y0: delete.y0 + 44.0, y1: delete.y1 + 44.0, ..delete };
        assert_eq!(replacement(&r, &gone), Some(delete.hit));
        let rest: Vec<PRegion> = r.iter().filter(|r| !is_row_button(r.hit)).copied().collect();
        assert_eq!(replacement(&rest, &gone), None, "hết mục: bàn phím về ô tìm");
    }

    #[test]
    fn clipboard_row_buttons_walk_left_and_right() {
        let Some(mut fonts) = Fonts::load() else { return };
        let r = regions(&mut fonts, "clipboard");
        let item = r.iter().find_map(|r| match r.hit {
            PanelHit::ClipDelete(i) => Some(i),
            _ => None,
        });
        let item = item.expect("dòng đang chọn có nút");
        let star = row_button(&r, None, item, Dir::Right);
        assert_eq!(star, Some(PanelHit::ClipStar(item)));
        assert_eq!(row_button(&r, star, item, Dir::Left), None, "về lại dòng");
        let mut at = star;
        for _ in 0..5 {
            at = row_button(&r, at, item, Dir::Right);
        }
        assert_eq!(at, Some(PanelHit::ClipDelete(item)), "tới nút cuối thì đứng yên");
        assert_eq!(row_button(&[], None, item, Dir::Right), None);
    }
}
