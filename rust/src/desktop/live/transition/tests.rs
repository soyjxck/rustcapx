use super::*;
use crate::game_media::PATIENCE;

fn target(pid: u32) -> Result<platform::Target> {
    Ok(platform::Target {
        pid,
        name: "test.exe".into(),
        title: String::new(),
    })
}

fn monitoring() -> Desktop {
    let mut app = Desktop::default();
    app.prefs.source = Source::Native;
    app.prefs.delay_s = 60;
    app.prefs.auto_target = true;
    app.live.monitor_only = true;
    app.live.pid = "40001".into();
    app
}

#[test]
fn shortcut_pins_once_and_never_resolves_on_stop() {
    let mut app = monitoring();
    app.shortcut_with(|| target(40002));
    let (_, plan) = app.live.countdown.as_ref().unwrap();
    assert_eq!(plan.pid, 40002);
    assert_eq!(app.live.pid, "40001", "keep the manual selection");
    assert!(plan.monitor_only && plan.permits_hud());
    app.shortcut_with(|| panic!("should stop even after focus changes"));
    assert!(!app.live.busy());
    assert!(app.live.folder_check.is_none());
}

#[test]
fn foreground_error_or_self_never_falls_back_to_the_previous_pid() {
    let mut app = monitoring();
    app.shortcut_with(|| anyhow::bail!("no window"));
    assert!(app.notice.as_ref().unwrap().error);
    assert!(!app.live.busy());
    app.shortcut_with(|| target(std::process::id()));
    assert!(!app.live.busy());
    // A manual capture is independent of the foreground shortcut.
    assert_eq!(app.live.pid, "40001");
    app.toggle_capture();
    assert_eq!(app.live.countdown.as_ref().unwrap().1.pid, 40001);
    app.live.stop();
}

#[test]
fn replay_has_no_foreground_io_sounds_or_hardware_snapshot() {
    let mut app = monitoring();
    app.prefs.source = Source::Replay;
    app.prefs.capture_sounds = true;
    app.prefs.attach_system = true;
    app.shortcut_with(|| panic!("replay must stay offline"));
    let (_, plan) = app.live.countdown.as_ref().unwrap();
    assert!(plan.permits_hud() && !plan.saves() && !plan.sounds && !plan.attach_system);
    assert!(app.live.folder_check.is_none());
}

// Simulate the end of a live preview with our deterministic in-process replay.
// No test here starts a trace, waits on audio, or launches another process.
fn active_monitor(path: &Path) -> Desktop {
    let mut app = monitoring();
    app.prefs.duration_s = 30;
    app.prefs.recordings = path.to_owned();
    app.live.hud = true;
    let plan = app.live.plan(&app.prefs).unwrap();
    app.prefs.source = Source::Replay;
    app.live.begin(app.live.plan(&app.prefs).unwrap()).unwrap();
    let active = app.live.active.as_mut().unwrap();
    active.plan = plan;
    active.began = Instant::now() - Duration::from_millis(200);
    app.prefs.source = Source::Native;
    assert!(app.live.show_hud());
    app
}

#[test]
fn monitoring_stops_without_writing_or_starting_a_recording_by_default() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = active_monitor(temp.path());
    app.shortcut_with(|| panic!());
    app.advance_capture();
    assert!(!app.live.busy() && app.live.handoff.is_none() && app.live.folder_check.is_none());
    assert!(!app.jobs.busy());
    assert_eq!(temp.path().read_dir().unwrap().count(), 0);
}

#[test]
fn opt_in_shortcut_starts_a_fresh_recording_only_after_the_monitor_ends() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = active_monitor(temp.path());
    app.live.record_from_monitor = true;
    app.live.pid = "40002".into();
    app.prefs.recordings = temp.path().join("changed");
    app.shortcut_with(|| panic!("must keep monitoring target"));
    assert!(app.live.active.as_ref().unwrap().stopping);
    assert!(app.live.countdown.is_none() && app.live.folder_check.is_none());
    app.advance_capture();
    assert!(!app.jobs.busy() && app.live.active.is_none());
    let (_, plan) = app.live.countdown.as_ref().unwrap();
    assert_eq!(plan.pid, 40001);
    assert_eq!(plan.directory, temp.path());
    assert_eq!(plan.duration, Duration::from_secs(30));
    assert!(plan.saves() && !plan.permits_hud());
    assert!(!app.live.record_from_monitor && !app.live.monitor_only);
    let until = Instant::now() + PATIENCE;
    while !app.live.folder_ready().unwrap() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    app.live.stop();
    assert_eq!(temp.path().read_dir().unwrap().count(), 0);
}

