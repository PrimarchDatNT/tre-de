//! Đọc trước theo gói, từng giai đoạn. Trong mỗi giai đoạn: mở các file theo thứ tự inode (bảng inode
//! của ext4 nằm liền nhau trên đĩa, nên đầu đọc đi một chiều), hỏi FIEMAP xem mỗi đoạn nằm đâu trên đĩa,
//! rồi đọc các đoạn theo thứ tự đó vào bộ nhớ đệm. Đọc từng đợt nhỏ và chờ đợt đó xong mới gửi đợt sau:
//! gửi dồn cả trăm MB thì hàng đợi của ổ đĩa đầy việc của mình, app cần đọc phải xếp hàng sau dù mình
//! ở mức ưu tiên thấp nhất.
//!
//! Mỗi lần `readahead` kernel chỉ đọc tới max(`read_ahead_kb`, `max_sectors_kb`) của ổ, phần thừa bỏ
//! (mm/readahead.c, `force_page_cache_ra`): đoạn dài hơn được chia nhỏ, không thì một file 322 MB chỉ
//! được đọc 8 MB đầu (đo trên lapHP: một lần cả file 7,8 MB; từng phần 2 MB đủ 322 MB trong 4,9 giây).
//!
//! File đã đổi kể từ lúc ghi (cài bản mới của chương trình, cơ sở dữ liệu ghi thêm) vẫn được đọc, theo
//! các đoạn của lần ghi (cắt theo cỡ mới): bản mới của một chương trình hay thư viện thường cùng bố cục,
//! nên phần cần lúc khởi động gần như nằm đúng chỗ cũ. Trước đây bỏ qua: sau khi cài tre-desktop mới,
//! `tre` và `tre-bar` (18 MB trên lapHP) bị đọc nguội ở mọi lần bật máy cho tới khi gói được ghi lại.
//!
//! Phần đọc trước nằm trong bộ nhớ đệm, kernel bỏ được bất cứ lúc nào, nên không chiếm RAM của app.
//! Nhưng máy đang thiếu RAM thì đọc thêm chỉ đẩy ra những thứ đang được dùng: không đọc khi RAM còn
//! dùng được dưới một phần tám RAM hay áp lực RAM (PSI) cao, kiểm lại trước mỗi đợt; và đọc nhiều nhất
//! nửa phần RAM còn dùng được lúc bắt đầu (file cần sớm nhất trước).

use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::time::Instant;

use crate::pack::{self, Entry, PHASES};
use crate::record::open;
use crate::system::{self, Memory};

/// Mỗi đợt đọc nhiều nhất chừng này byte, chừng này đoạn.
const BATCH_BYTES: u64 = 8 << 20;
const BATCH_RANGES: usize = 32;
/// Mỗi lần `readahead` đọc nhiều nhất chừng này (và không quá mức kernel cho phép với ổ đó).
const MAX_PIECE: u64 = 2 << 20;
/// Không biết ổ cho phép bao nhiêu (btrfs, thiết bị ảo…): mức `read_ahead_kb` mặc định.
const MIN_PIECE: u64 = 128 << 10;
/// Áp lực RAM (PSI `some avg10`, phần trăm) từ mức này thì thôi đọc trước: máy đang thiếu RAM.
const MAX_PRESSURE: f64 = 5.0;

#[derive(Debug, Default)]
pub struct Report {
    pub files: usize,
    /// File đã đổi (cỡ hay giờ sửa khác lúc ghi): vẫn đọc, theo các đoạn của lần ghi.
    pub stale: usize,
    /// Số byte gói ghi cho các file đã đổi đó.
    pub stale_bytes: u64,
    /// File không còn: bỏ qua.
    pub missing: usize,
    /// Số byte gói ghi cho các file không còn.
    pub skipped_bytes: u64,
    pub bytes: u64,
    pub secs: f64,
    /// Đọc ít hơn gói, hay không đọc, vì RAM: lý do.
    pub notes: Vec<String>,
    /// Không đọc, hay dừng giữa chừng, vì máy thiếu RAM.
    pub short_of_memory: bool,
}

