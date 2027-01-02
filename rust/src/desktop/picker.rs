//! The file and folder dialogs of Windows.
//!
//! A dialog runs a message loop, and that loop delivers GPUI's messages as well. Inside the update
//! of the click that opens it, the app is borrowed, so GPUI's tasks and callbacks would fail there.
//! Each dialog therefore gets a thread of its own, with the main window as its owner, and a task
//! brings the answer back. Meanwhile the app goes on working, but no capture and no second dialog
//! starts. That does not depend on Windows blocking the window: the dialog can be another program's.
use super::{Desktop, crash, startup::RETRY};
use crate::platform::{self, Cancel, Owner, Pick};
use anyhow::{Result, anyhow, ensure};
use gpui::{AppAccessError, Context, Task};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

/// Nothing if the user closed the dialog.
type Answer = Result<Option<PathBuf>>;
type Ask = Rc<dyn Fn(Pick, Cancel, &mut Context<Desktop>) -> Task<Answer>>;

/// How long a dialog may take to close when it is asked to. One that still hangs is left alone.
const PATIENCE: Duration = Duration::from_secs(2);

pub(super) struct Picker {
    /// Shows a dialog. Tests answer in its place, and without a window there is none.
    ask: Ask,
    owner: Option<Owner>,
    open: Option<Open>,
    /// The window was asked to close and goes as soon as the dialog has.
    closing: bool,
}

struct Open {
    cancel: Cancel,
    cancelled: Option<Instant>,
    /// Dropping it drops the answer.
    _answer: Task<()>,
}

impl Default for Picker {
    fn default() -> Self {
        Self::new(None, |_, _, _| {
            Task::ready(Err(anyhow!("File dialogs need the RustCapX window.")))
        })
    }
}

impl Picker {
    fn new(
        owner: Option<Owner>,
        ask: impl Fn(Pick, Cancel, &mut Context<Desktop>) -> Task<Answer> + 'static,
    ) -> Self {
        Self {
            ask: Rc::new(ask),
            owner,
            open: None,
            closing: false,
        }
    }

    pub(super) fn native(owner: Option<Owner>) -> Self {
        Self::new(owner, move |what, cancel, cx| {
            let thread = cx.background_executor().dedicated().name("file dialog");
            thread.spawn(move |_| async move {
                // Otherwise a panic would go on in the task that waits for the answer.
                catch_unwind(AssertUnwindSafe(|| platform::pick(what, owner, &cancel)))
                    .unwrap_or_else(|_| Err(stopped()))
            })
        })
    }

    /// Asks the open dialog to close, if there is one.
    pub(super) fn cancel(&mut self, now: Instant) -> bool {
        let Some(open) = &mut self.open else {
            return false;
        };
        open.cancel.request();
        open.cancelled.get_or_insert(now);
        true
    }

    /// Whether a request to close the window has to wait for the dialog.
    pub(super) fn delay_close(&mut self, now: Instant) -> bool {
        self.closing = self.cancel(now);
        self.closing
    }

    /// Once per turn of the loop: whether the delayed close goes on now.
    pub(super) fn resume_close(&mut self, now: Instant) -> bool {
        let hangs = |open: &Open| {
            open.cancelled
                .is_some_and(|since| now.saturating_duration_since(since) >= PATIENCE)
        };
        if self.open.as_ref().is_some_and(hangs) {
            self.open = None;
            if let Some(owner) = self.owner {
                owner.release();
            }
        }
        self.open.is_none() && std::mem::take(&mut self.closing)
    }
}

fn stopped() -> anyhow::Error {
    anyhow!("The file dialog stopped unexpectedly.")
}

impl Desktop {
    /// Whether a file dialog is open.
    pub(super) fn picking(&self) -> bool {
        self.file_dialog.open.is_some()
    }

    /// Starts what needs the user's attention outside of the window, unless something is going on.
    pub(super) fn picker<T>(&mut self, open: impl FnOnce() -> Result<T>) -> Result<T> {
        ensure!(!self.picking(), self.dialog_hint());
        ensure!(
            !self.live.busy() && !self.media_busy(),
            "Stop the current session before opening a system file dialog. You can still drop a recording here."
        );
        open()
    }

