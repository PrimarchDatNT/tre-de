//! Distro của máy, đọc từ `/etc/os-release`: lệnh gợi ý cài gói (`sudo pacman -S …` hay
//! `sudo apt install …`) theo đúng trình quản lý gói và đúng tên gói của distro đó.

use std::path::Path;

/// Họ distro, theo trình quản lý gói.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// Arch và các distro dựa trên nó (Manjaro, CachyOS, EndeavourOS…): pacman.
    Arch,
    /// Debian và các distro dựa trên nó (Ubuntu, Linux Mint…): apt.
    Debian,
    /// Distro khác: không biết lệnh cài, chỉ gợi ý tên gói.
    Other,
}

/// Tên một gói ở từng họ distro, vì có gói mỗi nơi một tên (`mako` / `mako-notifier`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Package {
    pub arch: &'static str,
    pub debian: &'static str,
}

impl Package {
    /// Gói cùng tên ở mọi distro.
    pub const fn same(name: &'static str) -> Self {
        Self { arch: name, debian: name }
    }
}

/// Họ distro của máy này.
pub fn family() -> Family {
    family_from(|p| std::fs::read_to_string(p).ok())
}

/// Như [`family`], đọc file bằng `read` (test đưa nội dung giả). Theo os-release(5): đọc
/// `/etc/os-release`, không có thì `/usr/lib/os-release`.
pub fn family_from(read: impl Fn(&Path) -> Option<String>) -> Family {
    ["/etc/os-release", "/usr/lib/os-release"].iter().find_map(|p| read(Path::new(p))).map_or(Family::Other, |t| parse(&t))
}

/// Họ distro theo `ID` rồi `ID_LIKE` (Ubuntu: `ID=ubuntu`, `ID_LIKE=debian`; Manjaro: `ID_LIKE=arch`).
fn parse(os_release: &str) -> Family {
    ["ID", "ID_LIKE"]
        .iter()
        .filter_map(|key| value(os_release, key))
        .flat_map(|v| v.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .find_map(|id| match id.as_str() {
            "arch" => Some(Family::Arch),
            "debian" | "ubuntu" => Some(Family::Debian),
            _ => None,
        })
        .unwrap_or(Family::Other)
}

/// Giá trị của dòng `KEY=giá trị`, bỏ ngoặc kép / ngoặc đơn bao ngoài.
fn value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let v = line.trim().strip_prefix(key)?.strip_prefix('=')?.trim();
        let unquoted = ['"', '\''].iter().find_map(|q| v.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(v);
        Some(unquoted.to_owned())
    })
}

impl Family {
    /// Lệnh cài `pkg` (`sudo pacman -S mako`, `sudo apt install mako-notifier`); distro khác thì
    /// chỉ tên gói (`gói mako`).
    pub fn install_hint(self, pkg: Package) -> String {
        match self {
            Family::Arch => format!("sudo pacman -S {}", pkg.arch),
            Family::Debian => format!("sudo apt install {}", pkg.debian),
            Family::Other => format!("gói {}", pkg.arch),
        }
    }

    /// Lệnh cập nhật cả hệ thống.
    pub fn upgrade_command(self) -> &'static str {
        match self {
            Family::Debian => "sudo apt update && sudo apt upgrade",
            Family::Arch | Family::Other => "sudo pacman -Syu",
        }
    }
}

/// Lệnh cài `pkg` trên máy này (xem [`Family::install_hint`]).
pub fn install_hint(pkg: Package) -> String {
    family().install_hint(pkg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(etc: Option<&'static str>, usr: Option<&'static str>) -> Family {
        family_from(|p| match p.to_str()? {
            "/etc/os-release" => etc.map(str::to_owned),
            "/usr/lib/os-release" => usr.map(str::to_owned),
            _ => None,
        })
    }

    #[test]
    fn id_and_id_like_pick_the_family() {
        assert_eq!(with(Some("NAME=\"Arch Linux\"\nID=arch\n"), None), Family::Arch);
        assert_eq!(with(Some("NAME=\"Manjaro Linux\"\nID=\"manjaro\"\nID_LIKE=\"arch\"\n"), None), Family::Arch);
        assert_eq!(with(Some("PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nVERSION_ID=\"13\"\nID=debian\n"), None), Family::Debian);
        assert_eq!(with(Some("ID=ubuntu\nID_LIKE=debian\n"), None), Family::Debian);
        assert_eq!(with(Some("ID=linuxmint\nID_LIKE='ubuntu debian'\n"), None), Family::Debian);
        assert_eq!(with(Some("ID=fedora\n"), None), Family::Other);
        assert_eq!(with(Some("VERSION_ID=13\n"), None), Family::Other, "thiếu ID");
    }

    #[test]
    fn usr_lib_is_read_only_without_etc() {
        assert_eq!(with(None, Some("ID=debian\n")), Family::Debian);
        assert_eq!(with(Some("ID=arch\n"), Some("ID=debian\n")), Family::Arch);
        assert_eq!(with(None, None), Family::Other);
    }

    #[test]
    fn keys_must_match_whole() {
        assert_eq!(value("ID_LIKE=arch\nID=cachyos\n", "ID").as_deref(), Some("cachyos"));
        assert_eq!(value("VERSION_ID=13\n", "ID"), None);
    }

    #[test]
    fn hints_use_each_distro_name() {
        let mako = Package { arch: "mako", debian: "mako-notifier" };
        assert_eq!(Family::Arch.install_hint(mako), "sudo pacman -S mako");
        assert_eq!(Family::Debian.install_hint(mako), "sudo apt install mako-notifier");
        assert_eq!(Family::Other.install_hint(Package::same("greetd")), "gói greetd");
        assert_eq!(Family::Debian.upgrade_command(), "sudo apt update && sudo apt upgrade");
        assert_eq!(Family::Arch.upgrade_command(), "sudo pacman -Syu");
    }
}