impl Report {
    /// Cộng thêm một lần đọc trước khác (các phần của cùng một gói).
    pub fn add(&mut self, other: Report) {
        self.files += other.files;
        self.stale += other.stale;
        self.stale_bytes += other.stale_bytes;
        self.missing += other.missing;
        self.skipped_bytes += other.skipped_bytes;
        self.bytes += other.bytes;
        self.secs += other.secs;
        self.notes.extend(other.notes);
        self.short_of_memory |= other.short_of_memory;
    }

    /// Gói `entries` đã cũ, nên ghi lại: số file đã đổi hay không còn, hoặc số byte gói ghi cho chúng,
    /// quá `MAX_STALE` của gói (gói của app; gói lúc vào phiên thì ghi lại ngay khi có file đổi, xem
    /// `refresh_reason` ở main.rs). File đã đổi vẫn được đọc, nhưng theo bố cục cũ. Phải đếm cả byte: một file lớn đổi (thư viện LLVM của Mesa sau khi cập
    /// nhật, chính chương trình sau khi cài bản mới) làm mất phần lớn gói mà số file đổi vẫn ít. Gói
    /// tre-term trên lapHP bỏ qua 108 trong 182 MB (60%) nhưng chỉ 41 trong 312 file (13%), nên không
    /// bao giờ được ghi lại: lần mở đầu tiên sau khi bật máy đọc chương trình 28 MB từ ổ cứng quay.
    pub fn too_stale(&self, entries: &[Entry]) -> bool {
        let pack_bytes: u64 = entries.iter().map(Entry::bytes).sum();
        self.stale + self.missing > (entries.len() as f64 * crate::MAX_STALE) as usize
            || (self.stale_bytes + self.skipped_bytes) as f64 > pack_bytes as f64 * crate::MAX_STALE
    }

    /// Gói khác với đĩa: có file đã đổi hay không còn.
    pub fn changed(&self) -> bool {
        self.stale + self.missing > 0
    }

    /// Phần trong ngoặc của dòng báo cáo: file đã đổi (số MB của chúng, vẫn đọc), file không còn (số MB
    /// không đọc).
    pub fn stale_text(&self) -> String {
        let mut s = format!("{} file đã đổi", self.stale);
        if self.stale_bytes > 0 {
            s += &format!(" ({:.1} MB, vẫn đọc)", crate::mb(self.stale_bytes));
        }
        s += &format!(", {} file không còn", self.missing);
        if self.skipped_bytes > 0 {
            s += &format!(": {:.1} MB không đọc", crate::mb(self.skipped_bytes));
        }
        s
    }

    /// Các lý do, nối sau dòng báo cáo (rỗng nếu đọc đủ).
    pub fn notes_text(&self) -> String {
        self.notes.iter().map(|n| format!(" {n}")).collect()
    }
}

