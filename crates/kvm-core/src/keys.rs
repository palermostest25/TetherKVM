//! USB HID keyboard usages (page 0x07) with human readable names.
//!
//! The UI layer maps native scan codes to these usages; macros and
//! shortcut buttons are parsed from text such as `Ctrl+Alt+Delete`.

use crate::ch9329::modbits;

pub type Usage = u8;

#[allow(dead_code)]
pub mod usage {
    use super::Usage;
    pub const A: Usage = 0x04;
    pub const B: Usage = 0x05;
    pub const C: Usage = 0x06;
    pub const D: Usage = 0x07;
    pub const E: Usage = 0x08;
    pub const F: Usage = 0x09;
    pub const G: Usage = 0x0A;
    pub const H: Usage = 0x0B;
    pub const I: Usage = 0x0C;
    pub const J: Usage = 0x0D;
    pub const K: Usage = 0x0E;
    pub const L: Usage = 0x0F;
    pub const M: Usage = 0x10;
    pub const N: Usage = 0x11;
    pub const O: Usage = 0x12;
    pub const P: Usage = 0x13;
    pub const Q: Usage = 0x14;
    pub const R: Usage = 0x15;
    pub const S: Usage = 0x16;
    pub const T: Usage = 0x17;
    pub const U: Usage = 0x18;
    pub const V: Usage = 0x19;
    pub const W: Usage = 0x1A;
    pub const X: Usage = 0x1B;
    pub const Y: Usage = 0x1C;
    pub const Z: Usage = 0x1D;
    pub const DIGIT1: Usage = 0x1E;
    pub const DIGIT0: Usage = 0x27;
    pub const ENTER: Usage = 0x28;
    pub const ESCAPE: Usage = 0x29;
    pub const BACKSPACE: Usage = 0x2A;
    pub const TAB: Usage = 0x2B;
    pub const SPACE: Usage = 0x2C;
    pub const MINUS: Usage = 0x2D;
    pub const EQUAL: Usage = 0x2E;
    pub const BRACKET_LEFT: Usage = 0x2F;
    pub const BRACKET_RIGHT: Usage = 0x30;
    pub const BACKSLASH: Usage = 0x31;
    pub const INTL_HASH: Usage = 0x32;
    pub const SEMICOLON: Usage = 0x33;
    pub const QUOTE: Usage = 0x34;
    pub const BACKQUOTE: Usage = 0x35;
    pub const COMMA: Usage = 0x36;
    pub const PERIOD: Usage = 0x37;
    pub const SLASH: Usage = 0x38;
    pub const CAPS_LOCK: Usage = 0x39;
    pub const F1: Usage = 0x3A;
    pub const F12: Usage = 0x45;
    pub const PRINT_SCREEN: Usage = 0x46;
    pub const SCROLL_LOCK: Usage = 0x47;
    pub const PAUSE: Usage = 0x48;
    pub const INSERT: Usage = 0x49;
    pub const HOME: Usage = 0x4A;
    pub const PAGE_UP: Usage = 0x4B;
    pub const DELETE: Usage = 0x4C;
    pub const END: Usage = 0x4D;
    pub const PAGE_DOWN: Usage = 0x4E;
    pub const ARROW_RIGHT: Usage = 0x4F;
    pub const ARROW_LEFT: Usage = 0x50;
    pub const ARROW_DOWN: Usage = 0x51;
    pub const ARROW_UP: Usage = 0x52;
    pub const NUM_LOCK: Usage = 0x53;
    pub const NUMPAD_DIVIDE: Usage = 0x54;
    pub const NUMPAD_MULTIPLY: Usage = 0x55;
    pub const NUMPAD_SUBTRACT: Usage = 0x56;
    pub const NUMPAD_ADD: Usage = 0x57;
    pub const NUMPAD_ENTER: Usage = 0x58;
    pub const NUMPAD1: Usage = 0x59;
    pub const NUMPAD0: Usage = 0x62;
    pub const NUMPAD_DECIMAL: Usage = 0x63;
    pub const INTL_BACKSLASH: Usage = 0x64;
    pub const CONTEXT_MENU: Usage = 0x65;
    pub const POWER: Usage = 0x66;
    pub const NUMPAD_EQUAL: Usage = 0x67;
    pub const F13: Usage = 0x68;
    pub const F24: Usage = 0x73;
    pub const HELP: Usage = 0x75;
    pub const NUMPAD_COMMA: Usage = 0x85;
    pub const INTL_RO: Usage = 0x87;
    pub const KANA_MODE: Usage = 0x88;
    pub const INTL_YEN: Usage = 0x89;
    pub const CONVERT: Usage = 0x8A;
    pub const NON_CONVERT: Usage = 0x8B;
    pub const LANG1: Usage = 0x90;
    pub const LANG2: Usage = 0x91;
    pub const LEFT_CTRL: Usage = 0xE0;
    pub const LEFT_SHIFT: Usage = 0xE1;
    pub const LEFT_ALT: Usage = 0xE2;
    pub const LEFT_GUI: Usage = 0xE3;
    pub const RIGHT_CTRL: Usage = 0xE4;
    pub const RIGHT_SHIFT: Usage = 0xE5;
    pub const RIGHT_ALT: Usage = 0xE6;
    pub const RIGHT_GUI: Usage = 0xE7;
}

