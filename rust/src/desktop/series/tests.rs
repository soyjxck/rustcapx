//! Synthetic recordings only. Nothing here starts a trace, reads a sensor or writes a file.

use super::*;
use crate::{
    model::{Frame, Metadata, Run, StreamId},
    recording::Sampling,
};
use serde_json::{Value, json};

/// As long as [`setup`] asks for.
const SECONDS: f64 = 3.;

fn setup() -> Setup {
    Setup {
        source: Source::Replay,
        pid: 0,
        duration: Duration::from_secs(3),
        sensors: None,
        pc_latency: false,
        hud_requested: Some(false),
        obs_requested: false,
        console: None,
    }
}

/// A live capture of 60 s.
fn minute() -> Setup {
    Setup {
        source: Source::Native,
        pid: 4711,
        duration: Duration::from_secs(60),
        ..setup()
    }
}

/// A stream with a frame every `ms`. With 0 there still is one every 10 ms, but no interval.
fn between(ms: f64, first_s: f64, last_s: f64) -> Run {
    let step_ms = if ms > 0. { ms } else { 10. };
    let steps = ((last_s - first_s) * 1000. / step_ms).round() as usize;
    Run {
        id: StreamId {
            application: "Test".into(),
            ..Default::default()
        },
        runtime: "Synthetic".into(),
        frames: (0..=steps)
            .map(|i| Frame {
                time_s: first_s + i as f64 * step_ms / 1000.,
                present_ms: Some(ms),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn stream(ms: f64, seconds: f64) -> Run {
    between(ms, 0., seconds)
}

/// What the native source reports about 60 s, as in `native_capture::timeline`.
fn native(covered_s: f64, end: &str) -> Value {
    json!({
        "source": "RustCapX (DXGI events)",
        "pid": 4711,
        "duration_s": 60.0,
        "covered_s": covered_s,
        "end": end,
        "qpc_start": 10_000_000,
        "qpc_frequency": 10_000_000,
        "events_lost": 0,
        "buffers_lost": 0,
        "loss_notices": 0,
        "results": "recorded",
        "results_unreadable": 0,
        "returns_without_start": 0,
        "swap_chains": 1,
    })
}

/// What the PresentMon source reports about 60 s, as in `capture::conclude`.
fn console(covered_s: f64, end: &str) -> Value {
    json!({
        "source": "PresentMon",
        "executable": "PresentMon.exe",
        "pid": 4711,
        "pc_latency": false,
        "duration_s": 60.0,
        "covered_s": covered_s,
        "end": end,
        "presentmon_exit_code": 0,
        "rows_outside": 3,
        "rows_foreign": 0,
        "rows_unreadable": 0,
        "rows_late": 0,
        "events_lost": 0,
        "buffers_lost": 0,
    })
}

fn recorded(report: Value, runs: Vec<Run>) -> Session {
    Session {
        runs,
        metadata: Metadata::from([("capture".to_owned(), report)]),
        ..Default::default()
    }
}

/// Judges the first stream of a recording that was meant to last 60 s.
fn judge(session: &Session) -> Result<(Metrics, Quality), String> {
    quality::inspect(session, 0, Duration::from_secs(60))
}

fn refusal(report: Value, runs: Vec<Run>) -> String {
    judge(&recorded(report, runs)).unwrap_err()
}

fn enabled() -> Series {
    Series {
        enabled: true,
        ..Default::default()
    }
}

impl Series {
    pub(in crate::desktop) fn automatic_example(auto_combine: bool) -> Self {
        Self {
            automatic: true,
            auto_combine,
            pause_s: 7,
            replace: true,
            ..enabled()
        }
    }
}

#[test]
fn automatic_repetitions_are_opt_in_and_cannot_chase_outliers() {
    let mut s = enabled();
    assert!(s.repetitions().is_none());
    s = Series::automatic_example(false);
    for count in [0, 2, 11, usize::MAX] {
        s.count = count;
        assert!(s.repetitions().is_none());
    }
    s.count = 3;
    for pause in [0, 301, u64::MAX] {
        s.pause_s = pause;
        assert!(s.repetitions().is_none());
    }
    s.pause_s = 5;
    let initial = s.repetitions().unwrap();
    s.reset();
    assert_ne!(s.repetitions(), Some(initial));
    assert!(!offer(&mut s, 1, 10.));
    assert!(!offer(&mut s, 2, 20.));
    assert_eq!(s.repetitions().unwrap().completed, 2);
    assert!(!offer(&mut s, 3, 10.));
    assert!(s.worst().is_some() && s.repetitions().is_none());
}

#[test]
fn the_capture_page_identifies_an_automatic_start_and_its_countdown() {
    let mut app = Desktop::default();
    app.series = Series::automatic_example(false);
    app.prefs.source = Source::Replay;
    app.prefs.delay_s = 60;
    app.select_page(Page::Capture);
    assert_eq!(app.capture_action_label(), "Start replay series");
    let repetitions = app.series.repetitions().unwrap();
    assert_eq!(repetitions.pause, Duration::from_secs(7));
    assert_eq!(repetitions.total, 3);
    app.toggle_capture();
    assert!(app.live.status().starts_with("Run 1/3 in "));
    assert_eq!(app.capture_action_label(), "Stop series");
    app.live.stop();
    assert!(!app.live.busy() && !app.jobs.busy());
}

/// Measures the last of these streams for a series, as after a capture.
fn measured(series: &Series, setup: Setup, record: Id, runs: Vec<Run>) -> Measured {
    let selection = Selection {
        record,
        run: runs.len() - 1,
    };
    let data = Arc::new(Session {
        runs,
        ..Default::default()
    });
    series.measure(setup, selection, data).unwrap().run()
}

/// Offers a full run beside a stream with more frames, which has to stay out.
fn offer(series: &mut Series, id: Id, ms: f64) -> bool {
    let runs = vec![stream(2., SECONDS), stream(ms, SECONDS)];
    let sample = measured(series, setup(), id, runs);
    series.accept(sample)
}

fn records(series: &Series) -> Vec<Id> {
    series.rows.iter().map(|r| r.selection.record).collect()
}

fn left_out(series: &Series) -> Vec<(Id, &str)> {
    series
        .left_out
        .iter()
        .map(|r| (r.selection.record, r.reason.as_str()))
        .collect()
}

fn settle(app: &mut Desktop) {
    let start = std::time::Instant::now();
    while app.jobs.busy() {
        if let Some(completed) = app.jobs.poll() {
            app.dispatch(completed);
        }
        assert!(start.elapsed() < crate::game_media::PATIENCE);
        std::thread::park_timeout(Duration::from_millis(1));
    }
}

/// Exercise actual GPUI dispatch with an isolated, offline example. The
/// test window has no native HWND, trace, hardware input or real timer.
#[cfg(all(windows, debug_assertions))]
#[test]
fn native_capture_controls_start_and_cancel_an_example_series() {
    use crate::desktop::ui::{Palette, begin_frame};
    use gpui::{Context, Entity, Modifiers, TestAppContext, Window, prelude::*, px, size};
    struct Capture(Entity<Desktop>);
    impl Render for Capture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |app, cx| {
                begin_frame(Palette::new(app.prefs.appearance), cx);
                app.capture_page(cx)
            })
        }
    }
    let mut test = TestAppContext::builder()
        .with_seed(0)
        .with_text_system(gpui_platform_windows::text_system().expect("DirectWrite initialization"))
        .build();
    let app = test.new(|_| {
        let mut app = Desktop::default();
        app.series = Series::automatic_example(false);
        app.prefs.source = Source::Replay;
        app.prefs.delay_s = 60;
        app.select_page(Page::Capture);
        app
    });
    let view = app.clone();
    let (_, mut window) = test.add_window_view(move |_, cx| {
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        Capture(view)
    });
    window.simulate_resize(size(px(940.), px(2400.)));
    test.run_until_parked_with_frame();
    for running in [true, false] {
        let bounds = window
            .debug_bounds(if running {
                "Start replay series"
            } else {
                "Stop series"
            })
            .expect("capture button");
        assert!(bounds.left() >= px(0.) && bounds.right() <= px(940.));
        let at = bounds.center();
        window.simulate_mouse_move(at, None, Modifiers::none());
        window.simulate_click(at, Modifiers::none());
        test.run_until_parked_with_frame();
        app.read_with(&test, |state, _| {
            assert_eq!(state.live.busy(), running);
            assert!(!state.jobs.busy());
            assert!(state.series.rows.is_empty());
        });
    }
    test.quit();
    test.run_until_parked();
}

/// A live session before its first frame.
fn viewer(setup: Setup, monitor: bool) -> Viewer<'static> {
    Viewer {
        setup,
        monitor,
        stream: None,
    }
}

