//! Target keyboard layouts for typing text through HID.
//!
//! Live keyboard forwarding sends *physical* key positions, so it works with
//! any layout as long as the local and target layouts match. Pasting text is
//! different: we must know which physical key (plus Shift/AltGr) produces a
//! character on the target. Characters that need dead keys are reported as
//! unsupported instead of being typed wrongly.

use crate::ch9329::modbits;
use crate::keys::{usage as u, Usage};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, Default,
)]
pub enum Layout {
    #[default]
    Us,
    Uk,
    De,
    Fr,
    Es,
}

impl Layout {
    pub const ALL: [Layout; 5] = [Layout::Us, Layout::Uk, Layout::De, Layout::Fr, Layout::Es];
    pub fn label(self) -> &'static str {
        match self {
            Layout::Us => "English (US)",
            Layout::Uk => "English (UK)",
            Layout::De => "German (QWERTZ)",
            Layout::Fr => "French (AZERTY)",
            Layout::Es => "Spanish",
        }
    }
}

/// One key press: a usage with the modifiers needed to produce a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    pub usage: Usage,
    pub modifiers: u8,
}

const SHIFT: u8 = modbits::LSHIFT;
const ALTGR: u8 = modbits::RALT;

fn k(usage: Usage) -> Option<Stroke> {
    Some(Stroke {
        usage,
        modifiers: 0,
    })
}
fn sh(usage: Usage) -> Option<Stroke> {
    Some(Stroke {
        usage,
        modifiers: SHIFT,
    })
}
fn ag(usage: Usage) -> Option<Stroke> {
    Some(Stroke {
        usage,
        modifiers: ALTGR,
    })
}

fn digit(d: u8) -> Usage {
    if d == 0 {
        u::DIGIT0
    } else {
        u::DIGIT1 + d - 1
    }
}

fn letter(c: char) -> Usage {
    u::A + (c.to_ascii_lowercase() as u8 - b'a')
}

fn common(c: char) -> Option<Stroke> {
    match c {
        '\n' | '\r' => k(u::ENTER),
        '\t' => k(u::TAB),
        ' ' => k(u::SPACE),
        _ => None,
    }
}

fn us(c: char) -> Option<Stroke> {
    match c {
        'a'..='z' => k(letter(c)),
        'A'..='Z' => sh(letter(c)),
        '0'..='9' => k(digit(c as u8 - b'0')),
        '!' => sh(digit(1)),
        '@' => sh(digit(2)),
        '#' => sh(digit(3)),
        '$' => sh(digit(4)),
        '%' => sh(digit(5)),
        '^' => sh(digit(6)),
        '&' => sh(digit(7)),
        '*' => sh(digit(8)),
        '(' => sh(digit(9)),
        ')' => sh(digit(0)),
        '-' => k(u::MINUS),
        '_' => sh(u::MINUS),
        '=' => k(u::EQUAL),
        '+' => sh(u::EQUAL),
        '[' => k(u::BRACKET_LEFT),
        '{' => sh(u::BRACKET_LEFT),
        ']' => k(u::BRACKET_RIGHT),
        '}' => sh(u::BRACKET_RIGHT),
        '\\' => k(u::BACKSLASH),
        '|' => sh(u::BACKSLASH),
        ';' => k(u::SEMICOLON),
        ':' => sh(u::SEMICOLON),
        '\'' => k(u::QUOTE),
        '"' => sh(u::QUOTE),
        '`' => k(u::BACKQUOTE),
        '~' => sh(u::BACKQUOTE),
        ',' => k(u::COMMA),
        '<' => sh(u::COMMA),
        '.' => k(u::PERIOD),
        '>' => sh(u::PERIOD),
        '/' => k(u::SLASH),
        '?' => sh(u::SLASH),
        _ => common(c),
    }
}

fn uk(c: char) -> Option<Stroke> {
    match c {
        '"' => sh(digit(2)),
        '£' => sh(digit(3)),
        '@' => sh(u::QUOTE),
        '#' => k(u::INTL_HASH),
        '~' => sh(u::INTL_HASH),
        '\\' => k(u::INTL_BACKSLASH),
        '|' => sh(u::INTL_BACKSLASH),
        '`' => k(u::BACKQUOTE),
        '¬' => sh(u::BACKQUOTE),
        '€' => ag(digit(4)),
        _ => us(c),
    }
}