/// Modifier bit for a modifier usage (0xE0..=0xE7).
pub fn modifier_bit(u: Usage) -> Option<u8> {
    if (0xE0..=0xE7).contains(&u) {
        Some(1 << (u - 0xE0))
    } else {
        None
    }
}

pub fn is_modifier(u: Usage) -> bool {
    modifier_bit(u).is_some()
}

/// Usage for a modifier bit (inverse of [`modifier_bit`]).
pub fn modifier_usage(bit: u8) -> Option<Usage> {
    (bit.count_ones() == 1).then(|| 0xE0 + bit.trailing_zeros() as u8)
}

/// (usage, canonical name, display label)
const NAMES: &[(Usage, &str, &str)] = &[
    (0x28, "Enter", "Enter"),
    (0x29, "Escape", "Esc"),
    (0x2A, "Backspace", "Backspace"),
    (0x2B, "Tab", "Tab"),
    (0x2C, "Space", "Space"),
    (0x2D, "Minus", "-"),
    (0x2E, "Equal", "="),
    (0x2F, "BracketLeft", "["),
    (0x30, "BracketRight", "]"),
    (0x31, "Backslash", "\\"),
    (0x32, "IntlHash", "#"),
    (0x33, "Semicolon", ";"),
    (0x34, "Quote", "'"),
    (0x35, "Backquote", "`"),
    (0x36, "Comma", ","),
    (0x37, "Period", "."),
    (0x38, "Slash", "/"),
    (0x39, "CapsLock", "Caps Lock"),
    (0x46, "PrintScreen", "Print Screen"),
    (0x47, "ScrollLock", "Scroll Lock"),
    (0x48, "Pause", "Pause"),
    (0x49, "Insert", "Insert"),
    (0x4A, "Home", "Home"),
    (0x4B, "PageUp", "Page Up"),
    (0x4C, "Delete", "Delete"),
    (0x4D, "End", "End"),
    (0x4E, "PageDown", "Page Down"),
    (0x4F, "Right", "→"),
    (0x50, "Left", "←"),
    (0x51, "Down", "↓"),
    (0x52, "Up", "↑"),
    (0x53, "NumLock", "Num Lock"),
    (0x54, "NumpadDivide", "Num /"),
    (0x55, "NumpadMultiply", "Num *"),
    (0x56, "NumpadSubtract", "Num -"),
    (0x57, "NumpadAdd", "Num +"),
    (0x58, "NumpadEnter", "Num Enter"),
    (0x63, "NumpadDecimal", "Num ."),
    (0x64, "IntlBackslash", "Intl \\"),
    (0x65, "ContextMenu", "Menu"),
    (0x66, "Power", "Power"),
    (0x67, "NumpadEqual", "Num ="),
    (0x75, "Help", "Help"),
    (0x85, "NumpadComma", "Num ,"),
    (0x87, "IntlRo", "Ro"),
    (0x88, "KanaMode", "Kana"),
    (0x89, "IntlYen", "¥"),
    (0x8A, "Convert", "Henkan"),
    (0x8B, "NonConvert", "Muhenkan"),
    (0x90, "Lang1", "Hangul"),
    (0x91, "Lang2", "Hanja"),
    (0xE0, "LeftCtrl", "Ctrl"),
    (0xE1, "LeftShift", "Shift"),
    (0xE2, "LeftAlt", "Alt"),
    (0xE3, "LeftGui", "Win"),
    (0xE4, "RightCtrl", "Right Ctrl"),
    (0xE5, "RightShift", "Right Shift"),
    (0xE6, "RightAlt", "AltGr"),
    (0xE7, "RightGui", "Right Win"),
];

