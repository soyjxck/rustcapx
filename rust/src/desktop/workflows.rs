//! Exercise the real desktop with GPUI's simulated platform and DirectWrite.
//! No native window, keyboard hook, file dialog, live capture or timer probe.
//! GPUI retains debug selectors only when debug assertions are enabled.
//! The loop that `launch` connects has its tests in `startup.rs`.
#![cfg(debug_assertions)]

use super::{
    Appearance, Desktop, Page, crash,
    picker::tests::{User, broken},
    records::{OpenMode, Selection, primary},
    settings::Source,
    ui::{Palette, glass},
};
use crate::{
    model::{self, Frame, Run, Sample, SensorTrack, Session},
    platform::Pick,
};
use gpui::{
    Background, Bounds, Entity, ExternalPaths, FileDropEvent, Modifiers, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
};

struct Window {
    test: TestAppContext,
    app: Entity<Desktop>,
    view: VisualTestContext,
    user: User,
    width: f32,
    height: f32,
}

impl Window {
    fn new(width: f32, height: f32) -> Self {
        let mut test = TestAppContext::builder()
            .with_seed(0)
            .with_text_system(
                gpui_platform_windows::text_system().expect("DirectWrite initialization"),
            )
            .build();
        let user = User::default();
        let picker = user.picker();
        let (app, view) = test.add_window_view(|_, _| {
            let mut app = Desktop::default();
            app.file_dialog = picker;
            app
        });
        view.simulate_resize(size(px(width), px(height)));
        test.run_until_parked_with_frame();
        Self {
            test,
            app,
            view,
            user,
            width,
            height,
        }
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.view.simulate_resize(size(px(width), px(height)));
        self.test.run_until_parked_with_frame();
        (self.width, self.height) = (width, height);
    }

    /// Points at a place, given as shares of the window.
    fn hover(&mut self, x: f32, y: f32) {
        let place = point(px(self.width * x), px(self.height * y));
        self.view
            .simulate_mouse_move(place, None, Modifiers::none());
        self.test.run_until_parked_with_frame();
    }

    fn drag_files(&mut self, event: FileDropEvent) {
        self.view.simulate_event(event);
        self.test.run_until_parked_with_frame();
    }

    fn center(&self) -> gpui::Point<Pixels> {
        point(px(self.width / 2.), px(self.height / 2.))
    }

    /// Whether the frame around the whole window says that files can be dropped.
    fn welcomes_files(&mut self) -> bool {
        let blue = self.read(|app| Palette::new(app.prefs.appearance).blue);
        let width = self.width;
        self.view.update(|window, _| {
            let scale = window.scale_factor();
            window.painted_quads().iter().any(|quad| {
                quad.border_color == blue && quad.bounds.size.width.0 > width * scale - 2.
            })
        })
    }

    fn change(&mut self, action: impl FnOnce(&mut Desktop)) {
        self.app.update(&mut self.test, |app, cx| {
            action(app);
            cx.notify();
        });
        self.test.run_until_parked_with_frame();
    }

    fn read<T>(&self, f: impl FnOnce(&Desktop) -> T) -> T {
        self.app.read_with(&self.test, |app, _| f(app))
    }

    fn open(&mut self, page: Page) {
        // Direct page selection deliberately avoids scanning a real library.
        self.change(|app| app.select_page(page));
    }

    fn bounds(&mut self, name: &str) -> Option<Bounds<Pixels>> {
        self.view.update(|window, _| window.debug_bounds(name))
    }

    #[track_caller]
    fn at(&mut self, name: &str) -> Bounds<Pixels> {
        // A wrapped control in a narrow window can be below the fold. Scroll
        // the body, never the navigation rail or a nested list.
        for _ in 0..6 {
            let rect = self
                .bounds(name)
                .unwrap_or_else(|| panic!("Missing {name:?}"));
            assert!(
                rect.left() >= px(0.) && rect.right() <= px(self.width),
                "Clipped {name:?}: {rect:?}"
            );
            let header = ["Open record…", "theme-switch"].contains(&name);
            let top = if header { 0. } else { 72. };
            if rect.top() >= px(top) && rect.bottom() <= px(self.height - 8.) {
                return rect;
            }
            let position = point(px(self.width - 30.), px(180.));
            self.view
                .simulate_mouse_move(position, None, Modifiers::none());
            self.view.simulate_scroll(
                position,
                point(px(0.), px(self.height * 0.45) - rect.center().y),
            );
            self.test.run_until_parked_with_frame();
        }
        panic!(
            "Could not bring {name:?} into view: {:?}",
            self.bounds(name)
        );
    }

