//! Luồng đĩa: việc đọc / ghi đĩa mà luồng chính cần, làm lần lượt ở một luồng riêng.
//!
//! Luồng chính của bar không được chờ đĩa: nó vừa vẽ vừa nhận lệnh của compositor (bấm Super là một dòng
//! `Toggle` trong kênh), nên chờ đĩa bao lâu thì Super chậm bấy lâu. Vụ HP 25-12-2026 (ổ cứng quay 5400
//! vòng, Brave lần đầu mở sau khi vào phiên đọc vài trăm MB): luồng chính đứng ~2 giây sau khi mở Brave và
//! ~9 giây lúc cửa sổ Brave hiện ra, vì tìm biểu tượng tab cho app mới phải hỏi ~650 thư mục của hicolor
//! (~2.000 lần `statx`) trong lúc Brave chiếm ổ; các lần bấm Super xếp hàng rồi chạy một loạt (mở, đóng,
//! mở…). Giờ luồng chính chỉ gửi việc sang đây và nhận kết quả qua kênh như các luồng nền khác.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};

use ui_kit::Icon;

use super::apps as app_files;
use super::icons::IconFinder;
use crate::ui::launcher::Icons;

/// Một việc cho luồng đĩa, làm theo đúng thứ tự gửi.
pub enum Job {
    /// Tìm và đọc biểu tượng tab của `app_id` ở cỡ `px`, thử lần lượt các tên `names`
    /// (`IconFinder::app_icon_names`, tính sẵn ở luồng chính). Bỏ qua nếu `generation` đã cũ.
    TabIcon { app_id: String, names: Vec<String>, px: u32, generation: u64 },
    /// Tìm và đọc biểu tượng menu của các tên `names` ở cỡ `px`.
    MenuIcons { names: Vec<String>, px: u32 },
    /// Quên danh sách thư mục các theme đã nhớ: lần tìm sau duyệt lại (theme vừa có thư mục mới).
    ForgetThemes,
    /// Ghi số lần mở từng app. Các lần ghi đi theo thứ tự nên bản mới nhất luôn ghi sau cùng.
    SaveCounts(HashMap<String, u32>),
}

/// Biểu tượng tab luồng đĩa vừa tìm (`icon: None`: không có ảnh nào), kèm cỡ và lượt của yêu cầu.
pub struct TabIcon {
    pub app_id: String,
    pub px: u32,
    pub generation: u64,
    pub icon: Option<Icon>,
    /// Hình riêng của app (sai: không tìm ra, hoặc chỉ có biểu tượng chung).
    pub own: bool,
}

/// Biểu tượng menu đã đọc ở cỡ `px`, theo tên (`None`: không có ảnh).
pub type MenuFound = Vec<(String, Option<Arc<Icon>>)>;

/// Kết quả của luồng đĩa.
pub enum Found {
    Tab(TabIcon),
    Menu { px: u32, icons: MenuFound },
}

/// Biểu tượng menu luồng chính đang giữ: nó chỉ vẽ từ đây, không đọc file nào.
#[derive(Default)]
pub struct MenuIcons {
    pub icons: Icons,
    /// Cỡ đang cần, và các tên đã nhờ hay đã có ở cỡ đó.
    px: u32,
    asked: HashSet<String>,
}

impl MenuIcons {
    /// Trong các biểu tượng `visible` cần vẽ ở cỡ `px`, những tên phải nhờ đọc (mỗi tên một lần mỗi cỡ).
    /// Đổi cỡ thì nhờ lại, hình cỡ cũ vẫn vẽ tới khi có hình mới.
    pub fn wanted<'a>(&mut self, visible: impl Iterator<Item = &'a str>, px: u32) -> Vec<String> {
        self.set_px(px);
        visible.filter(|n| !n.is_empty() && self.asked.insert(n.to_string())).map(String::from).collect()
    }

    pub fn set_px(&mut self, px: u32) {
        if px != self.px {
            self.px = px;
            self.asked.clear();
        }
    }

    /// Ảnh vừa đọc ở cỡ `px`; cỡ cũ thì chỉ dùng cho tên chưa có hình nào.
    pub fn found(&mut self, px: u32, found: MenuFound) {
        for (name, icon) in found {
            if px == self.px {
                self.asked.insert(name.clone());
                self.icons.insert(name, icon);
            } else {
                self.icons.entry(name).or_insert(icon);
            }
        }
    }
}

/// Chỗ tìm biểu tượng (thật: [`Finders`]; test thay bằng bản giả).
pub trait Lookup {
    fn load_named_own(&mut self, names: &[String], px: u32) -> (Option<Icon>, bool);
    fn menu_icon(&mut self, name: &str, px: u32) -> Option<Icon>;
}

