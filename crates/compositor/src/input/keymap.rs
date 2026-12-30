#![cfg(target_os = "linux")]
//! Phím tắt người dùng tự đặt bằng các dòng `bind.<tổ hợp> = <việc>` trong file cấu hình, đè lên phím
//! có sẵn (`keys`). Việc: một tên trong [`ACTIONS`], `run <lệnh>`, hay `none` (bỏ phím, gửi cho app).

use std::collections::HashMap;

use smithay::input::keyboard::{keysyms, xkb};

use crate::domain::config::Bind;
use crate::domain::input::Mod;
use crate::input::keys::{self, ACTIONS, Action, KeyCombo};

/// Một tổ hợp phím, so khớp chính xác.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
struct Chord {
    /// Keysym Latin chưa giữ Shift; hoặc ký hiệu chỉ gõ ra được khi giữ Shift / bật NumLock (`plus`,
    /// `KP_1`), khi đó không ghi `shift` cũng khớp.
    sym: u32,
    shift: bool,
    ctrl: bool,
    alt: bool,
    held: bool,
}

#[derive(Debug, Default)]
pub struct Keymap {
    /// `None`: `none`, phím gửi cho app.
    binds: HashMap<Chord, Option<Action>>,
    commands: Vec<String>,
}

impl Keymap {
    /// Dựng từ các dòng `bind.`; dòng sai thì bỏ, kèm một cảnh báo. Dòng sau thắng dòng trước.
    pub fn new(binds: &[Bind], mod_key: Mod) -> (Self, Vec<String>) {
        let mut map = Self::default();
        let mut warnings = Vec::new();
        for b in binds {
            let parsed = chord(&b.keys, mod_key).and_then(|c| Ok((c, map.action(&b.action)?)));
            match parsed {
                Ok((c, action)) => {
                    map.binds.insert(c, action);
                }
                Err(why) => warnings.push(format!("dòng {}: {why}", b.line)),
            }
        }
        (map, warnings)
    }

    fn action(&mut self, text: &str) -> Result<Option<Action>, String> {
        let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        if word == "run" {
            let command = rest.trim();
            if command.is_empty() {
                return Err("run thiếu lệnh (vd: run brave)".into());
            }
            self.commands.push(command.to_string());
            return Ok(Some(Action::Run(self.commands.len() - 1)));
        }
        if text == "none" {
            return Ok(None);
        }
        ACTIONS.iter().find(|(name, _)| *name == text).map(|(_, a)| Some(*a)).ok_or_else(|| {
            format!("không có việc '{text}' (vd: terminal, close, zoom, lock, run <lệnh>, none; đủ tên ở docs/shortcuts.md)")
        })
    }

    pub fn command(&self, index: usize) -> Option<&str> {
        self.commands.get(index).map(String::as_str)
    }

    /// Như [`keys::classify`], phím tự đặt đi trước. Đang khoá (hay ở màn hình đăng nhập) thì phím tự
    /// đặt không bao giờ chạy.
    pub fn classify(&self, k: &KeyCombo, locked: bool) -> Option<Action> {
        let bound = |sym, shift| {
            self.binds.get(&Chord {
                sym,
                shift,
                ctrl: k.ctrl,
                alt: k.alt,
                held: k.held,
            })
        };
        if !locked {
            // Theo phím trước, rồi theo ký hiệu: `Super+plus` là Super+Shift+= trên bàn phím US.
            let by_key = k.latin.and_then(|latin| bound(latin, k.shift));
            let by_symbol = (k.latin != Some(k.sym))
                .then(|| bound(k.sym, k.shift).or_else(|| bound(k.sym, false)))
                .flatten();
            if let Some(action) = by_key.or(by_symbol) {
                return *action;
            }
        }
        keys::classify(k, locked)
    }
}

