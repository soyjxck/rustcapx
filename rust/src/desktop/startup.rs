//! Native host. A headless Desktop used in tests never performs shutdown I/O.
use super::{
    Desktop, crash,
    picker::Picker,
    records::{Completed, Job, OpenMode},
};
use crate::platform::Owner;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

/// Only an explicit start with the bundled example can open a second window.
/// File arguments always take precedence over the demo switches.
#[derive(Default)]
struct Launch {
    opaque: bool,
    mode: OpenMode,
    replay: bool,
    hud: bool,
}

impl Launch {
    fn parse(paths: &mut Vec<PathBuf>) -> Self {
        let mut launch = Self::default();
        let mut portable = false;
        let mut count = 0;
        for path in paths.iter() {
            match path.to_str() {
                Some("--portable") => portable = true,
                Some("--compare") => launch.mode = OpenMode::Compare,
                Some("--opaque") => launch.opaque = true,
                Some("--demo-replay") => launch.replay = true,
                Some("--demo-hud") => launch.hud = true,
                _ => break,
            }
            count += 1;
        }
        paths.drain(..count);
        launch.replay =
            paths.is_empty() && launch.mode == OpenMode::Analyze && (launch.replay || launch.hud);
        launch.hud &= launch.replay && !launch.opaque;
        if portable {
            paths.insert(0, PathBuf::from("--portable"));
        }
        launch
    }

    fn apply(&self, desktop: &mut Desktop) {
        desktop.opaque = self.opaque;
        if self.replay {
            desktop.select_page(super::Page::Overlay);
            match desktop.replay_open_run(None) {
                Ok(()) => desktop.live.hud = self.hud,
                Err(error) => desktop.fail(error),
            }
        }
    }
}

use gpui::{
    App, AppAccessError, AppContext as _, Bounds, Context, Entity, IntoElement, Render,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_platform_windows::WindowsPlatform;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, rc::Rc};

/// When a task looks again that found the app borrowed.
pub(super) const RETRY: Duration = Duration::from_millis(60);

/// Runs the desktop until its window closes. A panic of the app comes back to the caller, after
/// the recording and the files have been finished. `report` gets one that cannot, and the process
/// ends with it.
pub fn launch(
    mut paths: Vec<PathBuf>,
    report: fn(&(dyn std::any::Any + Send)),
) -> anyhow::Result<()> {
    let launch = Launch::parse(&mut paths);
    let platform = WindowsPlatform::new(false)?;
    crash::install_hook(report);
    run(platform, move |window, cx| {
        let mut desktop = Desktop::with_paths(paths, launch.mode);
        desktop.shutdown_on_drop = true;
        desktop.file_dialog = Picker::native(native(window).map(Owner::new));
        launch.apply(&mut desktop);
        desktop.updates.activate();
        if !launch.replay && !desktop.opaque {
            desktop.restore_game_key();
        }
        desktop.connect(window, cx);
        desktop
    })
}

fn run(
    platform: WindowsPlatform,
    build: impl FnOnce(&mut Window, &mut Context<Desktop>) -> Desktop + 'static,
) -> anyhow::Result<()> {
    let watch = crash::Watch::start();
    let failure = Rc::new(RefCell::new(None));
    let exit = failure.clone();
    gpui::Application::with_platform(Rc::new(platform)).run(move |cx| {
        super::shell::install(cx);
        let display = cx
            .primary_display()
            .map(|display| display.bounds().size)
            .unwrap_or(size(px(1366.), px(960.)));
        let width = (f32::from(display.width) - 48.).clamp(740., 1300.);
        let height = (f32::from(display.height) - 104.).clamp(440., 852.);
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(width.min(940.)), px(height.min(640.)))),
            titlebar: Some(TitlebarOptions {
                title: Some("RustCapX".into()),
                ..Default::default()
            }),
            app_id: Some("RustCapX".into()),
            ..Default::default()
        };
        let opening = cx.open_window(options, move |window, cx| {
            let desktop = cx.new(|cx| crash::guard(|| build(window, cx)).unwrap_or_default());
            keep_for_rescue(&desktop, cx);
            desktop
        });
        cx.spawn(async move |cx| match opening.await {
            Ok(handle) => cx.update(|cx| {
                let root = handle.window_id();
                cx.on_window_closed(move |cx, id| {
                    if id == root {
                        cx.quit();
                    }
                })
                .detach();
                // A desktop that was never built has no loop to end the app.
                if crash::failed() {
                    cx.quit();
                }
            }),
            Err(error) => {
                exit.replace(Some(error));
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    watch.finish();
    failure.take().map_or(Ok(()), Err)
}

/// If a panic is about to end the process, dropping the desktop still saves what it can.
pub(super) fn keep_for_rescue(desktop: &Entity<Desktop>, cx: &mut App) {
    let (app, desktop) = (cx.to_async(), desktop.clone());
    crash::on_last_chance(move || {
        let _ = app.try_update(|cx| {
            desktop.update(cx, |desktop, _| drop(std::mem::take(desktop)));
        });
    });
    // On every other exit the desktop goes with its window.
    cx.on_app_quit(|_| {
        crash::forget_rescue();
        std::future::ready(())
    })
    .detach();
}

/// The handle of the window. A simulated one has none.
fn native(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(raw) => Some(raw.hwnd.get()),
        _ => None,
    }
}

fn minimized(window: &Window) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic;
    // SAFETY: borrowed from this live GPUI window on its owning UI thread.
    native(window).is_some_and(|window| unsafe { IsIconic(window as _) } != 0)
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crash::guard(|| {
            self.note_drawn(cx.background_executor().now());
            self.draw(window, cx).into_any_element()
        })
        .unwrap_or_else(|| div().into_any_element())
    }
}

