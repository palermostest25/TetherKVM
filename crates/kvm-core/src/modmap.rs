//! Modifier remapping between host and target keyboards.

use crate::keys::{usage as u, Usage};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, Default,
)]
pub enum ModifierMapping {
    /// Forward modifiers by physical position.
    #[default]
    None,
    /// Mac keyboard controlling Windows/Linux: Command acts as Ctrl and
    /// Control acts as the Windows key, so ⌘C copies on the target.
    MacToPc,
    /// Swap Alt and Win/Command (e.g. PC keyboard controlling a Mac so the
    /// key next to the space bar is Command).
    SwapAltGui,
}

impl ModifierMapping {
    pub const ALL: [ModifierMapping; 3] = [
        ModifierMapping::None,
        ModifierMapping::MacToPc,
        ModifierMapping::SwapAltGui,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ModifierMapping::None => "As pressed",
            ModifierMapping::MacToPc => "Mac → PC (Cmd sends Ctrl, Ctrl sends Win)",
            ModifierMapping::SwapAltGui => "Swap Alt and Win/Cmd",
        }
    }

    pub fn map(self, k: Usage) -> Usage {
        match self {
            ModifierMapping::None => k,
            ModifierMapping::MacToPc => match k {
                u::LEFT_GUI => u::LEFT_CTRL,
                u::RIGHT_GUI => u::RIGHT_CTRL,
                u::LEFT_CTRL => u::LEFT_GUI,
                u::RIGHT_CTRL => u::RIGHT_GUI,
                other => other,
            },
            ModifierMapping::SwapAltGui => match k {
                u::LEFT_GUI => u::LEFT_ALT,
                u::RIGHT_GUI => u::RIGHT_ALT,
                u::LEFT_ALT => u::LEFT_GUI,
                u::RIGHT_ALT => u::RIGHT_GUI,
                other => other,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mappings_are_involutions() {
        for m in ModifierMapping::ALL {
            for k in 0..=255u8 {
                assert_eq!(m.map(m.map(k)), k);
            }
        }
        assert_eq!(ModifierMapping::MacToPc.map(u::LEFT_GUI), u::LEFT_CTRL);
        assert_eq!(ModifierMapping::SwapAltGui.map(u::RIGHT_ALT), u::RIGHT_GUI);
        assert_eq!(ModifierMapping::MacToPc.map(u::A), u::A);
    }
}