#[test]
fn second_press_or_modal_dialog_cancels_transition_without_rearming() {
    for modal in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let mut app = active_monitor(temp.path());
        app.record_monitor();
        if modal {
            app.confirm_close = true;
        } else {
            app.shortcut_with(|| panic!());
        }
        app.advance_capture();
        assert!(app.live.handoff.is_none() && !app.live.busy());
        assert!(!app.jobs.busy() && app.live.folder_check.is_none());
        assert_eq!(temp.path().read_dir().unwrap().count(), 0);
    }
}

#[test]
fn distinguish_hud_off_from_changing_it_during_a_measurement() {
    for allowed in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let mut app = active_monitor(temp.path());
        let live = &mut app.live;
        let active = live.active.as_mut().unwrap();
        active.plan.monitor_only = false;
        active.plan.allow_hud = allowed;
        active.hud_requested = Some(allowed);
        live.hud = false;
        assert!(live.poll().unwrap().is_none());
        live.stop();
        let done = live.poll().unwrap().unwrap();
        assert_eq!(
            done.setup.hud_requested,
            if allowed { None } else { Some(false) }
        );
        assert_eq!(
            done.data.metadata["rustcapx_desktop"]["hud_requested"],
            if allowed { "changed" } else { "off" }
        );
        assert_eq!(
            done.data.metadata["rustcapx_desktop"]["obs_requested"],
            false
        );
    }
}

#[test]
fn minimized_preview_sleeps_but_the_hud_and_stop_still_work() {
    let mut live = Live::default();
    let prefs = Preferences {
        source: Source::Replay,
        duration_s: 30,
        ..Default::default()
    };
    live.begin(live.plan(&prefs).unwrap()).unwrap();
    live.active.as_mut().unwrap().began = Instant::now() - Duration::from_secs(2);
    live.minimized = true;
    assert!(live.poll().unwrap().is_none());
    assert!(live.active.as_ref().unwrap().last_preview.is_none());
    live.hud = true;
    assert!(live.poll().unwrap().is_none());
    assert!(live.readout.fps.is_some());
    live.hud = false;
    live.stop();
    let done = live.poll().unwrap().unwrap();
    assert!(done.simulated && !done.data.runs[0].frames.is_empty());
    assert!(!live.busy() && !live.show_hud());
}

#[test]
fn recording_hud_preference_is_frozen_at_start() {
    let mut app = monitoring();
    app.live.monitor_only = false;
    let plan = app.live.plan(&app.prefs).unwrap();
    assert!(!plan.permits_hud());
    app.prefs.show_hud_recording = true;
    assert!(app.live.plan(&app.prefs).unwrap().permits_hud());
    assert!(!plan.permits_hud());
}

#[test]
fn hardware_enrichment_preserves_the_recording_and_provenance() {
    let mut data = Session {
        gpu: "selected".into(),
        ..Default::default()
    };
    data.metadata.insert("capture".into(), "measured".into());
    let mut extra = Session {
        gpu: "other".into(),
        cpu: "cpu".into(),
        ..Default::default()
    };
    extra.metadata.insert("capture".into(), "override".into());
    extra.metadata.insert("system".into(), "info".into());
    extra.warnings.push("missing field".into());
    attach(&mut data, extra);
    assert_eq!(data.gpu, "selected");
    assert_eq!(data.cpu, "cpu");
    assert_eq!(data.metadata["capture"], "measured");
    assert_eq!(data.metadata["system"], "info");
    assert_eq!(data.warnings, ["missing field"]);
}

/// The title of the message in the game, and how often the failure cue played for it.
fn told(app: &mut Desktop) -> (Option<&'static str>, usize) {
    let failures = alert::PLAYED.take();
    assert!(failures.iter().all(|cue| matches!(cue, Cue::Failed)));
    (
        app.live.alert.take().map(|alert| alert.title),
        failures.len(),
    )
}

