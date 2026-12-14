//! Kiểu MIME của bộ lọc ra mẫu tên tệp: app (Qt, GTK) hay gửi bộ lọc dạng `image/png`, `text/plain`,
//! còn tre-filemanager lọc theo tên (`*.png`). Đọc cơ sở dữ liệu shared-mime-info như GTK, KDE: `globs2`
//! (mẫu tên của từng kiểu), `aliases` (tên cũ), `subclasses` (`text/x-rust` là một `text/plain`: bộ lọc
//! "Text" cũng hiện tệp .rs, như GTK).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Default)]
pub struct MimeDb {
    globs: HashMap<String, Vec<String>>,
    aliases: HashMap<String, String>,
    /// Kiểu cha → các kiểu con.
    children: HashMap<String, Vec<String>>,
}

impl MimeDb {
    /// Từ các thư mục `mime` (thư mục đầu được ưu tiên ở `aliases`, như spec: XDG_DATA_HOME trước).
    pub fn load(dirs: &[PathBuf]) -> Self {
        let mut db = Self::default();
        for dir in dirs.iter().rev() {
            if let Ok(text) = std::fs::read_to_string(dir.join("globs2")) {
                db.add_globs(&text);
            }
            if let Ok(text) = std::fs::read_to_string(dir.join("aliases")) {
                for (alias, mime) in text.lines().filter_map(|l| l.split_once(' ')) {
                    db.aliases.insert(alias.to_string(), mime.to_string());
                }
            }
            if let Ok(text) = std::fs::read_to_string(dir.join("subclasses")) {
                for (child, parent) in text.lines().filter_map(|l| l.split_once(' ')) {
                    db.children.entry(parent.to_string()).or_default().push(child.to_string());
                }
            }
        }
        db
    }

    /// Chỉ từ nội dung một tệp `globs2` (cho test).
    #[cfg(test)]
    pub fn from_globs2(text: &str) -> Self {
        let mut db = Self::default();
        db.add_globs(text);
        db
    }

    /// Dòng `trọng số:kiểu:mẫu[:cờ]`. `__NOGLOBS__` (thư mục sau xoá mẫu của thư mục trước) thì bỏ mẫu cũ.
    fn add_globs(&mut self, text: &str) {
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut parts = line.splitn(4, ':');
            let (Some(_weight), Some(mime), Some(glob)) = (parts.next(), parts.next(), parts.next()) else { continue };
            if glob == "__NOGLOBS__" {
                self.globs.remove(mime);
                continue;
            }
            let list = self.globs.entry(mime.to_string()).or_default();
            if !list.iter().any(|g| g == glob) {
                list.push(glob.to_string());
            }
        }
    }

    /// Mẫu tên tệp của một kiểu MIME: cả kiểu con, tên cũ; `image/*` là mọi kiểu ảnh;
    /// `application/octet-stream` là mọi tệp (`*`). Kiểu không biết: không có mẫu nào.
    pub fn globs(&self, mime: &str) -> Vec<String> {
        let mime = mime.trim().to_lowercase();
        if mime == "application/octet-stream" || mime == "*/*" || mime == "*" {
            return vec!["*".to_string()];
        }
        let mut types: Vec<String> = match mime.strip_suffix("/*") {
            Some(media) => {
                let prefix = format!("{media}/");
                self.globs.keys().filter(|k| k.starts_with(&prefix)).cloned().collect()
            }
            None => vec![self.aliases.get(&mime).cloned().unwrap_or(mime)],
        };
        // Kiểu con của kiểu con…; tập `seen` chặn vòng lặp nếu dữ liệu có vòng.
        let mut seen: HashSet<String> = types.iter().cloned().collect();
        let mut i = 0;
        while i < types.len() {
            for child in self.children.get(&types[i]).into_iter().flatten() {
                if seen.insert(child.clone()) {
                    types.push(child.clone());
                }
            }
            i += 1;
        }
        types.sort();
        let mut out: Vec<String> = Vec::new();
        for t in &types {
            for g in self.globs.get(t).into_iter().flatten() {
                if !out.contains(g) {
                    out.push(g.clone());
                }
            }
        }
        out
    }
}

/// Cơ sở dữ liệu của máy, đọc một lần: `$XDG_DATA_HOME/mime`, rồi `mime` trong từng `$XDG_DATA_DIRS`.
pub fn system() -> &'static MimeDb {
    static DB: OnceLock<MimeDb> = OnceLock::new();
    DB.get_or_init(|| {
        let home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
        let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let all: Vec<PathBuf> = home.into_iter().chain(dirs.split(':').map(PathBuf::from)).map(|d| d.join("mime")).collect();
        MimeDb::load(&all)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> MimeDb {
        let mut db = MimeDb::default();
        db.add_globs(
            "# comment\n50:image/png:*.png\n50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n50:text/plain:*.txt\n\
             50:text/x-rust:*.rs\n50:text/markdown:*.md\n50:application/pdf:*.pdf:cs\n10:text/x-makefile:Makefile\n",
        );
        db.aliases.insert("application/x-pdf".into(), "application/pdf".into());
        for (child, parent) in [("text/x-rust", "text/plain"), ("text/markdown", "text/plain"), ("text/x-makefile", "text/plain")] {
            db.children.entry(parent.into()).or_default().push(child.into());
        }
        db
    }

    #[test]
    fn types_become_name_patterns() {
        let db = db();
        assert_eq!(db.globs("image/jpeg"), ["*.jpg", "*.jpeg"]);
        assert_eq!(db.globs("IMAGE/PNG"), ["*.png"]);
        assert_eq!(db.globs("application/x-pdf"), ["*.pdf"], "an alias, and the case flag dropped");
        let mut images = db.globs("image/*");
        images.sort();
        assert_eq!(images, ["*.jpeg", "*.jpg", "*.png"]);
        let text = db.globs("text/plain");
        assert!(["*.txt", "*.rs", "*.md", "Makefile"].iter().all(|g| text.contains(&g.to_string())), "subclasses too: {text:?}");
        assert_eq!(db.globs("application/octet-stream"), ["*"]);
        assert!(db.globs("application/x-unknown").is_empty());
    }

    #[test]
    fn noglobs_drops_earlier_patterns() {
        let mut db = db();
        db.add_globs("50:image/png:__NOGLOBS__\n");
        assert!(db.globs("image/png").is_empty());
    }
}
