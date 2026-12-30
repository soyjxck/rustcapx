//! The windows offered as capture targets, read once per call. Nothing is watched.

use super::Target;
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, INVALID_HANDLE_VALUE, LPARAM, TRUE},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        UI::WindowsAndMessaging::{
            EnumWindows, FindWindowExW, GW_OWNER, GWL_EXSTYLE, GetShellWindow, GetWindow,
            GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
            WINDOW_EX_STYLE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
    },
    core::{BOOL, w},
};

/// Owns the windows of Store apps, but the apps draw into them from their own processes.
const FRAME_HOST: &str = "ApplicationFrameHost.exe";

/// Lists the titled windows other programs have in the taskbar, usually the topmost first.
/// Minimized ones are included, except for Store apps: their frame then names no process.
pub fn targets() -> Result<Vec<Target>> {
    // The windows come first, so the later snapshot also knows a process that just started.
    let windows = app_windows().context("could not list the open windows")?;
    let names = process_names().context("could not list the running processes")?;
    Ok(name_windows(windows, &names))
}

/// Adds the name of its process to every window. Left out are windows whose process has ended,
/// repeated entries and frames without a Store app inside.
fn name_windows(windows: Vec<(u32, String)>, names: &HashMap<u32, String>) -> Vec<Target> {
    let mut targets: Vec<Target> = Vec::with_capacity(windows.len());
    for (pid, title) in windows {
        let Some(name) = names.get(&pid) else {
            continue;
        };
        let name = name.clone();
        let target = Target { pid, title, name };
        if !target.name.eq_ignore_ascii_case(FRAME_HOST) && !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

/// The process ID and the title of every window with a taskbar button, except our own.
fn app_windows() -> io::Result<Vec<(u32, String)>> {
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: `add_window` only runs during this call, and nothing else uses `windows` meanwhile.
    if unsafe { EnumWindows(Some(add_window), (&raw mut windows) as LPARAM) } == 0 {
        return Err(io::Error::last_os_error());
    }

    let mut found = Vec::new();
    for window in windows.into_iter().filter(|&window| is_app_window(window)) {
        let pid = drawing_process(window);
        // Reading the title of an own window would wait for the thread it belongs to.
        if pid == process::id() {
            continue;
        }
        let title = title(window);
        if !title.is_empty() {
            found.push((pid, title));
        }
    }
    Ok(found)
}

unsafe extern "system" fn add_window(window: HWND, windows: LPARAM) -> BOOL {
    // SAFETY: `app_windows` passes a pointer to its vector.
    let windows = unsafe { &mut *(windows as *mut Vec<HWND>) };
    windows.push(window);
    TRUE
}

fn is_app_window(window: HWND) -> bool {
    // SAFETY: these take any handle and report nothing for a window that is gone.
    let (visible, style, owner) = unsafe {
        (
            IsWindowVisible(window) != 0 && window != GetShellWindow(),
            GetWindowLongW(window, GWL_EXSTYLE) as WINDOW_EX_STYLE,
            GetWindow(window, GW_OWNER),
        )
    };
    visible && has_taskbar_button(style, !owner.is_null()) && !is_cloaked(window)
}

/// The rule of the taskbar for a visible window.
fn has_taskbar_button(style: WINDOW_EX_STYLE, owned: bool) -> bool {
    let hidden = owned || style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0;
    style & WS_EX_APPWINDOW != 0 || !hidden
}

/// True for a window that counts as visible but is kept off the screen: a suspended Store app or
/// a window on another virtual desktop.
fn is_cloaked(window: HWND) -> bool {
    let mut cloaked = 0_u32;
    // SAFETY: the pointer and the size describe `cloaked`.
    let result = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    result >= 0 && cloaked != 0
}

/// The process that presents a window's frames, which is the one PresentMon reports. For a Store
/// app it owns a window inside the frame.
pub(super) fn drawing_process(window: HWND) -> u32 {
    let mut pid = 0_u32;
    // SAFETY: both calls take any window handle, the class name is a literal and `pid` is
    // writable.
    unsafe {
        let class = w!("Windows.UI.Core.CoreWindow");
        let content = FindWindowExW(window, null_mut(), class, null());
        let drawn = if content.is_null() { window } else { content };
        GetWindowThreadProcessId(drawn, &mut pid);
    }
    pid
}

/// Longer titles are cut off.
pub(super) fn title(window: HWND) -> String {
    let mut buffer = [0_u16; 512];
    // SAFETY: the pointer and the length describe `buffer`.
    unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    decode(&buffer).trim().to_owned()
}

/// Reads every name from one snapshot, so no process has to be opened. Anti-cheat software watches
/// for handles to its game.
pub(super) fn process_names() -> io::Result<HashMap<u32, String>> {
    // SAFETY: takes no pointers.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is valid and only used here. `OwnedHandle` closes it on every path.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };

    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: `entry` is writable and holds its size.
    if unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut names = HashMap::new();
    loop {
        names.insert(entry.th32ProcessID, decode(&entry.szExeFile));
        // SAFETY: as above.
        if unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } == 0 {
            return Ok(names);
        }
    }
}

/// Decodes the text before the first NUL.
fn decode(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&unit| unit == 0);
    String::from_utf16_lossy(&buffer[..end.unwrap_or(buffer.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_get_the_name_of_their_process() {
        let names = HashMap::from([
            (1, "game.exe".to_owned()),
            (2, "ApplicationFrameHost.exe".to_owned()),
            (3, "editor.exe".to_owned()),
        ]);
        let windows = [
            (3, "Notes"),
            (1, "Game"),
            (2, "Suspended app"),
            (3, "Draft"),
            (1, "Game"),
            (4, "Closed since"),
        ]
        .map(|(pid, title)| (pid, title.to_owned()));

        let targets = name_windows(windows.to_vec(), &names);

        let listed: Vec<_> = targets
            .iter()
            .map(|target| (target.pid, target.title.as_str(), target.name.as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                (3, "Notes", "editor.exe"),
                (1, "Game", "game.exe"),
                (3, "Draft", "editor.exe"),
            ]
        );
    }

    #[test]
    fn dialogs_and_tool_windows_have_no_taskbar_button() {
        assert!(has_taskbar_button(0, false));
        assert!(!has_taskbar_button(0, true));
        assert!(!has_taskbar_button(WS_EX_TOOLWINDOW, false));
        assert!(!has_taskbar_button(WS_EX_NOACTIVATE, false));
    }

    #[test]
    fn a_window_can_ask_for_a_taskbar_button() {
        assert!(has_taskbar_button(WS_EX_APPWINDOW, true));
        assert!(has_taskbar_button(
            WS_EX_APPWINDOW | WS_EX_NOACTIVATE,
            false
        ));
    }

    #[test]
    fn text_ends_at_the_first_nul() {
        assert_eq!(decode(&[0x47, 0x2122, 0, 0x58]), "G™");
        assert_eq!(decode(&[0x47, 0x48]), "GH");
        assert_eq!(decode(&[0]), "");
        // Half of a surrogate pair, as a title that was cut off can end.
        assert_eq!(decode(&[0x47, 0xD83D]), "G\u{FFFD}");
    }
}
