//! Native host. A headless Desktop used in tests never performs shutdown I/O.
use super::{
    Desktop,
    records::{Completed, Job, OpenMode},
    theme::app_icon,
};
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

fn options(opaque: bool) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("RustCapX")
            // The native Windows HUD owns its bitmap. Asking for transparent OpenGL
            // on the root would reject drivers that can show the desktop just fine.
            .with_transparent(!cfg!(windows) && !opaque)
            .with_title("RustCapX")
            .with_inner_size([1300., 852.])
            .with_min_inner_size([940., 640.])
            .with_icon(app_icon()),
        ..Default::default()
    }
}

pub fn launch(mut paths: Vec<PathBuf>) -> eframe::Result {
    let launch = Launch::parse(&mut paths);
    eframe::run_native(
        "RustCapX",
        options(launch.opaque),
        Box::new(move |_creation| {
            let mut desktop = Desktop::with_paths(paths, launch.mode);
            launch.apply(&mut desktop);
            #[cfg(windows)]
            {
                desktop.updates.activate();
                if !launch.replay && !desktop.opaque {
                    desktop.restore_game_key(&_creation.egui_ctx);
                }
            }
            Ok(Box::new(Host(desktop)))
        }),
    )
}

struct Host(Desktop);

impl eframe::App for Host {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if self.0.drive_updates(ctx) {
            return;
        }
        self.0.draw(ctx);
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        // Only the portable viewport implementation shares this clear color with its HUD.
        [
            0.,
            0.,
            0.,
            if cfg!(windows) || self.0.opaque {
                1.
            } else {
                0.
            },
        ]
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // The graphics backend can fail after a capture starts, without a final
        // UI pass. A second panic here during unwinding would abort the process.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            settle(&mut self.0, Instant::now() + Duration::from_secs(12));
        }));
    }
}

fn settle(app: &mut Desktop, deadline: Instant) {
    #[cfg(windows)]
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
    use crate::desktop::settings::Source;
    use crate::model::{Frame, Run, Session};
    use crate::platform::Action;
    use crate::storage;

    #[test]
    fn opaque_mode_is_explicit_and_compatible_with_portable_profiles() {
        for args in [["--portable", "--opaque"], ["--opaque", "--portable"]] {
            let mut paths: Vec<_> = args.into_iter().map(PathBuf::from).collect();
            assert!(Launch::parse(&mut paths).opaque);
            assert_eq!(paths, [PathBuf::from("--portable")]);
        }
        let mut paths = vec![PathBuf::from("run.csv"), PathBuf::from("--opaque")];
        assert!(!Launch::parse(&mut paths).opaque);
        assert_eq!(options(false).viewport.transparent, Some(!cfg!(windows)));
        assert_eq!(options(true).viewport.transparent, Some(false));
        let mut app = Desktop {
            opaque: true,
            ..Desktop::default()
        };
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
            drop(Host(app));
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
            drop(Host(app));
        }
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