pub fn replay(entries: &[Entry]) -> Report {
    raise_open_files_limit();
    let start = Instant::now();
    let mut report = Report::default();
    let memory = system::memory();
    if let Some(why) = memory.as_ref().and_then(short_of_memory) {
        report.notes.push(format!("Không đọc trước: {why}."));
        report.short_of_memory = true;
        return report;
    }
    let n = memory.map_or(entries.len(), |m| pack::fitting(entries, budget(&m)));
    if let (Some(m), true) = (memory, n < entries.len()) {
        let mb = |list: &[Entry]| list.iter().map(Entry::bytes).sum::<u64>() >> 20;
        report.notes.push(format!(
            "RAM còn dùng được {} MB: chỉ đọc {} MB đầu của gói {} MB.",
            m.available >> 20,
            mb(&entries[..n]),
            mb(entries)
        ));
    }
    let entries = &entries[..n];
    let mut pieces: HashMap<u64, u64> = HashMap::new();
    'phases: for phase in 0..PHASES {
        let mut list: Vec<&Entry> = entries.iter().filter(|e| e.phase == phase).collect();
        list.sort_by_key(|e| (e.dev, e.ino));
        let mut files = Vec::new();
        // (vị trí trên đĩa, file, vị trí trong file, độ dài)
        let mut reads: Vec<(u64, usize, u64, u64)> = Vec::new();
        for e in list {
            let opened = open(&e.path).and_then(|f| f.metadata().ok().filter(|m| m.is_file()).map(|m| (f, m)));
            let Some((file, meta)) = opened else {
                report.missing += 1;
                report.skipped_bytes += e.bytes();
                continue;
            };
            if meta.len() != e.size || (meta.mtime(), meta.mtime_nsec() as u32) != e.mtime {
                report.stale += 1;
                report.stale_bytes += e.bytes();
            }
            let extents = extents(&file);
            let dev = meta.dev();
            let piece = *pieces.entry(dev).or_insert_with(|| piece_bytes(dev));
            for (off, len) in clipped(&e.ranges, meta.len()) {
                for (o, l) in split(off, len, piece) {
                    reads.push((physical_at(&extents, o), files.len(), o, l));
                }
            }
            files.push(file);
        }
        report.files += files.len();
        reads.sort_unstable();
        for batch in batches(&reads) {
            if let Some(why) = system::memory().as_ref().and_then(short_of_memory) {
                report.notes.push(format!("Dừng giữa chừng: {why}."));
                report.short_of_memory = true;
                break 'phases;
            }
            for &(_, i, off, len) in batch {
                // An toàn: fd của file đang mở; kernel tự đọc vào bộ nhớ đệm, không ghi vào bộ nhớ của mình.
                unsafe { libc::readahead(files[i].as_raw_fd(), off as libc::off64_t, len as usize) };
                report.bytes += len;
            }
            // Chờ đợt này xong: đọc byte cuối của mỗi đoạn (đã nằm trong bộ nhớ đệm thì trả về ngay).
            for &(_, i, off, len) in batch {
                let mut byte = 0u8;
                // An toàn: đọc một byte vào biến của mình.
                unsafe { libc::pread(files[i].as_raw_fd(), (&mut byte as *mut u8).cast(), 1, (off + len - 1) as libc::off_t) };
            }
        }
    }
    report.secs = start.elapsed().as_secs_f64();
    report
}

/// Đọc trước nhiều nhất nửa phần RAM còn dùng được lúc bắt đầu.
fn budget(m: &Memory) -> u64 {
    m.available / 2
}

/// Lý do không đọc trước (hay thôi đọc tiếp): RAM còn dùng được dưới một phần tám RAM, hay áp lực RAM
/// từ `MAX_PRESSURE` trở lên.
fn short_of_memory(m: &Memory) -> Option<String> {
    if m.available < m.total / 8 {
        return Some(format!("RAM còn dùng được {} MB, dưới một phần tám RAM", m.available >> 20));
    }
    match m.pressure {
        Some(p) if p >= MAX_PRESSURE => Some(format!("máy đang thiếu RAM (áp lực RAM {p:.1}%)")),
        _ => None,
    }
}

/// Các đoạn `ranges` cắt theo cỡ `size` của file lúc này (file đã đổi có thể ngắn đi): bỏ phần từ
/// `size` trở đi.
fn clipped(ranges: &[(u64, u64)], size: u64) -> impl Iterator<Item = (u64, u64)> + '_ {
    ranges.iter().filter(move |r| r.0 < size).map(move |&(off, len)| (off, len.min(size - off)))
}

/// Chia đoạn (`off`, `len`) thành các phần dài nhất `piece` byte.
fn split(off: u64, len: u64, piece: u64) -> impl Iterator<Item = (u64, u64)> {
    let piece = piece.max(1);
    (0..len.div_ceil(piece)).map(move |i| (off + i * piece, piece.min(len - i * piece)))
}

