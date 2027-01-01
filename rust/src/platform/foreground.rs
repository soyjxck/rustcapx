//! Resolve a focused window for the shortcut or opt-in automatic monitoring.
//! The shortcut never falls back to a previously selected application.

use super::Target;
use anyhow::Result;

#[cfg(not(windows))]
pub fn foreground_app() -> Result<Target> {
    anyhow::bail!("Foreground targeting is only available on Windows")
}

#[cfg(not(windows))]
pub fn fullscreen_corner(_: u32) -> Option<[i32; 2]> {
    None
}

#[cfg(any(windows, test))]
fn eligible_class(class: &str) -> bool {
    !class.is_empty()
        && ![
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "MultitaskingViewFrame",
            "TaskSwitcherWnd",
            "#32770",
            "Ghost",
        ]
        .iter()
        .any(|s| class.eq_ignore_ascii_case(s))
}

#[cfg(any(windows, test))]
fn eligible_name(name: &str) -> bool {
    !name.trim().is_empty()
        && ![
            "explorer.exe",
            "ApplicationFrameHost.exe",
            "ShellExperienceHost.exe",
            "ShellHost.exe",
            "StartMenuExperienceHost.exe",
            "TextInputHost.exe",
            "SearchHost.exe",
            "SearchApp.exe",
            "LockApp.exe",
            "dwm.exe",
            "rustcap.exe",
            "rustcapx.exe",
        ]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}

#[cfg(any(windows, test))]
fn resolve(
    owner: u32,
    pid: u32,
    title: String,
    names: &std::collections::HashMap<u32, String>,
) -> Option<Target> {
    let name = names.get(&pid)?;
    // Only a Store frame is expected to present from a different process.
    if (owner != pid
        && !names
            .get(&owner)?
            .eq_ignore_ascii_case("ApplicationFrameHost.exe"))
        || title.trim().is_empty()
        || !eligible_name(name)
    {
        return None;
    }
    Some(Target {
        pid,
        name: name.clone(),
        title,
    })
}

#[cfg(any(windows, test))]
fn filled_monitor(client: [i32; 4], monitor: [i32; 4]) -> Option<[i32; 2]> {
    // Match the whole client area, not the outside of a maximized window
    // or a multi-display surface that happens to cover this monitor.
    let [left, top, right, bottom] = monitor;
    (left < right && top < bottom && client == monitor).then_some([left, top])
}

// Never log, serialize or display the image path. A basename alone could
// authorize an unrelated installation in another directory.
#[cfg(any(windows, test))]
fn same_image(expected: &str, actual: &str) -> bool {
    !expected.is_empty() && expected.eq_ignore_ascii_case(actual)
}

#[cfg(windows)]
pub(crate) use native::{Game, foreground_pid};
#[cfg(windows)]
pub use native::{foreground_app, fullscreen_corner};

