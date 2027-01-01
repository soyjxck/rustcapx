//! A global overlay press may start an explicitly opted-in temporary monitor.
//! A press during a manual session only changes visibility.
use super::*;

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
        plan.sensors = Sampling::for_capture(
            prefs.sensor_ms,
            self.sensors,
            self.hwinfo,
            self.logical_cpu,
            self.rustburner.then_some(self.rustburner_gpu),
        );
        self.enable_monitor_retry(&mut plan, prefs);
        Ok(plan)
    }

    fn register_game_monitor(&mut self, pid: u32) {
        self.quick_pid = Some(pid);
        self.hud = true;
    }

    pub(super) fn clear_game_monitor(&mut self) {
        if self.quick_pid.take().is_some() {
            self.hud = false;
        }
    }

    pub(in crate::desktop) fn stop_game_monitor(&mut self) {
        self.resume_game = None;
        if self.quick_pid.is_some() {
            self.stop();
        }
    }
}

impl Desktop {
    pub(super) fn return_to_game(&mut self) {
        let Some(resume) = self.live.resume_game.take() else {
            return;
        };
        #[cfg(windows)]
        let focused = platform::foreground_pid();
        #[cfg(not(windows))]
        let focused = None;
        if resume.may_resume(self, focused) {
            // Keep the original process handle until the next trace has opened.
            #[cfg(windows)]
            match self
                .live
                .game_monitor_plan(&self.prefs, resume.pid)
                .and_then(|plan| self.live.begin(plan))
            {
                Ok(()) => {
                    self.live.register_game_monitor(resume.pid);
                    self.live.record_from_monitor = self.hotkeys.is_some();
                    return;
                }
                Err(error) => self.fail(error.context("Could not resume game monitoring")),
            }
        }
        self.live.hud = false;
    }

    pub(in crate::desktop) fn overlay_pressed(&mut self, modal: bool) {
        #[cfg(windows)]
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
        #[cfg(not(windows))]
        self.overlay_with(modal, |_| {
            anyhow::bail!("The game shortcut requires Windows.")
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
            Ok(pid) => {
                self.live.register_game_monitor(pid);
                self.live.record_from_monitor = self.hotkeys.is_some();
            }
            Err(error) => self.fail(error.context("Could not start the game overlay")),
        }
    }
}

#[cfg(windows)]
impl Desktop {
    // The overlay key has a single owner whether or not the user has also
    // opted into global recording controls for this session.
    fn register_game_key(&self, ctx: &egui::Context) -> Result<platform::Hotkeys> {
        let ctx = ctx.clone();
        platform::Hotkeys::register_overlay(self.prefs.shortcuts, move || ctx.request_repaint())
    }

    pub(in crate::desktop) fn register_global_keys(
        &mut self,
        ctx: egui::Context,
    ) -> Result<platform::Hotkeys> {
        let repaint = ctx.clone();
        let capture = platform::Hotkeys::register_custom(self.prefs.shortcuts, false, move || {
            repaint.request_repaint()
        })?;
        if !self.opaque && self.overlay_key.is_none() {
            self.overlay_key = Some(self.register_game_key(&ctx)?);
        }
        Ok(capture)
    }

    pub(in crate::desktop) fn restore_game_key(&mut self, ctx: &egui::Context) {
        if self.prefs.game_shortcut && !self.opaque && self.overlay_key.is_none() {
            match self.register_game_key(ctx) {
                Ok(key) => self.overlay_key = Some(key),
                Err(error) => self.fail(error.context(
                    "Game shortcut unavailable. Change it in Settings → Keyboard shortcuts.",
                )),
            }
        }
    }

    fn set_game_key(&mut self, ctx: &egui::Context, enabled: bool) -> Result<()> {
        let registration = if enabled && self.overlay_key.is_none() {
            Some(self.register_game_key(ctx)?)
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

    pub(in crate::desktop) fn game_key_control(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let key = self.prefs.shortcuts.overlay;
        let mut enabled = self.prefs.game_shortcut;
        let label = format!("{}  ·  {key}", lang.text("Game shortcut"));
        if choice(ui,&label,lang.text("Press in the focused game to show FPS. Press again to stop. Works while minimized and remembers this shortcut on launch."),&mut enabled)
            && let Err(error)=self.set_game_key(ui.ctx(),enabled){
            self.fail(error);
        }
        if self.prefs.game_shortcut {
            if self.overlay_key.is_none() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(colors(ui).gold, lang.text("Shortcut unavailable"));
                    if ui.small_button(lang.text("Retry")).clicked() {
                        self.restore_game_key(ui.ctx());
                    }
                });
            } else if let Some(pid) = self.live.quick_pid {
                ui.horizontal_wrapped(|ui| {
                    badge(
                        ui,
                        &format!("{}  ·  PID {pid}", lang.text("Monitoring")),
                        colors(ui).trace,
                    );
                    if ui.small_button(lang.text("Stop monitoring")).clicked() {
                        self.live.stop_game_monitor();
                    }
                });
            } else if !self.live.busy() {
                small(
                    ui,
                    lang.text(
                        "Ready for a game. No recording is saved. Use windowed or borderless mode.",
                    ),
                );
            }
        }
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