impl Desktop {
    pub(super) fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |app, cx| {
                crash::guard(|| app.close_requested(window, cx))
            })
            .is_ok_and(|leaves| leaves == Some(true))
        });
        cx.observe_window_activation(window, |_, _, cx| cx.notify())
            .detach();
        // The independent timer keeps hotkeys, capture and saves alive even
        // when the compositor stops asking for frames for a minimized window.
        cx.spawn_in(window, async move |view, cx| {
            while !crash::failed() {
                let turn = cx.update(|window, cx| {
                    view.update(cx, |app, cx| crash::guard(|| app.pump(window, cx)))
                });
                let delay = match turn {
                    Ok(Ok(Some(Some(delay)))) => delay,
                    // A message loop inside an update delivers the turn too early. The app is
                    // busy then, not gone.
                    Err(error)
                        if matches!(
                            error.downcast_ref(),
                            Some(AppAccessError::Borrowed { .. })
                        ) =>
                    {
                        RETRY
                    }
                    _ => break,
                };
                cx.background_executor().timer(delay).await;
            }
            while crash::failed()
                && matches!(
                    cx.try_update(|cx| cx.quit()),
                    Err(AppAccessError::Borrowed { .. })
                )
            {
                cx.background_executor().timer(RETRY).await;
            }
        })
        .detach();
    }

    /// The user or Windows wants the window closed. Returns whether it can go now.
    fn close_requested(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // An open dialog belongs to the window. `pump` goes on with this once it is gone.
        if self.file_dialog.delay_close(cx.background_executor().now()) {
            return false;
        }
        self.live.minimized = false;
        if self.tick(true) {
            self.close_companion(cx);
            return true;
        }
        window.activate_window();
        cx.notify();
        false
    }

    /// One turn of the loop. Returns the time until the next one, or nothing once the window goes.
    fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Duration> {
        let now = cx.background_executor().now();
        self.live.minimized = minimized(window) && !self.modal() && self.screenshot.is_none();
        let leaves = if self.file_dialog.resume_close(now) {
            self.close_requested(window, cx)
        } else {
            self.tick(false)
        };
        if leaves {
            self.close_companion(cx);
            window.remove_window();
            return None;
        }
        self.update_companion(cx);
        let in_use = window.is_window_active();
        self.update_hud(in_use);
        self.expire_screenshot();
        if !self.live.minimized && self.redraw_due(in_use, now) {
            cx.notify();
        }
        let active = self.live.needs_repaint() || self.jobs.busy() || self.media_busy();
        Some(Duration::from_millis(
            if active || self.hotkeys.is_some() || self.overlay_key.is_some() {
                60
            } else {
                180
            },
        ))
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        if self.shutdown_on_drop {
            crash::forget_rescue();
            // Do not abort the process if shutdown itself fails during unwinding.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                settle(self, Instant::now() + Duration::from_secs(12));
            }));
        }
    }
}