#[test]
fn hud_history_follows_the_selected_benchmark_and_target() {
    let mut series = enabled();
    offer(&mut series, 1, 10.);
    offer(&mut series, 2, 20.);
    let history = series.history(Some(&viewer(setup(), false)));
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].avg_fps, 100.);
    assert_eq!(history[1].avg_fps, 50.);
    let mut other = setup();
    other.pid = 1024;
    assert!(series.history(Some(&viewer(other, false))).is_empty());
    assert_eq!(series.history(None), history);
    series.enabled = false;
    assert!(series.history(None).is_empty());
    series.enabled = true;
    series.reset();
    assert!(series.history(None).is_empty());
}

#[test]
fn a_monitor_shows_the_runs_of_its_process_whatever_its_own_options_are() {
    let mut series = enabled();
    let run = measured(&series, minute(), 1, vec![stream(10., 60.)]);
    assert!(!series.accept(run));
    let monitor = Setup {
        duration: Duration::from_secs(4 * 3600),
        sensors: Sampling::selected(500, true, false, false),
        hud_requested: Some(true),
        ..minute()
    };
    assert_eq!(
        series.history(Some(&viewer(monitor.clone(), true))).len(),
        1
    );
    // A recording with these options would not join the series.
    assert!(
        series
            .history(Some(&viewer(monitor.clone(), false)))
            .is_empty()
    );
    let other = Setup {
        pid: 4712,
        ..monitor
    };
    assert!(series.history(Some(&viewer(other, true))).is_empty());
}

