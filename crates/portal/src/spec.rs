//! Lời gọi FileChooser của portal ra yêu cầu cho `tre-filemanager --file-dialog` (JSON trên stdin), và câu
//! trả lời của nó ra kết quả portal. Định dạng yêu cầu: `src/dialog.rs` của tre-filemanager.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use zvariant::{OwnedValue, Value};

use crate::mime::MimeDb;

/// Bộ lọc kiểu portal: tên và các mẫu, mẫu là (0, glob) hay (1, kiểu MIME).
pub type Filter = (String, Vec<(u32, String)>);

pub type Options = HashMap<String, OwnedValue>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    OpenFile,
    SaveFile,
    SaveFiles,
}

impl Kind {
    pub fn method(self) -> &'static str {
        match self {
            Kind::OpenFile => "OpenFile",
            Kind::SaveFile => "SaveFile",
            Kind::SaveFiles => "SaveFiles",
        }
    }
}

#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Request {
    pub mode: &'static str,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub accept: String,
    pub multiple: bool,
    pub filters: Vec<FilterSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct FilterSpec {
    pub name: String,
    pub globs: Vec<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Answer {
    pub uris: Vec<String>,
    #[serde(default)]
    pub filter: Option<usize>,
}

/// Yêu cầu dựng từ lời gọi, kèm danh sách bộ lọc portal (để trả lại đúng bộ lọc người dùng chọn).
pub fn request(kind: Kind, title: &str, parent: &str, options: &Options, mime: &MimeDb) -> (Request, Vec<Filter>) {
    let text = |key: &str| options.get(key).and_then(|v| String::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
    let flag = |key: &str| options.get(key).and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
    let bytes = |key: &str| options.get(key).and_then(|v| Vec::<u8>::try_from(v.try_clone().ok()?).ok()).map(nul_trimmed);
    let mut filters: Vec<Filter> = options.get("filters").and_then(|v| Vec::<Filter>::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
    let current: Option<Filter> = options.get("current_filter").and_then(|v| Filter::try_from(v.try_clone().ok()?).ok());
    // Bộ lọc đang chọn phải là một trong danh sách; danh sách trống thì nó là bộ lọc duy nhất.
    let filter = match current {
        Some(c) if filters.is_empty() => {
            filters.push(c);
            Some(0)
        }
        Some(c) => filters.iter().position(|f| *f == c),
        None => None,
    };
    let mut req = Request {
        mode: match kind {
            Kind::OpenFile if flag("directory") => "folder",
            Kind::OpenFile => "open",
            Kind::SaveFile => "save",
            Kind::SaveFiles => "save-files",
        },
        title: title.to_string(),
        accept: text("accept_label"),
        multiple: kind == Kind::OpenFile && flag("multiple"),
        // Qt gửi tên còn dấu cách trước "(*.txt)" nó đã cắt ra ("Text files ").
        filters: filters.iter().map(|(name, patterns)| FilterSpec { name: name.trim().to_owned(), globs: globs(patterns, mime) }).collect(),
        filter,
        folder: bytes("current_folder").filter(|b| !b.is_empty()).map(|b| file_uri(Path::new(OsStr::from_bytes(&b)))),
        name: text("current_name"),
        files: Vec::new(),
        parent: parent.to_string(),
    };
    if kind == Kind::SaveFile
        && let Some(file) = bytes("current_file").filter(|b| !b.is_empty())
    {
        // Lưu đè một tệp có sẵn ("Save" của tệp đang mở): thư mục và tên của nó.
        let path = Path::new(OsStr::from_bytes(&file));
        if let Some(dir) = path.parent() {
            req.folder = Some(file_uri(dir));
        }
        if let Some(name) = path.file_name() {
            req.name = name.to_string_lossy().into_owned();
        }
    }
    if kind == Kind::SaveFiles {
        let files: Vec<Vec<u8>> = options.get("files").and_then(|v| Vec::<Vec<u8>>::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
        req.files = files
            .into_iter()
            .map(nul_trimmed)
            .filter_map(|f| Path::new(OsStr::from_bytes(&f)).file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
    }
    (req, filters)
}

/// Mẫu tên tệp của một bộ lọc: glob giữ nguyên, kiểu MIME đổi ra glob.
fn globs(patterns: &[(u32, String)], mime: &MimeDb) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (kind, pattern) in patterns {
        let more = if *kind == 1 { mime.globs(pattern) } else { vec![pattern.clone()] };
        for g in more {
            if !out.contains(&g) {
                out.push(g);
            }
        }
    }
    out
}

/// Kết quả portal của câu trả lời: `uris`, và `current_filter` là bộ lọc người dùng chọn.
pub fn results(answer: Answer, filters: &[Filter]) -> Options {
    let mut out = Options::new();
    if let Ok(v) = OwnedValue::try_from(Value::from(answer.uris)) {
        out.insert("uris".into(), v);
    }
    if let Some(f) = answer.filter.and_then(|i| filters.get(i))
        && let Ok(v) = OwnedValue::try_from(Value::from(f.clone()))
    {
        out.insert("current_filter".into(), v);
    }
    out
}

/// Đường dẫn dạng bytes của portal (`ay`) kết thúc bằng NUL.
fn nul_trimmed(mut b: Vec<u8>) -> Vec<u8> {
    while b.last() == Some(&0) {
        b.pop();
    }
    b
}

/// `file:///thư%20mục` cho một đường dẫn (bytes ngoài bộ không cần mã hoá thì thành %XX).
pub fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(pairs: Vec<(&str, Value<'static>)>) -> Options {
        pairs.into_iter().map(|(k, v)| (k.to_string(), OwnedValue::try_from(v).unwrap())).collect()
    }

    fn mime() -> MimeDb {
        MimeDb::from_globs2("50:image/png:*.png\n50:image/jpeg:*.jpg\n")
    }

    #[test]
    fn open_with_filters() {
        let images: Filter = ("Images".into(), vec![(1, "image/png".into()), (0, "*.webp".into())]);
        let all: Filter = ("All".into(), vec![(0, "*".into())]);
        let options = opts(vec![
            ("multiple", Value::from(true)),
            ("accept_label", Value::from("_Import")),
            ("filters", Value::from(vec![images.clone(), all.clone()])),
            ("current_filter", Value::from(all.clone())),
            ("current_folder", Value::from(b"/home/me/My Pictures\0".to_vec())),
        ]);
        let (req, filters) = request(Kind::OpenFile, "Import", "wayland:abc", &options, &mime());
        assert_eq!((req.mode, req.multiple, req.filter, req.accept.as_str()), ("open", true, Some(1), "_Import"));
        assert_eq!(req.filters[0].globs, ["*.png", "*.webp"]);
        assert_eq!(req.folder.as_deref(), Some("file:///home/me/My%20Pictures"));
        assert_eq!(req.parent, "wayland:abc");
        let out = results(Answer { uris: vec!["file:///a.png".into()], filter: Some(0) }, &filters);
        assert_eq!(Vec::<String>::try_from(out["uris"].try_clone().unwrap()).unwrap(), ["file:///a.png"]);
        assert_eq!(Filter::try_from(out["current_filter"].try_clone().unwrap()).unwrap(), images);
    }

    #[test]
    fn folders_and_saving() {
        let (req, _) = request(Kind::OpenFile, "Pick", "", &opts(vec![("directory", Value::from(true)), ("multiple", Value::from(true))]), &mime());
        assert_eq!(req.mode, "folder");
        let only: Filter = ("PNG".into(), vec![(0, "*.png".into())]);
        let (req, filters) = request(
            Kind::SaveFile,
            "Save",
            "",
            &opts(vec![("current_name", Value::from("a.png")), ("current_filter", Value::from(only.clone()))]),
            &mime(),
        );
        assert_eq!((req.mode, req.name.as_str(), req.multiple, req.filter), ("save", "a.png", false, Some(0)));
        assert_eq!(filters, [only], "a filter given alone becomes the list");
        let (req, _) = request(Kind::SaveFile, "Save", "", &opts(vec![("current_file", Value::from(b"/tmp/x/old.txt\0".to_vec()))]), &mime());
        assert_eq!((req.folder.as_deref(), req.name.as_str()), (Some("file:///tmp/x"), "old.txt"));
        let files = vec![b"a.txt\0".to_vec(), b"/abs/b.txt\0".to_vec()];
        let (req, _) = request(Kind::SaveFiles, "Save", "", &opts(vec![("files", Value::from(files))]), &mime());
        assert_eq!((req.mode, req.files.clone()), ("save-files", vec!["a.txt".to_string(), "b.txt".to_string()]));
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(json, r#"{"mode":"save-files","title":"Save","multiple":false,"filters":[],"files":["a.txt","b.txt"]}"#);
    }
}