/// Mỗi lần `readahead` đọc được bao nhiêu trên ổ chứa hệ thống file `dev` (st_dev): max(`read_ahead_kb`,
/// `max_sectors_kb`) của ổ (phân vùng thì của ổ chứa nó), trong khoảng `MIN_PIECE`–`MAX_PIECE`, tròn trang.
fn piece_bytes(dev: u64) -> u64 {
    let sys = format!("/sys/dev/block/{}:{}", libc::major(dev), libc::minor(dev));
    let kb = std::fs::canonicalize(sys)
        .ok()
        .and_then(|dir| [Some(dir.as_path()), dir.parent()].into_iter().flatten().find_map(|d| queue_limit_kb(&d.join("queue"))));
    piece_for(kb)
}

fn queue_limit_kb(queue: &std::path::Path) -> Option<u64> {
    let read = |name: &str| std::fs::read_to_string(queue.join(name)).ok()?.trim().parse::<u64>().ok();
    let (ra, sectors) = (read("read_ahead_kb"), read("max_sectors_kb"));
    ra.or(sectors).map(|_| ra.unwrap_or(0).max(sectors.unwrap_or(0)))
}

fn piece_for(limit_kb: Option<u64>) -> u64 {
    let bytes = limit_kb.map_or(MIN_PIECE, |kb| kb << 10).clamp(MIN_PIECE, MAX_PIECE);
    bytes / 4096 * 4096
}

/// Chia danh sách đọc thành từng đợt (`BATCH_BYTES`, `BATCH_RANGES`).
fn batches(reads: &[(u64, usize, u64, u64)]) -> Vec<&[(u64, usize, u64, u64)]> {
    let mut out = Vec::new();
    let (mut first, mut bytes) = (0, 0);
    for (i, r) in reads.iter().enumerate() {
        bytes += r.3;
        if i + 1 - first >= BATCH_RANGES || bytes >= BATCH_BYTES {
            out.push(&reads[first..=i]);
            (first, bytes) = (i + 1, 0);
        }
    }
    if first < reads.len() {
        out.push(&reads[first..]);
    }
    out
}

