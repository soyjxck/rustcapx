//! A global overlay press may start an explicitly opted-in temporary monitor.
//! A press during a manual session only changes visibility.
use super::*;
#[cfg(windows)]
use crate::desktop::ui::*;
#[cfg(windows)]
use gpui::{
    Context as ViewContext, Div,
    prelude::{ParentElement, Styled},
};

pub(super) struct Resume {
    pid: u32,
    alive: Box<dyn Fn() -> bool + Send>,
}

impl Resume {
    fn may_resume(&self, app: &Desktop, focused: Option<u32>) -> bool {
        app.prefs.game_shortcut
            && app.live.hud
            && !app.opaque
            && !app.live.busy()
            && !app.modal()
            && !app.allow_close
            && focused == Some(self.pid)
            && (self.alive)()
    }
}

impl Live {
    pub(super) fn pin_for_return(&self) -> Option<Resume> {
        #[cfg(all(windows, not(test)))]
        {
            let pid = self.quick_pid?;
            let alive = crate::native_capture::pin_target(pid).ok()?;
            Some(Resume {
                pid,
                alive: Box::new(alive),
            })
        }
        #[cfg(any(not(windows), test))]
        None
    }
    #[cfg(any(windows, test))]
    fn game_monitor_plan(&self, prefs: &Preferences, pid: u32) -> Result<Plan> {
        ensure!(
            prefs.game_shortcut && !self.busy() && !self.switching(),
            "Finish the current session before using the game shortcut."
        );
        ensure!(
            pid != 0 && pid != std::process::id(),
            "Focus a game outside RustCapX."
        );
        // Independent of the recording form, even if the last action was a replay.
        // Explicit session sensor switches still apply. Never write an OBS feed,
        // attach system details, request input tracing or create a saved recording.
        let mut plan = self.options(prefs, pid);
        plan.source = Source::Native;
        plan.monitor_only = true;
        plan.duration = Duration::from_secs(MAX_MONITOR_S);
        plan.path = None;
        plan.pc_latency = false;
        plan.obs = false;
        plan.sounds = false;
        plan.attach_system = false;
        plan.sensors = self.sampling(prefs);
        plan.from_shortcut = true;
        self.enable_monitor_retry(&mut plan, prefs);
        Ok(plan)
    }

    fn register_game_monitor(&mut self, pid: u32) {
        self.quick_pid = Some(pid);
        self.hud = true;
        // Counts as soon as the capture key is registered, also during this monitor.
        self.record_from_monitor = true;
    }

    pub(super) fn clear_game_monitor(&mut self) {
        if self.quick_pid.take().is_some() {
            self.hud = false;
        }
    }

    /// Without a return to the game, the HUD that waited for it goes as well.
    pub(super) fn forget_game(&mut self) {
        if self.resume_game.take().is_some() {
            self.hud = false;
        }
    }

    pub(in crate::desktop) fn stop_game_monitor(&mut self) {
        self.forget_game();
        if self.quick_pid.is_some() {
            self.stop();
        }
    }

    /// Until the user has used the switch, a HUD opened with the game shortcut follows the
    /// game, also through its recording. A display named in the layout is a choice as well.
    #[cfg(windows)]
    pub(super) fn follow_by_default(&mut self, layout: &overlay::Layout) {
        if !self.follow_chosen
            && let Some(active) = &self.active
        {
            self.follow_display = active.plan.from_shortcut && layout.monitor.is_none();
        }
    }

    #[cfg(windows)]
    pub(super) fn follow_game(&mut self, enabled: bool) {
        self.follow_display = enabled;
        self.follow_chosen = true;
    }
}

impl Desktop {
    pub(super) fn return_to_game(&mut self) {
        if self.live.repeat.is_some() {
            return; // the next run of the series comes first
        }
        let Some(resume) = self.live.resume_game.take() else {
            return;
        };
        let focused = platform::foreground_pid();
        if resume.may_resume(self, focused) {
            // Keep the original process handle until the next trace has opened.
            match self
                .live
                .game_monitor_plan(&self.prefs, resume.pid)
                .and_then(|plan| self.live.begin(plan))
            {
                Ok(()) => {
                    self.live.register_game_monitor(resume.pid);
                    return;
                }
                Err(error) => self.fail(error.context("Could not resume game monitoring")),
            }
        }
        self.live.hud = false;
    }

