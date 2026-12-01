//! Device-independent HID state tracking.
//!
//! [`HidState`] is the single source of truth for what the *target* computer
//! believes is pressed. Every change produces a complete report (keyboard
//! and mouse reports are absolute snapshots, never deltas of button state),
//! so a lost packet can never leave a key permanently down once a later
//! report arrives, and [`HidState::release_all`] always restores a clean
//! state.

use crate::ch9329::{self, buttonbits, Frame};
use crate::keys::{self, Usage};

/// A HID report to deliver to the target, independent of the transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HidReport {
    Keyboard {
        modifiers: u8,
        keys: [u8; 6],
    },
    MouseAbs {
        buttons: u8,
        x: u16,
        y: u16,
        wheel: i8,
    },
    MouseRel {
        buttons: u8,
        dx: i8,
        dy: i8,
        wheel: i8,
    },
    Media {
        bitmap: [u8; 3],
    },
    Acpi {
        bits: u8,
    },
}

impl HidReport {
    /// Encode for a CH9329 at `addr`.
    pub fn to_ch9329(&self, addr: u8) -> Frame {
        match *self {
            HidReport::Keyboard { modifiers, keys } => ch9329::keyboard(addr, modifiers, &keys),
            HidReport::MouseAbs {
                buttons,
                x,
                y,
                wheel,
            } => ch9329::mouse_abs(addr, buttons, x, y, wheel),
            HidReport::MouseRel {
                buttons,
                dx,
                dy,
                wheel,
            } => ch9329::mouse_rel(addr, buttons, dx as i32, dy as i32, wheel),
            HidReport::Media { bitmap } => ch9329::media(addr, bitmap),
            HidReport::Acpi { bits } => ch9329::acpi(addr, bits),
        }
    }
    pub fn is_keyboard(&self) -> bool {
        matches!(self, HidReport::Keyboard { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    /// "Back" side button; not representable by the CH9329 descriptor.
    Back,
    /// "Forward" side button; not representable by the CH9329 descriptor.
    Forward,
}

impl MouseButton {
    /// Bit in the CH9329 button byte, if the chip can represent it.
    pub fn bit(self) -> Option<u8> {
        match self {
            MouseButton::Left => Some(buttonbits::LEFT),
            MouseButton::Right => Some(buttonbits::RIGHT),
            MouseButton::Middle => Some(buttonbits::MIDDLE),
            MouseButton::Back | MouseButton::Forward => None,
        }
    }
}

/// Mouse positioning mode on the target.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, Default,
)]
pub enum MouseMode {
    /// Absolute digitizer-style positioning (0..4095); the target cursor
    /// follows the local pointer exactly. Works on any OS that supports
    /// absolute pointing devices (all modern desktops; not most BIOSes).
    #[default]
    Absolute,
    /// Relative movement with native pointer lock. Required for BIOS/UEFI
    /// setup screens, games and some remote OS installers.
    Relative,
}

#[derive(Debug, Clone, Default)]
pub struct HidState {
    modifiers: u8,
    keys: [u8; 6],
    /// Non-modifier keys pressed beyond the 6 key rollover limit. They are
    /// tracked so they can be reported once a slot frees up, and so that
    /// releasing them never leaves anything stuck.
    overflow: Vec<u8>,
    buttons: u8,
    abs_x: u16,
    abs_y: u16,
    media: [u8; 3],
}

impl HidState {
    pub fn new() -> Self {
        Self {
            abs_x: 2048,
            abs_y: 2048,
            ..Default::default()
        }
    }

    pub fn modifiers(&self) -> u8 {
        self.modifiers
    }
    pub fn keys(&self) -> [u8; 6] {
        self.keys
    }
    pub fn buttons(&self) -> u8 {
        self.buttons
    }
    pub fn abs_pos(&self) -> (u16, u16) {
        (self.abs_x, self.abs_y)
    }
    pub fn any_pressed(&self) -> bool {
        self.modifiers != 0
            || self.keys.iter().any(|&k| k != 0)
            || !self.overflow.is_empty()
            || self.buttons != 0
            || self.media != [0; 3]
    }

