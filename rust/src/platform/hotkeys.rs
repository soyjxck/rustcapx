//! Global hotkeys through RegisterHotKey. Windows reports only the registered combinations, so no other
//! key is ever seen.
//!
//! They live on a thread of their own, which sleeps until one is pressed. On the UI thread they
//! would get lost: its message loop (GPUI) takes every message from the thread's queue, and the
//! ones that belong to no window go nowhere.

use super::{Action, Key, Modifiers, Shortcut, Shortcuts};
use anyhow::{Context, Result};
use std::{
    io,
    ptr::null_mut,
    sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::WPARAM,
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
            UnregisterHotKey, VK_F1,
        },
        WindowsAndMessaging::{
            GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT,
            WM_USER,
        },
    },
};

/// The selected hotkeys, registered for the whole desktop until this value is dropped. Holding a
/// combination down counts as one press, and no other program receives it.
#[derive(Debug)]
pub struct Hotkeys {
    actions: Receiver<Action>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

#[derive(Clone, Copy)]
enum Bindings {
    Capture,
    Overlay,
    Both,
}

impl Hotkeys {
    /// Registers both hotkeys, or none if one of them is taken.
    pub fn register() -> Result<Self> {
        Self::register_with_wake(|| {})
    }

    /// Wake the event loop on a press instead of redrawing a large analysis at
    /// idle. A stalled UI can queue only a few actions and never block shutdown.
    pub fn register_with_wake(wake: impl Fn() + Send + 'static) -> Result<Self> {
        Self::register_custom(Shortcuts::default(), true, wake)
    }

    /// Registration is session-only. A failed attempt releases all keys
    /// before it reports failure. Opaque mode never claims the overlay key.
    pub(crate) fn register_custom(
        shortcuts: Shortcuts,
        overlay: bool,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let bindings = if overlay {
            Bindings::Both
        } else {
            Bindings::Capture
        };
        Self::register_bindings(shortcuts, bindings, wake)
    }

    /// The game shortcut can operate without registering a capture key.
    pub(crate) fn register_overlay(
        shortcuts: Shortcuts,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        Self::register_bindings(shortcuts, Bindings::Overlay, wake)
    }

    fn register_bindings(
        shortcuts: Shortcuts,
        bindings: Bindings,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let (send_action, actions) = mpsc::sync_channel(8);
        let (send_ready, ready) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("hotkeys".to_owned())
            .spawn(move || listen(&send_action, &send_ready, shortcuts, bindings, wake))
            .context("could not start the hotkey thread")?;
        let thread_id = ready.recv().context("the hotkey thread ended early")??;
        Ok(Self {
            actions,
            thread_id,
            thread: Some(thread),
        })
    }

    /// Returns the oldest queued press, without waiting for one.
    pub fn poll(&self) -> Option<Action> {
        self.actions.try_recv().ok()
    }

    /// Nothing is registered. What the sender gets counts as pressed.
    #[cfg(test)]
    pub(crate) fn simulated() -> (Self, SyncSender<Action>) {
        let (press, actions) = mpsc::sync_channel(8);
        let keys = Self {
            actions,
            thread_id: 0,
            thread: None,
        };
        (keys, press)
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        // SAFETY: takes no pointers. `thread` holds a handle to the thread, so its ID cannot have
        // passed to a thread of another program.
        if unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } != 0 {
            _ = thread.join();
        }
    }
}

/// Registers the hotkeys on this thread, reports its ID or the error and forwards the presses
/// until WM_QUIT.
fn listen(
    actions: &SyncSender<Action>,
    ready: &Sender<Result<u32>>,
    shortcuts: Shortcuts,
    bindings: Bindings,
    wake: impl Fn(),
) {
    let mut message = MSG::default();
    // SAFETY: `message` is writable. The call creates the queue that WM_QUIT is posted to.
    unsafe { PeekMessageW(&mut message, null_mut(), WM_USER, WM_USER, PM_NOREMOVE) };

    let _hotkeys = match register_keys(shortcuts, bindings, Hotkey::register) {
        Ok(hotkeys) => hotkeys,
        Err(error) => {
            _ = ready.send(Err(error));
            return;
        }
    };
    // SAFETY: takes no arguments.
    if ready.send(Ok(unsafe { GetCurrentThreadId() })).is_err() {
        return;
    }

    // SAFETY: `message` is writable. The result is 0 for WM_QUIT and -1 for an error.
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        if message.message == WM_HOTKEY
            && let Some(action) = action_of(message.wParam, bindings)
        {
            match actions.try_send(action) {
                Ok(()) => wake(),
                Err(TrySendError::Full(_)) => (),
                Err(TrySendError::Disconnected(_)) => return,
            }
        }
    }
}

/// Use a separate ID for each action even if their function keys match.
/// A registration guard drops on this thread if the next key is taken.
fn register_keys<T>(
    keys: Shortcuts,
    bindings: Bindings,
    mut register: impl FnMut(i32, Shortcut) -> Result<T>,
) -> Result<Vec<T>> {
    keys.validate()?;
    let mut guards = Vec::with_capacity(2);
    if !matches!(bindings, Bindings::Overlay) {
        guards.push(register(1, keys.capture)?);
    }
    if !matches!(bindings, Bindings::Capture) {
        guards.push(register(2, keys.overlay)?);
    }
    Ok(guards)
}