/// Đọc `Super+Shift+B`.
fn chord(keys: &str, mod_key: Mod) -> Result<Chord, String> {
    let mut c = Chord::default();
    let mut key = None;
    for part in keys.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "super" => c.held = true,
            "ctrl" | "control" => c.ctrl = true,
            "alt" => c.alt = true,
            "shift" => c.shift = true,
            _ => {
                if key.replace(keysym(part)?).is_some() {
                    return Err(format!("'{keys}' có hai phím thường"));
                }
            }
        }
    }
    let Some(sym) = key else {
        return Err(format!("'{keys}' thiếu phím ngoài phím bổ trợ"));
    };
    c.sym = sym;
    // Chạy lồng: phím chính là Alt, nên Super hay Alt đều là cả hai.
    if mod_key == Mod::Alt {
        c.alt |= c.held;
        c.held = c.alt;
    }
    let escape_hatch =
        sym == keysyms::KEY_BackSpace || (keysyms::KEY_F1..=keysyms::KEY_F12).contains(&sym);
    // Ký hiệu mà Ctrl+Alt+F1…F12 gõ ra.
    let vt_switch = (keysyms::KEY_XF86Switch_VT_1..=keysyms::KEY_XF86Switch_VT_12).contains(&sym);
    if vt_switch || c.ctrl && c.alt && escape_hatch {
        return Err(format!("'{keys}' là lối thoát khẩn cấp, không đổi được"));
    }
    if !(c.held || c.ctrl || c.alt) && xkb::keysym_to_utf32(sym.into()) != 0 {
        return Err(format!(
            "'{keys}' là phím gõ chữ: cần thêm Super, Ctrl hoặc Alt"
        ));
    }
    Ok(c)
}