    #[track_caller]
    fn click(&mut self, name: &str) {
        let pos = self.at(name).center();
        let mods = Modifiers::none();
        self.view.simulate_mouse_move(pos, None, mods);
        self.view.simulate_click(pos, mods);
        self.test.run_until_parked_with_frame();
    }

    // Read the selected state from the actual button background. This checks
    // GPUI repaints even for view-local selection with no public getter.
    fn highlighted(&mut self, name: &str) -> bool {
        let rect = self.at(name);
        let p = self.read(|app| Palette::new(app.prefs.appearance));
        self.view.update(|window, _| {
            let scale = window.scale_factor();
            let pos = rect.center();
            window.painted_quads().iter().any(|quad| {
                (quad.background == glass::button_fill(p, true)
                    || quad
                        .background
                        .as_solid()
                        .is_some_and(|color| color == p.accent || color == p.chosen()))
                    && (quad.bounds.center().x.0 - f32::from(pos.x) * scale).abs() < 2.
                    && (quad.bounds.center().y.0 - f32::from(pos.y) * scale).abs() < 2.
            })
        })
    }

    fn scene(&mut self) -> Background {
        self.view.update(|window, _| {
            let rect = window.debug_bounds("overlay-scene").unwrap();
            let scale = window.scale_factor();
            window
                .painted_quads()
                .into_iter()
                .find(|quad| {
                    quad.background.as_solid().is_none()
                        && (quad.bounds.size.height.0 - f32::from(rect.size.height) * scale).abs()
                            < 2.
                        && (quad.bounds.center().x.0 - f32::from(rect.center().x) * scale).abs()
                            < 2.
                        && (quad.bounds.center().y.0 - f32::from(rect.center().y) * scale).abs()
                            < 2.
                })
                .expect("overlay scene gradient")
                .background
        })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.test.quit();
        self.test.run_until_parked();
    }
}

#[test]
fn appearance_can_change_from_settings_or_the_header_without_resetting_the_session() {
    for [w, h] in [[940., 640.], [1300., 852.]] {
        let mut view = Window::new(w, h);
        view.open(Page::Settings);
        assert!(view.highlighted("Hibiki Dusk"));
        view.at("Appearance");
        view.click("Hibiki Daylight");
        assert!(view.highlighted("Hibiki Daylight"));
        assert_eq!(view.read(|app| app.prefs.appearance), Appearance::Light);
        view.click("Hibiki Dusk");
        assert!(view.highlighted("Hibiki Dusk"));
        view.open(Page::Pacer);
        view.click("60");
        view.click("theme-switch");
        view.at("16.667 ms budget");
        assert_eq!(view.read(|app| app.prefs.appearance), Appearance::Light);
        view.open(Page::Overlay);
        view.at("Replay open run");
        let original = view.read(|app| app.prefs.layout.clone());
        view.click("theme-switch");
        assert_eq!(view.read(|app| app.prefs.appearance), Appearance::Dark);
        assert_eq!(view.read(|app| app.prefs.layout.clone()), original);
        assert_eq!(view.read(|app| app.prefs.target), 60.);
        assert!(!view.read(|app| app.live.busy() || app.jobs.busy()));
    }
}

#[test]
fn pacer_shares_the_budget_with_analysis_and_the_scale_can_be_reset() {
    for [w, h] in [[940., 740.], [1300., 852.]] {
        let mut view = Window::new(w, h);
        view.open(Page::Pacer);
        view.click("60");
        view.click("Strict");
        assert!(view.highlighted("Strict"));
        view.at("16.667 ms budget");
        view.open(Page::Analysis);
        view.at("Budget  16.67 ms");
        assert!(!view.highlighted("Fit Y"));
        view.click("Fit Y");
        assert!(view.highlighted("Fit Y"));
        view.click("Fit Y");
        assert!(!view.highlighted("Fit Y"));
    }
}