    pub(in crate::desktop) fn overlay_pressed(&mut self, modal: bool) {
        self.overlay_with(modal, |app| {
            let target = platform::foreground_app()?;
            let game = platform::Game::selected(&target)
                .context("Cannot verify the focused game. Try Find windows in Capture.")?;
            let _pin = game
                .pin_foreground(target.pid)
                .context("The foreground changed. Focus the game and press the shortcut again.")?;
            let plan = app.live.game_monitor_plan(&app.prefs, target.pid)?;
            app.live.begin(plan)?;
            app.live.disarm_detection();
            Ok(target.pid)
        });
    }

    fn overlay_with(&mut self, modal: bool, start: impl FnOnce(&mut Desktop) -> Result<u32>) {
        if self.opaque {
            return;
        }
        if self.live.quick_pid.is_some() {
            self.live.stop_game_monitor();
            return;
        }
        if modal || self.allow_close {
            self.live.hud = false;
            return;
        }
        // A second key press during asynchronous shutdown must not arm the
        // following recording or create another trace.
        if self.live.active.as_ref().is_some_and(|r| r.stopping) {
            return;
        }
        if !self.prefs.game_shortcut || self.live.busy() || self.live.switching() {
            self.live.hud = !self.live.hud;
            return;
        }
        if self.screenshot.is_some() || self.pacer.timer_active() {
            self.inform(
                "Wait for the current operation to finish, then press the game shortcut again.",
            );
            return;
        }
        match start(self) {
            Ok(pid) => self.live.register_game_monitor(pid),
            Err(error) => self.fail(error.context("Could not start the game overlay")),
        }
    }
}

#[cfg(windows)]
impl Desktop {
    // The overlay key has a single owner whether or not the user has also
    // opted into global recording controls for this session.
    // Hotkeys runs on a Windows thread. The app's background tick drains
    // its queue even when minimized, without taking GPUI handles off-thread.
    fn register_game_key(&self) -> Result<platform::Hotkeys> {
        platform::Hotkeys::register_overlay(self.prefs.shortcuts, || {})
    }

    pub(in crate::desktop) fn register_global_keys(&mut self) -> Result<platform::Hotkeys> {
        let capture = platform::Hotkeys::register_custom(self.prefs.shortcuts, false, || {})?;
        if !self.opaque && self.overlay_key.is_none() {
            self.overlay_key = Some(self.register_game_key()?);
        }
        Ok(capture)
    }

    pub(in crate::desktop) fn restore_game_key(&mut self) {
        if self.prefs.game_shortcut && !self.opaque && self.overlay_key.is_none() {
            match self.register_game_key() {
                Ok(key) => self.overlay_key = Some(key),
                Err(error) => self.fail(error.context(
                    "Game shortcut unavailable. Change it in Settings → Keyboard shortcuts.",
                )),
            }
        }
    }

    fn set_game_key(&mut self, enabled: bool) -> Result<()> {
        let registration = if enabled && self.overlay_key.is_none() {
            Some(self.register_game_key()?)
        } else {
            None
        };
        if !enabled {
            self.live.stop_game_monitor();
            if self.hotkeys.is_none() {
                self.overlay_key = None;
            }
            self.prefs.game_shortcut = false;
        }
        // Do not retain an unconfirmed registration when the disk write fails.
        self.profile
            .save_game_shortcut(enabled, self.prefs.shortcuts)?;
        if registration.is_some() {
            self.overlay_key = registration;
        }
        self.prefs.game_shortcut = enabled;
        Ok(())
    }