#[cfg(windows)]
mod native {
    use super::{Result, Target, eligible_class, filled_monitor, resolve};
    use crate::platform::window_list::{drawing_process, process_names, title};
    use anyhow::{Context, ensure};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Gdi::{
                ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO,
                MonitorFromWindow,
            },
        },
        System::Threading::{
            GetProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::{
                GA_ROOT, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW,
                GetClientRect, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindow,
                GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_CHILD,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    };

    #[derive(Copy, Clone, Eq, PartialEq)]
    struct Focus {
        window: HWND,
        owner: u32,
        pid: u32,
    }

    fn focused() -> Option<Focus> {
        let mut owner = 0;
        let mut class = [0u16; 256];
        let mut cloaked = 0u32;
        let mut client = RECT::default();
        let own = std::process::id();
        // SAFETY: all HWNDs are borrowed and may disappear. The Win32 queries
        // return failures in that case. Each output points to local storage.
        let (window, len) = unsafe {
            let window = GetForegroundWindow();
            if window.is_null()
                || window == GetDesktopWindow()
                || window == GetShellWindow()
                || GetWindowThreadProcessId(window, &mut owner) == 0
                || owner == 0
                || owner == own
                || GetAncestor(window, GA_ROOT) != window
                || !GetWindow(window, GW_OWNER).is_null()
                || GetWindowLongW(window, GWL_STYLE) as u32 & WS_CHILD != 0
                || GetWindowLongW(window, GWL_EXSTYLE) as u32
                    & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
                    != 0
                || IsWindowVisible(window) == 0
                || IsIconic(window) != 0
                || GetClientRect(window, &mut client) == 0
                || client.right <= 0
                || client.bottom <= 0
                || DwmGetWindowAttribute(
                    window,
                    DWMWA_CLOAKED as u32,
                    (&raw mut cloaked).cast(),
                    size_of::<u32>() as u32,
                ) < 0
                || cloaked != 0
            {
                return None;
            }
            (
                window,
                GetClassNameW(window, class.as_mut_ptr(), class.len() as i32),
            )
        };
        if len <= 0 || !eligible_class(&String::from_utf16_lossy(&class[..len as usize])) {
            return None;
        }
        let pid = drawing_process(window);
        (pid != 0 && pid != own).then_some(Focus { window, owner, pid })
    }

    /// Look up one focused application. A foreground window can be a launcher
    /// or another app, so this is not evidence that its process is a game.
    pub fn foreground_app() -> Result<Target> {
        let first = focused().context("Focus the game window or choose a process manually.")?;
        let title = title(first.window);
        let names = process_names().context("Could not identify the foreground process")?;
        ensure!(
            focused() == Some(first),
            "The foreground window changed. Try again."
        );
        resolve(first.owner, first.pid, title, &names)
            .context("Choose a game window outside the desktop shell or select a PID manually.")
    }

    /// A cheap idle sample. Only a stable candidate needs an identity check.
    pub(crate) fn foreground_pid() -> Option<u32> {
        focused().map(|f| f.pid)
    }

    fn image(pid: u32) -> Option<(OwnedHandle, String)> {
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        // SAFETY: no pointers. Request only the right to query process information.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if raw.is_null() {
            return None;
        }
        // SAFETY: a successful OpenProcess returned a new handle solely owned here.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut buf = vec![0u16; 32_768];
        let mut len = buf.len() as u32;
        // SAFETY: process stays alive and buf has capacity for len UTF-16 units.
        let ok = unsafe {
            GetProcessId(process.as_raw_handle()) == pid
                && QueryFullProcessImageNameW(
                    process.as_raw_handle(),
                    PROCESS_NAME_WIN32,
                    buf.as_mut_ptr(),
                    &mut len,
                ) != 0
        };
        if !ok {
            return None;
        }
        let path = String::from_utf16(buf.get(..len as usize)?).ok()?;
        std::path::Path::new(&path)
            .is_absolute()
            .then_some((process, path))
    }

    pub(crate) struct Game {
        pub(crate) name: String,
        path: String,
    }

    impl Game {
        pub(crate) fn from_image(selected: &str, path: String) -> Option<Self> {
            let image = std::path::Path::new(&path);
            let name = image.file_name()?.to_str()?;
            if !image.is_absolute()
                || !super::eligible_name(name)
                || !name.eq_ignore_ascii_case(selected)
            {
                return None;
            }
            Some(Self {
                name: name.to_owned(),
                path,
            })
        }

        pub(crate) fn selected(target: &Target) -> Option<Self> {
            let (_pin, path) = image(target.pid)?;
            let game = Self::from_image(&target.name, path)?;
            // Reject stale entries, but tolerate a game updating its title.
            crate::platform::targets()
                .ok()?
                .iter()
                .any(|t| t.pid == target.pid && t.name.eq_ignore_ascii_case(&game.name))
                .then_some(game)
        }

        /// Keep this handle until the native backend opens its own. Otherwise
        /// a recycled PID could slip between verification and startup.
        pub(crate) fn pin_foreground(&self, pid: u32) -> Option<OwnedHandle> {
            let first = focused().filter(|f| f.pid == pid)?;
            let names = process_names().ok()?;
            if !names.get(&pid)?.eq_ignore_ascii_case(&self.name) {
                return None;
            }
            let (pin, path) = image(pid)?;
            if !super::same_image(&self.path, &path) {
                return None;
            }
            resolve(first.owner, pid, title(first.window), &names)?;
            (focused() == Some(first)).then_some(pin)
        }
    }

    /// Physical desktop origin of the display filled by this PID's foreground
    /// client area. Geometry alone cannot determine exclusive presentation.
    pub fn fullscreen_corner(pid: u32) -> Option<[i32; 2]> {
        let first = focused().filter(|f| f.pid == pid)?;
        let mut area = RECT::default();
        let mut point = POINT::default();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the monitor and window are borrowed. The output buffers are
        // valid and the thread-local DPI context is restored before any return.
        let ok = unsafe {
            let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            if previous.is_null() {
                return None;
            }
            let monitor = MonitorFromWindow(first.window, MONITOR_DEFAULTTONULL);
            let read = !monitor.is_null()
                && GetMonitorInfoW(monitor, &mut info) != 0
                && GetClientRect(first.window, &mut area) != 0
                && ClientToScreen(first.window, &mut point) != 0;
            SetThreadDpiAwarenessContext(previous);
            read
        };
        if !ok || focused() != Some(first) {
            return None;
        }
        let m = info.rcMonitor;
        filled_monitor(
            [
                point.x,
                point.y,
                point.x.checked_add(area.right)?,
                point.y.checked_add(area.bottom)?,
            ],
            [m.left, m.top, m.right, m.bottom],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn detection_requires_the_entire_image_path() {
        let game = r"C:\Games\Race.exe";
        assert!(same_image(game, r"c:\games\race.EXE"));
        for other in [
            "",
            "Race.exe",
            r"D:\Games\Race.exe",
            r"C:\Games\Race.exe.bak",
        ] {
            assert!(!same_image(game, other));
        }
        assert!(!same_image("", ""));
    }

    #[test]
    fn shell_windows_and_dialogs_are_never_shortcut_targets() {
        for class in [
            "",
            "WorkerW",
            "Progman",
            "shell_traywnd",
            "Shell_SecondaryTrayWnd",
            "#32770",
            "Ghost",
        ] {
            assert!(!eligible_class(class));
        }
        assert!(eligible_class("UnityWndClass"));
        for name in [
            "",
            "EXPLORER.EXE",
            "RustCap.exe",
            "RustCapX.exe",
            "ApplicationFrameHost.exe",
            "SearchHost.exe",
        ] {
            assert!(resolve(4, 4, "Window".into(), &HashMap::from([(4, name.into())])).is_none());
        }
    }

    #[test]
    fn one_foreground_process_or_a_known_store_frame_is_required() {
        let names = HashMap::from([
            (4, "game.exe".into()),
            (8, "ApplicationFrameHost.exe".into()),
            (11, "other.exe".into()),
        ]);
        let game = Target {
            pid: 4,
            name: "game.exe".into(),
            title: "Game".into(),
        };
        assert_eq!(resolve(4, 4, "Game".into(), &names).as_ref(), Some(&game));
        assert_eq!(resolve(8, 4, "Game".into(), &names).as_ref(), Some(&game));
        assert!(resolve(4, 4, "  ".into(), &names).is_none());
        assert!(resolve(11, 4, "Game".into(), &names).is_none());
        assert!(resolve(12, 4, "Game".into(), &names).is_none());
        assert!(resolve(10, 10, "Gone".into(), &names).is_none());
    }

    #[test]
    fn physical_origin_can_be_negative_and_only_full_client_coverage_matches() {
        let left = [-3840, -600, 0, 1560];
        assert_eq!(filled_monitor(left, left), Some([-3840, -600]));
        assert!(filled_monitor([-3840, -600, 0, 1520], left).is_none());
        assert!(filled_monitor([-3840, -600, 1920, 1560], left).is_none());
        assert!(filled_monitor([0; 4], [0; 4]).is_none());
    }

    #[cfg(not(windows))]
    #[test]
    fn no_default_target_on_other_platforms() {
        assert!(foreground_app().is_err());
        assert_eq!(fullscreen_corner(42), None);
    }
}