fn finish_folder_check(app: &mut Desktop) {
    let until = Instant::now() + PATIENCE;
    while app
        .live
        .folder_check
        .as_ref()
        .is_some_and(|(_, job)| !job.is_finished())
    {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_monitor_without_frames_still_hands_over_to_the_recording() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = active_monitor(temp.path());
    let Backend::Replay(run) = &mut app.live.active.as_mut().unwrap().backend else {
        unreachable!()
    };
    run.frames.clear(); // the game is still loading, so there was no Present so far
    app.live.record_from_monitor = true;
    app.shortcut_with(|| panic!("must keep the monitored process"));
    assert!(app.live.switching());
    app.advance_capture();
    let (_, plan) = app.live.countdown.as_ref().expect("the recording is armed");
    assert!(plan.saves() && plan.pid == 40001 && plan.source == Source::Native);
    assert!(app.notice.is_none());
    assert_eq!(told(&mut app), (None, 0));
    app.live.stop();
}

#[test]
fn every_press_that_starts_no_recording_says_so_in_the_game() {
    let temp = tempfile::tempdir().unwrap();
    let monitor = |record| {
        let mut app = active_monitor(temp.path());
        app.prefs.capture_sounds = true;
        app.live.record_from_monitor = record;
        app
    };
    let press = |app: &mut Desktop| app.shortcut_with(|| panic!("keep the process"));

    // Without the switch for it, the key ends the monitor and its HUD.
    let mut app = monitor(false);
    press(&mut app);
    assert_eq!(told(&mut app), (Some("Monitoring stopped"), 1));

    // Until the last trace has been drained, nothing can start.
    press(&mut app);
    assert_eq!(told(&mut app), (Some("Not recording"), 1));
    app.advance_capture();
    assert!(!app.live.busy());

    // A second press cancels the recording that waits for the end of the monitor.
    let mut app = monitor(true);
    press(&mut app);
    assert_eq!(told(&mut app), (None, 0));
    press(&mut app);
    assert_eq!(told(&mut app), (Some("Recording cancelled"), 1));
    app.advance_capture();
    assert!(!app.live.busy());

    // So does one during the start delay.
    let mut app = monitor(true);
    press(&mut app);
    app.advance_capture();
    assert!(app.live.countdown.is_some());
    press(&mut app);
    assert_eq!(told(&mut app), (Some("Recording cancelled"), 1));
    assert!(!app.live.busy());

    // A dialog in RustCapX blocks the start, but not the monitor.
    let mut app = monitor(true);
    app.confirm_close = true;
    app.global_action(platform::Action::Capture, true);
    assert_eq!(told(&mut app), (Some("Not recording"), 1));
    assert!(app.live.can_record_monitor() && app.live.show_hud());
    app.live.stop();
    app.advance_capture();
    app.global_action(platform::Action::Capture, true);
    assert_eq!(told(&mut app), (Some("Not recording"), 1));
    assert!(app.notice.as_ref().unwrap().text.contains("dialog"));

    // A monitor that has not begun yet can be called off as well.
    let mut app = monitoring();
    app.prefs.capture_sounds = true;
    app.shortcut_with(|| target(40002));
    assert!(app.live.countdown.is_some() && app.live.alert.is_none());
    press(&mut app);
    assert_eq!(told(&mut app), (Some("Monitoring stopped"), 1));

    // A dialog opened between the press and the end of the monitor.
    let mut app = monitor(true);
    press(&mut app);
    app.confirm_close = true;
    app.advance_capture();
    assert_eq!(told(&mut app), (Some("Not recording"), 1));
    assert!(!app.live.busy());

    // No window in front.
    let mut app = monitoring();
    app.prefs.capture_sounds = true;
    app.live.monitor_only = false;
    app.shortcut_with(|| anyhow::bail!("Focus the game window"));
    assert_eq!(
        app.live.alert.as_ref().unwrap().reason,
        "Focus the game window"
    );
    assert_eq!(told(&mut app), (Some("Not recording"), 1));
}

#[test]
fn a_press_that_ends_a_recording_is_no_failure() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = active_monitor(temp.path());
    app.live.active.as_mut().unwrap().plan.monitor_only = false;
    for modal in [false, true] {
        app.live.active.as_mut().unwrap().stopping = false;
        app.global_action(platform::Action::Capture, modal);
        assert!(app.live.active.as_ref().unwrap().stopping);
        assert_eq!(told(&mut app), (None, 0));
    }
}

#[test]
fn a_failed_start_behind_a_monitor_plays_the_cue_of_the_recording() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("occupied");
    std::fs::write(&file, b"keep").unwrap();
    let mut app = active_monitor(&file);
    assert!(!app.live.active.as_ref().unwrap().plan.sounds);
    app.prefs.capture_sounds = true;
    app.live.record_from_monitor = true;
    app.shortcut_with(|| panic!());
    app.advance_capture();
    finish_folder_check(&mut app);
    app.advance_capture();
    assert!(!app.live.busy());
    let reason = app.live.alert.as_ref().unwrap().reason.clone();
    assert_eq!(told(&mut app), (Some("Not recording"), 1));
    assert_eq!(app.notice.as_ref().unwrap().text, reason);
}