fn settle(app: &mut Desktop, deadline: Instant) {
    app.file_dialog.cancel(Instant::now());
    app.game_media.abort();
    app.hotkeys = None;
    app.overlay_key = None;
    app.live.hud = false;
    app.designs.hide();
    app.live.stop(); // cancels countdowns before a call to poll can start one
    if app.allow_close {
        return; // an explicit discard must never create recovery files
    }
    let mut edits = app.recover_edits;
    while Instant::now() < deadline {
        if app.live.busy()
            && let Some((folder, recording)) = app.live.recover()
        {
            app.jobs.push(Job::Save(0, folder, Arc::new(recording)));
        }
        if let Some(Ok(Completed::Saved(id, _))) = app.jobs.poll_write()
            && let Some(record) = app.records.iter_mut().find(|r| r.id == id)
        {
            record.unsaved = false;
        }
        if !app.jobs.writing() && !app.live.busy() {
            if !edits {
                break;
            }
            // Drain any existing saves first to avoid duplicate copies.
            edits = false;
            for record in app.records.iter().filter(|r| r.unsaved) {
                app.jobs.push(Job::Save(
                    record.id,
                    app.prefs.recordings.clone(),
                    record.data.clone(),
                ));
            }
            continue;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::picker::tests::{App, User, broken};
    use crate::desktop::settings::Source;
    use crate::model::{Frame, Run, Session};
    use crate::platform::{Action, Pick};
    use crate::storage;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn opaque_mode_is_explicit_and_compatible_with_portable_profiles() {
        for args in [["--portable", "--opaque"], ["--opaque", "--portable"]] {
            let mut paths: Vec<_> = args.into_iter().map(PathBuf::from).collect();
            assert!(Launch::parse(&mut paths).opaque);
            assert_eq!(paths, [PathBuf::from("--portable")]);
        }
        let mut paths = vec![PathBuf::from("run.csv"), PathBuf::from("--opaque")];
        assert!(!Launch::parse(&mut paths).opaque);
        let mut app = Desktop::default();
        app.opaque = true;
        app.global_action(Action::Overlay, false);
        assert!(!app.live.hud);
    }

    #[test]
    fn demo_switches_play_the_sample_without_opening_any_live_source() {
        for (args, hud) in [
            (vec!["--demo-replay"], false),
            (vec!["--demo-hud", "--portable"], true),
            (vec!["--portable", "--demo-hud", "--opaque"], false),
        ] {
            let mut paths = args.into_iter().map(PathBuf::from).collect();
            let launch = Launch::parse(&mut paths);
            let mut desktop = Desktop::default();
            launch.apply(&mut desktop);
            assert_eq!(desktop.page, super::super::Page::Overlay);
            assert!(desktop.live.playback.is_some() && desktop.live.needs_repaint());
            assert_eq!(desktop.live.show_hud(), hud);
            assert!(!desktop.live.sensors && !desktop.live.hwinfo && !desktop.live.logical_cpu);
            assert!(!desktop.live.obs_enabled && desktop.hotkeys.is_none());
            assert!(!desktop.jobs.busy() && !desktop.records[0].unsaved);
            desktop.live.stop();
            assert!(!desktop.live.busy() && !desktop.live.show_hud());
        }
    }

    #[test]
    fn normal_launch_and_recording_paths_never_activate_the_demo() {
        for args in [
            vec![],
            vec!["--portable"],
            vec!["--demo-hud", "run.csv"],
            vec!["a.csv", "--demo-hud"],
        ] {
            let mut paths = args.into_iter().map(PathBuf::from).collect();
            let launch = Launch::parse(&mut paths);
            assert!(!launch.replay && !launch.hud);
            if paths.first().is_some_and(|p| p.as_os_str() == "a.csv") {
                assert_eq!(paths[1], PathBuf::from("--demo-hud"));
            }
        }
    }

    #[test]
    fn compare_switch_has_no_live_side_effects_and_stops_at_paths() {
        let mut paths = [
            "--portable",
            "--demo-hud",
            "--compare",
            "one.csv",
            "two.json",
        ]
        .map(PathBuf::from)
        .to_vec();
        let options = Launch::parse(&mut paths);
        assert_eq!(options.mode, OpenMode::Compare);
        assert!(!options.hud && !options.replay);
        assert_eq!(
            paths,
            ["--portable", "one.csv", "two.json"].map(PathBuf::from)
        );
        let mut paths = vec![PathBuf::from("one.csv"), PathBuf::from("--compare")];
        assert_eq!(Launch::parse(&mut paths).mode, OpenMode::Analyze);
        assert_eq!(paths.len(), 2);
    }

    #[test]
    fn startup_comparison_pins_runs_in_argument_order_only_once() {
        use crate::desktop::Page;
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, count| {
            let path = folder.path().join(format!("{name}.rustcapx.json"));
            let run = Run {
                frames: vec![Frame {
                    present_ms: Some(10.),
                    ..Default::default()
                }],
                ..Default::default()
            };
            storage::save_archive(
                &path,
                &Session {
                    title: name.into(),
                    runs: vec![run; count],
                    ..Default::default()
                },
            )
            .unwrap();
            path
        };
        let first = write("first", 2);
        let second = write("second", 1);
        let mut app = Desktop::default();
        let drain = |app: &mut Desktop| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.jobs.busy() {
                assert!(Instant::now() < deadline);
                if let Some(result) = app.jobs.poll() {
                    app.dispatch(result);
                } else {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        };
        app.enqueue_paths_as(
            vec![first.clone(), first.clone(), second.clone()],
            OpenMode::Compare,
        );
        drain(&mut app);
        assert_eq!(app.page, Page::Compare);
        assert_eq!(app.records.len(), 3);
        let names: Vec<_> = app
            .pins
            .iter()
            .map(|p| (app.find(p.record).unwrap().data.title.as_str(), p.run))
            .collect();
        assert_eq!(names, [("first", 0), ("first", 1), ("second", 0)]);
        let pins = app.pins.clone();
        app.enqueue_paths(vec![first]);
        drain(&mut app);
        assert_eq!(app.page, Page::Analysis);
        assert_eq!(app.pins, pins);
        app.enqueue_paths_as(vec![second, write("large", 35)], OpenMode::Compare);
        drain(&mut app);
        assert_eq!(app.pins.len(), 32);
        assert_eq!(&app.pins[..3], &pins);
        assert_eq!(app.selected().data.runs.len(), 35);
        assert!(!app.live.busy() && !app.live.hud && app.hotkeys.is_none());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 3);
    }

    #[test]
    fn a_finished_replay_hides_the_hud_and_does_not_consume_the_capture_shortcut() {
        let mut app = Desktop::default();
        app.prefs.source = Source::Replay;
        app.prefs.delay_s = 30;
        app.live.hud = true;
        app.preview_playback_at(1_000.).unwrap();
        assert!(!app.live.show_hud());
        app.global_action(Action::Capture, false);
        assert!(app.live.playback.is_none());
        assert!(app.live.status().contains("Starts in"));
        app.global_action(Action::Capture, true);
        assert!(!app.live.busy());
        app.preview_playback_at(5.).unwrap();
        app.global_action(Action::Capture, true);
        assert!(!app.live.busy());
    }

    #[test]
    fn recovery_respects_consent_discard_and_existing_saves() {
        for (recover, discard, writing, count) in [
            (false, false, false, 0),
            (true, true, false, 0),
            (true, false, false, 1),
            (true, false, true, 1),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let mut app = Desktop::default();
            app.prefs.recordings = folder.path().to_owned();
            app.recover_edits = recover;
            app.allow_close = discard;
            let id = app.insert(
                Session {
                    title: "Recovery example".into(),
                    runs: vec![Run {
                        frames: vec![Frame::default()],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                None,
                true,
                false,
            );
            if writing {
                app.save(id);
            }
            app.shutdown_on_drop = true;
            drop(app);
            assert_eq!(storage::list(folder.path()).unwrap().len(), count);
        }
    }

    #[test]
    fn interrupted_countdown_and_offline_replay_write_nothing() {
        let folder = tempfile::tempdir().unwrap();
        for playback in [true, false] {
            let mut app = Desktop::default();
            app.prefs.recordings = folder.path().into();
            app.recover_edits = true;
            if playback {
                app.preview_playback_at(1.).unwrap();
            } else {
                app.prefs.source = Source::Replay;
                app.toggle_capture();
            }
            app.shutdown_on_drop = true;
            drop(app);
        }
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_loop_runs_a_session_to_its_end_and_acknowledges_a_saved_file() {
        let folder = tempfile::tempdir().unwrap();
        let mut app = App::new(User::default());
        let edit = app.change(|app, _| {
            app.prefs.recordings = folder.path().to_owned();
            app.prefs.source = Source::Replay;
            app.prefs.duration_s = 1;
            app.prefs.delay_s = 0;
            app.toggle_capture();
            assert!(app.live.busy());
            let edit = app.insert(unsaved_edit(), None, true, false);
            app.save(edit);
            edit
        });
        app.wait(|app| !app.live.busy() && !app.jobs.busy());
        assert_eq!(storage::list(folder.path()).unwrap().len(), 1);
        app.change(|app, _| {
            assert_eq!(
                app.records.len(),
                3,
                "with the built-in example and its replay"
            );
            assert!(!app.find(edit).unwrap().unsaved);
            app.notice.as_mut().unwrap().created -= Duration::from_secs(10);
        });
        app.turn();
        assert!(app.read(|app| app.notice.is_none()));
    }

    /// Once, a file dialog ran its message loop inside the click that opened it. Whatever does
    /// so again delivers the next turn while the app is borrowed.
    #[test]
    fn the_loop_outlives_a_message_loop_inside_an_update() {
        let mut app = App::new(User::default());
        let driver = app.test.driver().clone();
        for nested in [false, true] {
            app.change(|app, _| {
                if nested {
                    driver.advance_clock(Duration::from_secs(1));
                }
                app.inform("old");
                app.notice.as_mut().unwrap().created -= Duration::from_secs(10);
            });
            app.turn();
            assert!(app.read(|app| app.notice.is_none()), "nested: {nested}");
        }
    }

    #[test]
    fn the_window_closes_at_once_or_after_the_answer_of_the_prompt() {
        let app = App::new(User::default());
        assert!(app.view.simulate_close(), "there is nothing to lose");

        let mut app = App::new(User::default());
        app.change(|app, _| app.records[0].unsaved = true);
        assert!(!app.view.simulate_close());
        app.turn();
        assert!(app.open() && app.read(|app| app.confirm_close));
        app.change(|app, _| app.allow_close = true);
        app.turn();
        assert!(!app.open());
    }

    fn unsaved_edit() -> Session {
        Session {
            title: "An edit".into(),
            runs: vec![Run {
                frames: vec![Frame::default()],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// What is left of it must be a file in `folder`.
    fn with_unsaved_edit(app: &mut Desktop, folder: &std::path::Path) {
        app.prefs.recordings = folder.to_owned();
        app.recover_edits = true;
        app.shutdown_on_drop = true;
        app.insert(unsaved_edit(), None, true, false);
    }

    /// Nothing the app does leaves it with such a selection, and everything that needs the
    /// selected record panics.
    fn lose_the_selection(app: &mut Desktop) {
        app.current.record = 99;
    }

    /// The result of a job for the next turn of the loop, which then needs the selected record.
    fn finish_a_read(app: &mut Desktop) {
        let read = Completed::Opened("empty.json".into(), Arc::default(), OpenMode::Compare);
        app.jobs.hold_save(1).send(Ok(read)).unwrap();
    }

    #[test]
    fn a_panic_anywhere_in_the_app_ends_it_after_its_work_is_saved() {
        type Cause = fn(&mut App);
        let causes: [(&str, Cause); 4] = [
            ("the loop", |app| {
                app.change(|app, _| {
                    lose_the_selection(app);
                    finish_a_read(app);
                });
                app.turn();
            }),
            ("drawing", |app| {
                app.change(|app, cx| {
                    lose_the_selection(app);
                    cx.notify();
                });
                app.test.run_until_parked_with_frame();
            }),
            ("a key", |app| {
                app.change(|app, _| app.file_dialog = broken());
                app.view.simulate_keystrokes("ctrl-o");
            }),
            ("a task", |app| {
                app.change(|app, cx| app.pick(Pick::Data, cx, |_, _| panic!("a defect")));
                app.user.answers(Ok(Some("run.csv".into())));
                app.turn();
            }),
        ];
        for (name, cause) in causes {
            let folder = tempfile::tempdir().unwrap();
            let watch = crash::Watch::start();
            let mut app = App::new(User::default());
            app.change(|app, _| with_unsaved_edit(app, folder.path()));
            cause(&mut app);
            assert!(crash::failed(), "{name}");
            app.turn();
            assert!(!app.open(), "{name}");
            let saved = storage::list(folder.path()).unwrap();
            assert_eq!(saved.len(), 1, "{name}");
            drop(app);
            // `main` gets the panic and shows it.
            assert!(catch_unwind(AssertUnwindSafe(|| watch.finish())).is_err());
        }
    }

    /// What the panic hook does when GPUI itself has failed.
    #[test]
    fn the_last_chance_saves_the_work_and_every_other_exit_gives_it_up() {
        for fails in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let mut app = App::new(User::default());
            app.change(|app, _| with_unsaved_edit(app, folder.path()));
            if fails {
                crash::tests::last_chance();
                assert!(app.open(), "the process ends right after it");
            } else {
                // As when the user signs out.
                app.test.quit();
                app.test.run_until_parked();
                assert!(!app.open());
            }
            let saved = storage::list(folder.path()).unwrap().len();
            assert_eq!(saved, 1, "fails: {fails}");
            crash::tests::last_chance();
            assert_eq!(storage::list(folder.path()).unwrap().len(), 1);
        }
    }
}
