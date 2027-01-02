//! Boundaries between idle, temporary monitoring and a saved recording.
use super::*;

mod monitor;
pub(super) use monitor::{ApprovedConsole, NativeProbe};

#[cfg(test)]
mod tests;

impl Plan {
    pub(super) fn saves(&self) -> bool {
        !self.monitor_only && self.source != Source::Replay
    }

    pub(super) fn permits_hud(&self) -> bool {
        !self.saves() || self.allow_hud
    }
}

pub(super) fn system_details() -> Box<Session> {
    let mut info = Box::<Session>::default();
    if let Err(error) = crate::system_info::attach_to_capture(&mut info) {
        info.warnings
            .push(format!("System details unavailable. {error}"));
    }
    info
}

pub(super) fn attach(data: &mut Session, details: Session) {
    if data.cpu.is_empty() {
        data.cpu = details.cpu;
    }
    if data.gpu.is_empty() {
        data.gpu = details.gpu;
    }
    for (key, value) in details.metadata {
        data.metadata.entry(key).or_insert(value);
    }
    data.warnings.extend(details.warnings);
}

/// A recording that waits for the trace of its monitor to end.
pub(super) struct Handoff {
    plan: Plan,
    delay: Duration,
    /// The monitor may try the approved console, but only after its first seconds.
    fallback: bool,
    repeat: Option<repeat::Repeat>,
}

impl Live {
    pub(in crate::desktop) fn cancel_handoff(&mut self) {
        self.handoff = None;
        if self.active.as_ref().is_none_or(|r| r.plan.monitor_only) {
            self.forget_game();
        }
    }

    /// Whether the recording that the user waits for plays cues. A monitor on its
    /// way out does not decide that for the recording behind it.
    pub(super) fn sound_enabled(&self) -> bool {
        self.handoff
            .as_ref()
            .map(|next| &next.plan)
            .or_else(|| self.active.as_ref().map(|r| &r.plan))
            .or_else(|| self.countdown.as_ref().map(|(_, plan)| plan))
            .is_some_and(|plan| plan.sounds && plan.saves())
    }

    pub(super) fn can_record_monitor(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|r| r.plan.monitor_only && r.plan.source != Source::Replay && !r.stopping)
    }

    /// The recording behind a monitor. A preview leaves out what a recording may not
    /// miss, so only the process and the folder come from it. The rest is what the user
    /// chose for recordings, even while the form still shows the example replay.
    fn recording_plan(&self, prefs: &Preferences, monitor: &Plan) -> Result<Plan> {
        let mut plan = Plan {
            monitor_only: false,
            duration: Duration::from_secs(prefs.duration_s.clamp(1, 3600)),
            sensors: self.sampling(prefs),
            obs: self.obs_enabled,
            sounds: prefs.capture_sounds,
            allow_hud: prefs.show_hud_recording,
            attach_system: prefs.attach_system,
            ..monitor.clone()
        };
        if prefs.source == Source::PresentMon {
            let console = prefs
                .presentmon
                .clone()
                .context("Select the PresentMon console executable first")?;
            console_path(&console)?;
            plan.source = Source::PresentMon;
            plan.path = Some(console);
            plan.pc_latency = prefs.pc_latency;
            plan.on_approval = false;
        } else if plan.source == Source::Native {
            // Never carry the optional monitor fallback over to a native recording.
            plan.path = None;
        }
        Ok(plan)
    }

    /// `silent` says that the trace of the monitor drained without any event.
    pub(super) fn start_handoff(&mut self, prefs: &Preferences, silent: bool) -> Result<()> {
        let mut next = self.handoff.take().context("No recording requested")?;
        ensure!(
            next.plan.saves() && !self.busy(),
            "The monitor is still active"
        );
        if silent && next.fallback {
            self.record_with_approved_console(&mut next.plan, prefs);
        }
        self.schedule(next.plan.clone(), next.delay)?;
        self.monitor_only = false;
        self.repeat = next
            .repeat
            .map(|repeat| repeat.freeze(next.plan, self, prefs));
        Ok(())
    }

    /// The session is over and only its trace has to be drained.
    pub(super) fn finishing(&self) -> bool {
        self.handoff.is_none() && self.active.as_ref().is_some_and(|r| r.stopping)
    }

    /// What a press of the capture key ends now without leaving a recording.
    fn ends_unrecorded(&self) -> Option<(&'static str, &'static str)> {
        let waiting = self
            .handoff
            .as_ref()
            .map(|next| &next.plan)
            .or_else(|| self.countdown.as_ref().map(|(_, plan)| plan));
        if self.repeat.is_some() && self.active.is_none() {
            Some(("Series stopped", "No further run starts."))
        } else if waiting.is_some_and(Plan::saves) {
            Some(("Recording cancelled", "Nothing was recorded."))
        } else if self.monitoring() && !self.finishing() {
            Some(("Monitoring stopped", "Nothing was recorded."))
        } else {
            None
        }
    }
}

impl Desktop {
    pub(super) fn capture_failure(&mut self, error: anyhow::Error, sounds: bool) {
        self.session_failure("Not recording", error, sounds);
    }