#[test]
fn a_recording_without_frames_says_so_once_and_falls_silent_when_they_arrive() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = active_monitor(temp.path());
    let active = app.live.active.as_mut().unwrap();
    active.plan.monitor_only = false;
    active.plan.sounds = true;
    let Backend::Replay(run) = &mut active.backend else {
        unreachable!()
    };
    let frames = std::mem::take(&mut run.frames);
    app.advance_capture();
    assert_eq!(told(&mut app), (None, 0));
    app.live.active.as_mut().unwrap().began = Instant::now() - Duration::from_secs(5);
    app.advance_capture();
    assert!(app.live.alert.is_some());
    app.advance_capture();
    assert_eq!(alert::PLAYED.take().len(), 1);
    let Backend::Replay(run) = &mut app.live.active.as_mut().unwrap().backend else {
        unreachable!()
    };
    run.frames = frames;
    app.advance_capture();
    assert!(app.live.alert.is_none() && app.live.recording());
}

#[test]
fn a_recording_that_cannot_be_written_is_reported_in_the_game() {
    let mut app = Desktop::default();
    for saved in [true, false] {
        let id = app.insert(example(), None, true, false);
        app.live.saving = Some(id);
        let write = app.jobs.hold_save(id);
        app.advance_capture();
        assert_eq!(told(&mut app), (None, 0));
        let result = if saved {
            Ok(crate::desktop::records::Completed::Saved(
                id,
                "saved.json".into(),
            ))
        } else {
            Err(anyhow::anyhow!("The disk is full"))
        };
        write.send(result).unwrap();
        let done = app.jobs.poll().unwrap();
        app.dispatch(done);
        app.advance_capture();
        let reason = app.live.alert.as_ref().map(|alert| alert.reason.clone());
        assert_eq!(reason.as_deref(), (!saved).then_some("The disk is full"));
        app.live.alert = None;
    }
}

#[test]
fn messages_end_by_themselves_or_with_the_next_recording() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = active_monitor(temp.path());
    app.refuse_capture("Close the open dialog in RustCapX first.");
    app.advance_capture();
    assert!(app.live.alert.is_some());
    app.live.record_from_monitor = true;
    app.shortcut_with(|| panic!());
    app.advance_capture();
    assert!(app.live.countdown.is_some() && app.live.alert.is_none());
    app.live.stop();
    app.refuse_capture("Close the open dialog in RustCapX first.");
    app.live.alert.as_mut().unwrap().since -= Duration::from_secs(9);
    app.advance_capture();
    assert!(app.live.alert.is_none());
}

#[test]
fn a_message_waits_until_the_frames_of_a_recording_are_measured() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = active_monitor(temp.path());
    app.live.active.as_mut().unwrap().plan.monitor_only = false;
    app.advance_capture(); // frames have arrived
    app.tell_player(
        "Series stopped",
        "The target or recording options changed.",
        false,
    );
    app.live.alert.as_mut().unwrap().since -= Duration::from_secs(60);
    app.advance_capture();
    assert!(app.live.alert.as_ref().unwrap().since.elapsed() < Duration::from_secs(9));
    // The user wants to see the overlay during recordings, or it is over.
    for over in [false, true] {
        let active = app.live.active.as_mut().unwrap();
        active.plan.allow_hud = !over;
        active.stopping = over;
        app.tell_player("Series stopped", "", false);
        app.live.alert.as_mut().unwrap().since -= Duration::from_secs(60);
        app.advance_alert();
        assert!(app.live.alert.is_none());
    }
}

#[test]
fn the_hud_of_a_monitor_shows_the_runs_completed_so_far() {
    use crate::model::Frame;
    let temp = tempfile::tempdir().unwrap();
    let mut app = active_monitor(temp.path());
    app.series = crate::desktop::series::Series::automatic_example(false);
    let mut recording = app.live.active.as_ref().unwrap().plan.clone();
    recording.monitor_only = false;
    let frames = (0..=3000)
        .map(|i| Frame {
            time_s: f64::from(i) / 100.,
            present_ms: Some(10.),
            ..Default::default()
        })
        .collect();
    let run = Run {
        frames,
        ..Default::default()
    };
    app.insert(
        Session {
            runs: vec![run],
            ..Default::default()
        },
        None,
        false,
        false,
    );
    app.queue_series(recording.setup(Some(false)));
    let until = Instant::now() + PATIENCE;
    while app.jobs.busy() {
        if let Some(done) = app.jobs.poll() {
            app.dispatch(done);
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.series.history(None).len(), 1);
    app.advance_capture();
    assert!(app.live.show_hud());
    assert_eq!(app.live.readout.history.len(), 1);
}