#[test]
fn hud_history_survives_a_permitted_restart_of_the_same_game_only() {
    let mut run = stream(10., 60.);
    run.id.application = "Game.exe".into();
    for allow_restart in [false, true] {
        let mut series = Series {
            allow_restart,
            ..enabled()
        };
        let first = measured(&series, minute(), 1, vec![run.clone()]);
        assert!(!series.accept(first));
        let restarted = Setup {
            pid: minute().pid + 1,
            ..minute()
        };
        for monitor in [false, true] {
            let shown = |stream| {
                series
                    .history(Some(&Viewer {
                        setup: restarted.clone(),
                        monitor,
                        stream,
                    }))
                    .len()
            };
            assert_eq!(shown(Some(&run)), usize::from(allow_restart));
            // Only the frames tell which program this is.
            assert_eq!(shown(None), 0);
            let mut other = run.clone();
            other.id.application = "Another.exe".into();
            assert_eq!(shown(Some(&other)), 0);
        }
    }
}

#[test]
fn only_the_chosen_stream_contributes_once_and_completion_freezes_the_group() {
    let mut series = Series::default();
    let request = |series: &Series, record| {
        let data = Arc::new(Session {
            runs: vec![stream(10., SECONDS)],
            ..Default::default()
        });
        series.measure(setup(), Selection { record, run: 0 }, data)
    };
    assert!(request(&series, 1).is_none());
    series.enabled = true;
    assert!(!offer(&mut series, 1, 10.));
    assert!(!offer(&mut series, 1, 5.));
    assert!(!offer(&mut series, 2, 10.));
    assert!(offer(&mut series, 3, 20.));
    assert_eq!(series.rows.len(), 3);
    assert_eq!(series.rows[0].metrics.avg_fps, 100.);
    assert_eq!(series.worst(), Some(2));
    assert!(series.ready());
    assert!(request(&series, 4).is_none());
    series.forget(3);
    assert!(!series.ready());
    assert!(offer(&mut series, 4, 10.));
    assert_eq!(series.worst(), None);
}

#[test]
fn replacement_waits_for_an_explicit_new_run_and_rechecks_the_median() {
    let mut s = Series {
        replace: true,
        ..enabled()
    };
    for (i, ms) in [10., 20., 10.].into_iter().enumerate() {
        assert!(!offer(&mut s, i as u64 + 1, ms));
    }
    assert_eq!(s.worst(), Some(1));
    assert!(!offer(&mut s, 4, 30.));
    assert_eq!(s.worst(), Some(2));
    assert!(offer(&mut s, 5, 10.));
    assert_eq!(records(&s), [1, 3, 5]);
}

#[test]
fn a_run_that_does_not_count_replaces_no_outlier() {
    let mut s = Series {
        replace: true,
        ..enabled()
    };
    for (i, ms) in [10., 20., 10.].into_iter().enumerate() {
        assert!(!offer(&mut s, i as u64 + 1, ms));
    }
    // Its frame rate would have completed the series.
    let cut = measured(&s, setup(), 4, vec![stream(10., 1.)]);
    assert!(!s.accept(cut));
    assert_eq!(records(&s), [1, 2, 3]);
    assert_eq!(s.worst(), Some(1));
    assert_eq!(left_out(&s), [(4, "Frames cover 1.0 of 3 s.")]);
    assert!(offer(&mut s, 5, 10.));
    assert_eq!(records(&s), [1, 3, 5]);
}

#[test]
fn an_early_automatic_run_never_sets_the_target_or_completes_a_group() {
    let mut series = Series::automatic_example(true);
    for id in [1, 4] {
        // Within the ordinary 10% tolerance, but noticeably short.
        let mut sample = measured(&series, minute(), id, vec![stream(20., 57.)]);
        assert!(sample.outcome.as_ref().unwrap().1.ended_early);
        sample.automatic = true;
        assert!(!series.accept(sample));
        if id == 1 {
            assert!(series.target.is_none());
            for id in [2, 3] {
                let full = measured(&series, minute(), id, vec![stream(20., 60.)]);
                assert!(!series.accept(full));
            }
        }
    }
    assert_eq!(records(&series), [2, 3]);
    assert_eq!(series.repetitions().unwrap().completed, 2);
    assert!(!series.ready());
}

