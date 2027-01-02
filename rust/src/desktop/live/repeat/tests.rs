//! Advance only synthetic replay clocks. No OS targets, folder probes or saves.
use super::*;
use crate::desktop::{records::Completed, series::Series};
use crate::game_media::PATIENCE;
use std::sync::mpsc;

fn series() -> Desktop {
    let mut app = Desktop::default();
    app.series = Series::automatic_example(false);
    app.prefs.source = Source::Replay;
    app.prefs.duration_s = 3;
    app.prefs.delay_s = 20;
    app.toggle_capture();
    app
}

fn start(app: &mut Desktop) {
    app.live.countdown.as_mut().unwrap().0 = Instant::now();
    app.advance_capture();
    assert!(app.live.active.is_some());
}

fn finish(app: &mut Desktop) {
    app.live.active.as_mut().unwrap().began = Instant::now() - Duration::from_secs(4);
    app.advance_capture();
    assert!(app.jobs.busy() && app.live.busy() && app.live.countdown.is_none());
}

fn settle(app: &mut Desktop) {
    let until = Instant::now() + PATIENCE;
    while app.jobs.busy() {
        if let Some(completed) = app.jobs.poll() {
            app.dispatch(completed);
        }
        assert!(Instant::now() < until);
        std::thread::park_timeout(Duration::from_millis(1));
    }
    app.advance_capture();
}

// Start at review of the last recording. Supply the archive completion by
// hand and use the real measurement queue without opening a live backend.
fn final_review() -> (Desktop, mpsc::Sender<Result<Completed>>) {
    let mut app = Desktop::default();
    app.series = Series::automatic_example(true);
    app.prefs.source = Source::Native;
    app.prefs.recordings = "expected".into();
    app.prefs.duration_s = 3;
    app.live.pid = "4711".into();
    let plan = app.live.options(&app.prefs, 4711);
    let setup = plan.setup(Some(false));
    let mut run = example().runs.remove(0);
    run.id.pid = plan.pid;
    run.frames.retain(|frame| frame.time_s <= 3.);
    let mut data = Session {
        runs: vec![run],
        ..Default::default()
    };
    data.metadata.insert(
        "capture".into(),
        serde_json::json!({"end": "complete", "pid": plan.pid}),
    );
    for n in 1..=2 {
        app.insert(
            data.clone(),
            Some(format!("expected/{n}.json").into()),
            false,
            false,
        );
        app.queue_series(setup.clone());
        settle(&mut app);
    }
    app.live.repeat = Some(Repeat {
        budget: app.series.repetitions().unwrap(),
        hud: app.live.hud,
        auto_target: app.prefs.auto_target,
        delay_s: app.prefs.delay_s,
        pinned: false,
        foreground: false,
        review: None,
        #[cfg(windows)]
        process: None,
        options: plan.clone(),
        plan,
    });
    let id = app.insert(data, None, true, false);
    let write = app.jobs.hold_save(id);
    app.queue_series(setup);
    (app, write)
}

fn dispatch_one(app: &mut Desktop) {
    let until = Instant::now() + PATIENCE;
    loop {
        if let Some(completed) = app.jobs.poll() {
            app.dispatch(completed);
            app.advance_capture();
            return;
        }
        assert!(Instant::now() < until);
        std::thread::park_timeout(Duration::from_millis(1));
    }
}

#[test]
fn final_review_waits_for_both_results_in_either_order_before_combining_once() {
    for save_first in [true, false] {
        let (mut app, write) = final_review();
        let id = app.current.record;
        let saved = || {
            write
                .send(Ok(Completed::Saved(id, "expected/3.json".into())))
                .unwrap()
        };
        if save_first {
            saved();
        }
        dispatch_one(&mut app);
        assert_eq!(app.jobs.measuring(id), save_first);
        assert_eq!(app.jobs.saving(id), !save_first);
        app.advance_capture();
        assert!(app.live.busy() && app.live.status().contains("Checking run 3/3"));
        assert_eq!(app.series.history(None).len(), 2);
        assert!(!app.jobs.editing() && app.live.countdown.is_none());
        if !save_first {
            saved();
        }
        dispatch_one(&mut app);
        assert!(!app.live.busy() && app.jobs.editing());
        assert_eq!(app.series.history(None).len(), 3);
        settle(&mut app);
        assert_eq!(app.records.len(), 5);
        assert_eq!(app.selected().data.runs.len(), 3);
    }
}

