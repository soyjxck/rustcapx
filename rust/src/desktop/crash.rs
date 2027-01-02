//! Ends the desktop in good order when its code panics.
//!
//! GPUI calls the app inside window procedures, and a panic that reaches one aborts the process. So
//! what the app does there runs in [`guard`], which keeps the first panic and runs nothing after
//! it. The loop then quits the app. Dropping the `Desktop` finishes the recording and the files as
//! on every exit, and [`Watch::finish`] passes the panic on to whoever launched the app.
//!
//! A panic outside of a guard, for example in GPUI itself, does reach the window procedure. By then
//! it has unwound everything in between, so the app is no longer borrowed. Rust calls the panic
//! hook once more before it aborts, and there the same can still be done.

use std::{
    any::Any,
    cell::{Cell, RefCell},
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind, set_hook, take_hook},
    process,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

type Panic = Box<dyn Any + Send>;
/// Tells the user about a panic.
pub(super) type Report = fn(&(dyn Any + Send));

/// How the hook learns that a panic can go no further.
const LAST_WORDS: [&str; 2] = [
    "panic in a function that cannot unwind",
    "panic in a destructor during cleanup",
];

/// GPUI's thread for the display. It ends with a panic when Direct3D cannot be restored, and
/// nothing is drawn any more.
const DISPLAY_THREAD: &str = "VSyncProvider";

/// What the UI thread knows about it.
#[derive(Default)]
struct State {
    watched: Cell<bool>,
    failed: Cell<bool>,
    display_lost: Arc<AtomicBool>,
    panic: RefCell<Option<Panic>>,
    message: RefCell<Option<String>>,
    rescue: RefCell<Option<Box<dyn FnOnce()>>>,
}

thread_local! {
    static STATE: State = State::default();
}

/// While it lives, [`guard`] keeps the panics of this thread. Tests and previews do without, so a
/// panic fails them.
pub(super) struct Watch(PhantomData<*const ()>);

impl Watch {
    pub(super) fn start() -> Self {
        STATE.with(|state| state.watched.set(true));
        Self(PhantomData)
    }

