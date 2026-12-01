//! Local shortcut handling while input is captured.
//!
//! While captured, almost every key goes to the target. Two mechanisms let
//! the user get control back:
//!
//! * a **release chord** (e.g. Right Ctrl, or Ctrl+Alt) which triggers when
//!   the chord is pressed and released *on its own*, so combinations like
//!   Ctrl+Alt+Delete still reach the target untouched;
//! * **hold Escape**: Escape alone is held back for a short time; a quick tap
//!   is forwarded as a normal Escape, holding it releases capture.

use std::time::{Duration, Instant};

use crate::keys::{usage as u, Usage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ReleaseShortcut {
    RightCtrl,
    RightAlt,
    CtrlAlt,
    CtrlAltShift,
    CtrlShift,
}

impl Default for ReleaseShortcut {
    fn default() -> Self {
        if cfg!(target_os = "macos") {
            // Most Mac keyboards have no Right Ctrl.
            ReleaseShortcut::CtrlAlt
        } else {
            ReleaseShortcut::RightCtrl
        }
    }
}

impl ReleaseShortcut {
    pub const ALL: [ReleaseShortcut; 5] = [
        ReleaseShortcut::RightCtrl,
        ReleaseShortcut::RightAlt,
        ReleaseShortcut::CtrlAlt,
        ReleaseShortcut::CtrlAltShift,
        ReleaseShortcut::CtrlShift,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ReleaseShortcut::RightCtrl => "Right Ctrl",
            ReleaseShortcut::RightAlt => "Right Alt / Option",
            ReleaseShortcut::CtrlAlt => {
                if cfg!(target_os = "macos") {
                    "Ctrl + Option"
                } else {
                    "Ctrl + Alt"
                }
            }
            ReleaseShortcut::CtrlAltShift => "Ctrl + Alt + Shift",
            ReleaseShortcut::CtrlShift => "Ctrl + Shift",
        }
    }

    /// The groups of keys that must be held; each group is satisfied by any
    /// of its members (left or right variant).
    fn groups(self) -> &'static [&'static [Usage]] {
        const CTRL: &[Usage] = &[u::LEFT_CTRL, u::RIGHT_CTRL];
        const ALT: &[Usage] = &[u::LEFT_ALT, u::RIGHT_ALT];
        const SHIFT: &[Usage] = &[u::LEFT_SHIFT, u::RIGHT_SHIFT];
        match self {
            ReleaseShortcut::RightCtrl => &[&[u::RIGHT_CTRL]],
            ReleaseShortcut::RightAlt => &[&[u::RIGHT_ALT]],
            ReleaseShortcut::CtrlAlt => &[CTRL, ALT],
            ReleaseShortcut::CtrlAltShift => &[CTRL, ALT, SHIFT],
            ReleaseShortcut::CtrlShift => &[CTRL, SHIFT],
        }
    }

    fn member(self, k: Usage) -> bool {
        self.groups().iter().any(|g| g.contains(&k))
    }
}

/// Outcome of feeding a key event to [`ShortcutFilter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterAction {
    /// Forward these (usage, down) events to the target, in order.
    Forward(Vec<(Usage, bool)>),
    /// The release shortcut fired: release capture (and all target keys).
    Release,
}

#[derive(Debug, Clone)]
pub struct ShortcutFilter {
    pub shortcut: ReleaseShortcut,
    pub esc_hold: bool,
    pub esc_hold_time: Duration,
    /// All keys currently held (for the "Escape alone" rule).
    held: Vec<Usage>,
    /// Chord member keys currently held.
    chord_held: Vec<Usage>,
    armed: bool,
    spoiled: bool,
    esc_pending: Option<Instant>,
}

impl ShortcutFilter {
    pub fn new(shortcut: ReleaseShortcut, esc_hold: bool, esc_hold_ms: u64) -> Self {
        Self {
            shortcut,
            esc_hold,
            esc_hold_time: Duration::from_millis(esc_hold_ms.max(200)),
            held: Vec::new(),
            chord_held: Vec::new(),
            armed: false,
            spoiled: false,
            esc_pending: None,
        }
    }

    pub fn reset(&mut self) {
        self.held.clear();
        self.chord_held.clear();
        self.armed = false;
        self.spoiled = false;
        self.esc_pending = None;
    }

