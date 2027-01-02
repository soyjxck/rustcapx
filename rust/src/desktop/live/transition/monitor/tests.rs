use super::*;

// All grants below refer to inert test data. Only a replay backend is created.
fn approved_console() -> (tempfile::TempDir, Live, Preferences) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("PresentMon.exe");
    std::fs::write(&path, b"offline fixture").unwrap();
    let live = Live {
        monitor_only: true,
        native_retry: Some(ApprovedConsole::inspect(&path).unwrap().0),
        pid: "4711".into(),
        ..Default::default()
    };
    let prefs = Preferences {
        source: Source::Native,
        presentmon: Some(path),
        duration_s: 60,
        pc_latency: true,
        ..Default::default()
    };
    (dir, live, prefs)
}

fn drained() -> (tempfile::TempDir, Live, Recording) {
    let (dir, mut live, mut prefs) = approved_console();
    let plan = live.options(&prefs, 4711);
    prefs.source = Source::Replay;
    live.begin(live.plan(&prefs).unwrap()).unwrap();
    let mut done = live.active.take().unwrap();
    done.plan = plan;
    done.began = Instant::now() - Duration::from_secs(5);
    done.probe = Some(NativeProbe {
        alive: Box::new(|| true),
        draining: true,
    });
    (dir, live, done)
}

fn silence() -> Result<Session> {
    Err(NoNativeEvents {
        covered_s: 4.,
        reason: "empty trace".into(),
    }
    .into())
}

#[test]
fn the_selected_path_alone_never_authorizes_a_console_retry() {
    let (dir, mut live, mut prefs) = approved_console();
    assert_eq!(live.options(&prefs, 4711).path, prefs.presentmon);
    live.monitor_only = false;
    let mut quick = live.options(&prefs, 4711);
    assert!(quick.path.is_none());
    quick.monitor_only = true;
    live.enable_monitor_retry(&mut quick, &prefs);
    assert_eq!(quick.path, prefs.presentmon);
    live.monitor_only = true;
    let selected = prefs.presentmon.clone();
    prefs.presentmon = Some(dir.path().join("PresentMonOther.exe"));
    live.revoke_unselected(&prefs);
    assert!(live.native_retry.is_none());
    prefs.presentmon = selected;
    assert!(live.options(&prefs, 4711).path.is_none());
    prefs.source = Source::PresentMon;
    assert_eq!(live.options(&prefs, 4711).path, prefs.presentmon);
    prefs.source = Source::Replay;
    assert!(live.options(&prefs, 0).path.is_none());
}

#[test]
fn approved_monitor_keeps_the_target_and_remaining_time_but_never_requests_input() {
    let (_dir, live, done) = drained();
    let next = live.retry_plan(&done, &silence()).unwrap();
    assert_eq!(next.source, Source::PresentMon);
    assert_eq!(next.pid, done.plan.pid);
    assert_eq!(next.path, done.plan.path);
    assert!(!next.pc_latency && next.monitor_only && !next.saves());
    assert!(next.duration <= Duration::from_secs(55) && !next.duration.is_zero());
    assert!(NativeProbe::new(&next).is_none());
}

#[test]
fn timeout_alone_or_the_wrong_end_reason_cannot_restart_a_monitor() {
    let (_dir, mut live, mut done) = drained();
    // Even matching diagnostic text cannot substitute for the typed result.
    let error = Err(anyhow::anyhow!("empty trace"));
    assert!(live.retry_plan(&done, &error).is_none());
    assert!(live.retry_plan(&done, &Ok(Session::default())).is_none());
    let empty = silence();
    done.probe.as_mut().unwrap().draining = false;
    assert!(live.retry_plan(&done, &empty).is_none());
    done.probe.as_mut().unwrap().draining = true;
    done.stopping = true;
    assert!(live.retry_plan(&done, &empty).is_none());
    done.stopping = false;
    done.automatic = true;
    assert!(live.retry_plan(&done, &empty).is_none());
    done.automatic = false;
    done.plan.monitor_only = false;
    assert!(live.retry_plan(&done, &empty).is_none());
    done.plan.monitor_only = true;
    live.handoff = Some(Handoff {
        plan: done.plan.clone(),
        delay: Duration::ZERO,
        fallback: true,
        repeat: None,
    });
    assert!(live.retry_plan(&done, &empty).is_none());
    live.handoff = None;
    done.plan.duration = WAIT;
    assert!(live.retry_plan(&done, &empty).is_none());
    done.plan.duration = Duration::from_secs(60);
    done.probe.as_mut().unwrap().alive = Box::new(|| false);
    assert!(live.retry_plan(&done, &empty).is_none());
    done.probe.as_mut().unwrap().alive = Box::new(|| true);
    live.native_retry = None;
    assert!(live.retry_plan(&done, &empty).is_none());
}