/// Tab và menu tìm theo thứ tự theme khác nhau.
struct Finders {
    apps: IconFinder,
    menu: IconFinder,
}

impl Lookup for Finders {
    fn load_named_own(&mut self, names: &[String], px: u32) -> (Option<Icon>, bool) {
        self.apps.load_named_own(names, px)
    }

    fn menu_icon(&mut self, name: &str, px: u32) -> Option<Icon> {
        self.menu.load(name, None, px)
    }
}

/// Đầu gửi việc của luồng đĩa.
pub struct Disk {
    tx: mpsc::Sender<Job>,
    /// Lượt hiện tại của biểu tượng tab: đổi cỡ hay quên theme thì tăng, việc của lượt cũ còn trong hàng
    /// bị bỏ qua (đĩa chậm thì không tìm lại những thứ đã có yêu cầu mới thay).
    generation: Arc<AtomicU64>,
}

impl Disk {
    /// Mở luồng đĩa thật; `done` nhận từng kết quả (gọi trên luồng đĩa).
    pub fn spawn(done: impl Fn(Found) + Send + 'static) -> Self {
        Self::spawn_with(|| Finders { apps: IconFinder::for_apps(), menu: IconFinder::for_menu() }, app_files::save_counts, done)
    }

    fn spawn_with<L: Lookup>(
        new_lookup: impl Fn() -> L + Send + 'static,
        save: impl Fn(&HashMap<String, u32>) + Send + 'static,
        done: impl Fn(Found) + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let current = generation.clone();
        // Không mở được luồng thì việc gửi sau đó rơi mất: tab không có biểu tượng, số lần mở không được
        // ghi; bar vẫn chạy.
        let _ = std::thread::Builder::new().name("bar-disk".into()).spawn(move || run(&rx, &current, new_lookup, save, done));
        Self { tx, generation }
    }

    pub fn send(&self, job: Job) {
        let _ = self.tx.send(job);
    }

    /// Bắt đầu lượt mới: yêu cầu biểu tượng tab còn chờ của lượt trước bị bỏ.
    pub fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Lượt mới và quên danh sách thư mục theme đã nhớ (`Job::ForgetThemes`).
    pub fn forget_themes(&self) -> u64 {
        let generation = self.next_generation();
        self.send(Job::ForgetThemes);
        generation
    }
}

