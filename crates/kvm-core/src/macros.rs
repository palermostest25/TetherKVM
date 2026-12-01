//! Keyboard macros and shortcut buttons.
//!
//! A macro is a small script, one step per line:
//!
//! ```text
//! # comment
//! Ctrl+Alt+Delete        tap a chord
//! wait 500               pause in milliseconds (also: delay 1.5s)
//! type: hello world      type text using the target layout
//! hold Shift             press and keep holding
//! release Shift          release a held key (release all: everything)
//! media Mute             multimedia key (Mute, VolumeUp, PlayPause ...)
//! repeat 3 Tab           tap a chord several times
//! ```
//!
//! Several short steps may share a line separated by `;` (not after
//! `type:`).

use crate::ch9329::MediaKey;
use crate::keys::{Chord, Usage};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Tap(Chord),
    Repeat(u32, Chord),
    Wait(u64),
    Text(String),
    Hold(Usage),
    Release(Usage),
    ReleaseAll,
    Media(MediaKey),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Macro {
    pub name: String,
    pub script: String,
    /// Shown as a button in the toolbar's quick bar.
    #[serde(default)]
    pub pinned: bool,
    /// Ask before running (power actions, SysRq...).
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

fn parse_duration_ms(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase();
    let (num, mult) = if let Some(v) = s.strip_suffix("ms") {
        (v, 1.0)
    } else if let Some(v) = s.strip_suffix('s') {
        (v, 1000.0)
    } else {
        (s.as_str(), 1.0)
    };
    let v: f64 = num.trim().parse().ok()?;
    if !(0.0..=600_000.0).contains(&(v * mult)) {
        return None;
    }
    Some((v * mult).round() as u64)
}

fn parse_media(s: &str) -> Option<MediaKey> {
    let n: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    Some(match n.as_str() {
        "mute" => MediaKey::Mute,
        "volumeup" | "volup" => MediaKey::VolumeUp,
        "volumedown" | "voldown" => MediaKey::VolumeDown,
        "playpause" | "play" | "pause" => MediaKey::PlayPause,
        "next" | "nexttrack" => MediaKey::NextTrack,
        "prev" | "previous" | "prevtrack" | "previoustrack" => MediaKey::PrevTrack,
        "stop" => MediaKey::Stop,
        "eject" => MediaKey::Eject,
        _ => return None,
    })
}

fn parse_step(s: &str, line: usize) -> Result<Option<Step>, ParseError> {
    let err = |m: String| ParseError { line, message: m };
    let s = s.trim();
    if s.is_empty() || s.starts_with('#') {
        return Ok(None);
    }
    let lower = s.to_ascii_lowercase();
    let word_rest = |w: &str| -> Option<&str> {
        if lower.starts_with(w) && s.len() > w.len() && s.as_bytes()[w.len()].is_ascii_whitespace()
        {
            Some(s[w.len()..].trim())
        } else {
            None
        }
    };
    if let Some(r) = word_rest("wait")
        .or_else(|| word_rest("delay"))
        .or_else(|| word_rest("sleep"))
    {
        return parse_duration_ms(r)
            .map(|ms| Some(Step::Wait(ms)))
            .ok_or_else(|| err(format!("invalid duration '{r}'")));
    }
    if let Some(r) = word_rest("hold").or_else(|| word_rest("press")) {
        let k = crate::keys::parse_key(r).ok_or_else(|| err(format!("unknown key '{r}'")))?;
        return Ok(Some(Step::Hold(k)));
    }
    if lower == "release all" || lower == "releaseall" {
        return Ok(Some(Step::ReleaseAll));
    }
    if let Some(r) = word_rest("release") {
        let k = crate::keys::parse_key(r).ok_or_else(|| err(format!("unknown key '{r}'")))?;
        return Ok(Some(Step::Release(k)));
    }
    if let Some(r) = word_rest("media") {
        return parse_media(r)
            .map(|m| Some(Step::Media(m)))
            .ok_or_else(|| err(format!("unknown media key '{r}'")));
    }
    if let Some(r) = word_rest("repeat") {
        let mut it = r.splitn(2, char::is_whitespace);
        let n: u32 = it
            .next()
            .and_then(|v| v.trim_end_matches(['x', 'X']).parse().ok())
            .filter(|&n| (1..=1000).contains(&n))
            .ok_or_else(|| err("repeat count must be 1-1000".into()))?;
        let c = it.next().unwrap_or("").trim();
        let chord = Chord::parse(c).ok_or_else(|| err(format!("unknown key combination '{c}'")))?;
        return Ok(Some(Step::Repeat(n, chord)));
    }
    Chord::parse(s)
        .map(|c| Some(Step::Tap(c)))
        .ok_or_else(|| err(format!("unknown key combination '{s}'")))
}

pub fn parse(script: &str) -> Result<Vec<Step>, ParseError> {
    let mut steps = Vec::new();
    for (i, raw) in script.lines().enumerate() {
        let line = i + 1;
        let trimmed = raw.trim_start();
        let lower = trimmed.to_ascii_lowercase();
        for prefix in ["type:", "text:"] {
            if lower.starts_with(prefix) {
                let text = &trimmed[prefix.len()..];
                let text = text.strip_prefix(' ').unwrap_or(text);
                steps.push(Step::Text(text.to_string()));
            }
        }
        if lower.starts_with("type:") || lower.starts_with("text:") {
            continue;
        }
        for part in raw.split(';') {
            if let Some(s) = parse_step(part, line)? {
                steps.push(s);
            }
        }
    }
    Ok(steps)
}

/// Built-in quick actions offered in the keyboard menu.
pub fn builtin_actions() -> Vec<(&'static str, &'static [(&'static str, &'static str)])> {
    vec![
        (
            "System",
            &[
                ("Ctrl+Alt+Delete", "Ctrl+Alt+Delete"),
                ("Ctrl+Shift+Esc", "Ctrl+Shift+Escape"),
                ("Alt+Tab", "Alt+Tab"),
                ("Alt+F4", "Alt+F4"),
                ("Print Screen", "PrintScreen"),
                ("Win", "LeftGui"),
                ("Win+R (Run)", "Win+R"),
                ("Win+L (Lock)", "Win+L"),
                ("Win+D (Desktop)", "Win+D"),
                ("Win+E (Explorer)", "Win+E"),
                ("Win+X", "Win+X"),
                ("Cmd+Space (Spotlight)", "Cmd+Space"),
                ("Cmd+Tab", "Cmd+Tab"),
                ("Cmd+Q", "Cmd+Q"),
                ("Ctrl+Cmd+Q (Lock Mac)", "Ctrl+Cmd+Q"),
            ],
        ),
        (
            "BIOS / Boot",
            &[
                ("Del", "Delete"),
                ("F1", "F1"),
                ("F2", "F2"),
                ("F8", "F8"),
                ("F10", "F10"),
                ("F11", "F11"),
                ("F12", "F12"),
                ("Esc", "Escape"),
                ("Enter", "Enter"),
            ],
        ),
        (
            "Linux",
            &[
                ("Ctrl+Alt+F1", "Ctrl+Alt+F1"),
                ("Ctrl+Alt+F2", "Ctrl+Alt+F2"),
                ("Ctrl+Alt+F3", "Ctrl+Alt+F3"),
                ("Ctrl+Alt+F7", "Ctrl+Alt+F7"),
                ("Ctrl+Alt+T (Terminal)", "Ctrl+Alt+T"),
                ("Ctrl+C", "Ctrl+C"),
                ("Ctrl+D", "Ctrl+D"),
                ("Ctrl+Z", "Ctrl+Z"),
            ],
        ),
    ]
}

/// Default user macros created on first run (all editable).
pub fn default_macros() -> Vec<Macro> {
    vec![
        Macro {
            name: "Ctrl+Alt+Del".into(),
            script: "Ctrl+Alt+Delete".into(),
            pinned: true,
            confirm: false,
        },
        Macro {
            name: "Run dialog".into(),
            script: "Win+R".into(),
            pinned: false,
            confirm: false,
        },
        Macro {
            name: "SysRq REISUB (safe reboot)".into(),
            script: "# Linux magic SysRq: hold Alt+SysRq and press R E I S U B\n\
                     hold Alt\nhold PrintScreen\nR\nwait 1000\nE\nwait 3000\nI\nwait 2000\nS\nwait 3000\nU\nwait 3000\nB\nrelease all"
                .into(),
            pinned: false,
            confirm: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::usage as u;

    #[test]
    fn parse_all_step_kinds() {
        let s = parse(
            "# header\nCtrl+Alt+Delete\nwait 500\ndelay 1.5s\ntype: Hello; world\nhold Shift; A; release Shift\nmedia Mute\nrepeat 3 Tab\nrelease all",
        )
        .unwrap();
        assert_eq!(
            s,
            vec![
                Step::Tap(Chord {
                    modifiers: 0x05,
                    keys: vec![u::DELETE]
                }),
                Step::Wait(500),
                Step::Wait(1500),
                Step::Text("Hello; world".into()),
                Step::Hold(u::LEFT_SHIFT),
                Step::Tap(Chord {
                    modifiers: 0,
                    keys: vec![u::A]
                }),
                Step::Release(u::LEFT_SHIFT),
                Step::Media(MediaKey::Mute),
                Step::Repeat(
                    3,
                    Chord {
                        modifiers: 0,
                        keys: vec![u::TAB]
                    }
                ),
                Step::ReleaseAll,
            ]
        );
    }

    #[test]
    fn errors_have_line_numbers() {
        let e = parse("Ctrl+C\nwait forever").unwrap_err();
        assert_eq!(e.line, 2);
        let e = parse("Ctrl+Nope").unwrap_err();
        assert_eq!(e.line, 1);
        assert!(parse("repeat 0 Tab").is_err());
        assert!(parse("media Banana").is_err());
    }

    #[test]
    fn defaults_and_builtins_parse() {
        for m in default_macros() {
            parse(&m.script).unwrap_or_else(|e| panic!("{}: {e}", m.name));
        }
        for (_, actions) in builtin_actions() {
            for (label, chord) in actions {
                assert!(Chord::parse(chord).is_some(), "{label}");
            }
        }
    }
}
