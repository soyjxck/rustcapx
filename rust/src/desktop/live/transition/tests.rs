use super::*;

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
    let until = Instant::now() + Duration::from_secs(3);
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
