use super::*;

#[test]
fn foreground_queries_are_throttled_and_a_stable_process_is_verified_once() {
    let mut trigger = Trigger::default();
    let now = Instant::now();
    assert_eq!(trigger.sample(now, || Some(17)), None);
    assert_eq!(
        trigger.sample(now + POLL / 2, || panic!("early poll")),
        None
    );
    assert_eq!(trigger.sample(now + POLL, || Some(17)), None);
    assert_eq!(trigger.sample(now + STABLE, || Some(17)), Some(17));
    // A failed identity check must not cause repeated process queries on each tick.
    assert_eq!(trigger.sample(now + STABLE + POLL, || Some(17)), None);
}

#[test]
fn focus_changes_inactivity_and_suspended_polling_restart_the_wait() {
    let mut trigger = Trigger::default();
    let now = Instant::now();
    for (ms, pid) in [
        (0, Some(1)),
        (500, Some(2)),
        (1000, None),
        (1500, Some(2)),
        (2000, Some(0)),
        (2500, Some(2)),
        (8000, Some(2)),
        (8500, Some(2)),
    ] {
        assert_eq!(
            trigger.sample(now + Duration::from_millis(ms), || pid),
            None
        );
    }
    trigger.pause();
    assert_eq!(
        trigger.sample(now + Duration::from_secs(9), || Some(2)),
        None
    );
    assert_eq!(
        trigger.sample(now + Duration::from_secs(10), || Some(2)),
        Some(2)
    );
}

#[test]
fn a_finished_monitor_cannot_retrigger_until_the_game_relaunches() {
    let mut trigger = Trigger {
        started: Some(22),
        ..Default::default()
    };
    let now = Instant::now();
    for (i, pid) in [Some(22), Some(22), None, Some(22), Some(22), Some(77)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            trigger.sample(now + Duration::from_secs(i as u64), || pid),
            None
        );
    }
    assert_eq!(
        trigger.sample(now + Duration::from_secs(6), || Some(77)),
        Some(77)
    );
}

fn native_monitor() -> (Live, Preferences) {
    (
        Live {
            monitor_only: true,
            monitor_duration_s: Some(120),
            pid: "314159".into(),
            sensors: true,
            obs_enabled: true,
            hwinfo: true,
            logical_cpu: true,
            ..Default::default()
        },
        Preferences {
            source: Source::Native,
            presentmon: Some("unused-console.exe".into()),
            pc_latency: true,
            attach_system: true,
            ..Default::default()
        },
    )
}

#[test]
fn automatic_plans_cannot_spawn_save_collect_sensors_or_write_obs() {
    let (mut live, mut prefs) = native_monitor();
    let plan = live.automatic_plan(&prefs, 314161).unwrap();
    assert_eq!(plan.pid, 314161);
    assert_eq!(plan.duration, Duration::from_secs(120));
    assert_eq!(plan.source, Source::Native);
    assert!(plan.monitor_only && !plan.saves());
    assert!(plan.path.is_none() && plan.sensors.is_none());
    assert!(!plan.pc_latency && !plan.attach_system && !plan.obs);
    assert!(live.automatic_plan(&prefs, std::process::id()).is_err());
    assert!(live.automatic_plan(&prefs, 0).is_err());
    live.countdown = Some((Instant::now(), plan));
    assert!(live.automatic_plan(&prefs, 314161).is_err());
    live.stop();
    live.monitor_only = false;
    assert!(live.automatic_plan(&prefs, 314161).is_err());
    live.monitor_only = true;
    for source in [Source::PresentMon, Source::Replay] {
        prefs.source = source;
        assert!(live.automatic_plan(&prefs, 314161).is_err());
    }
}

#[cfg(windows)]
fn watched() -> Desktop {
    let mut app = Desktop::default();
    (app.live, app.prefs) = native_monitor();
    app.live.watch = Some(Watch {
        game: platform::Game::from_image("game.exe", r"C:\Games\Game.exe".into()).unwrap(),
        selected: 314159,
        trigger: Trigger::default(),
    });
    app
}

#[cfg(windows)]
#[test]
fn manual_stop_manual_start_and_errors_all_disarm_the_watch() {
    let mut app = watched();
    app.live.stop();
    assert!(app.live.watch.is_none());
    let mut app = watched();
    app.live.arm(&app.prefs).unwrap();
    assert!(app.live.watch.is_none());
    let mut app = watched();
    app.capture_failure(anyhow::anyhow!("trace unavailable"), false);
    assert!(app.live.watch.is_none());
    assert!(!app.live.busy() && !app.jobs.busy());
}

#[cfg(windows)]
#[test]
fn changed_selection_closing_and_non_native_modes_cancel_before_polling() {
    for change in 0..4 {
        let mut app = watched();
        match change {
            0 => app.live.pid = "314163".into(),
            1 => app.prefs.source = Source::PresentMon,
            2 => app.live.monitor_only = false,
            _ => {}
        }
        app.detect_game(change == 3);
        assert!(app.live.watch.is_none());
        assert!(!app.live.busy() && !app.jobs.busy());
    }
}

#[cfg(windows)]
#[test]
fn selection_rejects_relative_paths_shell_hosts_and_different_file_names() {
    for (name, path) in [
        ("Game.exe", "Game.exe"),
        ("Game.exe", r"C:\Games\OtherGame.exe"),
        ("Explorer.exe", r"C:\Windows\explorer.exe"),
        (
            "ApplicationFrameHost.exe",
            r"C:\Apps\ApplicationFrameHost.exe",
        ),
    ] {
        assert!(platform::Game::from_image(name, path.into()).is_none());
    }
}

#[cfg(windows)]
#[test]
fn a_recording_from_an_automatic_monitor_keeps_the_ticked_sensors() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = Desktop::default();
    (app.live, app.prefs) = native_monitor();
    app.prefs.recordings = temp.path().to_owned();
    app.prefs.delay_s = 60;
    let plan = app.live.automatic_plan(&app.prefs, 314161).unwrap();
    let mut stand_in = plan.clone();
    stand_in.source = Source::Replay;
    app.live.begin(stand_in).unwrap();
    app.live.active.as_mut().unwrap().plan = plan;
    app.record_monitor();
    app.advance_capture();
    let (_, plan) = app.live.countdown.as_ref().expect("the recording is armed");
    let sensors = plan.sensors.expect("sensors are on");
    assert!(sensors.system && sensors.hwinfo && sensors.logical_cpu);
    assert!(plan.obs && plan.attach_system && plan.pid == 314161);
    app.live.stop();
}