fn de(c: char) -> Option<Stroke> {
    match c {
        'y' => k(u::Z),
        'Y' => sh(u::Z),
        'z' => k(u::Y),
        'Z' => sh(u::Y),
        'a'..='z' => k(letter(c)),
        'A'..='Z' => sh(letter(c)),
        '0'..='9' => k(digit(c as u8 - b'0')),
        '!' => sh(digit(1)),
        '"' => sh(digit(2)),
        '§' => sh(digit(3)),
        '$' => sh(digit(4)),
        '%' => sh(digit(5)),
        '&' => sh(digit(6)),
        '/' => sh(digit(7)),
        '(' => sh(digit(8)),
        ')' => sh(digit(9)),
        '=' => sh(digit(0)),
        '²' => ag(digit(2)),
        '³' => ag(digit(3)),
        '{' => ag(digit(7)),
        '[' => ag(digit(8)),
        ']' => ag(digit(9)),
        '}' => ag(digit(0)),
        'ß' => k(u::MINUS),
        '?' => sh(u::MINUS),
        '\\' => ag(u::MINUS),
        'ü' => k(u::BRACKET_LEFT),
        'Ü' => sh(u::BRACKET_LEFT),
        '+' => k(u::BRACKET_RIGHT),
        '*' => sh(u::BRACKET_RIGHT),
        '~' => ag(u::BRACKET_RIGHT),
        '#' => k(u::INTL_HASH),
        '\'' => sh(u::INTL_HASH),
        'ö' => k(u::SEMICOLON),
        'Ö' => sh(u::SEMICOLON),
        'ä' => k(u::QUOTE),
        'Ä' => sh(u::QUOTE),
        '°' => sh(u::BACKQUOTE),
        ',' => k(u::COMMA),
        ';' => sh(u::COMMA),
        '.' => k(u::PERIOD),
        ':' => sh(u::PERIOD),
        '-' => k(u::SLASH),
        '_' => sh(u::SLASH),
        '<' => k(u::INTL_BACKSLASH),
        '>' => sh(u::INTL_BACKSLASH),
        '|' => ag(u::INTL_BACKSLASH),
        '@' => ag(u::Q),
        '€' => ag(u::E),
        'µ' => ag(u::M),
        _ => common(c),
    }
}

fn fr(c: char) -> Option<Stroke> {
    // AZERTY letters that move: a<->q, z<->w, m sits on the US ';' key.
    let swap = |ch: char| -> Option<Usage> {
        Some(match ch {
            'a' => u::Q,
            'q' => u::A,
            'z' => u::W,
            'w' => u::Z,
            'm' => u::SEMICOLON,
            'b'..='y' => letter(ch),
            _ => return None,
        })
    };
    match c {
        'a'..='z' => swap(c).and_then(k),
        'A'..='Z' => swap(c.to_ascii_lowercase()).and_then(sh),
        '0'..='9' => sh(digit(c as u8 - b'0')),
        '&' => k(digit(1)),
        'é' => k(digit(2)),
        '"' => k(digit(3)),
        '\'' => k(digit(4)),
        '(' => k(digit(5)),
        '-' => k(digit(6)),
        'è' => k(digit(7)),
        '_' => k(digit(8)),
        'ç' => k(digit(9)),
        'à' => k(digit(0)),
        '#' => ag(digit(3)),
        '{' => ag(digit(4)),
        '[' => ag(digit(5)),
        '|' => ag(digit(6)),
        '\\' => ag(digit(8)),
        '^' => ag(digit(9)),
        '@' => ag(digit(0)),
        ')' => k(u::MINUS),
        '°' => sh(u::MINUS),
        ']' => ag(u::MINUS),
        '=' => k(u::EQUAL),
        '+' => sh(u::EQUAL),
        '}' => ag(u::EQUAL),
        '$' => k(u::BRACKET_RIGHT),
        '£' => sh(u::BRACKET_RIGHT),
        '¤' => ag(u::BRACKET_RIGHT),
        'ù' => k(u::QUOTE),
        '%' => sh(u::QUOTE),
        '*' => k(u::INTL_HASH),
        'µ' => sh(u::INTL_HASH),
        ',' => k(u::M),
        '?' => sh(u::M),
        ';' => k(u::COMMA),
        '.' => sh(u::COMMA),
        ':' => k(u::PERIOD),
        '/' => sh(u::PERIOD),
        '!' => k(u::SLASH),
        '§' => sh(u::SLASH),
        '<' => k(u::INTL_BACKSLASH),
        '>' => sh(u::INTL_BACKSLASH),
        '²' => k(u::BACKQUOTE),
        '€' => ag(u::E),
        _ => common(c),
    }
}

fn es(c: char) -> Option<Stroke> {
    match c {
        'a'..='z' => k(letter(c)),
        'A'..='Z' => sh(letter(c)),
        '0'..='9' => k(digit(c as u8 - b'0')),
        '!' => sh(digit(1)),
        '"' => sh(digit(2)),
        '·' => sh(digit(3)),
        '$' => sh(digit(4)),
        '%' => sh(digit(5)),
        '&' => sh(digit(6)),
        '/' => sh(digit(7)),
        '(' => sh(digit(8)),
        ')' => sh(digit(9)),
        '=' => sh(digit(0)),
        '|' => ag(digit(1)),
        '@' => ag(digit(2)),
        '#' => ag(digit(3)),
        '~' => ag(digit(4)),
        '€' => ag(u::E),
        'º' => k(u::BACKQUOTE),
        'ª' => sh(u::BACKQUOTE),
        '\\' => ag(u::BACKQUOTE),
        '\'' => k(u::MINUS),
        '?' => sh(u::MINUS),
        '¡' => k(u::EQUAL),
        '¿' => sh(u::EQUAL),
        '[' => ag(u::BRACKET_LEFT),
        '+' => k(u::BRACKET_RIGHT),
        '*' => sh(u::BRACKET_RIGHT),
        ']' => ag(u::BRACKET_RIGHT),
        'ñ' => k(u::SEMICOLON),
        'Ñ' => sh(u::SEMICOLON),
        '{' => ag(u::QUOTE),
        'ç' => k(u::INTL_HASH),
        'Ç' => sh(u::INTL_HASH),
        '}' => ag(u::INTL_HASH),
        ',' => k(u::COMMA),
        ';' => sh(u::COMMA),
        '.' => k(u::PERIOD),
        ':' => sh(u::PERIOD),
        '-' => k(u::SLASH),
        '_' => sh(u::SLASH),
        '<' => k(u::INTL_BACKSLASH),
        '>' => sh(u::INTL_BACKSLASH),
        _ => common(c),
    }
}