#[test]
fn a_new_pid_only_matches_a_known_executable_with_explicit_opt_in() {
    let original = Target {
        setup: minute(),
        application: "Game.exe".into(),
        runtime: "DXGI".into(),
    };
    let mut next = original.clone();
    next.setup.pid += 1;
    next.application = "game.EXE".into();
    assert!(!original.compatible(&next, false));
    assert!(original.compatible(&next, true));
    next.setup.duration = Duration::from_secs(5);
    assert!(!original.compatible(&next, true));
    next.setup.duration = original.setup.duration;
    next.runtime = "Vulkan".into();
    assert!(!original.compatible(&next, true));
    next.runtime.clone_from(&original.runtime);
    next.application = "another.exe".into();
    assert!(!original.compatible(&next, true));
    for unknown in ["", "unknown", "Process 4711", ".exe"] {
        let mut unnamed = original.clone();
        unnamed.application = unknown.into();
        next.application = unknown.into();
        assert!(!unnamed.compatible(&next, true));
    }
}

#[test]
fn changing_hud_mid_run_cannot_establish_a_baseline() {
    let mut series = enabled();
    let mixed = Setup {
        hud_requested: None,
        ..setup()
    };
    let first = measured(&series, mixed, 1, vec![stream(10., SECONDS)]);
    assert!(!series.accept(first));
    assert!(series.rows.is_empty() && series.target.is_none());
    assert!(series.left_out[0].reason.contains("Overlay toggled"));
}

#[test]
fn other_targets_and_recording_options_never_join_a_series() {
    let sampled = Setup {
        sensors: Sampling::selected(500, true, true, false),
        ..setup()
    };
    let mut s = enabled();
    let first = measured(&s, sampled.clone(), 1, vec![stream(10., SECONDS)]);
    assert!(!s.accept(first));
    let changes: [fn(&mut Target); 14] = [
        |t| t.setup.pid = 12345,
        |t| t.setup.source = Source::Native,
        |t| t.setup.duration = Duration::from_secs(30),
        |t| t.setup.pc_latency = true,
        |t| t.setup.hud_requested = Some(true),
        |t| t.setup.obs_requested = true,
        |t| t.setup.console = Some("PresentMon.exe".into()),
        |t| t.setup.sensors = None,
        |t| t.setup.sensors = Sampling::selected(1000, true, true, false),
        |t| t.setup.sensors = Sampling::selected(500, false, true, false),
        |t| t.setup.sensors = Sampling::selected(500, true, false, false),
        |t| t.setup.sensors = Sampling::selected(500, true, true, true),
        |t| t.application = "Different".into(),
        |t| t.runtime = "Different".into(),
    ];
    for (i, change) in changes.iter().enumerate() {
        let id = 10 + i as Id;
        let mut sample = measured(&s, sampled.clone(), id, vec![stream(10., SECONDS)]);
        change(&mut sample.target);
        assert!(!s.accept(sample));
        assert_eq!(left_out(&s)[i], (id, OTHER_TARGET), "change {i}");
    }
    assert_eq!(records(&s), [1]);
    // The same choices still belong to it.
    let same = measured(&s, sampled, 2, vec![stream(10., SECONDS)]);
    assert!(!s.accept(same));
    assert_eq!(records(&s), [1, 2]);
}

#[test]
fn resets_and_closed_records_leave_nothing_behind() {
    let mut s = enabled();
    let old = measured(&s, setup(), 1, vec![stream(10., SECONDS)]);
    s.reset();
    assert!(!s.accept(old));
    assert!(s.rows.is_empty() && s.left_out.is_empty());

    // A run without intervals does not decide the target of the series either.
    assert!(!offer(&mut s, 2, 0.));
    assert!(s.rows.is_empty() && s.target.is_none());
    assert_eq!(left_out(&s), [(2, "No valid present intervals.")]);
    assert!(!offer(&mut s, 3, 10.));
    s.forget(2);
    assert!(s.left_out.is_empty());
    assert_eq!(records(&s), [3]);

    assert!(!offer(&mut s, 4, 0.));
    s.reset();
    assert!(s.rows.is_empty() && s.left_out.is_empty() && s.target.is_none());
}