    fn chord_complete(&self) -> bool {
        self.shortcut
            .groups()
            .iter()
            .all(|g| g.iter().any(|k| self.chord_held.contains(k)))
    }

    /// Is an Escape press being held back right now?
    pub fn esc_pending(&self) -> bool {
        self.esc_pending.is_some()
    }

    /// Feed a local key event (key repeats must be filtered by the caller).
    ///
    /// The release chord is tracked as a *sequence*: it starts when the first
    /// chord key goes down, is spoiled by any other key pressed while chord
    /// keys are held, and fires when a chord key is released after the full
    /// chord was held. Keys held from before the sequence started are
    /// ignored, so a stale "held" key (lost key-up event) can never disable
    /// the release shortcut.
    pub fn key(&mut self, usage: Usage, down: bool, now: Instant) -> FilterAction {
        let member = self.shortcut.member(usage);
        if down {
            if !self.held.contains(&usage) {
                self.held.push(usage);
            }
            if member {
                if self.chord_held.is_empty() {
                    self.spoiled = false;
                    self.armed = false;
                }
                if !self.chord_held.contains(&usage) {
                    self.chord_held.push(usage);
                }
                if !self.spoiled && self.chord_complete() {
                    self.armed = true;
                }
            } else if !self.chord_held.is_empty() {
                self.spoiled = true;
                self.armed = false;
            }
            if usage == u::ESCAPE && self.esc_hold && self.held.len() == 1 {
                self.esc_pending = Some(now);
                return FilterAction::Forward(vec![]);
            }
            // Another key while Escape is held back: Escape was meant as a
            // modifier-like press (e.g. Esc+something); flush it first.
            if usage != u::ESCAPE && self.esc_pending.take().is_some() {
                return FilterAction::Forward(vec![(u::ESCAPE, true), (usage, true)]);
            }
            FilterAction::Forward(vec![(usage, true)])
        } else {
            self.held.retain(|&k| k != usage);
            let mut fire = false;
            if member && self.chord_held.contains(&usage) {
                fire = self.armed && !self.spoiled;
                self.chord_held.retain(|&k| k != usage);
                if fire {
                    // Fire once, on the first chord key released.
                    self.armed = false;
                    self.spoiled = true;
                }
                if self.chord_held.is_empty() {
                    self.armed = false;
                }
            }
            if usage == u::ESCAPE && self.esc_pending.take().is_some() {
                return FilterAction::Forward(vec![(u::ESCAPE, true), (u::ESCAPE, false)]);
            }
            if fire {
                return FilterAction::Release;
            }
            FilterAction::Forward(vec![(usage, false)])
        }
    }

    /// Call periodically while an Escape press is pending.
    pub fn tick(&mut self, now: Instant) -> Option<FilterAction> {
        let t = self.esc_pending?;
        if now.duration_since(t) >= self.esc_hold_time {
            self.esc_pending = None;
            // The Escape key itself is still physically down; ignore its
            // eventual key-up by forgetting it now.
            self.held.retain(|&k| k != u::ESCAPE);
            return Some(FilterAction::Release);
        }
        None
    }