#[test]
fn a_failed_final_save_never_consumes_the_last_slot_or_combines() {
    for save_first in [true, false] {
        let (mut app, write) = final_review();
        let id = app.current.record;
        if !save_first {
            dispatch_one(&mut app);
        }
        write.send(Err(anyhow::anyhow!("Save failed"))).unwrap();
        dispatch_one(&mut app);
        assert_eq!(app.notice.as_ref().unwrap().text, "Save failed");
        if save_first {
            assert!(app.live.busy());
            // Even a later success for a different record may replace the notice.
            app.dispatch(Ok(Completed::Saved(2, "expected/copy.json".into())));
            dispatch_one(&mut app);
        }
        assert!(!app.live.busy() && !app.jobs.busy());
        assert!(app.find(id).unwrap().unsaved);
        assert_eq!(app.series.repetitions().unwrap().completed, 2);
        assert_eq!(app.records.len(), 4);
    }
}

#[test]
fn retrying_a_save_while_the_measurement_is_pending_does_not_revive_a_failed_run() {
    let (mut app, write) = final_review();
    let id = app.current.record;
    write.send(Err(anyhow::anyhow!("Save failed"))).unwrap();
    dispatch_one(&mut app);
    app.dispatch(Ok(Completed::Saved(id, "expected/retry.json".into())));
    dispatch_one(&mut app);
    assert!(!app.find(id).unwrap().unsaved);
    assert!(!app.live.busy() && !app.jobs.busy());
    assert_eq!(app.series.repetitions().unwrap().completed, 2);
}

#[test]
fn stopping_after_measurement_discards_the_review_even_if_the_archive_succeeds() {
    let (mut app, write) = final_review();
    dispatch_one(&mut app);
    app.capture_shortcut();
    let id = app.current.record;
    write
        .send(Ok(Completed::Saved(id, "expected/3.json".into())))
        .unwrap();
    dispatch_one(&mut app);
    assert!(!app.live.busy() && !app.jobs.busy());
    assert_eq!(app.series.repetitions().unwrap().completed, 2);
    assert!(!app.find(id).unwrap().unsaved);
}

#[test]
fn a_live_result_must_be_complete_and_saved_for_this_record_and_process() {
    use serde_json::json;
    use std::sync::Arc;

    let live = Live::default();
    let prefs = Preferences {
        source: Source::Native,
        recordings: "expected".into(),
        ..Default::default()
    };
    let plan = live.options(&prefs, 4711);
    let selection = Selection { record: 8, run: 0 };
    let mut record = Record {
        id: 8,
        path: None,
        example: false,
        unsaved: true,
        prior_version: false,
        data: Arc::new(Session {
            runs: vec![Run::default()],
            ..Default::default()
        }),
    };
    assert!(saved(&plan, &record, selection).is_err());
    let data = Arc::make_mut(&mut record.data);
    data.metadata
        .insert("capture".into(), json!({"end": "complete", "pid": 4711}));
    data.runs[0].id.pid = 4711;
    assert!(saved(&plan, &record, selection).is_err());
    record.unsaved = false;
    record.path = Some("elsewhere/run.json".into());
    assert!(saved(&plan, &record, selection).is_err());
    record.path = Some("expected/run.json".into());
    saved(&plan, &record, selection).unwrap();
    assert!(saved(&plan, &record, Selection { record: 9, run: 0 }).is_err());
    for (pid, report_pid, end) in [
        (4712, 4711, "complete"),
        (4711, 4712, "complete"),
        (4711, 4711, "process exited"),
        (4711, 4711, "stopped"),
    ] {
        let data = Arc::make_mut(&mut record.data);
        data.runs[0].id.pid = pid;
        data.metadata
            .insert("capture".into(), json!({"end": end, "pid": report_pid}));
        assert!(saved(&plan, &record, selection).is_err());
    }
}