impl Layout {
    pub fn lookup(self, c: char) -> Option<Stroke> {
        match self {
            Layout::Us => us(c),
            Layout::Uk => uk(c),
            Layout::De => de(c),
            Layout::Fr => fr(c),
            Layout::Es => es(c),
        }
    }

    /// Convert text to strokes. `\r\n` collapses to one Enter. Returns the
    /// strokes and the characters that cannot be typed on this layout.
    pub fn text_to_strokes(self, text: &str) -> (Vec<Stroke>, Vec<char>) {
        let mut out = Vec::with_capacity(text.len());
        let mut bad = Vec::new();
        let mut prev_cr = false;
        for c in text.chars() {
            if c == '\n' && prev_cr {
                prev_cr = false;
                continue;
            }
            prev_cr = c == '\r';
            match self.lookup(c) {
                Some(s) => out.push(s),
                None => {
                    if !bad.contains(&c) {
                        bad.push(c);
                    }
                }
            }
        }
        (out, bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_basics() {
        let l = Layout::Us;
        assert_eq!(
            l.lookup('a'),
            Some(Stroke {
                usage: u::A,
                modifiers: 0
            })
        );
        assert_eq!(
            l.lookup('A'),
            Some(Stroke {
                usage: u::A,
                modifiers: SHIFT
            })
        );
        assert_eq!(
            l.lookup('@'),
            Some(Stroke {
                usage: 0x1F,
                modifiers: SHIFT
            })
        );
        assert_eq!(
            l.lookup('0'),
            Some(Stroke {
                usage: 0x27,
                modifiers: 0
            })
        );
        assert_eq!(l.lookup('\n').unwrap().usage, u::ENTER);
        assert_eq!(l.lookup('é'), None);
    }

    #[test]
    fn every_printable_ascii_on_us_and_uk() {
        for l in [Layout::Us, Layout::Uk] {
            for b in 0x20u8..0x7F {
                assert!(
                    l.lookup(b as char).is_some(),
                    "{:?} missing {:?}",
                    l,
                    b as char
                );
            }
        }
    }

    #[test]
    fn most_ascii_on_european_layouts() {
        // Characters that only exist as dead keys are allowed to be missing.
        let dead: &[(Layout, &[char])] = &[
            (Layout::De, &['^', '`']),
            (Layout::Fr, &['~', '`']),
            (Layout::Es, &['^', '`']),
        ];
        for (l, allowed) in dead {
            for b in 0x20u8..0x7F {
                let c = b as char;
                if allowed.contains(&c) {
                    continue;
                }
                assert!(l.lookup(c).is_some(), "{:?} missing {:?}", l, c);
            }
        }
    }

    #[test]
    fn layout_specifics() {
        assert_eq!(Layout::De.lookup('z').unwrap().usage, u::Y);
        assert_eq!(
            Layout::De.lookup('@'),
            Some(Stroke {
                usage: u::Q,
                modifiers: ALTGR
            })
        );
        assert_eq!(Layout::Fr.lookup('a').unwrap().usage, u::Q);
        assert_eq!(
            Layout::Fr.lookup('1'),
            Some(Stroke {
                usage: 0x1E,
                modifiers: SHIFT
            })
        );
        assert_eq!(
            Layout::Fr.lookup('M'),
            Some(Stroke {
                usage: u::SEMICOLON,
                modifiers: SHIFT
            })
        );
        assert_eq!(Layout::Uk.lookup('"').unwrap().usage, 0x1F);
        assert_eq!(Layout::Es.lookup('ñ').unwrap().usage, u::SEMICOLON);
    }

    #[test]
    fn text_conversion() {
        let (s, bad) = Layout::Us.text_to_strokes("Hi!\r\nok\u{1F600}");
        assert_eq!(s.len(), 6);
        assert_eq!(s[3].usage, u::ENTER);
        assert_eq!(bad, vec!['\u{1F600}']);
    }

    #[test]
    fn no_layout_maps_two_chars_to_same_stroke() {
        for l in Layout::ALL {
            let mut seen = std::collections::HashMap::new();
            for c in (0x20u32..0x250).filter_map(char::from_u32) {
                if let Some(s) = l.lookup(c) {
                    if let Some(prev) = seen.insert((s.usage, s.modifiers), c) {
                        panic!("{l:?}: {prev:?} and {c:?} share a stroke");
                    }
                }
            }
        }
    }
}
