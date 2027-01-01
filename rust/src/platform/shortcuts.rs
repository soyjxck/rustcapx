//! Saved combinations are independent of live registration. Restrict them
//! to function keys or modified letters. F12 belongs to Windows debuggers.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Modifiers {
    None,
    Alt,
    CtrlShift,
    CtrlAlt,
    Ctrl,
    Shift,
}

impl Modifiers {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Alt,
        Self::CtrlShift,
        Self::CtrlAlt,
        Self::Ctrl,
        Self::Shift,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Alt => "Alt",
            Self::CtrlShift => "Ctrl+Shift",
            Self::CtrlAlt => "Ctrl+Alt",
            Self::Ctrl => "Ctrl",
            Self::Shift => "Shift",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Key {
    Function(u8),
    Letter(char),
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Function(n) => write!(f, "F{n}"),
            Self::Letter(c) => write!(f, "{c}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredShortcut")]
pub(crate) struct Shortcut {
    pub modifiers: Modifiers,
    // Keep the original {"function":11} representation in existing profiles.
    #[serde(flatten)]
    pub key: Key,
}

// A flattened enum alone accepts the first recognized field. Reject mixed
// bindings so a stale function key cannot silently replace a chosen letter.
#[derive(Deserialize)]
struct StoredShortcut {
    modifiers: Modifiers,
    function: Option<u8>,
    letter: Option<char>,
}

impl TryFrom<StoredShortcut> for Shortcut {
    type Error = &'static str;

    fn try_from(stored: StoredShortcut) -> Result<Self, Self::Error> {
        let key = match (stored.function, stored.letter) {
            (Some(n), None) => Key::Function(n),
            (None, Some(c)) => Key::Letter(c),
            _ => return Err("A shortcut requires exactly one key"),
        };
        Ok(Self {
            modifiers: stored.modifiers,
            key,
        })
    }
}

impl Shortcut {
    pub fn choices(self) -> impl Iterator<Item = Key> {
        let letters = matches!(
            self.modifiers,
            Modifiers::Ctrl | Modifiers::Alt | Modifiers::CtrlAlt | Modifiers::CtrlShift
        );
        (1..=11)
            .chain(13..=24)
            .filter(move |&n| !(n == 4 && self.modifiers == Modifiers::Alt))
            .map(Key::Function)
            .chain(('A'..='Z').filter(move |_| letters).map(Key::Letter))
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.modifiers != Modifiers::None {
            write!(f, "{}+", self.modifiers.label())?;
        }
        write!(f, "{}", self.key)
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
                modifiers: Modifiers::None,
                key: Key::Function(11),
            },
            overlay: Shortcut {
                modifiers: Modifiers::Alt,
                key: Key::Letter('O'),
            },
        }
    }
}

impl Shortcuts {
    pub fn validate(self) -> Result<()> {
        for key in [self.capture, self.overlay] {
            ensure!(
                key.choices().any(|candidate| candidate == key.key),
                "Choose an available function key or a letter with Ctrl or Alt"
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
    fn ambiguous_shortcuts_cannot_select_a_different_key() {
        for invalid in [
            r#"{"modifiers":"alt","function":5,"letter":"O"}"#,
            r#"{"modifiers":"alt","letter":"O","function":5}"#,
            r#"{"modifiers":"alt"}"#,
        ] {
            assert!(serde_json::from_str::<Shortcut>(invalid).is_err());
        }
    }

    #[test]
    fn capframex_shortcuts_are_the_defaults() {
        let keys = Shortcuts::default();
        assert_eq!(keys.capture.to_string(), Action::Capture.shortcut());
        assert_eq!(keys.overlay.to_string(), Action::Overlay.shortcut());
        keys.validate().unwrap();
    }

    #[test]
    fn old_function_key_profiles_round_trip_and_bare_letters_are_never_registered() {
        let legacy = serde_json::json!({"capture":{"modifiers":"ctrl_shift","function":11},"overlay":{"modifiers":"ctrl_shift","function":10}});
        let keys: Shortcuts = serde_json::from_value(legacy.clone()).unwrap();
        keys.validate().unwrap();
        assert_eq!(keys.overlay.to_string(), "Ctrl+Shift+F10");
        assert_eq!(serde_json::to_value(keys).unwrap(), legacy);
        let mut defaults = Shortcuts::default();
        assert_eq!(defaults.overlay.to_string(), "Alt+O");
        assert_eq!(defaults.capture.to_string(), "F11");
        assert_eq!(
            serde_json::from_value::<Shortcuts>(serde_json::to_value(defaults).unwrap()).unwrap(),
            defaults
        );
        for modifiers in [Modifiers::None, Modifiers::Shift] {
            defaults.overlay.modifiers = modifiers;
            assert!(defaults.validate().is_err());
        }
        defaults.overlay = Shortcut {
            modifiers: Modifiers::Alt,
            key: Key::Function(4),
        };
        assert!(defaults.validate().is_err());
    }

    #[test]
    fn reject_invalid_and_reserved_keys_but_allow_distinct_modifiers() {
        let mut keys = Shortcuts::default();
        for invalid in [0, 12, 25, 255] {
            keys.capture.key = Key::Function(invalid);
            assert!(keys.validate().is_err());
        }
        keys.capture = keys.overlay;
        assert!(keys.validate().is_err());
        keys.capture.modifiers = Modifiers::CtrlAlt;
        keys.validate().unwrap();
        assert_eq!(keys.capture.to_string(), "Ctrl+Alt+O");
    }
}