#[test]
fn the_final_start_gate_rejects_a_different_pid_or_plan() {
    let app = series();
    let repeat = app.live.repeat.as_ref().unwrap();
    let mut changed = repeat.plan.clone();
    changed.pid = 4711;
    assert!(repeat.check_start(&changed).is_err());
    changed = repeat.plan.clone();
    changed.sensors = Sampling::selected(500, true, false, false);
    assert!(repeat.check_start(&changed).is_err());
}

#[test]
fn a_monitor_start_never_arms_repetitions() {
    let mut app = series();
    app.live.stop();
    app.live.monitor_only = true;
    app.prefs.source = Source::Native;
    app.live.pid = "100001".into();
    app.toggle_capture();
    assert!(app.live.monitoring() && app.live.repeat.is_none());
    assert!(app.live.folder_check.is_none());
    app.live.stop();
}

#[test]
fn one_start_checks_each_replay_then_pauses_and_stops_at_the_limit() {
    let mut app = series();
    for run in 1..=3 {
        assert!(app.live.status().contains(&format!("Run {run}/3 in ")));
        let (deadline, plan) = app.live.countdown.as_ref().unwrap();
        let delay = if run == 1 { 20 } else { 7 };
        let left = deadline.saturating_duration_since(Instant::now());
        assert!((delay - 1..=delay).contains(&left.as_secs()));
        assert!(!plan.saves() && app.live.folder_check.is_none());
        start(&mut app);
        finish(&mut app);
        app.advance_capture();
        assert!(app.live.busy());
        assert!(app.live.status().contains("Checking run"));
        settle(&mut app);
        assert_eq!(app.series.history(None).len(), run);
        assert_eq!(app.records.len(), run + 1);
    }
    assert!(!app.live.busy() && !app.jobs.busy());
    assert!(
        app.records
            .iter()
            .all(|r| r.example && !r.unsaved && r.path.is_none())
    );
}

#[test]
fn stop_during_capture_review_or_pause_never_rearms_on_a_late_result() {
    for stage in 0..=2 {
        let mut app = series();
        start(&mut app);
        if stage > 0 {
            finish(&mut app);
        }
        if stage == 2 {
            settle(&mut app);
            assert!(app.live.countdown.is_some());
        }
        app.capture_shortcut();
        app.advance_capture();
        settle(&mut app);
        assert!(!app.live.busy() && app.live.repeat.is_none());
        assert_eq!(app.records.len(), 2);
        assert_eq!(app.series.history(None).len(), usize::from(stage == 2));
    }
}

#[test]
fn changed_options_close_and_reset_cancel_before_a_due_countdown() {
    let changes: [fn(&mut Desktop); 8] = [
        |a| a.prefs.source = Source::Native,
        |a| a.prefs.duration_s += 1,
        |a| a.prefs.recordings.push("other"),
        |a| a.live.hud = true,
        |a| a.confirm_close = true,
        |a| a.allow_close = true,
        |a| a.series = Series::default(),
        |a| a.live.countdown.as_mut().unwrap().0 -= Duration::from_secs(30),
    ];
    for change in changes {
        let mut app = series();
        start(&mut app);
        finish(&mut app);
        settle(&mut app);
        app.live.countdown.as_mut().unwrap().0 = Instant::now();
        change(&mut app);
        app.advance_capture();
        assert!(!app.live.busy() && app.live.folder_check.is_none());
        assert!(app.notice.as_ref().unwrap().error);
    }
}

#[test]
fn unrelated_background_errors_and_writes_do_not_interrupt_a_valid_run() {
    let mut app = series();
    start(&mut app);
    finish(&mut app);
    let _other_write = app.jobs.hold_save(1);
    app.dispatch(Err(anyhow::anyhow!("Failed to import a different record")));
    app.advance_capture();
    dispatch_one(&mut app);
    assert!(app.live.countdown.is_some() && app.jobs.writing());
    assert_eq!(app.series.history(None).len(), 1);
    assert_eq!(
        app.notice.as_ref().unwrap().text,
        "Failed to import a different record"
    );
}