fn action_of(id: WPARAM, bindings: Bindings) -> Option<Action> {
    match id {
        1 if !matches!(bindings, Bindings::Overlay) => Some(Action::Capture),
        2 if !matches!(bindings, Bindings::Capture) => Some(Action::Overlay),
        _ => None,
    }
}

fn combination(binding: Shortcut) -> (HOT_KEY_MODIFIERS, u32) {
    let modifiers = match binding.modifiers {
        Modifiers::None => 0,
        Modifiers::Alt => MOD_ALT,
        Modifiers::CtrlShift => MOD_CONTROL | MOD_SHIFT,
        Modifiers::CtrlAlt => MOD_CONTROL | MOD_ALT,
        Modifiers::Ctrl => MOD_CONTROL,
        Modifiers::Shift => MOD_SHIFT,
    };
    let key = match binding.key {
        Key::Function(n) => u32::from(VK_F1) + u32::from(n) - 1,
        Key::Letter(c) => u32::from(c),
    };
    (modifiers | MOD_NOREPEAT, key)
}

/// One registered hotkey. It belongs to the thread that registered it, which has to drop it too.
struct Hotkey {
    id: i32,
}

impl Hotkey {
    fn register(id: i32, shortcut: Shortcut) -> Result<Self> {
        let (modifiers, key) = combination(shortcut);
        // SAFETY: takes no pointers. Without a window the presses go to this thread's queue.
        if unsafe { RegisterHotKey(null_mut(), id, modifiers, key) } == 0 {
            return Err(io::Error::last_os_error())
                .with_context(|| format!("Could not register {shortcut}. Choose a different shortcut or free it in the other app."));
        }
        Ok(Self { id })
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        // SAFETY: takes no pointers.
        unsafe { UnregisterHotKey(null_mut(), self.id) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_F11, VK_F24};

    #[test]
    fn defaults_and_custom_modifiers_always_disable_repeat() {
        let keys = Shortcuts::default();
        let default_mask = MOD_NOREPEAT;
        assert_eq!(combination(keys.capture), (default_mask, u32::from(VK_F11)));
        assert_eq!(
            combination(keys.overlay),
            (MOD_ALT | MOD_NOREPEAT, u32::from('O'))
        );
        for (modifiers, mask) in [
            (Modifiers::Ctrl, MOD_CONTROL),
            (Modifiers::Shift, MOD_SHIFT),
            (Modifiers::CtrlAlt, MOD_CONTROL | MOD_ALT),
        ] {
            let last = Shortcut {
                modifiers,
                key: Key::Function(24),
            };
            assert_eq!(combination(last), (mask | MOD_NOREPEAT, u32::from(VK_F24)));
        }
    }

    #[test]
    fn actions_remain_distinct_even_when_only_the_modifiers_differ() {
        let mut keys = Shortcuts::default();
        keys.capture.key = keys.overlay.key;
        keys.capture.modifiers = Modifiers::Ctrl;
        let registered = register_keys(keys, Bindings::Both, |id, key| Ok((id, key))).unwrap();
        assert_eq!(registered, [(1, keys.capture), (2, keys.overlay)]);
        assert_eq!(action_of(1, Bindings::Both), Some(Action::Capture));
        assert_eq!(action_of(2, Bindings::Both), Some(Action::Overlay));
        assert_eq!(action_of(usize::MAX, Bindings::Both), None);
        let opaque = register_keys(keys, Bindings::Capture, |id, key| Ok((id, key))).unwrap();
        assert_eq!(opaque, [(1, keys.capture)]);
        assert_eq!(action_of(2, Bindings::Capture), None);
        let game = register_keys(keys, Bindings::Overlay, |id, key| Ok((id, key))).unwrap();
        assert_eq!(game, [(2, keys.overlay)]);
        assert_eq!(action_of(1, Bindings::Overlay), None);
        assert_eq!(action_of(2, Bindings::Overlay), Some(Action::Overlay));
    }

    #[test]
    fn a_conflict_releases_the_first_key_and_duplicate_choices_register_nothing() {
        struct Guard<'a>(&'a Cell<bool>);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let held = Cell::new(false);
        let mut keys = Shortcuts::default();
        let result = register_keys(keys, Bindings::Both, |id, _| {
            if id == 2 {
                assert!(held.get());
                anyhow::bail!("already taken");
            }
            held.set(true);
            Ok(Guard(&held))
        });
        assert!(result.is_err() && !held.get());
        keys.capture = keys.overlay;
        assert!(
            register_keys::<()>(keys, Bindings::Both, |_, _| panic!("invalid bindings")).is_err()
        );
    }

    #[test]
    fn a_worker_thread_can_own_the_hotkeys() {
        fn assert_send<T: Send>() {}
        assert_send::<Hotkeys>();
    }
}
