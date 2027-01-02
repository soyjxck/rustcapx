//! Window-only chooser. Enumerate on a user click, bind the chosen HWND once and
//! never resolve it again by title, foreground status, or process name.
use super::{
    frames::Size,
    runtime::{Apartment, capture_supported, factory},
};
use anyhow::{Context, Result, ensure};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::Capture::GraphicsCaptureItem,
    Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop,
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, IInspectable},
};

const CHANGED: &str = "The selected window closed, changed or became unavailable. Choose it again.";

#[derive(PartialEq, Eq)]
struct Identity {
    handle: isize,
    pid: u32,
    tid: u32,
    class: Vec<u16>,
}

impl Identity {
    fn hwnd(&self) -> HWND {
        HWND(self.handle as *mut _)
    }

    /// The window, its process, thread and class pin a choice, from the list to the last frame
    /// of a clip. A title can change at any time and says nothing about them.
    fn confirm(&self, current: Option<Self>) -> Result<()> {
        ensure!(current.as_ref() == Some(self), CHANGED);
        Ok(())
    }

    fn read(hwnd: HWND) -> Option<Self> {
        let mut pid = 0;
        let mut class = [0u16; 256];
        let mut cloaked = 0u32;
        let mut affinity = 0u32;
        // SAFETY: the OS validates the borrowed handle. Every output points to
        // the indicated type and every buffer has its length supplied by windows-rs.
        unsafe {
            if hwnd.is_invalid()
                || hwnd == GetShellWindow()
                || hwnd == GetDesktopWindow()
                || GetAncestor(hwnd, GA_ROOT) != hwnd
                || !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CHILD.0 != 0
            {
                return None;
            }
            let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || tid == 0 {
                return None;
            }
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let tool = style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0;
            let owned = GetWindow(hwnd, GW_OWNER).is_ok() && style & WS_EX_APPWINDOW.0 == 0;
            if (tool || owned) && !(cfg!(test) && pid == std::process::id()) {
                return None;
            }
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            )
            .ok()?;
            if cloaked != 0
                || (GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok() && affinity != 0)
            {
                return None;
            }
            let n = GetClassNameW(hwnd, &mut class);
            if n <= 0 {
                return None;
            }
            let class = class[..n as usize].to_vec();
            if matches!(
                String::from_utf16_lossy(&class).as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return None;
            }
            Some(Self {
                handle: hwnd.0 as isize,
                pid,
                tid,
                class,
            })
        }
    }
}

/// The UTF-16 title is retained only in this transient picker and the selected
/// target. It never becomes a filename, log entry, preference or media attribute.
pub struct Choice {
    identity: Identity,
    title: Vec<u16>,
}

impl Choice {
    pub fn available() -> Result<Vec<Self>> {
        let mut handles = Vec::<HWND>::new();
        // SAFETY: enumeration is synchronous. The callback has exclusive access.
        unsafe { EnumWindows(Some(collect), LPARAM((&raw mut handles) as isize))? };
        Ok(handles
            .into_iter()
            .filter_map(|hwnd| {
                let identity = Identity::read(hwnd)?;
                if identity.pid == std::process::id() {
                    return None;
                }
                Some(Self {
                    identity,
                    title: title(hwnd)?,
                })
            })
            .collect())
    }

    pub fn label(&self) -> String {
        let title = String::from_utf16_lossy(&self.title);
        let text: String = title
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            .collect();
        format!("{}  ·  PID {}", text.trim(), self.identity.pid)
    }

    /// Pin a single OS capture item. No frame pool or capture session exists yet.
    pub fn select(mut self) -> Result<Target> {
        self.recheck()?;
        // Games and emulators write their frame rate into the title. Show the current one.
        if let Some(title) = title(self.identity.hwnd()) {
            self.title = title;
        }
        let apartment = Apartment::ui().context("Cannot initialize the window picker.")?;
        ensure!(
            capture_supported()?,
            "Windows Graphics Capture is unavailable on this system."
        );
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: the visible top-level handle came from this exact selection.
        // CreateForWindow returns an agile item tied to this window's lifetime.
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(self.identity.hwnd()) }
            .context("Windows could not select this window.")?;
        self.recheck()?;
        let closed = Arc::new(AtomicBool::new(false));
        let signal = closed.clone();
        let cookie = item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                signal.store(true, Ordering::Release);
                Ok(())
            }),
        )?;
        let binding = Arc::new(Binding {
            choice: self,
            item,
            closed,
            cookie,
        });
        binding.validate()?;
        Ok(Target {
            binding,
            _apartment: apartment,
        })
    }

    fn recheck(&self) -> Result<()> {
        self.identity.confirm(Identity::read(self.identity.hwnd()))
    }

    /// Only the harness can construct a choice without enumerating windows.
    #[cfg(test)]
    pub(super) fn own_test_window(hwnd: HWND) -> Result<Self> {
        let identity = Identity::read(hwnd).context("Test window is unavailable.")?;
        ensure!(
            identity.pid == std::process::id(),
            "Own test window required."
        );
        Ok(Self {
            identity,
            title: title(hwnd).context("Test window has no title.")?,
        })
    }
}

unsafe extern "system" fn collect(hwnd: HWND, parameter: LPARAM) -> BOOL {
    // SAFETY: only Choice::available registers this callback, with a live Vec.
    unsafe { (&mut *(parameter.0 as *mut Vec<HWND>)).push(hwnd) };
    BOOL(1)
}

fn title(hwnd: HWND) -> Option<Vec<u16>> {
    let mut text = [0u16; 512];
    // SAFETY: the slice supplies the buffer size. Reject truncated titles.
    let n = unsafe { GetWindowTextW(hwnd, &mut text) };
    if n <= 0 || n as usize == text.len() - 1 {
        return None;
    }
    let title = text[..n as usize].to_vec();
    (!String::from_utf16_lossy(&title).trim().is_empty()).then_some(title)
}

pub struct Target {
    pub(super) binding: Arc<Binding>,
    _apartment: Apartment,
}

impl Target {
    pub fn label(&self) -> String {
        self.binding.choice.label()
    }

    pub fn closed(&self) -> bool {
        self.binding.closed.load(Ordering::Acquire)
    }

    pub(super) fn before_start(&self) -> Result<()> {
        ensure!(!self.closed(), CHANGED);
        self.binding.choice.recheck()
    }
}

pub(super) struct Binding {
    choice: Choice,
    pub item: GraphicsCaptureItem,
    closed: Arc<AtomicBool>,
    cookie: i64,
}

impl Binding {
    pub fn validate(&self) -> Result<Size> {
        ensure!(!self.closed.load(Ordering::Acquire), CHANGED);
        self.choice.recheck()?;
        let size = self.item.Size().context(CHANGED)?;
        Size::checked(size.Width, size.Height)
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.cookie);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> Identity {
        Identity {
            handle: 0x1234,
            pid: 4711,
            tid: 4712,
            class: "Qt5QWindowIcon".encode_utf16().collect(),
        }
    }

    #[test]
    fn only_another_window_process_thread_or_class_invalidates_a_choice() {
        window().confirm(Some(window())).unwrap();
        assert!(window().confirm(None).is_err());
        let changes: [fn(&mut Identity); 4] = [
            |w| w.handle += 2,
            |w| w.pid += 4,
            |w| w.tid += 4,
            |w| w.class.push(u16::from(b'2')),
        ];
        for change in changes {
            let mut other = window();
            change(&mut other);
            assert!(window().confirm(Some(other)).is_err());
        }
    }
}