/// Vị trí trên đĩa của byte `off` trong file, theo danh sách extent (vị trí trong file, trên đĩa,
/// độ dài). Không biết thì xếp cuối.
fn physical_at(extents: &[(u64, u64, u64)], off: u64) -> u64 {
    extents
        .iter()
        .rev()
        .find(|(logical, _, _)| *logical <= off)
        .map(|(logical, physical, len)| physical + (off - logical).min(*len))
        .unwrap_or(u64::MAX)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FiemapExtent {
    logical: u64,
    physical: u64,
    length: u64,
    reserved64: [u64; 2],
    flags: u32,
    reserved: [u32; 3],
}

const MAX_EXTENTS: usize = 64;

#[repr(C)]
struct Fiemap {
    start: u64,
    length: u64,
    flags: u32,
    mapped_extents: u32,
    extent_count: u32,
    reserved: u32,
    extents: [FiemapExtent; MAX_EXTENTS],
}

/// `_IOWR('f', 11, struct fiemap)`.
const FS_IOC_FIEMAP: libc::c_ulong = 0xC020_660B;
const FIEMAP_EXTENT_LAST: u32 = 1;

/// Các extent của file (vị trí trong file, trên đĩa, độ dài), tối đa vài nghìn: đủ để xếp thứ tự đọc.
fn extents(file: &std::fs::File) -> Vec<(u64, u64, u64)> {
    let mut out = Vec::new();
    let mut start = 0u64;
    while out.len() < 4096 {
        let empty = FiemapExtent { logical: 0, physical: 0, length: 0, reserved64: [0; 2], flags: 0, reserved: [0; 3] };
        let mut map = Fiemap {
            start,
            length: u64::MAX - start,
            flags: 0,
            mapped_extents: 0,
            extent_count: MAX_EXTENTS as u32,
            reserved: 0,
            extents: [empty; MAX_EXTENTS],
        };
        // An toàn: struct đúng bố cục kernel chờ, có chỗ cho `extent_count` extent.
        if unsafe { libc::ioctl(file.as_raw_fd(), FS_IOC_FIEMAP as _, &mut map) } != 0 {
            break;
        }
        let n = (map.mapped_extents as usize).min(MAX_EXTENTS);
        if n == 0 {
            break;
        }
        out.extend(map.extents[..n].iter().map(|e| (e.logical, e.physical, e.length)));
        let last = map.extents[n - 1];
        if last.flags & FIEMAP_EXTENT_LAST != 0 || last.length == 0 {
            break;
        }
        start = last.logical + last.length;
    }
    out
}

/// Giữ được vài nghìn file mở cùng lúc (mặc định của dịch vụ là 1024).
fn raise_open_files_limit() {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // An toàn: chỉ đọc / ghi struct của mình.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) == 0 && lim.rlim_cur < lim.rlim_max {
            lim.rlim_cur = lim.rlim_max;
            libc::setrlimit(libc::RLIMIT_NOFILE, &lim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_position_follows_the_extent_holding_the_offset() {
        let extents = [(0, 1_000_000, 8192), (8192, 5_000_000, 4096)];
        assert_eq!(physical_at(&extents, 0), 1_000_000);
        assert_eq!(physical_at(&extents, 4096), 1_004_096);
        assert_eq!(physical_at(&extents, 9000), 5_000_808);
        assert_eq!(physical_at(&[], 0), u64::MAX);
    }

    #[test]
    fn long_ranges_are_read_in_pieces_the_kernel_allows() {
        assert_eq!(split(0, 5 << 20, 2 << 20).collect::<Vec<_>>(), [(0, 2 << 20), (2 << 20, 2 << 20), (4 << 20, 1 << 20)]);
        assert_eq!(split(4096, 100, 2 << 20).collect::<Vec<_>>(), [(4096, 100)]);
        assert_eq!(split(0, 0, 2 << 20).count(), 0);
        assert_eq!(piece_for(Some(8192)), 2 << 20, "lapHP: read_ahead_kb 8192");
        assert_eq!(piece_for(Some(1280)), 1280 << 10, "max_sectors_kb 1280");
        assert_eq!(piece_for(Some(16)), 128 << 10);
        assert_eq!(piece_for(None), 128 << 10);
    }

    #[test]
    fn memory_guard_reads_at_most_half_and_stops_when_short() {
        let gb = 1u64 << 30;
        let m = |available: u64, pressure: Option<f64>| Memory { total: 8 * gb, available, pressure };
        assert_eq!(budget(&m(5 * gb, Some(0.0))), 5 * gb / 2);
        assert_eq!(short_of_memory(&m(5 * gb, Some(0.0))), None);
        assert_eq!(short_of_memory(&m(5 * gb, None)), None, "kernel không có PSI");
        assert_eq!(short_of_memory(&m(gb, Some(0.0))), None, "đúng một phần tám: còn đọc");
        assert!(short_of_memory(&m(gb - 1, Some(0.0))).is_some_and(|w| w.contains("một phần tám")));
        assert!(short_of_memory(&m(5 * gb, Some(5.0))).is_some_and(|w| w.contains("5.0%")));
        assert_eq!(short_of_memory(&m(5 * gb, Some(4.9))), None);
    }

    #[test]
    fn reports_of_two_parts_add_up() {
        let mut a = Report { files: 2, stale: 1, stale_bytes: 4, skipped_bytes: 7, bytes: 100, secs: 1.5, ..Report::default() };
        let b = Report {
            files: 3,
            stale: 2,
            stale_bytes: 5,
            missing: 1,
            skipped_bytes: 3,
            bytes: 50,
            secs: 0.5,
            notes: vec!["x".into()],
            short_of_memory: true,
        };
        a.add(b);
        assert_eq!((a.files, a.stale, a.stale_bytes, a.missing, a.skipped_bytes, a.bytes), (5, 3, 9, 1, 10, 150));
        assert!((a.secs - 2.0).abs() < 1e-9 && a.short_of_memory);
        assert_eq!(a.notes_text(), " x");
    }

    #[test]
    fn a_pack_is_stale_by_file_count_or_by_bytes() {
        let entry = |mb: u64| Entry {
            phase: 1,
            dev: 1,
            ino: 1,
            size: mb << 20,
            mtime: (0, 0),
            ranges: vec![(0, mb << 20)],
            path: "/x".into(),
        };
        // Như gói tre-term trên lapHP: một file lớn đổi, còn lại là nhiều file nhỏ không đổi.
        let mut pack = vec![entry(100)];
        pack.extend((0..19).map(|_| entry(1)));
        let big_one = Report { stale: 1, stale_bytes: 100 << 20, ..Report::default() };
        assert!(big_one.too_stale(&pack), "1/20 file nhưng 100/119 MB");
        let gone = Report { missing: 1, skipped_bytes: 100 << 20, ..Report::default() };
        assert!(gone.too_stale(&pack), "file không còn cũng tính theo byte");
        let small_ones = Report { stale: 5, stale_bytes: 5 << 20, ..Report::default() };
        assert!(!small_ones.too_stale(&pack), "5/20 file, 5/119 MB: chưa quá một phần tư");
        let many = Report { stale: 4, missing: 2, skipped_bytes: 6 << 20, ..Report::default() };
        assert!(many.too_stale(&pack), "6/20 file");
        assert!(!Report::default().too_stale(&pack));
        assert!(!Report::default().too_stale(&[]));
        assert!(big_one.changed() && gone.changed() && !Report::default().changed());
        assert_eq!(big_one.stale_text(), "1 file đã đổi (100.0 MB, vẫn đọc), 0 file không còn");
        assert_eq!(gone.stale_text(), "0 file đã đổi, 1 file không còn: 100.0 MB không đọc");
        assert_eq!(Report::default().stale_text(), "0 file đã đổi, 0 file không còn");
    }

    #[test]
    fn ranges_of_a_changed_file_are_cut_to_its_size() {
        let ranges = [(0, 8192), (8192, 4096), (20_000, 4096)];
        assert_eq!(clipped(&ranges, 10_000).collect::<Vec<_>>(), [(0, 8192), (8192, 1808)]);
        assert_eq!(clipped(&ranges, 1 << 20).collect::<Vec<_>>(), ranges);
        assert_eq!(clipped(&ranges, 0).count(), 0);
    }

    /// File đã đổi kể từ lúc ghi vẫn được đọc (theo đoạn cũ, cắt theo cỡ mới); file không còn thì bỏ qua.
    #[test]
    fn a_changed_file_is_still_read_and_a_missing_one_skipped() {
        // Thư mục riêng của test này: các test chạy song song trong cùng tiến trình.
        let dir = std::env::temp_dir().join(format!("tre-prefetch-replay-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bin");
        std::fs::write(&path, vec![7u8; 10_000]).unwrap();
        let entry = |path: std::path::PathBuf| Entry {
            phase: 1,
            dev: 0,
            ino: 0,
            // Lần ghi thấy file 30 000 byte, sửa lúc khác: file đã đổi.
            size: 30_000,
            mtime: (1, 0),
            ranges: vec![(0, 8192), (8192, 4096), (20_000, 4096)],
            path,
        };
        let r = replay(&[entry(path.clone()), entry(dir.join("không-còn"))]);
        std::fs::remove_dir_all(&dir).unwrap();
        if r.short_of_memory {
            return; // máy đang thiếu RAM: replay không đọc gì, không kiểm được
        }
        assert_eq!((r.files, r.stale, r.stale_bytes), (1, 1, 16_384));
        assert_eq!((r.missing, r.skipped_bytes), (1, 16_384));
        assert_eq!(r.bytes, 10_000, "đọc 8192 + 1808 byte còn trong file, bỏ đoạn từ 20 000");
    }

    #[test]
    fn batches_split_by_count_and_size() {
        let small: Vec<_> = (0..70).map(|i| (i, 0, 0, 4096)).collect();
        let sizes: Vec<usize> = batches(&small).iter().map(|b| b.len()).collect();
        assert_eq!(sizes, [32, 32, 6]);
        let big = vec![(0, 0, 0, 6 << 20), (1, 0, 0, 6 << 20), (2, 0, 0, 1)];
        let sizes: Vec<usize> = batches(&big).iter().map(|b| b.len()).collect();
        assert_eq!(sizes, [2, 1]);
    }
}