    pub(in crate::desktop) fn game_key_control(&mut self, cx: &mut ViewContext<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let key = self.prefs.shortcuts.overlay;
        let mut controls = col()
            .child(toggle(
                "shortcut-monitor",
                format!("{}  ·  {key}", lang.text("Game shortcut")),
                self.prefs.game_shortcut,
                !self.opaque,
                cx,
                |app, enabled| {
                    if let Err(error) = app.set_game_key(enabled) {
                        app.fail(error);
                    }
                },
            ))
            .child(label(
                lang.text("Press in the focused game to show FPS. Press again to stop. Works while minimized and remembers this shortcut on launch."),
                12., p.muted,
            ));
        if self.prefs.game_shortcut {
            if self.overlay_key.is_none() {
                controls = controls.child(
                    row()
                        .child(label(lang.text("Shortcut unavailable"), 13., p.gold))
                        .child(button(
                            "shortcut-retry",
                            lang.text("Retry"),
                            false,
                            true,
                            cx,
                            Self::restore_game_key,
                        )),
                );
            } else if let Some(pid) = self.live.quick_pid {
                controls = controls.child(
                    row()
                        .flex_wrap()
                        .child(label(
                            format!("{}  ·  PID {pid}", lang.text("Monitoring")),
                            13.,
                            p.green,
                        ))
                        .child(button(
                            "shortcut-stop",
                            lang.text("Stop monitoring"),
                            false,
                            true,
                            cx,
                            |app| app.live.stop_game_monitor(),
                        )),
                );
            } else if !self.live.busy() {
                controls = controls.child(label(
                    lang.text(
                        "Ready for a game. No recording is saved. Use windowed or borderless mode.",
                    ),
                    12.,
                    p.muted,
                ));
            }
        }
        controls
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn enabled() -> Desktop {
        let mut app = Desktop::default();
        app.prefs.game_shortcut = true;
        app
    }

    #[test]
    fn shortcut_bypasses_manual_pid_delay_and_recording_output() {
        let mut app = enabled();
        app.live.pid = "123".into();
        app.prefs.source = Source::Replay;
        app.prefs.pc_latency = true;
        app.prefs.capture_sounds = true;
        app.prefs.attach_system = true;
        app.prefs.presentmon = Some(PathBuf::from("not-authorized.exe"));
        app.prefs.delay_s = 60;
        app.live.obs_enabled = true;
        app.live.monitor_duration_s = Some(2);
        let plan = app.live.game_monitor_plan(&app.prefs, 4321).unwrap();
        assert!(plan.source == Source::Native && plan.monitor_only && plan.permits_hud());
        assert!(
            !plan.pc_latency && !plan.obs && !plan.sounds && !plan.attach_system && !plan.saves()
        );
        assert!(plan.path.is_none() && plan.sensors.is_none());
        assert_eq!(plan.pid, 4321);
        assert_eq!(plan.duration, Duration::from_secs(MAX_MONITOR_S));
        assert_eq!(app.live.pid, "123");
        assert!(!app.live.monitor_only);
        for invalid in [0, std::process::id()] {
            assert!(app.live.game_monitor_plan(&app.prefs, invalid).is_err());
        }
    }

    #[test]
    fn only_the_original_live_foreground_can_resume_after_a_recording() {
        let mut app = enabled();
        app.live.hud = true;
        let mut token = Resume {
            pid: 123,
            alive: Box::new(|| true),
        };
        assert!(token.may_resume(&app, Some(123)));
        assert!(!token.may_resume(&app, Some(124)));
        assert!(!token.may_resume(&app, None));
        app.confirm_close = true;
        assert!(!token.may_resume(&app, Some(123)));
        app.confirm_close = false;
        app.live.hud = false;
        assert!(!token.may_resume(&app, Some(123)));
        app.live.hud = true;
        token.alive = Box::new(|| false);
        assert!(!token.may_resume(&app, Some(123)));
        app.live.resume_game = Some(token);
        app.live.stop_game_monitor();
        assert!(app.live.resume_game.is_none());
    }

    #[test]
    fn second_press_stops_only_the_shortcut_owned_monitor() {
        let mut app = enabled();
        // Use a replay backend for the lifecycle. Never open a live process.
        app.overlay_with(false, |app| {
            let mut plan = app.live.game_monitor_plan(&app.prefs, 4321)?;
            plan.source = Source::Replay;
            app.live.begin(plan)?;
            Ok(4321)
        });
        assert_eq!(app.live.quick_pid, Some(4321));
        assert!(app.live.show_hud());
        app.overlay_with(false, |_| panic!("no target lookup on stop"));
        assert!(!app.live.show_hud() && app.live.quick_pid.is_none());
        assert!(app.live.active.as_ref().unwrap().stopping);
        app.overlay_with(false, |_| panic!("no restart during drain"));
        assert!(!app.live.hud && !app.jobs.busy());
    }

    #[test]
    fn normal_recordings_and_replays_are_not_stopped_or_retargeted() {
        let mut app = enabled();
        app.prefs.source = Source::Replay;
        app.live.begin(app.live.options(&app.prefs, 0)).unwrap();
        for on in [true, false] {
            app.overlay_with(false, |_| panic!("already active"));
            assert_eq!(app.live.show_hud(), on);
            assert!(!app.live.active.as_ref().unwrap().stopping);
        }
        app.live.active.as_mut().unwrap().plan.source = Source::Native;
        app.live.active.as_mut().unwrap().plan.allow_hud = false;
        app.overlay_with(false, |_| panic!("recording"));
        assert!(!app.live.show_hud());
        assert!(!app.live.active.as_ref().unwrap().stopping);
    }

    /// The monitor of the game shortcut over a replay, as no test opens a live trace.
    fn shortcut_monitor(mut app: Desktop) -> Desktop {
        app.overlay_with(false, |app| {
            let plan = app.live.game_monitor_plan(&app.prefs, 4321)?;
            let mut stand_in = plan.clone();
            stand_in.source = Source::Replay;
            app.live.begin(stand_in)?;
            app.live.active.as_mut().unwrap().plan = plan;
            Ok(4321)
        });
        app
    }

    fn recording_behind(app: &mut Desktop) -> Plan {
        app.record_monitor();
        app.advance_capture();
        let (_, plan) = app.live.countdown.as_ref().expect("the recording is armed");
        let plan = plan.clone();
        app.live.stop();
        plan
    }

    #[test]
    fn a_recording_from_the_shortcut_monitor_takes_every_recording_setting() {
        let temp = tempfile::tempdir().unwrap();
        let console = temp.path().join("PresentMon.exe");
        std::fs::write(&console, b"offline fixture").unwrap();
        for source in [Source::Native, Source::PresentMon, Source::Replay] {
            let mut app = enabled();
            app.prefs.source = source;
            app.prefs.presentmon = Some(console.clone());
            app.prefs.recordings = temp.path().to_owned();
            app.prefs.delay_s = 60;
            app.prefs.duration_s = 45;
            app.prefs.pc_latency = true;
            app.prefs.capture_sounds = true;
            app.prefs.attach_system = true;
            app.prefs.show_hud_recording = true;
            app.live.obs_enabled = true;
            app.live.logical_cpu = true;
            let mut app = shortcut_monitor(app);
            let plan = recording_behind(&mut app);
            assert!(plan.saves() && plan.pid == 4321, "{source:?}");
            assert!(plan.sounds && plan.attach_system && plan.obs && plan.allow_hud);
            assert!(plan.sensors.is_some_and(|sources| sources.logical_cpu));
            assert_eq!(plan.duration, Duration::from_secs(45));
            assert_eq!(plan.directory, temp.path());
            // An example replay in the form is no source for a recording.
            if source == Source::PresentMon {
                assert!(plan.source == Source::PresentMon && plan.pc_latency);
                assert_eq!(plan.path.as_ref(), Some(&console));
            } else {
                assert!(plan.source == Source::Native && plan.path.is_none());
            }
        }
    }

    #[test]
    fn a_missing_console_refuses_the_recording_and_keeps_the_monitor() {
        let mut app = enabled();
        app.prefs.source = Source::PresentMon;
        app.prefs.capture_sounds = true;
        for console in [None, Some(PathBuf::from("no-such-folder/PresentMon.exe"))] {
            app.prefs.presentmon = console;
            app = shortcut_monitor(app);
            app.record_monitor();
            assert!(app.live.can_record_monitor() && app.live.show_hud());
            assert!(!app.live.switching() && app.notice.as_ref().unwrap().error);
            assert_eq!(app.live.alert.take().unwrap().title, "Not recording");
            assert_eq!(alert::PLAYED.take().len(), 1);
            app.live.stop();
            app.advance_capture();
        }
    }

    #[test]
    fn the_capture_key_records_the_monitor_even_if_it_is_enabled_later() {
        let mut app = shortcut_monitor(enabled());
        assert!(app.hotkeys.is_none() && app.live.record_from_monitor);
        app.capture_shortcut();
        assert!(app.live.switching());
    }

    #[test]
    fn the_hud_stays_on_the_chosen_display_until_following_is_switched_on() {
        use crate::overlay::monitors::simulated::monitor;
        let other = monitor("Other", [-1920, 0], [1920, 1080], 1.).choice();
        let corner = Some([0, 0]);
        let target = |app: &mut Desktop| {
            app.advance_capture();
            app.live.active.as_mut().unwrap().fullscreen_corner = corner;
            app.live.hud_target()
        };
        let mut app = enabled();
        app.prefs.layout.monitor = Some(other.clone());
        let mut app = shortcut_monitor(app);
        assert_eq!(target(&mut app), None);
        assert!(!app.live.follow_display);
        app.live.follow_game(true);
        assert_eq!(target(&mut app), corner);

        // Without a named display the switch turns on by itself, and shows it.
        let mut app = shortcut_monitor(enabled());
        assert_eq!(target(&mut app), corner);
        assert!(app.live.follow_display);
        app.prefs.layout.monitor = Some(other);
        assert_eq!(target(&mut app), None);
        app.prefs.layout.monitor = None;
        app.live.follow_game(false);
        assert_eq!(target(&mut app), None);
        // The next monitor of the same session keeps that choice.
        app.live.stop();
        app.advance_capture();
        let mut app = shortcut_monitor(app);
        assert_eq!(target(&mut app), None);

        // A monitor started by hand stays where the layout puts it.
        let mut app = shortcut_monitor(enabled());
        app.live.active.as_mut().unwrap().plan.from_shortcut = false;
        assert_eq!(target(&mut app), None);
    }

    #[test]
    fn the_hud_keeps_the_display_of_the_game_through_its_recording() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = enabled();
        app.prefs.recordings = temp.path().to_owned();
        app.prefs.show_hud_recording = true;
        app.prefs.delay_s = 60;
        let mut app = shortcut_monitor(app);
        let mut plan = recording_behind(&mut app);
        plan.source = Source::Replay;
        app.live.begin(plan).unwrap();
        app.live.hud = true;
        app.advance_capture();
        app.live.active.as_mut().unwrap().fullscreen_corner = Some([2560, 0]);
        assert!(app.live.quick_pid.is_none() && app.live.show_hud());
        assert_eq!(app.live.hud_target(), Some([2560, 0]));
    }