#[test]
fn automatic_group_is_an_unsaved_copy_and_does_not_change_comparison_pins() {
    let mut app = Desktop::default();
    app.series.enabled = true;
    app.series.auto_combine = true;
    let first = app.current;
    app.pin(first);
    for _ in 0..3 {
        let data = Session {
            runs: vec![stream(10., SECONDS)],
            ..Default::default()
        };
        app.insert(data, None, false, true);
        app.queue_series(setup());
        settle(&mut app);
    }
    let current = app.selected();
    assert_eq!(current.data.runs.len(), 3);
    assert!(current.unsaved && current.example && current.path.is_none());
    assert_eq!(app.pins, [first]);
    assert_eq!(app.records.len(), 5);
}

#[test]
fn only_full_repetitions_reach_the_ranking_and_the_automatic_group() {
    let mut app = Desktop::default();
    app.series.enabled = true;
    app.series.auto_combine = true;
    let full = || recorded(native(60., "complete"), vec![stream(20., 60.)]);
    let mut lossy = native(60., "complete");
    lossy["events_lost"] = json!(7);
    for data in [
        full(),
        // At this pace, either of the two would have been an outlier and part of the group.
        recorded(native(5., "process exited"), vec![stream(50., 5.)]),
        full(),
        recorded(lossy, vec![stream(50., 60.)]),
        full(),
    ] {
        app.insert(data, None, true, false);
        app.queue_series(minute());
        settle(&mut app);
    }

    let group = &app.selected().data;
    assert_eq!(group.runs.len(), 3);
    assert!(group.runs.iter().all(|run| run.frames.len() == 3001));
    assert_eq!(app.series.history(None).len(), 3);
    assert_eq!(
        left_out(&app.series),
        [
            (3, "Frames cover 5.0 of 60 s (process exited)."),
            (5, "Windows lost 7 trace events."),
        ]
    );
    // The example, five recordings and the group. Nothing was closed or changed.
    assert_eq!(app.records.len(), 7);
    for (id, frames) in [(3, 101), (5, 1201)] {
        assert_eq!(app.find(id).unwrap().data.runs[0].frames.len(), frames);
    }
}

/// This is the replay of the Capture page itself. It needs no trace and no file.
#[test]
fn a_replay_that_is_stopped_stays_open_and_does_not_count() {
    let mut app = Desktop::default();
    app.series.enabled = true;
    app.prefs.source = Source::Replay;
    app.toggle_capture();
    app.advance_capture();
    assert!(app.live.busy());
    app.live.stop();
    app.advance_capture();
    settle(&mut app);

    assert!(!app.live.busy());
    assert!(app.series.rows.is_empty() && app.series.target.is_none());
    let [left] = app.series.left_out.as_slice() else {
        panic!("the replay is not listed");
    };
    assert!(
        left.reason.starts_with("Frames cover 0.")
            && left
                .reason
                .ends_with(&format!(" of {} s.", app.prefs.duration_s)),
        "{}",
        left.reason
    );
    assert_eq!(left.selection, app.current);
    let notice = app.notice.as_ref().unwrap();
    assert!(notice.text.starts_with("Excluded from benchmark series."));
    assert!(notice.text.contains(&left.reason));
    assert!(app.page == Page::Capture && app.records.len() == 2);
}

#[test]
fn a_complete_recording_of_either_source_counts() {
    // The native source has nothing to measure its first frame from.
    for (report, first_ms, intervals) in [
        (native(60., "complete"), None, "3000 present intervals, 1"),
        (
            console(60., "complete"),
            Some(20.),
            "3001 present intervals, 0",
        ),
    ] {
        let mut run = stream(20., 60.);
        run.frames[0].present_ms = first_ms;
        let (metrics, quality) = judge(&recorded(report, vec![run])).unwrap();
        assert_eq!(metrics.avg_fps, 50.);
        assert_eq!(
            quality,
            Quality {
                length_s: 60.,
                ended_early: false,
                bursts: false,
                basis: format!(
                    "Frames cover 60.0 of 60 s\n{intervals} unavailable\nNo trace events lost"
                ),
                notes: Vec::new(),
            }
        );
    }
}

#[test]
fn a_replay_has_no_report_and_is_judged_by_its_frames() {
    let replay = |seconds| Session {
        runs: vec![stream(20., seconds)],
        ..Default::default()
    };
    let (_, quality) = judge(&replay(60.)).unwrap();
    assert!(!quality.ended_early);
    // It does not claim to know anything about lost events.
    assert!(quality.basis.ends_with(" 0 unavailable"));
    assert_eq!(judge(&replay(5.)).unwrap_err(), "Frames cover 5.0 of 60 s.");
}

#[test]
fn five_of_sixty_seconds_never_count_whatever_ended_them() {
    let native_ends = [
        "stopped",
        "process exited",
        "frame limit",
        "trace session ended",
    ]
    .map(|end| (native(5., end), end));
    let console_ends = [
        "stopped",
        "process exited",
        "frame limit",
        "first frame too late",
        "process stopped presenting",
        "PresentMon exited",
        "output unusable",
    ]
    .map(|end| (console(5., end), end));
    for (report, end) in native_ends.into_iter().chain(console_ends) {
        assert_eq!(
            refusal(report, vec![stream(20., 5.)]),
            format!("Frames cover 5.0 of 60 s ({end}).")
        );
    }
}