#[test]
fn rejected_measurements_and_closed_records_end_the_sequence() {
    for closed in [true, false] {
        let mut app = series();
        start(&mut app);
        if !closed {
            let Backend::Replay(run) = &mut app.live.active.as_mut().unwrap().backend else {
                unreachable!()
            };
            run.frames.truncate(5);
        }
        finish(&mut app);
        if closed {
            app.records.pop();
            app.current.record = 1;
        }
        app.advance_capture();
        settle(&mut app);
        assert!(!app.live.busy() && app.notice.as_ref().unwrap().error);
        assert!(app.series.history(None).is_empty());
    }
}

#[test]
fn an_older_error_does_not_hide_why_the_series_stopped() {
    let mut app = series();
    app.fail(anyhow::anyhow!("Game shortcut unavailable")); // stays until it is dismissed
    app.live.hud = true; // the overlay key during the countdown stops the series
    app.advance_capture();
    assert!(!app.live.busy());
    let text = &app.notice.as_ref().unwrap().text;
    assert!(text.contains("Automatic repetitions stopped"), "{text}");
    assert!(text.contains("options changed"), "{text}");
    let alert = app.live.alert.as_ref().unwrap();
    assert!(alert.title == "Series stopped" && alert.reason.contains("options changed"));
}

#[test]
fn a_failed_save_stays_in_the_notice_and_the_panel_keeps_the_reason() {
    let (mut app, write) = final_review();
    dispatch_one(&mut app);
    write.send(Err(anyhow::anyhow!("Save failed"))).unwrap();
    dispatch_one(&mut app);
    assert!(!app.live.busy());
    assert_eq!(app.notice.as_ref().unwrap().text, "Save failed");
    assert_eq!(
        app.series.note(),
        "Automatic repetitions stopped. The recording was not saved."
    );
    // The next start has nothing to do with it any more.
    app.prefs.source = Source::Replay;
    app.toggle_capture();
    assert!(app.live.repeat.is_some() && app.series.note().is_empty());
    app.live.stop();
}

/// A monitor of the game shortcut over a replay. The process has to exist for a series.
fn monitored(path: &Path) -> Desktop {
    let mut app = Desktop::default();
    app.series = Series::automatic_example(false);
    app.prefs.recordings = path.to_owned();
    app.prefs.delay_s = 20;
    let mut plan = app.live.options(&app.prefs, std::process::id());
    plan.monitor_only = true;
    plan.source = Source::Replay;
    app.live.begin(plan).unwrap();
    app.live.active.as_mut().unwrap().plan.source = Source::Native;
    app
}

#[test]
fn a_recording_behind_a_monitor_starts_the_automatic_series() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = monitored(temp.path());
    app.record_monitor();
    app.advance_capture();
    assert!(app.live.countdown.is_some() && app.live.repeat.is_some());
    // The form names no process, and what it shows has not changed since.
    for _ in 0..3 {
        app.advance_capture();
    }
    assert!(app.live.status().starts_with("Run 1/3 in "));
    assert!(!app.live.repeat.as_ref().unwrap().foreground);
    let (_, plan) = app.live.countdown.as_ref().unwrap();
    let repeat = app.live.repeat.as_ref().unwrap();
    repeat.check_start(plan).unwrap();
    assert!(plan.saves() && plan.pid == std::process::id());
    app.prefs.duration_s += 1;
    app.advance_capture();
    assert!(!app.live.busy() && app.series.note().contains("options changed"));
}

#[test]
fn a_series_behind_a_monitor_needs_its_process() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = monitored(temp.path());
    // No process has an odd ID.
    app.live.active.as_mut().unwrap().plan.pid = u32::MAX;
    app.record_monitor();
    assert!(app.live.can_record_monitor() && !app.live.switching());
    assert!(app.notice.as_ref().unwrap().error);
    assert_eq!(app.live.alert.as_ref().unwrap().title, "Not recording");
}
