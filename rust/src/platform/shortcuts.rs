//! Saved combinations are independent of live registration. Restrict them
//! to modified function keys. F12 belongs to Windows debuggers.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Modifiers {
    CtrlShift,
    CtrlAlt,
    Ctrl,
    Shift,
}

impl Modifiers {
    pub const ALL: [Self; 4] = [Self::CtrlShift, Self::CtrlAlt, Self::Ctrl, Self::Shift];

    pub fn label(self) -> &'static str {
        match self {
            Self::CtrlShift => "Ctrl+Shift",
            Self::CtrlAlt => "Ctrl+Alt",
            Self::Ctrl => "Ctrl",
            Self::Shift => "Shift",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Shortcut {
    pub modifiers: Modifiers,
    pub function: u8,
}

impl Shortcut {
    pub fn functions() -> impl Iterator<Item = u8> {
        (1..=11).chain(13..=24)
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}+F{}", self.modifiers.label(), self.function)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Shortcuts {
    pub capture: Shortcut,
    pub overlay: Shortcut,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            capture: Shortcut {
                modifiers: Modifiers::CtrlShift,
                function: 11,
            },
            overlay: Shortcut {
                modifiers: Modifiers::CtrlShift,
                function: 10,
            },
        }
    }
}

impl Shortcuts {
    pub fn validate(self) -> Result<()> {
        for key in [self.capture, self.overlay] {
            ensure!(
                Shortcut::functions().any(|number| number == key.function),
                "Choose a function key from F1–F11 or F13–F24"
            );
        }
        ensure!(
            self.capture != self.overlay,
            "Capture and overlay need different shortcuts"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Action;

    #[test]
    fn legacy_keys_remain_the_defaults() {
        let keys = Shortcuts::default();
        assert_eq!(keys.capture.to_string(), Action::Capture.shortcut());
        assert_eq!(keys.overlay.to_string(), Action::Overlay.shortcut());
        keys.validate().unwrap();
    }

    #[test]
    fn reject_invalid_and_reserved_keys_but_allow_distinct_modifiers() {
        let mut keys = Shortcuts::default();
        for invalid in [0, 12, 25, 255] {
            keys.capture.function = invalid;
            assert!(keys.validate().is_err());
        }
        keys.capture = keys.overlay;
        assert!(keys.validate().is_err());
        keys.capture.modifiers = Modifiers::CtrlAlt;
        keys.validate().unwrap();
        assert_eq!(keys.capture.to_string(), "Ctrl+Alt+F10");
    }
}