#[test]
fn a_complete_window_does_not_vouch_for_the_stream_in_it() {
    // The native source reports its whole window, although the game was minimized after 5 s.
    assert_eq!(
        refusal(native(60., "complete"), vec![stream(20., 5.)]),
        "Frames cover 5.0 of 60 s."
    );
    // The game replaced its swap chain halfway, so neither stream is the whole run.
    let halves = vec![stream(20., 30.), between(20., 30., 60.)];
    assert_eq!(
        refusal(native(60., "complete"), halves),
        "Frames cover 30.0 of 60 s (one of 2 streams)."
    );
}

#[test]
fn an_end_shortly_before_the_requested_time_counts_and_shows() {
    let session = recorded(native(57., "stopped"), vec![stream(20., 57.)]);
    let (_, quality) = judge(&session).unwrap();
    assert!(quality.ended_early);
    let silent = recorded(native(60., "complete"), vec![stream(20., 54.1)]);
    assert!(judge(&silent).unwrap().1.ended_early);
    assert_eq!(quality.length_s, 57.);
    assert!(
        quality
            .basis
            .starts_with("Frames cover 57.0 of 60 s (stopped)\n")
    );
}

#[test]
fn short_slow_and_slightly_late_runs_count() {
    let counts = |seconds, run| {
        let session = recorded(native(60., "complete"), vec![run]);
        quality::inspect(&session, 0, Duration::from_secs(seconds)).is_ok()
    };
    // A single second at 62.5 and at 5 FPS. The window begins and ends between two frames.
    assert!(counts(1, between(16., 0.012, 0.988)));
    assert!(counts(1, between(200., 0.15, 0.95)));
    // One frame a second, and one every eight.
    assert!(counts(3, between(1000., 0.5, 2.5)));
    assert!(counts(20, between(8000., 0., 16.)));
    // A tenth of the time may be missing, but not more.
    assert!(counts(60, between(20., 6., 60.)));
    assert!(!counts(60, between(20., 7., 60.)));
    assert!(!counts(1, between(16., 0., 0.4)));
    // A low frame rate is no excuse for a short run.
    assert!(!counts(60, between(1000., 0., 5.)));
}

#[test]
fn a_freeze_that_no_frame_time_covers_disqualifies_a_run() {
    // PresentMon can leave it out. Five of 60 seconds are less than may be missing at the edges.
    let mut frozen = between(20., 0., 30.);
    frozen.frames.extend(between(20., 35., 60.).frames);
    assert_eq!(
        refusal(console(60., "complete"), vec![frozen.clone()]),
        "5.0 s are missing between the frames."
    );
    // As a frame of its own it is in the results.
    frozen.frames[1501].present_ms = Some(5000.);
    assert!(judge(&recorded(native(60., "complete"), vec![frozen])).is_ok());
}

#[test]
fn losses_disqualify_a_recording_of_full_length() {
    let lossy = |mut report: Value, losses: &[(&str, u32)]| {
        for (name, count) in losses {
            report[*name] = json!(count);
        }
        refusal(report, vec![stream(20., 60.)])
    };
    let native = |losses: &[(&str, u32)]| lossy(native(60., "complete"), losses);
    assert_eq!(
        native(&[("events_lost", 7), ("buffers_lost", 1)]),
        "Windows lost 7 trace events and 1 trace buffer."
    );
    assert_eq!(native(&[("events_lost", 1)]), "Windows lost 1 trace event.");
    assert_eq!(
        native(&[("buffers_lost", 3), ("loss_notices", 1)]),
        "Windows lost 3 trace buffers."
    );
    // The counters can stay at zero, and only the stream of events shows the gap.
    assert_eq!(
        native(&[("loss_notices", 2)]),
        "Windows reported a gap in the trace events."
    );
    assert_eq!(
        native(&[("returns_without_start", 31)]),
        "Present calls ended that nobody saw begin (31)."
    );
    assert_eq!(
        native(&[("returns_without_start", 2), ("events_lost", 7)]),
        "Windows lost 7 trace events."
    );
    assert_eq!(
        lossy(
            console(60., "complete"),
            &[("events_lost", 30), ("buffers_lost", 2)]
        ),
        "Windows lost 30 trace events and 2 trace buffers."
    );
}

#[test]
fn isolated_stray_returns_warn_without_excluding_an_entire_stream() {
    let mut report = native(60., "complete");
    report["returns_without_start"] = json!(30);
    let mut session = recorded(report, vec![stream(20., 60.)]);
    session
        .warnings
        .push("Present calls ended that nobody saw begin (30).".into());
    assert_eq!(judge(&session).unwrap().1.notes, session.warnings);
}