fn run<L: Lookup>(
    rx: &mpsc::Receiver<Job>,
    current: &AtomicU64,
    new_lookup: impl Fn() -> L,
    save: impl Fn(&HashMap<String, u32>),
    done: impl Fn(Found),
) {
    let mut lookup: Option<L> = None;
    for job in rx {
        match job {
            Job::TabIcon { app_id, names, px, generation } => {
                if generation < current.load(Ordering::Relaxed) {
                    continue;
                }
                let (icon, own) = lookup.get_or_insert_with(&new_lookup).load_named_own(&names, px);
                done(Found::Tab(TabIcon { app_id, px, generation, icon, own }));
            }
            Job::MenuIcons { names, px } => {
                let lookup = lookup.get_or_insert_with(&new_lookup);
                let icons = names.into_iter().map(|n| { let icon = lookup.menu_icon(&n, px).map(|i| Arc::new(i.shrink_to(px))); (n, icon) }).collect();
                done(Found::Menu { px, icons });
            }
            Job::ForgetThemes => lookup = None,
            Job::SaveCounts(counts) => save(&counts),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use super::*;

    /// Tìm giả: báo `entered` khi bắt đầu tìm, chỉ tìm xong khi test mở `gate`, ghi lại tên được hỏi.
    struct Fake {
        asked: Arc<Mutex<Vec<String>>>,
        entered: mpsc::Sender<()>,
        gate: Arc<Mutex<mpsc::Receiver<()>>>,
    }

    impl Lookup for Fake {
        fn load_named_own(&mut self, names: &[String], px: u32) -> (Option<Icon>, bool) {
            let _ = self.entered.send(());
            self.gate.lock().unwrap().recv().unwrap();
            self.asked.lock().unwrap().push(names[0].clone());
            (Some(Icon { w: px, h: px, rgba: vec![0; (px * px * 4) as usize] }), names[0] != "generic")
        }

        fn menu_icon(&mut self, name: &str, px: u32) -> Option<Icon> {
            (name != "none").then(|| Icon { w: px, h: px, rgba: vec![0; (px * px * 4) as usize] })
        }
    }

    #[test]
    fn menu_icons_are_asked_once_per_size_and_the_old_size_never_wins() {
        let icon = |px: u32| Some(Arc::new(Icon { w: px, h: px, rgba: vec![0; (px * px * 4) as usize] }));
        let size = |m: &MenuIcons, name: &str| m.icons[name].as_ref().map(|i| i.w);
        let mut menu = MenuIcons::default();
        assert_eq!(menu.wanted(["a", "", "b", "a"].into_iter(), 2), ["a", "b"]);
        assert!(menu.wanted(["a", "b"].into_iter(), 2).is_empty(), "đang chờ thì không nhờ lại");
        menu.found(2, vec![("a".into(), icon(2)), ("c".into(), None)]);
        assert!(menu.wanted(["c"].into_iter(), 2).is_empty(), "đã biết là không có ảnh");
        // Đổi tỉ lệ: nhờ lại, hình cũ còn đó.
        assert_eq!(menu.wanted(["a", "b"].into_iter(), 4), ["a", "b"]);
        assert_eq!(size(&menu, "a"), Some(2));
        menu.found(4, vec![("a".into(), icon(4))]);
        // Kết quả cỡ cũ tới muộn.
        menu.found(2, vec![("a".into(), icon(2)), ("b".into(), icon(2))]);
        assert_eq!((size(&menu, "a"), size(&menu, "b")), (Some(4), Some(2)));
    }

    fn job(app_id: &str, generation: u64) -> Job {
        Job::TabIcon { app_id: app_id.into(), names: vec![app_id.into()], px: 2, generation }
    }

    #[test]
    fn stale_requests_are_skipped_and_results_come_back_in_order() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (open, gate) = mpsc::channel();
        let gate = Arc::new(Mutex::new(gate));
        let made = Arc::new(AtomicU64::new(0));
        let saved = Arc::new(Mutex::new(Vec::new()));
        let (done_tx, done_rx) = mpsc::channel();
        let (entered_tx, entered) = mpsc::channel();
        let (a, g, m, s) = (asked.clone(), gate.clone(), made.clone(), saved.clone());
        let disk = Disk::spawn_with(
            move || {
                m.fetch_add(1, Ordering::Relaxed);
                Fake { asked: a.clone(), entered: entered_tx.clone(), gate: g.clone() }
            },
            move |c: &HashMap<String, u32>| s.lock().unwrap().push(c.get("brave").copied()),
            move |found| match found {
                Found::Tab(t) => {
                    let _ = done_tx.send((t.app_id, t.generation, t.own, t.icon.map(|i| i.w)));
                }
                Found::Menu { px, icons } => {
                    let names: Vec<_> = icons.into_iter().map(|(n, i)| format!("{n}:{}", i.map_or(0, |i| i.w))).collect();
                    let _ = done_tx.send((names.join(" "), u64::from(px), false, None));
                }
            },
        );
        let wait = Duration::from_secs(5);
        // Luồng đĩa kẹt ở việc đầu (đĩa chậm): luồng chính vẫn gửi được tiếp, không chờ.
        disk.send(job("brave", 0));
        entered.recv_timeout(wait).unwrap();
        disk.send(job("telegram", 0));
        disk.send(Job::SaveCounts(HashMap::from([("brave".to_string(), 1)])));
        disk.send(Job::SaveCounts(HashMap::from([("brave".to_string(), 2)])));
        // Lượt mới trước khi việc "telegram" kịp chạy: việc đó bị bỏ, theme được duyệt lại.
        let generation = disk.forget_themes();
        assert_eq!(generation, 1);
        disk.send(job("generic", generation));
        for _ in 0..2 {
            open.send(()).unwrap();
        }
        assert_eq!(done_rx.recv_timeout(wait).unwrap(), ("brave".into(), 0, true, Some(2)));
        assert_eq!(done_rx.recv_timeout(wait).unwrap(), ("generic".into(), 1, false, Some(2)));
        assert_eq!(*asked.lock().unwrap(), ["brave", "generic"]);
        assert_eq!(made.load(Ordering::Relaxed), 2, "quên theme thì lần tìm sau dựng bộ tìm mới");
        assert_eq!(*saved.lock().unwrap(), [Some(1), Some(2)], "ghi theo thứ tự gửi, bản mới nhất sau cùng");
        disk.send(Job::MenuIcons { names: vec!["mpv".into(), "none".into()], px: 3 });
        assert_eq!(done_rx.recv_timeout(wait).unwrap(), ("mpv:3 none:0".into(), 3, false, None));
    }
}
