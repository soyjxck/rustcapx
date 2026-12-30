//! Windows desktop integration: file pickers, the windows offered as capture targets and
//! opt-in hotkeys. Automatic monitoring uses limited process queries to verify the
//! selected executable. No component here requests elevation.
//!
//! Features of windows-sys 0.61.2: `Win32_Graphics_Dwm`, `Win32_System_Com`,
//! `Win32_System_Diagnostics_ToolHelp`, `Win32_System_Threading`,
//! `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_Shell_Common`, `Win32_UI_WindowsAndMessaging`.
//!
//! Other systems return errors or no matching monitor.

#[cfg(windows)]
mod dialogs;
mod foreground;
#[cfg(windows)]
mod hotkeys;
mod shortcuts;
#[cfg(windows)]
mod window_list;
pub(crate) use shortcuts::{Modifiers, Shortcut, Shortcuts};

#[cfg(not(windows))]
pub use fallback::{Hotkeys, open_executable, open_file, select_folder, targets};
#[cfg(windows)]
pub(crate) use foreground::{Game, foreground_pid};
pub use foreground::{foreground_app, fullscreen_corner};
#[cfg(windows)]
pub use {
    dialogs::{open_executable, open_file, select_folder},
    hotkeys::Hotkeys,
    window_list::targets,
};

/// An open window and the process that draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub pid: u32,
    pub title: String,
    /// File name of the executable, such as `game.exe`.
    pub name: String,
}

/// What a hotkey asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Capture,
    Overlay,
}

impl Action {
    /// The key combination as shown to the user.
    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Capture => "Ctrl+Shift+F11",
            Self::Overlay => "Ctrl+Shift+F10",
        }
    }
}

#[cfg(not(windows))]
mod fallback {
    use super::{Action, Target};
    use anyhow::{Result, bail};
    use std::{convert::Infallible, path::PathBuf};

    pub fn open_file() -> Result<Option<PathBuf>> {
        bail!("file dialogs are only available on Windows")
    }

    pub fn open_executable() -> Result<Option<PathBuf>> {
        bail!("file dialogs are only available on Windows")
    }

    pub fn select_folder() -> Result<Option<PathBuf>> {
        bail!("file dialogs are only available on Windows")
    }

    pub fn targets() -> Result<Vec<Target>> {
        bail!("the window list is only available on Windows")
    }

    /// Never exists, because `register` always fails.
    #[derive(Debug)]
    pub struct Hotkeys(Infallible);

    impl Hotkeys {
        pub fn register() -> Result<Self> {
            bail!("hotkeys are only available on Windows")
        }

        pub fn register_with_wake(_: impl Fn() + Send + 'static) -> Result<Self> {
            Self::register()
        }

        pub fn poll(&self) -> Option<Action> {
            match self.0 {}
        }
    }
}