#[test]
fn changed_binary_at_the_same_path_revokes_the_grant_before_launch() {
    let (_dir, mut live, mut done) = drained();
    let path = done.plan.path.as_ref().unwrap();
    std::fs::write(path, b"another fixture").unwrap();
    assert!(live.retry_monitor(&mut done, &silence()).is_err());
    assert!(live.native_retry.is_none() && live.active.is_none());
}

#[test]
fn late_native_frames_prevent_launch_and_explain_the_short_run() {
    let (_dir, mut live, mut done) = drained();
    let session = example();
    assert!(!live.retry_monitor(&mut done, &Ok(session)).unwrap());
    assert!(
        done.warnings
            .iter()
            .any(|message| message.contains("final buffers"))
    );
    assert!(live.active.is_none());
}

/// The capture key was pressed before the monitor could try the approved console.
fn handed_over(prefs: &Preferences, live: &mut Live, fallback: bool) {
    let mut plan = live.options(prefs, 4711);
    plan.monitor_only = false;
    plan.path = None;
    live.handoff = Some(Handoff {
        plan,
        delay: Duration::from_secs(60),
        fallback,
        repeat: None,
    });
}

#[test]
fn a_recording_behind_a_silent_monitor_takes_the_approved_console() {
    for (silent, fallback, approved, expected) in [
        (true, true, true, Source::PresentMon),
        // Frames arrived, an automatic monitor never falls back, nothing was approved.
        (false, true, true, Source::Native),
        (true, false, true, Source::Native),
        (true, true, false, Source::Native),
    ] {
        let (dir, mut live, mut prefs) = approved_console();
        prefs.recordings = dir.path().to_owned();
        if !approved {
            live.native_retry = None;
        }
        handed_over(&prefs, &mut live, fallback);
        live.start_handoff(&prefs, silent).unwrap();
        let (_, plan) = live.countdown.as_ref().unwrap();
        assert!(plan.source == expected && plan.saves() && plan.pid == 4711);
        let console = expected == Source::PresentMon;
        assert_eq!(plan.on_approval, console);
        assert_eq!(plan.path, prefs.presentmon.filter(|_| console));
        // Nobody allowed the console to trace input.
        assert!(!console || !plan.pc_latency);
        live.stop();
    }
}

#[test]
fn an_approved_console_is_checked_again_right_before_a_recording_starts_it() {
    let (_dir, mut live, prefs) = approved_console();
    let mut plan = live.options(&prefs, 4711);
    plan.monitor_only = false;
    live.record_with_approved_console(&mut plan, &prefs);
    std::fs::write(plan.path.as_ref().unwrap(), b"another fixture").unwrap();
    let error = live.begin(plan.clone()).unwrap_err();
    assert!(format!("{error:#}").contains("changed"), "{error:#}");
    assert!(live.native_retry.is_none() && live.active.is_none());
    // Without the approval it does not start at all.
    assert!(live.begin(plan).is_err() && live.active.is_none());
}

#[test]
fn a_series_behind_a_silent_monitor_repeats_the_approved_console() {
    let (dir, live, mut prefs) = approved_console();
    prefs.recordings = dir.path().to_owned();
    let mut app = Desktop::default();
    (app.live, app.prefs) = (live, prefs);
    app.series = crate::desktop::series::Series::automatic_example(false);
    let mut plan = app.live.options(&app.prefs, std::process::id());
    plan.monitor_only = false;
    let repeat = app.repetitions_of(&plan, false).unwrap();
    app.live.handoff = Some(Handoff {
        plan,
        delay: Duration::from_secs(60),
        fallback: true,
        repeat,
    });
    app.live.start_handoff(&app.prefs, true).unwrap();
    app.advance_capture();
    let (_, plan) = app.live.countdown.as_ref().expect("the first run is armed");
    assert!(plan.source == Source::PresentMon && plan.on_approval);
    let repeat = app.live.repeat.as_ref().unwrap();
    repeat.check_start(plan).unwrap();
    app.live.stop();
}