#[test]
fn capture_duration_and_delay_presets_edit_separate_fields_at_both_widths() {
    for width in [940., 1300.] {
        let mut view = Window::new(width, 852.);
        view.open(Page::Capture);
        view.click("15s");
        view.click("5s");
        assert_eq!(
            view.read(|app| (app.prefs.duration_s, app.prefs.delay_s)),
            (15, 5)
        );
        view.at("Start capture");
        view.click("Example replay");
        view.at("Start replay");
        assert!(view.bounds("Read hardware sensors").is_none());
        view.click("Native Windows");
        assert!(view.highlighted("15s"));
        assert!(view.highlighted("5s"));
        view.at("Process ID");
        assert_eq!(view.read(|app| app.prefs.source), Source::Native);
    }
}

#[test]
fn long_monitoring_never_extends_the_next_recording() {
    for width in [940., 1300.] {
        let mut view = Window::new(width, 852.);
        view.open(Page::Capture);
        view.click("15s");
        view.click("Monitor only");
        view.at("Monitor for");
        view.click("4h");
        assert_eq!(view.read(|app| app.live.monitor_duration_s), Some(14_400));
        view.at("Start monitoring");
        view.click("Record");
        assert_eq!(view.read(|app| app.prefs.duration_s), 15);
        view.at("Start capture");
        view.click("Monitor only");
        assert!(view.highlighted("4h"));
        assert!(!view.read(|app| app.live.busy()));
    }
}