    fn kb_report(&self) -> HidReport {
        HidReport::Keyboard {
            modifiers: self.modifiers,
            keys: self.keys,
        }
    }

    /// Press a key by HID usage. Returns a report if the target-visible
    /// state changed.
    pub fn key_down(&mut self, usage: Usage) -> Option<HidReport> {
        if usage == 0 {
            return None;
        }
        if let Some(bit) = keys::modifier_bit(usage) {
            if self.modifiers & bit != 0 {
                return None;
            }
            self.modifiers |= bit;
            return Some(self.kb_report());
        }
        if self.keys.contains(&usage) || self.overflow.contains(&usage) {
            return None;
        }
        if let Some(slot) = self.keys.iter_mut().find(|k| **k == 0) {
            *slot = usage;
            Some(self.kb_report())
        } else {
            self.overflow.push(usage);
            None
        }
    }

    pub fn key_up(&mut self, usage: Usage) -> Option<HidReport> {
        if usage == 0 {
            return None;
        }
        if let Some(bit) = keys::modifier_bit(usage) {
            if self.modifiers & bit == 0 {
                return None;
            }
            self.modifiers &= !bit;
            return Some(self.kb_report());
        }
        if let Some(pos) = self.overflow.iter().position(|&k| k == usage) {
            self.overflow.remove(pos);
            return None;
        }
        let slot = self.keys.iter().position(|&k| k == usage)?;
        self.keys[slot] = 0;
        // Keep slots compact and promote an overflowed key if one waits.
        let mut compact: Vec<u8> = self.keys.iter().copied().filter(|&k| k != 0).collect();
        if !self.overflow.is_empty() {
            compact.push(self.overflow.remove(0));
        }
        self.keys = [0; 6];
        for (i, k) in compact.into_iter().take(6).enumerate() {
            self.keys[i] = k;
        }
        Some(self.kb_report())
    }

    /// Set the complete modifier byte (used by macros and remapping).
    pub fn set_modifiers(&mut self, mods: u8) -> Option<HidReport> {
        if self.modifiers == mods {
            return None;
        }
        self.modifiers = mods;
        Some(self.kb_report())
    }

