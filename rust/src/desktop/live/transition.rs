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

impl Live {
    pub(in crate::desktop) fn cancel_handoff(&mut self) {
        self.handoff = None;
        if self.active.as_ref().is_none_or(|r| r.plan.monitor_only) {
            self.resume_game = None;
        }
    }

    pub(super) fn sound_enabled(&self) -> bool {
        self.active
            .as_ref()
            .map(|r| &r.plan)
            .or_else(|| self.countdown.as_ref().map(|(_, plan)| plan))
            .is_some_and(|p| p.sounds && (p.saves() || self.handoff.is_some()))
    }

    pub(super) fn can_record_monitor(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|r| r.plan.monitor_only && r.plan.source != Source::Replay && !r.stopping)
    }

    pub(super) fn start_handoff(&mut self) -> Result<()> {
        let (plan, delay) = self.handoff.take().context("No recording requested")?;
        ensure!(plan.saves() && !self.busy(), "The monitor is still active");
        self.schedule(plan, delay)?;
        self.monitor_only = false;
        Ok(())
    }
}

impl Desktop {
    pub(super) fn capture_failure(&mut self, error: anyhow::Error, sounds: bool) {
        #[cfg(windows)]
        self.live.disarm_detection();
        self.live.cancel_handoff();
        self.live.resume_game = None;
        self.live.repeat = None;
        self.live.record_from_monitor = false;
        if sounds {
            cues::play(Cue::Failed);
        }
        self.fail(error);
        self.select_page(Page::Capture);
    }

    // Close the monitor's trace before starting the new one. Discard its
    // preview, keep the exact target and start with a fresh recording timer.
    pub(super) fn record_monitor(&mut self) {
        if !self.live.can_record_monitor() {
            return;
        }
        let mut plan = self.live.active.as_ref().unwrap().plan.clone();
        plan.monitor_only = false;
        plan.duration = Duration::from_secs(self.prefs.duration_s.clamp(1, 3600));
        let delay = Duration::from_secs(self.prefs.delay_s.min(60));
        let resume = self.live.pin_for_return();
        // Never carry the optional monitor fallback over to a native recording.
        if plan.source == Source::Native {
            plan.path = None;
        }
        self.live.stop();
        if let Some(resume) = resume {
            self.live.hud = true;
            self.live.resume_game = Some(resume);
        }
        self.live.handoff = Some((plan, delay));
    }

    pub(in crate::desktop) fn capture_shortcut(&mut self) {
        self.shortcut_with(platform::foreground_app);
    }

    fn shortcut_with(&mut self, resolve: impl FnOnce() -> Result<platform::Target>) {
        if self.live.playback.is_some() {
            self.live.stop();
        }
        if self.live.record_from_monitor && self.live.can_record_monitor() {
            self.record_monitor();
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
        self.toggle_capture();
    }
}