#[test]
fn library_can_compare_a_pin_from_each_record_without_opening_a_file_picker() {
    let mut view = Window::new(1060., 1080.);
    let longest = view.read(|app| primary(&app.selected().data));
    view.change(|app| {
        app.open_session(Session {
            title: "Test capture".into(),
            runs: vec![Run {
                frames: (0..150)
                    .map(|i| Frame {
                        time_s: f64::from(i) / 100.,
                        present_ms: Some(10.),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .unwrap();
        app.select_page(Page::Library);
    });
    view.click("Pin");
    view.click(&format!("Pin run {}", longest + 1));
    let pins = view.read(|app| app.pins.clone());
    assert_eq!(pins.len(), 2);
    assert_ne!(pins[0].record, pins[1].record);
    assert_eq!(pins[1].run, longest);
    view.click("Compare pinned (2)");
    assert_eq!(view.read(|app| app.page), Page::Compare);
    view.at("Pinned runs · Full runs, one series per row.");
    view.at("Run details");
    view.at("100.00");
}

#[test]
fn overlay_schemes_can_be_changed_and_immediately_undone() {
    let mut view = Window::new(940., 770.);
    view.open(Page::Overlay);
    // The Presets tab has a distinct selector from the matching section heading.
    view.click("layout-tab-4");
    let graphite = view.read(|app| app.prefs.layout.clone());
    view.click("Graphite");
    assert_eq!(view.read(|app| app.prefs.layout.clone()), graphite);
    view.click("Classic");
    assert_ne!(view.read(|app| app.prefs.layout.clone()), graphite);
    view.click("Undo");
    assert_eq!(view.read(|app| app.prefs.layout.clone()), graphite);
    view.click("Undo");
    assert_eq!(view.read(|app| app.prefs.layout.clone()), graphite);
    view.at("Replay open run");
    assert!(!view.read(|app| app.live.busy()));
}

#[test]
fn scene_controls_change_the_editor_backdrop_without_starting_replay() {
    let mut view = Window::new(1300., 940.);
    view.open(Page::Overlay);
    view.at("Bright scene");
    let night = view.scene();
    view.click("Bright scene");
    assert_ne!(view.scene(), night);
    view.click("Dark scene");
    assert_eq!(view.scene(), night);
    view.at("Replay open run");
    view.click("Set up game HUD");
    view.at("Start monitoring");
    view.at("Process ID");
    assert!(view.read(|app| app.page == Page::Capture && app.live.hud && app.live.monitor_only));
    assert!(!view.read(|app| app.live.busy() || app.jobs.busy()));
}

#[test]
fn replay_slider_accepts_clicks_and_keyboard_seek_without_starting_a_recorder() {
    let mut view = Window::new(1300., 852.);
    view.open(Page::Capture);
    let before = view.read(|app| app.records.len());
    view.click("Replay open run");
    view.click("Pause");
    assert!(!view.read(|app| app.live.needs_repaint()));
    view.click("replay-position");
    let middle = view.read(|app| app.live.readout.elapsed_s);
    assert!(middle > 0.);
    view.view.simulate_keystrokes("end");
    view.test.run_until_parked_with_frame();
    assert!(view.read(|app| app.live.readout.elapsed_s) > middle);
    view.at("Restart");
    view.view.simulate_keystrokes("home");
    view.test.run_until_parked_with_frame();
    assert_eq!(view.read(|app| app.live.readout.elapsed_s), 0.);
    view.click("Resume");
    assert!(view.read(|app| app.live.needs_repaint()));
    view.click("Stop replay");
    assert!(!view.read(|app| app.live.busy() || app.jobs.busy()));
    assert_eq!(view.read(|app| app.records.len()), before);
}

#[test]
fn capture_sensor_choices_are_mutually_exclusive_whenever_a_shared_feed_is_selected() {
    let mut view = Window::new(1300., 852.);
    view.open(Page::Capture);
    view.click("Read hardware sensors");
    view.click("Read HWiNFO");
    let sensors = |app: &Desktop| (app.live.sensors, app.live.hwinfo, app.live.rustburner);
    assert_eq!(view.read(sensors), (true, true, false));
    view.click("Read RustBurner");
    assert_eq!(view.read(sensors), (false, false, true));
    view.click("Read hardware sensors");
    assert_eq!(view.read(sensors), (true, false, false));
    assert!(!view.read(|app| app.live.busy() || app.jobs.busy()));
}

#[test]
fn every_dialog_button_asks_for_its_kind_of_path_and_uses_the_answer() {
    const PICKED: &str = r"C:\Picked";
    type Case = (fn(&mut Window), &'static str, Pick, fn(&mut Window) -> bool);

    fn page(view: &mut Window, page: Page) {
        view.open(page);
    }
    fn reads(view: &mut Window) -> bool {
        view.read(|app| app.jobs.opening(Path::new(PICKED), OpenMode::Analyze))
    }
    fn records_there(view: &mut Window) -> bool {
        view.read(|app| app.prefs.recordings == Path::new(PICKED))
    }
    fn runs_it(view: &mut Window) -> bool {
        view.read(|app| app.prefs.presentmon.as_deref() == Some(Path::new(PICKED)))
    }
    fn shows_it(view: &mut Window) -> bool {
        view.bounds(PICKED).is_some()
    }
    let cases: [Case; 13] = [
        (
            |view| page(view, Page::Analysis),
            "Open record…",
            Pick::Data,
            reads,
        ),
        (
            |view| page(view, Page::Library),
            "library-open-file",
            Pick::Data,
            reads,
        ),
        (
            |view| page(view, Page::Library),
            "Browse…",
            Pick::Folder,
            |view| {
                view.read(|app| {
                    app.library.folder(&app.prefs.recordings) == Path::new(PICKED)
                        && app.prefs.recordings != Path::new(PICKED)
                })
            },
        ),
        (
            |view| page(view, Page::Library),
            "Change…",
            Pick::Folder,
            records_there,
        ),
        (
            |view| page(view, Page::Settings),
            "Choose folder",
            Pick::Folder,
            records_there,
        ),
        (
            |view| page(view, Page::Settings),
            "Choose file",
            Pick::Program,
            runs_it,
        ),
        (
            |view| page(view, Page::Capture),
            "Change folder",
            Pick::Folder,
            records_there,
        ),
        (
            |view| {
                view.change(|app| app.prefs.source = Source::PresentMon);
                view.open(Page::Capture);
            },
            "Choose file",
            Pick::Program,
            runs_it,
        ),
        (
            |view| {
                view.open(Page::Capture);
                view.click("Game screenshots and video");
            },
            "Choose folder…",
            Pick::Folder,
            shows_it,
        ),
        (
            |view| page(view, Page::Sensors),
            "Choose CSV…",
            Pick::Data,
            |view| view.read(|app| app.jobs.editing()),
        ),
        (
            |view| page(view, Page::Overlay),
            "Import design…",
            Pick::Data,
            |view| view.read(|app| app.jobs.busy()),
        ),
        (
            |view| page(view, Page::Exchange),
            "Choose synced or local folder…",
            Pick::Folder,
            |view| view.bounds("Check folder & list").is_some(),
        ),
        (
            |view| view.change(Desktop::start_export),
            "Choose…",
            Pick::Folder,
            shows_it,
        ),
    ];
    for (prepare, button, what, used) in cases {
        for answer in [None, Some(PathBuf::from(PICKED))] {
            let mut view = Window::new(1300., 852.);
            prepare(&mut view);
            assert!(!used(&mut view), "{button}");
            let chosen = answer.is_some();
            view.user.answers(Ok(answer));
            view.click(button);
            assert_eq!(view.user.asked(), [what], "{button}");
            assert!(!view.read(Desktop::picking), "{button}");
            assert_eq!(used(&mut view), chosen, "{button}");
            assert!(!view.read(|app| app.notice.as_ref().is_some_and(|n| n.error)));
        }
    }
}

#[test]
fn files_dropped_on_any_page_are_opened_unless_a_prompt_waits() {
    let files = ["one.csv", "two.json"].map(PathBuf::from);
    let mut view = Window::new(940., 640.);
    let entered = |view: &Window| FileDropEvent::Entered {
        position: view.center(),
        paths: ExternalPaths(files.iter().cloned().collect()),
    };
    let submit = |view: &Window| FileDropEvent::Submit {
        position: view.center(),
    };
    let opens = |view: &mut Window| {
        let opens = view.read(|app| {
            files
                .iter()
                .all(|file| app.jobs.opening(file, OpenMode::Analyze))
        });
        assert_eq!(opens, view.read(|app| app.jobs.busy()));
        view.change(|app| app.jobs = Default::default());
        opens
    };
    for page in Page::ALL {
        view.open(page);
        assert!(!view.welcomes_files());
        view.drag_files(entered(&view));
        assert!(view.welcomes_files(), "{page:?}");
        view.drag_files(submit(&view));
        assert!(!view.welcomes_files());
        assert!(opens(&mut view), "{page:?}");
    }
    // Files that only pass over the window stay where they are.
    view.drag_files(entered(&view));
    view.drag_files(FileDropEvent::Exited);
    assert!(!view.welcomes_files() && !opens(&mut view));
    // No dialog opens during a session, but a drop still works.
    view.change(|app| app.preview_playback_at(5.).unwrap());
    view.drag_files(entered(&view));
    view.drag_files(submit(&view));
    assert!(opens(&mut view));
    view.change(Desktop::start_export);
    view.drag_files(entered(&view));
    assert!(!view.welcomes_files());
    view.drag_files(submit(&view));
    assert!(!opens(&mut view));
}

#[test]
fn a_panic_behind_a_button_waits_for_the_loop() {
    let watch = crash::Watch::start();
    let mut view = Window::new(1300., 852.);
    view.change(|app| app.file_dialog = broken());
    view.click("Open record…");
    assert!(crash::failed());
    drop(view);
    assert!(catch_unwind(AssertUnwindSafe(|| watch.finish())).is_err());
}

/// What no capture should contain, but a damaged file or another program's can.
fn odd_recordings() -> Vec<Session> {
    const ODD: [f64; 6] = [f64::NAN, f64::INFINITY, -1., 0., 1e300, 5.];
    let frames = |count: usize, of: fn(usize) -> Frame| (0..count).map(of).collect::<Vec<_>>();
    let steady = |index: usize| Frame {
        time_s: index as f64 / 100.,
        present_ms: Some(10.),
        display_ms: Some(10.),
        ..Default::default()
    };
    let hostile = |index: usize| {
        let value = Some(ODD[index % ODD.len()]);
        Frame {
            time_s: [f64::NAN, 0., index as f64 / 100.][index.min(2)],
            present_ms: value,
            display_ms: value,
            gpu_busy_ms: value,
            cpu_busy_ms: value,
            latency_ms: value,
            animation_ms: value,
            in_present_ms: value,
            until_displayed_ms: value,
            render_complete_ms: value,
            qpc_ms: value,
            frame_type: Some(format!("{index}\u{202E}\n{}", "W".repeat(300))),
            present_mode: Some("\u{0}".repeat(40)),
            sync_interval: Some(i32::MAX),
            layer: Some(i32::MIN),
            dropped: (index.is_multiple_of(3)).then_some(index.is_multiple_of(2)),
            ..Default::default()
        }
    };
    let gaps = |index: usize| Frame {
        // A hole of a quarter of an hour, and a step back.
        time_s: [0., 900., 899.][index / 40] + index as f64 / 100.,
        present_ms: (!index.is_multiple_of(3))
            .then_some([8., f64::NAN, 1e-6, 86_400_000.][index % 4]),
        ..Default::default()
    };
    let track = |name: &str, samples: Vec<(f64, Option<f64>)>| SensorTrack {
        key: format!("/odd/{name}"),
        name: name.into(),
        kind: "Load".into(),
        unit: "%".into(),
        samples: samples
            .into_iter()
            .map(|(time_s, value)| Sample { time_s, value })
            .collect(),
    };
    let sensors = vec![
        track("without samples", vec![]),
        track("one sample", vec![(0.5, Some(50.))]),
        track("without values", vec![(0., None), (1., None)]),
        track(
            "out of order",
            vec![(1., Some(1.)), (0., Some(2.)), (f64::NAN, Some(3.))],
        ),
        track(
            "odd values",
            ODD.iter().map(|&v| (v.abs().min(1.), Some(v))).collect(),
        ),
    ];
    let run = |frames: Vec<Frame>| Run {
        frames,
        ..Default::default()
    };
    let session = |title: &str, runs: Vec<Run>| Session {
        title: title.into(),
        runs,
        ..Default::default()
    };
    let moment = |_: usize| Frame {
        present_ms: Some(0.),
        ..Default::default()
    };
    let silent = |index: usize| Frame {
        time_s: index as f64 / 100.,
        ..Default::default()
    };
    vec![
        session("One frame", vec![run(frames(1, steady))]),
        session("One moment", vec![run(frames(4, moment))]),
        session("No timings", vec![run(frames(50, silent))]),
        session("Gaps", vec![run(frames(120, gaps))]),
        session(
            "Streams of different lengths",
            vec![
                run(vec![]),
                run(frames(3, steady)),
                run(frames(300, steady)),
            ],
        ),
        session(
            "Odd sensors",
            vec![Run {
                sensors,
                ..run(frames(200, steady))
            }],
        ),
        session(
            &"A name that is too long\u{202E}\n".repeat(20),
            vec![Run {
                runtime: "\u{202E}\n".repeat(300),
                ..run(frames(120, hostile))
            }],
        ),
    ]
}

/// A chart that panics on a file takes the whole app with it.
#[test]
fn odd_recordings_can_be_shown_on_every_page_at_any_size() {
    type Show = fn(&mut Desktop);
    let single: [Show; 10] = [
        |app| app.select_page(Page::Library),
        |app| app.select_page(Page::Capture),
        |app| app.select_page(Page::Analysis),
        Desktop::show_consistency,
        Desktop::show_sync,
        Desktop::show_insights,
        |app| app.select_page(Page::Sensors),
        |app| app.select_page(Page::Overlay),
        |app| app.select_page(Page::Pacer),
        |app| app.select_page(Page::Exchange),
    ];
    let together: [Show; 4] = [
        |app| app.select_page(Page::Compare),
        Desktop::show_graphs,
        Desktop::show_budgets,
        Desktop::show_report,
    ];
    let mut view = Window::new(740., 440.);
    let mut runs = Vec::new();
    view.change(|app| {
        for session in odd_recordings() {
            app.open_session(session).unwrap();
            let record = app.current.record;
            runs.extend((0..app.selected().data.runs.len()).map(|run| Selection { record, run }));
        }
        for &run in &runs {
            app.pin(run);
        }
    });
    // The first one is the smallest window that fits a small display.
    for [width, height] in [[740., 440.], [1300., 852.]] {
        view.resize(width, height);
        for &run in &runs {
            for (index, show) in single.iter().enumerate() {
                view.change(|app| {
                    app.select(run);
                    app.range = (index % 2 == 1).then_some(model::Window {
                        start_s: 0.2,
                        end_s: 0.5,
                    });
                    show(app);
                });
                view.hover(0.6, 0.6);
            }
            // A replay may refuse such a run. If it starts, it is drawn as well.
            view.change(|app| {
                app.range = None;
                if app.preview_playback_at(0.3).is_ok() {
                    app.select_page(Page::Overlay);
                }
            });
            view.change(|app| app.live.stop());
        }
        for show in together {
            view.change(show);
            view.hover(0.6, 0.6);
            view.hover(0.6, 0.85);
        }
    }
    assert!(!view.read(|app| app.live.busy()));
}