    pub fn button(&mut self, button: MouseButton, down: bool) -> Option<u8> {
        let bit = button.bit()?;
        let before = self.buttons;
        if down {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        (before != self.buttons).then_some(self.buttons)
    }

    pub fn set_abs(&mut self, x: u16, y: u16) {
        self.abs_x = x.min(4095);
        self.abs_y = y.min(4095);
    }

    pub fn abs_report(&self, wheel: i8) -> HidReport {
        HidReport::MouseAbs {
            buttons: self.buttons,
            x: self.abs_x,
            y: self.abs_y,
            wheel,
        }
    }

    pub fn rel_report(&self, dx: i8, dy: i8, wheel: i8) -> HidReport {
        HidReport::MouseRel {
            buttons: self.buttons,
            dx,
            dy,
            wheel,
        }
    }

    /// Report for the current mouse button state in the given mode.
    pub fn mouse_report(&self, mode: MouseMode) -> HidReport {
        match mode {
            MouseMode::Absolute => self.abs_report(0),
            MouseMode::Relative => self.rel_report(0, 0, 0),
        }
    }

    pub fn media_key(&mut self, bit: u8, down: bool) -> Option<HidReport> {
        let before = self.media[0];
        if down {
            self.media[0] |= bit;
        } else {
            self.media[0] &= !bit;
        }
        (before != self.media[0]).then_some(HidReport::Media { bitmap: self.media })
    }

    /// Release everything. Always returns the full set of "all up" reports,
    /// even if the local state believes nothing is pressed, because the
    /// point is to fix the target's state when ours may be wrong (e.g. after
    /// a reconnect or a lost packet).
    pub fn release_all(&mut self, mode: MouseMode) -> Vec<HidReport> {
        self.modifiers = 0;
        self.keys = [0; 6];
        self.overflow.clear();
        self.buttons = 0;
        self.media = [0; 3];
        vec![
            HidReport::Keyboard {
                modifiers: 0,
                keys: [0; 6],
            },
            match mode {
                MouseMode::Absolute => self.abs_report(0),
                MouseMode::Relative => self.rel_report(0, 0, 0),
            },
            HidReport::Media { bitmap: [0; 3] },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::usage as u;

    #[test]
    fn modifiers_and_keys() {
        let mut s = HidState::new();
        assert_eq!(
            s.key_down(u::LEFT_CTRL),
            Some(HidReport::Keyboard {
                modifiers: 0x01,
                keys: [0; 6]
            })
        );
        assert_eq!(s.key_down(u::LEFT_CTRL), None, "repeat is not a change");
        let r = s.key_down(u::C).unwrap();
        assert_eq!(
            r,
            HidReport::Keyboard {
                modifiers: 0x01,
                keys: [0x06, 0, 0, 0, 0, 0]
            }
        );
        s.key_down(u::RIGHT_ALT);
        assert_eq!(s.modifiers(), 0x41);
        s.key_up(u::C);
        s.key_up(u::LEFT_CTRL);
        s.key_up(u::RIGHT_ALT);
        assert!(!s.any_pressed());
    }

    #[test]
    fn release_unknown_key_is_noop() {
        let mut s = HidState::new();
        assert_eq!(s.key_up(u::A), None);
        assert_eq!(s.key_up(u::LEFT_SHIFT), None);
    }

    #[test]
    fn rollover_overflow_never_sticks() {
        let mut s = HidState::new();
        let ks = [u::A, u::B, u::C, u::D, u::E, u::F, u::G, u::H];
        for k in ks {
            s.key_down(k);
        }
        assert_eq!(s.keys(), [u::A, u::B, u::C, u::D, u::E, u::F]);
        // Releasing a reported key promotes the first overflowed key.
        let r = s.key_up(u::A).unwrap();
        assert_eq!(
            r,
            HidReport::Keyboard {
                modifiers: 0,
                keys: [u::B, u::C, u::D, u::E, u::F, u::G]
            }
        );
        // Releasing an overflowed key produces no report and is forgotten.
        assert_eq!(s.key_up(u::H), None);
        for k in ks {
            s.key_up(k);
        }
        assert!(!s.any_pressed());
        assert_eq!(s.keys(), [0; 6]);
    }

    #[test]
    fn mouse_buttons() {
        let mut s = HidState::new();
        assert_eq!(s.button(MouseButton::Left, true), Some(0x01));
        assert_eq!(s.button(MouseButton::Left, true), None);
        assert_eq!(s.button(MouseButton::Middle, true), Some(0x05));
        assert_eq!(s.button(MouseButton::Back, true), None, "not representable");
        assert_eq!(s.button(MouseButton::Left, false), Some(0x04));
        s.set_abs(9999, 10);
        assert_eq!(
            s.abs_report(0),
            HidReport::MouseAbs {
                buttons: 0x04,
                x: 4095,
                y: 10,
                wheel: 0
            }
        );
    }

    #[test]
    fn release_all_always_emits_clean_reports() {
        let mut s = HidState::new();
        s.key_down(u::LEFT_GUI);
        s.key_down(u::R);
        s.button(MouseButton::Right, true);
        s.media_key(0x04, true);
        let reps = s.release_all(MouseMode::Absolute);
        assert!(reps.contains(&HidReport::Keyboard {
            modifiers: 0,
            keys: [0; 6]
        }));
        assert!(reps
            .iter()
            .any(|r| matches!(r, HidReport::MouseAbs { buttons: 0, .. })));
        assert!(reps.contains(&HidReport::Media { bitmap: [0; 3] }));
        assert!(!s.any_pressed());
        // Idempotent and still emits reports when nothing is pressed.
        assert_eq!(s.release_all(MouseMode::Relative).len(), 3);
    }

    #[test]
    fn encode_reports() {
        let f = HidReport::MouseRel {
            buttons: 1,
            dx: -3,
            dy: 0,
            wheel: 0,
        }
        .to_ch9329(0);
        assert_eq!(f.data(), &[0x01, 0x01, 0xFD, 0x00, 0x00]);
        let f = HidReport::Acpi { bits: 0xFF }.to_ch9329(0);
        assert_eq!(f.data(), &[0x01, 0x07]);
    }
}