    /// Time until the pending Escape would trigger, for scheduling a wakeup.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.esc_pending.map(|t| t + self.esc_hold_time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fwd(v: &[(Usage, bool)]) -> FilterAction {
        FilterAction::Forward(v.to_vec())
    }

    #[test]
    fn right_ctrl_alone_releases() {
        let t = Instant::now();
        let mut f = ShortcutFilter::new(ReleaseShortcut::RightCtrl, false, 800);
        assert_eq!(f.key(u::RIGHT_CTRL, true, t), fwd(&[(u::RIGHT_CTRL, true)]));
        assert_eq!(f.key(u::RIGHT_CTRL, false, t), FilterAction::Release);
    }

    #[test]
    fn right_ctrl_combo_does_not_release() {
        let t = Instant::now();
        let mut f = ShortcutFilter::new(ReleaseShortcut::RightCtrl, false, 800);
        f.key(u::RIGHT_CTRL, true, t);
        f.key(u::C, true, t);
        f.key(u::C, false, t);
        assert_eq!(
            f.key(u::RIGHT_CTRL, false, t),
            fwd(&[(u::RIGHT_CTRL, false)])
        );
        // And works again afterwards.
        f.key(u::RIGHT_CTRL, true, t);
        assert_eq!(f.key(u::RIGHT_CTRL, false, t), FilterAction::Release);
    }

    #[test]
    fn ctrl_alt_delete_is_forwarded_not_released() {
        let t = Instant::now();
        let mut f = ShortcutFilter::new(ReleaseShortcut::CtrlAlt, false, 800);
        f.key(u::LEFT_CTRL, true, t);
        f.key(u::LEFT_ALT, true, t);
        assert_eq!(f.key(u::DELETE, true, t), fwd(&[(u::DELETE, true)]));
        f.key(u::DELETE, false, t);
        assert_eq!(f.key(u::LEFT_ALT, false, t), fwd(&[(u::LEFT_ALT, false)]));
        assert_eq!(f.key(u::LEFT_CTRL, false, t), fwd(&[(u::LEFT_CTRL, false)]));
    }

    #[test]
    fn ctrl_alt_chord_releases_once() {
        let t = Instant::now();
        let mut f = ShortcutFilter::new(ReleaseShortcut::CtrlAlt, false, 800);
        f.key(u::RIGHT_ALT, true, t);
        f.key(u::LEFT_CTRL, true, t);
        assert_eq!(f.key(u::LEFT_CTRL, false, t), FilterAction::Release);
        assert_eq!(f.key(u::RIGHT_ALT, false, t), fwd(&[(u::RIGHT_ALT, false)]));
    }

    #[test]
    fn esc_tap_forwarded_and_hold_releases() {
        let t0 = Instant::now();
        let mut f = ShortcutFilter::new(ReleaseShortcut::RightCtrl, true, 800);
        assert_eq!(f.key(u::ESCAPE, true, t0), fwd(&[]));
        assert!(f.tick(t0 + Duration::from_millis(100)).is_none());
        assert_eq!(
            f.key(u::ESCAPE, false, t0),
            fwd(&[(u::ESCAPE, true), (u::ESCAPE, false)])
        );

        f.key(u::ESCAPE, true, t0);
        assert_eq!(f.next_deadline(), Some(t0 + Duration::from_millis(800)));
        assert_eq!(
            f.tick(t0 + Duration::from_millis(900)),
            Some(FilterAction::Release)
        );
        // The eventual key-up just forwards a harmless release.
        assert_eq!(f.key(u::ESCAPE, false, t0), fwd(&[(u::ESCAPE, false)]));
    }

    #[test]
    fn ctrl_shift_esc_forwarded_immediately() {
        let t = Instant::now();
        let mut f = ShortcutFilter::new(ReleaseShortcut::RightCtrl, true, 800);
        f.key(u::LEFT_CTRL, true, t);
        f.key(u::LEFT_SHIFT, true, t);
        assert_eq!(f.key(u::ESCAPE, true, t), fwd(&[(u::ESCAPE, true)]));
    }

    #[test]
    fn stale_or_earlier_keys_do_not_block_release() {
        let t = Instant::now();
        let mut f = ShortcutFilter::new(ReleaseShortcut::RightCtrl, false, 800);
        // A key whose release event was lost stays "held" forever.
        f.key(u::A, true, t);
        f.key(u::RIGHT_CTRL, true, t);
        assert_eq!(f.key(u::RIGHT_CTRL, false, t), FilterAction::Release);
        // xdotool-style Left Ctrl + Right Ctrl sequence.
        let mut f = ShortcutFilter::new(ReleaseShortcut::RightCtrl, false, 800);
        f.key(u::LEFT_CTRL, true, t);
        f.key(u::RIGHT_CTRL, true, t);
        f.key(u::LEFT_CTRL, false, t);
        assert_eq!(f.key(u::RIGHT_CTRL, false, t), FilterAction::Release);
    }

    #[test]
    fn esc_then_other_key_flushes_escape() {
        let t = Instant::now();
        let mut f = ShortcutFilter::new(ReleaseShortcut::RightCtrl, true, 800);
        f.key(u::ESCAPE, true, t);
        assert_eq!(
            f.key(u::A, true, t),
            fwd(&[(u::ESCAPE, true), (u::A, true)])
        );
        assert!(!f.esc_pending());
    }
}