#[test]
fn mixed_runtimes_use_the_requested_streams_return_tracking() {
    let mut report = native(60., "complete");
    report["results"] = json!("recorded");
    report["source"] = json!("RustCapX (DXGI and D3D9 events)");
    report["return_tracking"] = json!({"DXGI":false, "D3D9":true});
    let mut run = stream(20., 60.);
    run.runtime = "DXGI".into();
    run.extras.insert("do_not_wait_presents".into(), json!(45));
    assert!(refusal(report.clone(), vec![run.clone()]).contains("nonblocking"));
    run.runtime = "D3D9".into();
    assert!(judge(&recorded(report.clone(), vec![run.clone()])).is_ok());
    run.extras.insert("not_visible_presents".into(), json!(31));
    assert!(refusal(report, vec![run]).contains("D3D9 marked"));
}

#[test]
fn hidden_and_unconfirmed_retry_frames_cannot_distort_a_series() {
    let mut report = native(60., "complete");
    let mut run = stream(20., 60.);
    run.extras.insert("not_visible_presents".into(), json!(31));
    assert!(refusal(report.clone(), vec![run.clone()]).contains("invisible"));
    run.extras.insert("not_visible_presents".into(), json!(30));
    assert!(judge(&recorded(report.clone(), vec![run.clone()])).is_ok());
    report["results"] = json!("unavailable");
    assert!(judge(&recorded(report.clone(), vec![run.clone()])).is_ok());
    run.extras.insert("do_not_wait_presents".into(), json!(50));
    assert!(refusal(report.clone(), vec![run.clone()]).contains("nonblocking"));
    report["results"] = json!("recorded");
    run.extras
        .insert("presents_without_result".into(), json!(30));
    assert!(judge(&recorded(report.clone(), vec![run.clone()])).is_ok());
    run.extras
        .insert("presents_without_result".into(), json!(31));
    assert!(refusal(report, vec![run]).contains("nonblocking"));
}

#[test]
fn every_reason_is_given() {
    let mut report = native(5., "process exited");
    report["events_lost"] = json!(7);
    assert_eq!(
        refusal(report, vec![stream(20., 5.)]),
        "Frames cover 5.0 of 60 s (process exited). Windows lost 7 trace events."
    );
}

/// PresentMon 2.6.1 has these messages. The capture quotes them and leaves the counters empty.
#[test]
fn presentmon_tells_its_losses_when_it_ended_its_session_itself() {
    let mut report = console(60., "complete");
    report["events_lost"] = Value::Null;
    report["buffers_lost"] = Value::Null;
    let told = |warning: &str| {
        let mut session = recorded(report.clone(), vec![stream(20., 60.)]);
        session.warnings.push(warning.to_owned());
        judge(&session).map(|(_, quality)| quality)
    };
    for (warning, reason) in [
        (
            "PresentMon: warning: 12 ETW events were lost.",
            "PresentMon: 12 ETW events were lost.",
        ),
        (
            "PresentMon: warning: 2 ETW buffers were lost.",
            "PresentMon: 2 ETW buffers were lost.",
        ),
        (
            "PresentMon: warning: 5 overflowed present events detected. This could be due to a \
             high-fps application. Consider increasing the present event circular buffer size to \
             a value larger than the default of 2048, e.g., --set_circular_buffer_size 4096.",
            "PresentMon: 5 overflowed present events detected.",
        ),
    ] {
        assert_eq!(told(warning).unwrap_err(), reason);
    }
    // An unknown count is no loss, and neither is any other message.
    for warning in [
        "PresentMon: warning: 0 ETW events were lost.",
        "PresentMon: warning: could not toggle scroll lock.",
        "OBS output stopped. The connection was lost",
    ] {
        let quality = told(warning).unwrap();
        assert_eq!(quality.notes, [warning]);
        let basis = "Losses of trace events were not counted";
        assert!(quality.basis.ends_with(basis));
    }
}

#[test]
fn unreadable_rows_count_once_they_outnumber_the_slowest_frames() {
    let counts = |seconds: u64, ms, unreadable: u32| {
        let mut report = console(60., "complete");
        report["rows_unreadable"] = json!(unreadable);
        let session = recorded(report, vec![stream(ms, seconds as f64)]);
        quality::inspect(&session, 0, Duration::from_secs(seconds)).map(|_| ())
    };
    // One second has 51 frames here. The row that PresentMon broke off does not matter.
    assert_eq!(counts(1, 20., 1), Ok(()));
    assert_eq!(
        counts(1, 20., 2),
        Err("2 of 53 rows could not be read.".to_owned())
    );
    // A minute has 601.
    assert_eq!(counts(60, 100., 6), Ok(()));
    assert_eq!(
        counts(60, 100., 7),
        Err("7 of 608 rows could not be read.".to_owned())
    );
}