const ALIASES: &[(&str, Usage)] = &[
    ("ctrl", 0xE0),
    ("control", 0xE0),
    ("lctrl", 0xE0),
    ("rctrl", 0xE4),
    ("shift", 0xE1),
    ("lshift", 0xE1),
    ("rshift", 0xE5),
    ("alt", 0xE2),
    ("option", 0xE2),
    ("opt", 0xE2),
    ("lalt", 0xE2),
    ("ralt", 0xE6),
    ("altgr", 0xE6),
    ("win", 0xE3),
    ("windows", 0xE3),
    ("super", 0xE3),
    ("meta", 0xE3),
    ("cmd", 0xE3),
    ("command", 0xE3),
    ("gui", 0xE3),
    ("lwin", 0xE3),
    ("rwin", 0xE7),
    ("return", 0x28),
    ("esc", 0x29),
    ("del", 0x4C),
    ("ins", 0x49),
    ("bksp", 0x2A),
    ("pgup", 0x4B),
    ("pgdn", 0x4E),
    ("prtsc", 0x46),
    ("printscr", 0x46),
    ("sysrq", 0x46),
    ("break", 0x48),
    ("menu", 0x65),
    ("apps", 0x65),
    ("arrowleft", 0x50),
    ("arrowright", 0x4F),
    ("arrowup", 0x52),
    ("arrowdown", 0x51),
    ("capslock", 0x39),
    ("numlock", 0x53),
    ("scrolllock", 0x47),
];

/// Parse a single key name (case-insensitive). Accepts canonical names,
/// common aliases, single characters (US positions), `F1`-`F24`,
/// `Num0`-`Num9`/`Numpad0`-`Numpad9`, digits and `0x..` raw usages.
pub fn parse_key(name: &str) -> Option<Usage> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    let lower = n.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix("0x") {
        return u8::from_str_radix(hex, 16).ok().filter(|&u| u != 0);
    }
    if let Some((_, u)) = ALIASES.iter().find(|(a, _)| *a == lower) {
        return Some(*u);
    }
    if let Some((u, _, _)) = NAMES.iter().find(|(_, c, _)| c.eq_ignore_ascii_case(n)) {
        return Some(*u);
    }
    if let Some(rest) = lower.strip_prefix('f') {
        if let Ok(k) = rest.parse::<u8>() {
            return match k {
                1..=12 => Some(usage::F1 + k - 1),
                13..=24 => Some(usage::F13 + k - 13),
                _ => None,
            };
        }
    }
    for prefix in ["numpad", "num", "kp"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if let Ok(d) = rest.parse::<u8>() {
                return match d {
                    0 => Some(usage::NUMPAD0),
                    1..=9 => Some(usage::NUMPAD1 + d - 1),
                    _ => None,
                };
            }
        }
    }
    let mut chars = n.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return crate::layout::Layout::Us
            .lookup(c.to_ascii_lowercase())
            .map(|s| s.usage);
    }
    if let Some(rest) = lower.strip_prefix("key") {
        if rest.len() == 1 {
            return parse_key(rest);
        }
    }
    if let Some(rest) = lower.strip_prefix("digit") {
        if rest.len() == 1 {
            return parse_key(rest);
        }
    }
    None
}

/// A short label for a usage, for the UI.
pub fn label(u: Usage) -> String {
    match u {
        0x04..=0x1D => ((b'A' + (u - 0x04)) as char).to_string(),
        0x1E..=0x26 => ((b'1' + (u - 0x1E)) as char).to_string(),
        0x27 => "0".into(),
        0x3A..=0x45 => format!("F{}", u - 0x3A + 1),
        0x68..=0x73 => format!("F{}", u - 0x68 + 13),
        0x59..=0x61 => format!("Num {}", u - 0x59 + 1),
        0x62 => "Num 0".into(),
        _ => NAMES
            .iter()
            .find(|(x, _, _)| *x == u)
            .map(|(_, _, l)| l.to_string())
            .unwrap_or_else(|| format!("0x{u:02X}")),
    }
}

/// Canonical (round-trippable) name for a usage.
pub fn name(u: Usage) -> String {
    match u {
        0x04..=0x1D | 0x1E..=0x27 | 0x3A..=0x45 | 0x68..=0x73 => label(u),
        0x59..=0x62 => label(u).replace(' ', ""),
        _ => NAMES
            .iter()
            .find(|(x, _, _)| *x == u)
            .map(|(_, c, _)| c.to_string())
            .unwrap_or_else(|| format!("0x{u:02X}")),
    }
}

/// A key chord such as Ctrl+Alt+Delete: modifiers plus up to six keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chord {
    pub modifiers: u8,
    pub keys: Vec<Usage>,
}