/// Keysym của một tên phím XKB (không phân biệt hoa thường, ra phím chữ thường).
fn keysym(name: &str) -> Result<u32, String> {
    let name = match name.to_ascii_lowercase().as_str() {
        "enter" => "Return",
        "esc" => "Escape",
        _ => name,
    };
    let sym = if name.is_empty() || name.contains('\0') {
        keysyms::KEY_NoSymbol
    } else {
        xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE).raw()
    };
    if sym == keysyms::KEY_NoSymbol {
        return Err(format!(
            "không có phím tên '{name}' (dấu = viết là equal, dấu + là plus)"
        ));
    }
    if (keysyms::KEY_Shift_L..=keysyms::KEY_Hyper_R).contains(&sym) {
        return Err(format!("'{name}' là phím bổ trợ, chưa đặt riêng được"));
    }
    Ok(sym)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::desks::Desk;

    fn binds(lines: &[(&str, &str)]) -> Vec<Bind> {
        lines
            .iter()
            .enumerate()
            .map(|(i, (k, a))| Bind {
                line: i + 1,
                keys: k.to_string(),
                action: a.to_string(),
            })
            .collect()
    }

    fn keymap(lines: &[(&str, &str)], mod_key: Mod) -> Keymap {
        let (map, warnings) = Keymap::new(&binds(lines), mod_key);
        assert!(warnings.is_empty(), "{warnings:?}");
        map
    }

    fn key(sym: u32) -> KeyCombo {
        KeyCombo {
            sym,
            latin: Some(sym),
            ..Default::default()
        }
    }

    fn held(sym: u32) -> KeyCombo {
        KeyCombo {
            held: true,
            ..key(sym)
        }
    }

    #[test]
    fn overrides_builtin_and_leaves_the_rest() {
        let map = keymap(&[("Super+W", "zoom")], Mod::Super);
        assert_eq!(
            map.classify(&held(keysyms::KEY_w), false),
            Some(Action::Zoom)
        );
        assert_eq!(
            map.classify(&held(keysyms::KEY_q), false),
            Some(Action::Close)
        );
        assert_eq!(
            map.classify(&held(keysyms::KEY_2), false),
            Some(Action::Desk(Desk::Two))
        );
        assert_eq!(map.classify(&key(keysyms::KEY_w), false), None);
    }

    #[test]
    fn none_gives_the_key_back_to_the_app() {
        let map = keymap(&[("Super+M", "none"), ("Print", "none")], Mod::Super);
        assert_eq!(map.classify(&held(keysyms::KEY_m), false), None);
        assert_eq!(map.classify(&key(keysyms::KEY_Print), false), None);
    }

    #[test]
    fn run_keeps_the_command() {
        let map = keymap(
            &[
                ("Super+B", "run brave --new-window"),
                ("Super+G", "run  foot"),
            ],
            Mod::Super,
        );
        assert_eq!(
            map.classify(&held(keysyms::KEY_b), false),
            Some(Action::Run(0))
        );
        assert_eq!(map.command(0), Some("brave --new-window"));
        assert_eq!(
            map.classify(&held(keysyms::KEY_g), false),
            Some(Action::Run(1))
        );
        assert_eq!(map.command(1), Some("foot"));
        assert_eq!(map.command(2), None);
    }

    #[test]
    fn later_line_wins() {
        let map = keymap(&[("Super+G", "zoom"), ("super+g", "lock")], Mod::Super);
        assert_eq!(
            map.classify(&held(keysyms::KEY_g), false),
            Some(Action::Lock)
        );
    }

    #[test]
    fn modifiers_match_exactly() {
        let map = keymap(&[("Super+B", "zoom")], Mod::Super);
        for extra in [
            KeyCombo {
                alt: true,
                ..held(keysyms::KEY_b)
            },
            KeyCombo {
                ctrl: true,
                ..held(keysyms::KEY_b)
            },
            KeyCombo {
                shift: true,
                ..held(keysyms::KEY_b)
            },
            key(keysyms::KEY_b),
        ] {
            assert_eq!(map.classify(&extra, false), None, "{extra:?}");
        }
    }

    #[test]
    fn nested_session_uses_alt_for_super() {
        let pressed = KeyCombo {
            alt: true,
            ..held(keysyms::KEY_b)
        };
        for keys in ["Super+B", "Alt+B", "Super+Alt+B"] {
            assert_eq!(
                keymap(&[(keys, "zoom")], Mod::Alt).classify(&pressed, false),
                Some(Action::Zoom),
                "{keys}"
            );
        }
    }

    #[test]
    fn never_runs_while_locked() {
        let map = keymap(
            &[
                ("Super+B", "run brave"),
                ("Super+Shift+L", "none"),
                ("XF86AudioRaiseVolume", "zoom"),
            ],
            Mod::Super,
        );
        assert_eq!(map.classify(&held(keysyms::KEY_b), true), None);
        let off = KeyCombo {
            shift: true,
            ..held(keysyms::KEY_l)
        };
        assert_eq!(
            map.classify(&off, true),
            Some(Action::ScreenOff),
            "phím có sẵn của màn khoá vẫn như cũ"
        );
        let volume = map.classify(&key(keysyms::KEY_XF86AudioRaiseVolume), true);
        assert!(matches!(volume, Some(Action::Media(_))));
    }

    #[test]
    fn names_ignore_case_and_know_enter_and_esc() {
        let map = keymap(
            &[
                ("CONTROL+super+ENTER", "zoom"),
                ("shift+Super+esc", "lock"),
                ("Super+equal", "files"),
                ("f5", "equalize"),
            ],
            Mod::Super,
        );
        assert_eq!(
            map.classify(
                &KeyCombo {
                    ctrl: true,
                    ..held(keysyms::KEY_Return)
                },
                false
            ),
            Some(Action::Zoom)
        );
        assert_eq!(
            map.classify(
                &KeyCombo {
                    shift: true,
                    ..held(keysyms::KEY_Escape)
                },
                false
            ),
            Some(Action::Lock)
        );
        assert_eq!(
            map.classify(&held(keysyms::KEY_equal), false),
            Some(Action::Files)
        );
        assert_eq!(
            map.classify(&key(keysyms::KEY_F5), false),
            Some(Action::Equalize)
        );
    }

    #[test]
    fn symbols_typed_with_shift_or_numlock_work_by_name() {
        let map = keymap(
            &[
                ("Super+plus", "zoom"),
                ("Super+KP_1", "lock"),
                ("Super+F5", "close"),
            ],
            Mod::Super,
        );
        let press = |sym, latin, shift| {
            map.classify(
                &KeyCombo {
                    sym,
                    shift,
                    ..held(latin)
                },
                false,
            )
        };
        // Đúng thứ bàn phím US gửi: phím `=` khi giữ Shift, phím số khi bật NumLock.
        assert_eq!(
            press(keysyms::KEY_plus, keysyms::KEY_equal, true),
            Some(Action::Zoom)
        );
        assert_eq!(press(keysyms::KEY_equal, keysyms::KEY_equal, false), None);
        assert_eq!(
            press(keysyms::KEY_KP_1, keysyms::KEY_KP_End, false),
            Some(Action::Lock)
        );
        // Phím không đổi ký hiệu theo Shift thì vẫn phải khớp đúng Shift.
        assert_eq!(press(keysyms::KEY_F5, keysyms::KEY_F5, true), None);
    }

    #[test]
    fn the_same_keys_written_three_ways() {
        let plus = KeyCombo {
            sym: keysyms::KEY_plus,
            shift: true,
            ..held(keysyms::KEY_equal)
        };
        // Ghi cách nào cũng chạy; nhiều cách cùng lúc thì cách sát phím nhất thắng, không theo thứ tự dòng.
        let lines = [
            ("Super+Shift+equal", "zoom"),
            ("Super+Shift+plus", "lock"),
            ("Super+plus", "close"),
        ];
        for (from, expect) in [Action::Zoom, Action::Lock, Action::Close]
            .into_iter()
            .enumerate()
        {
            let map = keymap(&lines[from..], Mod::Super);
            assert_eq!(
                map.classify(&plus, false),
                Some(expect),
                "{:?}",
                &lines[from..]
            );
        }
    }

    #[test]
    fn follows_the_latin_layout() {
        let map = keymap(&[("Super+W", "zoom")], Mod::Super);
        let cyrillic = KeyCombo {
            sym: keysyms::KEY_Cyrillic_tse,
            ..held(keysyms::KEY_w)
        };
        assert_eq!(map.classify(&cyrillic, false), Some(Action::Zoom));
    }

    #[test]
    fn rejected_lines() {
        for (keys, action) in [
            ("Ctrl+Alt+F1", "zoom"),
            ("Ctrl+Alt+Shift+F12", "none"),
            ("Ctrl+Alt+BackSpace", "none"),
            ("Ctrl+Alt+XF86Switch_VT_1", "none"),
            ("XF86Switch_VT_12", "zoom"),
            ("b", "zoom"),
            ("Shift+B", "zoom"),
            ("Enter", "zoom"),
            ("Esc", "zoom"),
            ("Tab", "zoom"),
            ("Shift+BackSpace", "zoom"),
            ("Super", "zoom"),
            ("Super+Shift", "zoom"),
            ("Super+Super_L", "zoom"),
            ("Super+A+B", "zoom"),
            ("Super++", "zoom"),
            ("Super+nokey", "zoom"),
            ("Super+B", "fly"),
            ("Super+B", "run"),
            ("Super+B", "run   "),
        ] {
            let (map, warnings) = Keymap::new(&binds(&[(keys, action)]), Mod::Super);
            assert_eq!(warnings.len(), 1, "{keys} = {action}");
            assert!(warnings[0].starts_with("dòng 1: "), "{warnings:?}");
            assert!(map.binds.is_empty(), "{keys} = {action}");
        }
        keymap(&[("Ctrl+Super+F1", "zoom")], Mod::Super);
        assert_eq!(
            Keymap::new(&binds(&[("Ctrl+Super+F1", "zoom")]), Mod::Alt)
                .1
                .len(),
            1,
            "chạy lồng: Super là Alt"
        );
    }

    #[test]
    fn keys_that_type_nothing_may_be_bare() {
        keymap(
            &[
                ("F1", "zoom"),
                ("F12", "zoom"),
                ("Print", "zoom"),
                ("XF86Calculator", "run kcalc"),
            ],
            Mod::Super,
        );
    }

    #[test]
    fn action_names_are_unique_and_documented() {
        let docs = include_str!("../../../../docs/shortcuts.md");
        let mut seen = std::collections::HashSet::new();
        for (name, _) in ACTIONS {
            assert!(seen.insert(name), "trùng tên {name}");
            assert!(
                docs.contains(&format!("`{name}`")),
                "docs/shortcuts.md thiếu `{name}`"
            );
        }
    }
}