    /// Why something has to wait while a dialog is open.
    pub(super) fn dialog_hint(&self) -> &'static str {
        self.prefs
            .language
            .text("Close the open file dialog first. Esc cancels it.")
    }

    /// Asks the user for a file or folder. `done` only gets what was chosen.
    pub(super) fn pick(
        &mut self,
        what: Pick,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, PathBuf) + 'static,
    ) {
        self.pick_with(what, cx, |app, answer| match answer {
            Ok(Some(path)) => done(app, path),
            Ok(None) => {}
            Err(error) => app.fail(error),
        });
    }

    /// The same for a caller with its own place for errors.
    pub(super) fn pick_with(
        &mut self,
        what: Pick,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Answer) + 'static,
    ) {
        let ask = Rc::clone(&self.file_dialog.ask);
        let cancel = Cancel::default();
        let answer = match self.picker(|| Ok(ask(what, cancel.clone(), cx))) {
            Ok(answer) => answer,
            Err(error) => return done(self, Err(error)),
        };
        let task = cx.spawn(async move |desktop, cx| {
            let answer = answer.fallible().await.unwrap_or_else(|| Err(stopped()));
            let mut result = Some((answer, done));
            loop {
                let given = cx.try_update(|cx| {
                    desktop.update(cx, |app, cx| {
                        let (answer, done) = result.take().expect("an answer is given once");
                        crash::guard(|| app.picked(answer, done));
                        cx.notify();
                    })
                });
                if !matches!(given, Err(AppAccessError::Borrowed { .. })) {
                    break;
                }
                cx.background_executor().timer(RETRY).await;
            }
        });
        self.file_dialog.open = Some(Open {
            cancel,
            cancelled: None,
            _answer: task,
        });
    }

    fn picked(&mut self, answer: Answer, done: impl FnOnce(&mut Self, Answer)) {
        // Up to its last moment, keys were meant for the dialog.
        self.handle_hotkeys(true);
        self.file_dialog.open = None;
        if !self.file_dialog.closing {
            done(self, answer);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        desktop::{settings::Source, startup::keep_for_rescue},
        platform::{Action, Hotkeys},
    };
    use gpui::{TestAppContext, VisualTestContext, WeakEntity};
    use std::cell::RefCell;

    /// The user in front of a dialog. It stays open until the test gives an answer.
    #[derive(Clone, Default)]
    pub(in crate::desktop) struct User {
        asked: Rc<RefCell<Vec<Pick>>>,
        answer: Rc<RefCell<Option<Answer>>>,
        /// Another program's dialog does not have to react.
        deaf: bool,
    }

    impl User {
        pub(in crate::desktop) fn picker(&self) -> Picker {
            let user = self.clone();
            Picker::new(None, move |what, cancel, cx| {
                user.asked.borrow_mut().push(what);
                let (answer, deaf) = (Rc::clone(&user.answer), user.deaf);
                cx.spawn(async move |_, cx| {
                    loop {
                        if let Some(answer) = answer.take() {
                            return answer;
                        }
                        if cancel.requested() && !deaf {
                            return Ok(None);
                        }
                        let wait = Duration::from_millis(20);
                        cx.background_executor().timer(wait).await;
                    }
                })
            })
        }

        /// What the app has asked for since the last call.
        pub(in crate::desktop) fn asked(&self) -> Vec<Pick> {
            self.asked.take()
        }

        pub(in crate::desktop) fn answers(&self, answer: Answer) {
            self.answer.replace(Some(answer));
        }
    }

    /// A dialog that fails in the click that opens it.
    pub(in crate::desktop) fn broken() -> Picker {
        Picker::new(None, |_, _, _| panic!("a defect in the app"))
    }

    /// The desktop with its loop as `launch` connects it, in a simulated window.
    pub(in crate::desktop) struct App {
        pub test: TestAppContext,
        pub view: VisualTestContext,
        pub user: User,
        /// Whoever keeps it outside of tests decides here as well when it goes.
        app: WeakEntity<Desktop>,
    }

    impl App {
        pub fn new(user: User) -> Self {
            let mut test = TestAppContext::builder()
                .with_seed(0)
                .with_text_system(gpui_platform_windows::text_system().unwrap())
                .build();
            let picker = user.picker();
            let (app, view) = test.add_window_view(|window, cx| {
                let mut app = Desktop::default();
                app.file_dialog = picker;
                app.connect(window, cx);
                app
            });
            test.update(|cx| keep_for_rescue(&app, cx));
            test.run_until_parked_with_frame();
            Self {
                test,
                view,
                user,
                app: app.downgrade(),
            }
        }

        pub fn change<T>(
            &mut self,
            change: impl FnOnce(&mut Desktop, &mut Context<Desktop>) -> T,
        ) -> T {
            self.app.update(&mut self.test, change).unwrap()
        }

        pub fn read<T>(&self, read: impl FnOnce(&Desktop) -> T) -> T {
            self.app.read_with(&self.test, |app, _| read(app)).unwrap()
        }

        pub fn pass(&self, time: Duration) {
            self.test.advance_clock(time);
        }

        /// Lets the loop take a turn and the app notice an answer.
        pub fn turn(&self) {
            self.pass(Duration::from_millis(200));
        }

        /// Takes turns until `done`, for work on other threads.
        #[track_caller]
        pub fn wait(&self, done: impl Fn(&Desktop) -> bool) {
            let until = Instant::now() + Duration::from_secs(10);
            while !self.read(&done) {
                assert!(Instant::now() < until, "the loop has ended");
                self.turn();
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        pub fn open(&self) -> bool {
            !self.test.windows().is_empty()
        }
    }

    impl Drop for App {
        fn drop(&mut self) {
            self.test.quit();
            self.test.run_until_parked();
        }
    }

    #[test]
    fn the_app_goes_on_working_while_a_dialog_is_open() {
        let mut app = App::new(User::default());
        let folder = tempfile::tempdir().unwrap();
        app.change(|app, cx| {
            app.open_dialog(cx);
            assert!(app.picking());
            app.prefs.recordings = folder.path().to_owned();
            app.refresh_library();
        });
        assert_eq!(app.user.asked(), [Pick::Data]);
        // Only the turns of the loop start the reader and collect its list.
        app.wait(|app| !app.jobs.busy());
        assert!(app.read(Desktop::picking));

        app.user.answers(Ok(None));
        app.turn();
        assert!(!app.read(|app| app.picking() || app.jobs.busy() || app.notice.is_some()));
        // What goes wrong with the dialog is shown.
        app.change(|app, cx| app.open_dialog(cx));
        app.user.answers(Err(anyhow!("the dialog failed")));
        app.turn();
        let notice = app.read(|app| app.notice.as_ref().map(|n| (n.text.clone(), n.error)));
        assert_eq!(notice, Some(("the dialog failed".to_owned(), true)));
        // A thread that ends without an answer does not keep the app waiting either.
        app.change(|app, cx| {
            app.file_dialog = Picker::new(None, |_, _, cx| {
                let thread = cx.background_executor().dedicated_executor();
                thread.spawn(std::future::pending())
            });
            app.open_dialog(cx);
        });
        app.turn();
        let notice = app.read(|app| app.notice.as_ref().map(|notice| notice.text.clone()));
        assert!(!app.read(Desktop::picking) && notice == Some(stopped().to_string()));
    }

    #[test]
    fn no_second_dialog_and_no_capture_starts_while_one_is_open() {
        let mut app = App::new(User::default());
        app.change(|app, cx| {
            app.prefs.source = Source::Replay;
            app.prefs.delay_s = 30;
            app.open_dialog(cx);
            app.choose_folder(cx);
            let notice = app.notice.take().unwrap();
            assert!(notice.error && notice.text.contains("Close the open file dialog first"));
            app.toggle_capture();
            assert!(!app.live.busy());
            let notice = app.notice.take().unwrap();
            assert!(notice.text.contains("Close the open file dialog first"));
            // An update must not replace the program now.
            assert!(!app.update_idle());
        });
        assert_eq!(app.user.asked(), [Pick::Data]);
        app.user.answers(Ok(None));
        app.turn();
        app.change(|app, cx| {
            app.toggle_capture();
            assert!(app.live.busy() && app.notice.is_none());
            // And the other way round, as before.
            app.open_dialog(cx);
            assert!(!app.picking() && app.notice.as_ref().unwrap().error);
            app.live.stop();
        });
        assert!(app.user.asked().is_empty());
    }

    #[test]
    fn hotkeys_pressed_in_a_dialog_are_dropped_up_to_its_last_moment() {
        let mut app = App::new(User::default());
        let (keys, press) = Hotkeys::simulated();
        app.change(|app, cx| {
            app.prefs.source = Source::Replay;
            app.prefs.delay_s = 30;
            app.hotkeys = Some(keys);
            app.live.hud = true;
            app.open_dialog(cx);
        });
        press.send(Action::Capture).unwrap();
        press.send(Action::Overlay).unwrap();
        app.turn();
        assert!(app.read(|app| !app.live.busy() && app.live.hud));
        // These arrive together with the answer, before another turn of the loop.
        press.send(Action::Capture).unwrap();
        press.send(Action::Overlay).unwrap();
        app.user.answers(Ok(None));
        app.pass(Duration::from_millis(20));
        assert!(app.read(|app| !app.picking() && !app.live.busy() && app.live.hud));
        app.turn();
        assert!(app.read(|app| !app.live.busy() && app.live.hud));

        press.send(Action::Overlay).unwrap();
        press.send(Action::Capture).unwrap();
        app.turn();
        assert!(app.read(|app| app.live.busy() && !app.live.hud));
    }

    #[test]
    fn closing_the_window_closes_the_dialog_first() {
        for deaf in [false, true] {
            let mut app = App::new(User {
                deaf,
                ..User::default()
            });
            app.change(|app, cx| app.open_dialog(cx));
            assert!(!app.view.simulate_close(), "the dialog belongs to it");
            app.turn();
            if deaf {
                assert!(app.open() && app.read(Desktop::picking));
                app.pass(PATIENCE);
            }
            assert!(!app.open(), "deaf: {deaf}");
        }

        // With unsaved work the prompt appears instead, and the answer is of no use any more.
        let mut app = App::new(User::default());
        app.change(|app, cx| {
            app.records[0].unsaved = true;
            app.choose_folder(cx);
        });
        let before = app.read(|app| app.prefs.recordings.clone());
        assert!(!app.view.simulate_close());
        app.user.answers(Ok(Some("elsewhere".into())));
        app.turn();
        app.change(|app, _| {
            assert!(app.confirm_close && !app.picking());
            assert_eq!(app.prefs.recordings, before);
            app.confirm_close = false;
            app.records[0].unsaved = false;
        });
        assert!(app.view.simulate_close());
    }

    #[test]
    fn escape_gives_up_on_a_dialog_that_does_not_answer() {
        let mut app = App::new(User {
            deaf: true,
            ..User::default()
        });
        app.view.simulate_keystrokes("ctrl-o");
        assert_eq!(app.user.asked(), [Pick::Data]);
        app.view.simulate_keystrokes("escape");
        app.turn();
        assert!(app.read(Desktop::picking));
        app.pass(PATIENCE);
        assert!(app.open() && !app.read(Desktop::picking));
        // Its late answer goes nowhere, and another dialog can open.
        let page = app.read(|app| app.page);
        app.user.answers(Ok(Some("late.csv".into())));
        app.turn();
        assert!(app.read(|app| app.page == page && !app.jobs.busy() && app.notice.is_none()));
        app.user.answer.take();
        app.view.simulate_keystrokes("ctrl-o");
        assert!(app.read(Desktop::picking));
        assert_eq!(app.user.asked(), [Pick::Data]);
    }
}
