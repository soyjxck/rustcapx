//! Opt-in foreground monitoring. State belongs to Live, never to Preferences.

#[cfg(test)]
mod tests;
#[cfg(windows)]
use super::{Desktop, Ui, platform, small};
use super::{Duration, Instant, Live, Plan, Preferences, Result, Source, ensure};

const POLL: Duration = Duration::from_millis(500);
const STABLE: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Trigger {
    last_poll: Option<Instant>,
    candidate: Option<(u32, Instant)>,
    checked: bool,
    started: Option<u32>,
}

impl Trigger {
    fn pause(&mut self) {
        self.candidate = None;
        self.checked = false;
    }

    // Verify a stable PID once per focus change. Even after the monitor timer
    // expires, refocusing that process must not start an endless series of runs.
    fn sample(&mut self, now: Instant, foreground: impl FnOnce() -> Option<u32>) -> Option<u32> {
        if let Some(previous) = self.last_poll {
            let gap = now.saturating_duration_since(previous);
            if gap < POLL {
                return None;
            }
            if gap > Duration::from_secs(2) {
                self.pause();
            }
        }
        self.last_poll = Some(now);
        let Some(pid) = foreground().filter(|&p| p != 0 && Some(p) != self.started) else {
            self.pause();
            return None;
        };
        if self.candidate.is_none_or(|(id, _)| id != pid) {
            self.candidate = Some((pid, now));
            self.checked = false;
        }
        let (_, since) = self.candidate?;
        if self.checked || now.saturating_duration_since(since) < STABLE {
            return None;
        }
        self.checked = true;
        Some(pid)
    }
}

impl Live {
    fn automatic_plan(&self, prefs: &Preferences, pid: u32) -> Result<Plan> {
        // Gate before plan(), which can inspect an external console's path.
        ensure!(
            !self.busy()
                && self.monitor_only
                && prefs.source == Source::Native
                && pid != 0
                && pid != std::process::id(),
            "Automatic monitoring requires an idle native monitor and a game window."
        );
        let mut plan = self.plan(prefs)?;
        plan.pid = pid;
        plan.path = None;
        plan.pc_latency = false;
        plan.sensors = None;
        plan.obs = false;
        plan.attach_system = false;
        Ok(plan)
    }
}

#[cfg(windows)]
pub(super) struct Watch {
    game: platform::Game,
    selected: u32,
    trigger: Trigger,
}

#[cfg(windows)]
impl Live {
    pub(super) fn disarm_detection(&mut self) {
        self.watch = None;
    }
}

#[cfg(windows)]
impl Desktop {
    pub(super) fn automatic_control(&mut self, ui: &mut Ui) {
        let pid = self.live.target_pid(&self.prefs).ok();
        if self
            .live
            .watch
            .as_ref()
            .is_some_and(|w| Some(w.selected) != pid)
        {
            self.live.disarm_detection();
        }
        let target = self.live.targets.iter().find(|t| Some(t.pid) == pid);
        let name = self
            .live
            .watch
            .as_ref()
            .map(|w| &w.game.name)
            .or_else(|| target.map(|t| &t.name));
        let mut enabled = self.live.watch.is_some();
        let label = name.map_or_else(
            || "Auto-monitor this session".into(),
            |name| format!("Auto-monitor {name} this session"),
        );
        if ui.add_enabled(name.is_some(), egui::Checkbox::new(&mut enabled, label))
            .on_hover_text("Choose a game with Find windows. While idle, RustCapX checks foreground focus twice a second, even when minimized.")
            .changed()
        {
            if enabled {
                if let Some(t) = target && let Some(game) = platform::Game::selected(t) {
                    self.live.watch = Some(Watch { game, selected: t.pid, trigger: Trigger::default() });
                    ui.ctx().request_repaint_after(POLL);
                } else {
                    self.fail(anyhow::anyhow!("Cannot verify the selected executable. Refresh Find windows and select the game again."));
                }
            } else {
                self.live.disarm_detection();
            }
        }
        if self.live.watch.is_some() {
            small(
                ui,
                "Starts after 1 s in focus, once per process, including relaunches. No delay, sensors, OBS or saves. Stop disables it.",
            );
        }
    }

    pub(in crate::desktop) fn detect_game(&mut self, ctx: &egui::Context, closing: bool) {
        let Some(watch) = self.live.watch.as_ref() else {
            return;
        };
        if closing
            || self.allow_close
            || self.prefs.source != Source::Native
            || !self.live.monitor_only
            || self.live.target_pid(&self.prefs) != Ok(watch.selected)
        {
            self.live.disarm_detection();
            return;
        }
        // Keep a wakeup scheduled across monitor completion and minimization.
        ctx.request_repaint_after(POLL + Duration::from_millis(50));
        let paused = self.live.busy()
            || self.modal()
            || self.screenshot.is_some()
            || self.jobs.busy()
            || self.pacer.timer_active();
        let Some(watch) = self.live.watch.as_mut() else {
            return;
        };
        if paused {
            watch.trigger.pause();
            return;
        }
        let Some(pid) = watch
            .trigger
            .sample(Instant::now(), platform::foreground_pid)
        else {
            return;
        };
        let Some(_pin) = watch.game.pin_foreground(pid) else {
            return;
        };
        // No countdown gap between the last focus check and the native open.
        let result = self
            .live
            .automatic_plan(&self.prefs, pid)
            .and_then(|plan| self.live.begin(plan));
        if let Err(error) = result {
            self.live.disarm_detection();
            self.fail(error.context("Automatic monitoring disabled"));
            return;
        }
        self.live.pid = pid.to_string();
        self.live.readout = Default::default();
        self.live.record_from_monitor = false;
        if let Some(watch) = self.live.watch.as_mut() {
            watch.selected = pid;
            watch.trigger.started = Some(pid);
        }
        self.inform(format!(
            "Monitoring PID {pid} automatically. Stop disables automatic monitoring."
        ));
    }
}