#[test]
fn other_warnings_are_notes_beside_a_run_that_counts() {
    let mut session = recorded(
        console(60., "complete"),
        vec![stream(20., 60.), stream(50., 60.)],
    );
    let notes = [
        "PresentMon wrote 2 rows after a later one. The frames were sorted.",
        "PresentMon also wrote 1 row of other processes, left out here.",
        "The process presented with 2 swap chains, each a run of its own.",
        "PresentMon: warning: ignoring --multi_csv due to --output_stdout.",
        "Sensor sampling returned no readings.",
    ];
    session.warnings = notes.map(String::from).to_vec();
    // This one is about the other stream.
    session.warnings.push("Run 2: DXGI refused calls.".into());
    let (_, quality) = judge(&session).unwrap();
    assert_eq!(quality.notes, notes);
    assert!(
        quality
            .basis
            .starts_with("Frames cover 60.0 of 60 s (one of 2 streams)\n")
    );
}

#[test]
fn bursts_are_mentioned_and_do_not_disqualify_a_run() {
    let mut run = stream(10., 60.);
    for (i, frame) in run.frames.iter_mut().enumerate() {
        frame.present_ms = Some(if i % 2 == 0 { 19.9 } else { 0.1 });
    }
    let (_, quality) = judge(&recorded(native(60., "complete"), vec![run])).unwrap();
    assert!(quality.bursts);
}

#[test]
fn the_panel_says_what_a_run_rests_on_and_which_ones_do_not_count() {
    let mut app = Desktop::default();
    app.series.enabled = true;
    let mut noted = recorded(
        native(57., "stopped"),
        vec![stream(20., 57.), stream(50., 57.)],
    );
    noted.warnings = vec![
        "Run 1: Frames were not visible.".into(),
        "Run 2: Frames were not visible.".into(),
        "The process presented with 2 swap chains, each a run of its own.".into(),
    ];
    let cut = recorded(native(5., "process exited"), vec![stream(20., 5.)]);
    for data in [noted, cut] {
        app.insert(data, None, false, true);
        app.queue_series(minute());
        settle(&mut app);
    }

    let mut test = gpui::TestAppContext::builder().with_seed(0).build();
    use gpui::AppContext;
    let desktop = test.new(|_| app);
    for replaying in [false, true] {
        desktop.update(&mut test, |app, cx| {
            use crate::desktop::ui::{Palette, begin_frame};
            begin_frame(Palette::new(app.prefs.appearance), cx);
            if replaying {
                app.prefs.source = Source::Replay;
                app.toggle_capture();
                app.advance_capture();
            }
            let _ = app.capture_page(cx);
            assert_eq!(app.series.progress(), "1 of 3 runs");
            let quality = &app.series.rows[0].quality;
            assert_eq!(quality.length_s, 57.);
            assert_eq!(quality.notes.len(), 2);
            let (_, exclusions) = app.series.listed_exclusions();
            assert_eq!(
                exclusions[0].reason,
                "Frames cover 5.0 of 60 s (process exited)."
            );
            assert_eq!(app.live.busy(), replaying);
        });
    }
    desktop.update(&mut test, |app, _| app.live.stop());
    test.quit();
    test.run_until_parked();
}

#[test]
fn many_failed_attempts_do_not_fill_the_panel() {
    let mut app = Desktop::default();
    app.select_page(Page::Capture);
    app.series.enabled = true;
    let selection = app.current;
    app.series.left_out = (1..=5)
        .map(|n| LeftOut {
            selection,
            reason: format!("Reason {n}."),
        })
        .collect();
    let (earlier, shown) = app.series.listed_exclusions();
    assert_eq!(earlier, 2);
    assert_eq!(
        shown
            .iter()
            .map(|run| run.reason.as_str())
            .collect::<Vec<_>>(),
        ["Reason 3.", "Reason 4.", "Reason 5."]
    );
}

/// The reports are read by name. If a source renamed an entry, its lossy runs would count again
/// without a word.
#[test]
fn both_sources_still_report_under_the_names_that_are_read() {
    let native = include_str!("../../native_capture/timeline.rs");
    let console = include_str!("../../capture.rs");
    let has = |source: &str, name: &str| source.contains(&format!("\"{name}\""));
    for name in ["capture", "end", "complete", "events_lost", "buffers_lost"] {
        assert!(has(native, name) && has(console, name), "{name}");
    }
    for name in ["loss_notices", "returns_without_start"] {
        assert!(has(native, name), "{name}");
    }
    for name in ["rows_unreadable", "PresentMon: {message}"] {
        assert!(has(console, name), "{name}");
    }
}