impl Chord {
    /// Parse `Ctrl+Alt+Delete`, `Win+R`, `Shift+F10`, `Ctrl+Plus`...
    pub fn parse(s: &str) -> Option<Chord> {
        let mut chord = Chord::default();
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        // Allow a literal '+' key written as "Ctrl++" or "Plus".
        let mut parts: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut prev_plus = false;
        for ch in s.chars() {
            if ch == '+' && !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
                prev_plus = true;
            } else if ch == '+' && prev_plus {
                cur.push('+');
                prev_plus = false;
            } else {
                cur.push(ch);
                prev_plus = false;
            }
        }
        if !cur.is_empty() {
            parts.push(cur);
        }
        for p in parts {
            let p = p.trim();
            let u = match p.to_ascii_lowercase().as_str() {
                "plus" => Some(usage::EQUAL),
                "+" => Some(usage::EQUAL),
                _ => parse_key(p),
            }?;
            if let Some(bit) = modifier_bit(u) {
                chord.modifiers |= bit;
            } else if !chord.keys.contains(&u) {
                if chord.keys.len() == 6 {
                    return None;
                }
                chord.keys.push(u);
            }
        }
        if chord.modifiers == 0 && chord.keys.is_empty() {
            return None;
        }
        Some(chord)
    }

    pub fn display(&self) -> String {
        let mut parts = vec![];
        for bit in 0..8 {
            if self.modifiers & (1 << bit) != 0 {
                parts.push(label(0xE0 + bit));
            }
        }
        for k in &self.keys {
            parts.push(label(*k));
        }
        parts.join("+")
    }
}

/// Human readable modifier set, e.g. for status displays.
pub fn modifiers_label(m: u8) -> String {
    let mut v = vec![];
    if m & (modbits::LCTRL | modbits::RCTRL) != 0 {
        v.push("Ctrl");
    }
    if m & (modbits::LSHIFT | modbits::RSHIFT) != 0 {
        v.push("Shift");
    }
    if m & (modbits::LALT | modbits::RALT) != 0 {
        v.push("Alt");
    }
    if m & (modbits::LGUI | modbits::RGUI) != 0 {
        v.push("Win");
    }
    v.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_names() {
        assert_eq!(parse_key("a"), Some(usage::A));
        assert_eq!(parse_key("Z"), Some(usage::Z));
        assert_eq!(parse_key("F1"), Some(usage::F1));
        assert_eq!(parse_key("f12"), Some(usage::F12));
        assert_eq!(parse_key("F13"), Some(usage::F13));
        assert_eq!(parse_key("F24"), Some(usage::F24));
        assert_eq!(parse_key("F25"), None);
        assert_eq!(parse_key("Del"), Some(usage::DELETE));
        assert_eq!(parse_key("delete"), Some(usage::DELETE));
        assert_eq!(parse_key("Cmd"), Some(usage::LEFT_GUI));
        assert_eq!(parse_key("Num5"), Some(0x5D));
        assert_eq!(parse_key("Numpad0"), Some(usage::NUMPAD0));
        assert_eq!(parse_key("0x4c"), Some(0x4C));
        assert_eq!(parse_key("KeyQ"), Some(usage::Q));
        assert_eq!(parse_key("Digit7"), Some(0x24));
        assert_eq!(parse_key("1"), Some(usage::DIGIT1));
        assert_eq!(parse_key("0"), Some(usage::DIGIT0));
        assert_eq!(parse_key("/"), Some(usage::SLASH));
        assert_eq!(parse_key("nonsense"), None);
    }

    #[test]
    fn label_roundtrip_for_all_named_usages() {
        for u in 0x04..=0xE7u8 {
            let n = name(u);
            if n.starts_with("0x") {
                assert_eq!(parse_key(&n), Some(u));
                continue;
            }
            assert_eq!(parse_key(&n), Some(u), "usage 0x{u:02X} name {n}");
        }
    }

    #[test]
    fn modifier_bits() {
        assert_eq!(modifier_bit(usage::LEFT_CTRL), Some(0x01));
        assert_eq!(modifier_bit(usage::RIGHT_GUI), Some(0x80));
        assert_eq!(modifier_bit(usage::A), None);
        for b in 0..8 {
            assert_eq!(modifier_bit(modifier_usage(1 << b).unwrap()), Some(1 << b));
        }
        assert_eq!(modifier_usage(0x03), None);
    }

    #[test]
    fn chords() {
        let c = Chord::parse("Ctrl+Alt+Delete").unwrap();
        assert_eq!(c.modifiers, 0x05);
        assert_eq!(c.keys, vec![usage::DELETE]);
        assert_eq!(c.display(), "Ctrl+Alt+Delete");
        let c = Chord::parse("Win + R").unwrap();
        assert_eq!((c.modifiers, c.keys.clone()), (0x08, vec![usage::R]));
        let c = Chord::parse("Ctrl++").unwrap();
        assert_eq!(c.keys, vec![usage::EQUAL]);
        assert_eq!(Chord::parse("Ctrl+Bogus"), None);
        assert_eq!(Chord::parse(""), None);
        let c = Chord::parse("RightAlt").unwrap();
        assert_eq!(c.modifiers, 0x40);
        assert_eq!(Chord::parse("a+b+c+d+e+f+g"), None);
    }
}