    /// Goes on with the panic that ended the app, if one did.
    pub(super) fn finish(self) {
        if let Some(panic) = STATE.with(|state| state.panic.take()) {
            resume_unwind(panic);
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        STATE.with(|state| {
            state.watched.set(false);
            state.failed.set(false);
            state.panic.take();
        });
    }
}

/// Runs code of the app that GPUI calls. Returns nothing if it panics or something did before.
pub(super) fn guard<R>(run: impl FnOnce() -> R) -> Option<R> {
    if !STATE.with(|state| state.watched.get()) {
        return Some(run());
    }
    if failed() {
        return None;
    }
    catch_unwind(AssertUnwindSafe(run)).map_err(fail).ok()
}

fn fail(panic: Panic) {
    STATE.with(|state| {
        state.failed.set(true);
        state.panic.replace(Some(panic));
    });
}

/// Whether the app has to end because of a panic.
pub(super) fn failed() -> bool {
    STATE.with(|state| {
        if state.watched.get() && state.display_lost.swap(false, Ordering::Relaxed) {
            fail(Box::new("Device lost"));
        }
        state.failed.get()
    })
}

/// What the panic hook does before the process ends, if the app is still there.
pub(super) fn on_last_chance(rescue: impl FnOnce() + 'static) {
    STATE.with(|state| state.rescue.replace(Some(Box::new(rescue))));
}

/// Nothing is left to rescue.
pub(super) fn forget_rescue() {
    let rescue = STATE.with(|state| state.rescue.take());
    drop(rescue);
}

/// For the rest of the process. The calling thread is the one with the windows.
pub(super) fn install_hook(report: Report) {
    let windows = thread::current().id();
    let display_lost = STATE.with(|state| Arc::clone(&state.display_lost));
    let next = take_hook();
    set_hook(Box::new(move |info| {
        let here = thread::current();
        if here.id() != windows {
            if here.name() == Some(DISPLAY_THREAD) {
                display_lost.store(true, Ordering::Relaxed);
            }
            return next(info);
        }
        let payload = info.payload();
        let text = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or_default();
        if LAST_WORDS.contains(&text) {
            last_chance(report);
        }
        // Of several, the first one is the cause.
        STATE.with(|state| {
            state
                .message
                .borrow_mut()
                .get_or_insert_with(|| text.to_owned());
        });
        next(info);
    }));
}

fn last_chance(report: Report) -> ! {
    let (rescue, message) = STATE.with(|state| (state.rescue.take(), state.message.take()));
    if let Some(rescue) = rescue {
        rescue();
    }
    // A message box runs a message loop, which would call GPUI again on this thread.
    let message = message.unwrap_or_default();
    if let Ok(shown) = thread::Builder::new().spawn(move || report(&message)) {
        let _ = shown.join();
    }
    process::exit(1);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::{env, ffi::c_void, fs, path::PathBuf, process::Command, rc::Rc};

    /// Does what the hook does before it reports a panic.
    pub(in crate::desktop) fn last_chance() {
        if let Some(rescue) = STATE.with(|state| state.rescue.take()) {
            rescue();
        }
    }

    #[test]
    fn a_guard_keeps_the_first_panic_and_runs_nothing_after_it() {
        // Without a watch a panic goes its way.
        assert!(catch_unwind(|| guard(|| -> i32 { panic!("seen by the test") })).is_err());
        assert_eq!(guard(|| 1), Some(1));

        let watch = Watch::start();
        assert_eq!(guard(|| 2), Some(2));
        assert!(!failed());
        assert_eq!(guard(|| -> i32 { panic!("first") }), None);
        assert!(failed());
        assert_eq!(
            guard(|| -> i32 { unreachable!("nothing runs any more") }),
            None
        );
        let panic = catch_unwind(AssertUnwindSafe(|| watch.finish())).unwrap_err();
        assert_eq!(panic.downcast_ref(), Some(&"first"));
        assert!(!failed());
    }

    /// Without the hook the process aborts, and nothing below the window procedure is saved.
    #[test]
    fn a_panic_at_a_window_procedure_is_rescued_and_reported_before_the_end() {
        const NAME: &str = "desktop::crash::tests::\
            a_panic_at_a_window_procedure_is_rescued_and_reported_before_the_end";
        const FOLDER: &str = "RUSTCAPX_CRASH_TEST_FOLDER";
        fn note(name: &str, text: &str) {
            let folder = PathBuf::from(env::var_os(FOLDER).unwrap());
            fs::write(folder.join(name), text).unwrap();
        }
        /// Like GPUI's: the app is borrowed in it, and no panic can leave it.
        extern "system" fn window_procedure(app: *const c_void) {
            // SAFETY: the test passes the address of a live cell.
            let app = unsafe { &*app.cast::<RefCell<i32>>() };
            let _borrowed = app.borrow_mut();
            panic!("a defect in GPUI");
        }

        if env::var_os(FOLDER).is_some() {
            let app = Rc::new(RefCell::new(0));
            let free = Rc::clone(&app);
            on_last_chance(move || {
                let free = free.try_borrow_mut().is_ok();
                note("saved", if free { "free" } else { "borrowed" });
            });
            install_hook(|panic| note("reported", panic.downcast_ref::<String>().unwrap()));
            window_procedure(Rc::as_ptr(&app).cast());
            unreachable!("the process has ended");
        }
        let folder = tempfile::tempdir().unwrap();
        let app = Command::new(env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
            .env(FOLDER, folder.path())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&app.stderr);
        assert_eq!(app.status.code(), Some(1), "{said}");
        let read = |name| fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!(read("saved"), "free");
        assert_eq!(read("reported"), "a defect in GPUI");
    }

    #[test]
    fn the_loss_of_the_display_ends_the_app_like_a_panic() {
        // That panic is on another thread, and the hook only leaves a note.
        STATE.with(|state| state.display_lost.store(true, Ordering::Relaxed));
        assert!(!failed(), "nobody watches");
        let watch = Watch::start();
        assert!(failed());
        let panic = catch_unwind(AssertUnwindSafe(|| watch.finish())).unwrap_err();
        assert_eq!(panic.downcast_ref(), Some(&"Device lost"));
    }
}