    pub(super) fn session_failure(
        &mut self,
        title: &'static str,
        error: anyhow::Error,
        sounds: bool,
    ) {
        #[cfg(windows)]
        self.live.disarm_detection();
        self.live.cancel_handoff();
        self.live.forget_game();
        self.live.record_from_monitor = false;
        let reason = format!("{error:#}");
        if self.live.repeat.take().is_some() {
            self.series.stopped(&reason);
        }
        self.tell_player(title, reason, sounds);
        self.fail(error);
        self.select_page(Page::Capture);
    }

    /// Nothing starts, and whatever runs goes on. Without a word in the game the
    /// press would look like the start of a recording.
    pub(super) fn refuse_capture(&mut self, reason: &'static str) {
        let reason = self.prefs.language.text(reason);
        self.inform(reason);
        self.tell_player("Not recording", reason, self.prefs.capture_sounds);
    }

    // Close the monitor's trace before starting the new one. Discard its
    // preview, keep the exact target and start with a fresh recording timer.
    pub(super) fn record_monitor(&mut self) {
        self.record_monitor_for(false);
    }

    fn record_monitor_for(&mut self, foreground: bool) {
        if !self.live.can_record_monitor() {
            return;
        }
        let monitor = &self.live.active.as_ref().unwrap().plan;
        let fallback = monitor.source == Source::Native && monitor.path.is_some();
        let next = self
            .live
            .recording_plan(&self.prefs, monitor)
            .and_then(|plan| Ok((self.repetitions_of(&plan, foreground)?, plan)));
        let (repeat, plan) = match next {
            Ok(next) => next,
            Err(error) => {
                // The monitor is not at fault. Keep it and its HUD running.
                self.tell_player(
                    "Not recording",
                    format!("{error:#}"),
                    self.prefs.capture_sounds,
                );
                self.fail(error);
                return;
            }
        };
        if repeat.is_some() {
            self.series.resumed();
        }
        let resume = self.live.pin_for_return();
        self.live.stop();
        if let Some(resume) = resume {
            self.live.hud = true;
            self.live.resume_game = Some(resume);
        }
        self.live.handoff = Some(Handoff {
            plan,
            delay: Duration::from_secs(self.prefs.delay_s.min(60)),
            fallback,
            repeat,
        });
    }

    pub(super) fn finish_handoff(&mut self, monitor: Result<Option<ResultSet>>, sounds: bool) {
        if self.modal() {
            self.live.cancel_handoff();
            self.refuse_capture("Recording cancelled while a dialog was open.");
            return;
        }
        let silent =
            monitor.is_err_and(|error| error.is::<crate::native_capture::NoNativeEvents>());
        if let Err(error) = self.live.start_handoff(&self.prefs, silent) {
            self.capture_failure(error, sounds);
        } else if silent
            && let Some((_, plan)) = &self.live.countdown
            && plan.on_approval
        {
            self.inform(
                self.prefs.language.text(
                    "No native frames so far. Recording with the approved PresentMon console.",
                ),
            );
        }
    }

    pub(in crate::desktop) fn capture_shortcut(&mut self) {
        self.shortcut_with(platform::foreground_app);
    }

    /// A dialog in RustCapX is open. The key still stops a session, but starts none.
    pub(in crate::desktop) fn blocked_shortcut(&mut self) {
        let from_monitor = self.live.record_from_monitor && self.live.can_record_monitor();
        if from_monitor || self.live.finishing() || !self.live.busy() {
            self.refuse_capture("Close the open dialog in RustCapX first.");
        } else {
            self.stop_from_game(|app| app.live.stop());
        }
    }

    fn shortcut_with(&mut self, resolve: impl FnOnce() -> Result<platform::Target>) {
        if self.live.playback.is_some() {
            self.live.stop();
        }
        if self.live.record_from_monitor && self.live.can_record_monitor() {
            self.record_monitor_for(true);
            return;
        }
        // Never re-resolve on Stop. A foreground lookup failure is a hard
        // stop, even if the user previously picked a valid process manually.
        if !self.live.busy() && self.prefs.auto_target && self.prefs.source != Source::Replay {
            match resolve() {
                Ok(target) => {
                    // The manual picker remains independent of global capture.
                    let manual = std::mem::replace(&mut self.live.pid, target.pid.to_string());
                    self.toggle_for_target(true);
                    self.live.pid = manual;
                    return;
                }
                Err(e) => {
                    self.capture_failure(e, self.prefs.capture_sounds && !self.live.monitor_only);
                    return;
                }
            }
        }
        self.stop_from_game(Self::toggle_capture);
    }

    /// The HUD goes away with a monitor or a cancelled start just as it does when a
    /// recording begins. So say which of them it was.
    fn stop_from_game(&mut self, toggle: impl FnOnce(&mut Self)) {
        let ended = self.live.ends_unrecorded();
        toggle(self);
        if let Some((title, text)) = ended {
            let lang = self.prefs.language;
            self.inform(format!("{}. {}", lang.text(title), lang.text(text)));
            self.tell_player(title, lang.text(text), self.prefs.capture_sounds);
        }
    }
}