    #[test]
    fn a_return_to_the_game_that_never_comes_leaves_no_hud_switched_on() {
        let mut app = enabled();
        let waiting = |app: &mut Desktop| {
            app.live.hud = true;
            app.live.resume_game = Some(Resume {
                pid: 123,
                alive: Box::new(|| true),
            });
        };
        waiting(&mut app);
        app.live.countdown = Some((Instant::now(), app.live.options(&app.prefs, 123)));
        app.live.stop();
        assert!(app.live.resume_game.is_none() && !app.live.hud);
        waiting(&mut app);
        app.capture_failure(anyhow::anyhow!("no frames"), false);
        assert!(app.live.resume_game.is_none() && !app.live.hud);
    }

    #[test]
    fn disabled_modal_opaque_and_invalid_focus_never_start_a_monitor() {
        let mut app = Desktop::default();
        app.overlay_with(false, |_| panic!("opt in first"));
        assert!(app.live.hud && !app.live.busy());
        app.prefs.game_shortcut = true;
        app.overlay_with(true, |_| panic!("modal"));
        assert!(!app.live.hud);
        app.opaque = true;
        app.overlay_with(false, |_| panic!("opaque"));
        app.opaque = false;
        app.live.pid = "42".into();
        app.overlay_with(false, |_| anyhow::bail!("no game window"));
        assert!(app.notice.as_ref().unwrap().error);
        assert!(!app.live.busy() && !app.live.hud && app.live.quick_pid.is_none());
    }
}
