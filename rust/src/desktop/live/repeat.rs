//! Only a user start can create a sequence. The next start needs both the
//! original recording's save and its independent quality check to succeed.
use super::*;
use crate::desktop::{
    records::{Record, Selection},
    series::{Measured, Repetitions},
};

#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;

pub(super) struct Repeat {
    budget: Repetitions,
    plan: Plan,
    hud: bool,
    delay_s: u64,
    auto_target: bool,
    foreground: bool,
    review: Option<Review>,
    #[cfg(windows)]
    process: Option<windows::Process>,
}

struct Review {
    selection: Selection,
    since: Instant,
    save: Option<Result<()>>,
    measurement: Option<Measured>,
}

impl Live {
    pub(in crate::desktop) fn review_repetition(&mut self, selection: Selection) -> bool {
        let Some(repeat) = &mut self.repeat else {
            return false;
        };
        repeat.review = Some(Review {
            selection,
            since: Instant::now(),
            save: None,
            measurement: None,
        });
        true
    }

    pub(in crate::desktop) fn repetition_measured(&mut self, sample: Measured) {
        if let Some(review) = self.repeat.as_mut().and_then(|r| r.review.as_mut())
            && review.selection == sample.selection
        {
            review.measurement = Some(sample);
        }
    }
}

impl Repeat {
    pub(super) fn replaying(&self) -> bool {
        self.plan.source == Source::Replay
    }

    pub(super) fn status(&self, live: &Live) -> Option<String> {
        let run = self.budget.completed + 1;
        let total = self.budget.total;
        if self.review.is_some() {
            return Some(format!("Checking run {run}/{total}…"));
        }
        if let Some(active) = &live.active {
            let seconds = active.recorded_s?;
            return (!active.stopping).then(|| format!("Run {run}/{total} · {seconds:.1}s"));
        }
        let (deadline, _) = live.countdown.as_ref()?;
        let seconds = deadline
            .saturating_duration_since(Instant::now())
            .as_secs_f64();
        Some(if seconds == 0. && live.checking_folder() {
            format!("Run {run}/{total} · Checking folder…")
        } else {
            format!("Run {run}/{total} in {seconds:.1}s")
        })
    }

    // System details are collected anew for every recording and kept out of
    // both sides of this final comparison.
    pub(super) fn check_start(&self, plan: &Plan) -> Result<()> {
        ensure!(
            plan == &self.plan && !plan.monitor_only,
            "The benchmark target or options changed."
        );
        #[cfg(windows)]
        if let Some(process) = &self.process {
            ensure!(process.running(), "The benchmark process exited.");
            ensure!(
                !self.foreground || platform::foreground_pid() == Some(plan.pid),
                "The original game is no longer in the foreground."
            );
        }
        Ok(())
    }

    fn validate(&self, app: &mut Desktop) -> Result<()> {
        ensure!(
            !app.modal() && !app.allow_close && !app.pacer.timer_active(),
            "A dialog, shutdown or timer check interrupted the series."
        );
        // Do not resume a missed countdown after a long suspension. Allow
        // the normal ten-second folder preflight to finish first.
        if let Some((deadline, _)) = &app.live.countdown {
            ensure!(
                Instant::now().saturating_duration_since(*deadline) < Duration::from_secs(10),
                "The benchmark countdown expired while RustCapX was paused."
            );
        }
        let pid = if self.foreground {
            self.plan.pid
        } else {
            app.live
                .target_pid(&app.prefs)
                .map_err(anyhow::Error::msg)?
        };
        ensure!(
            self.hud == app.live.hud
                && self.delay_s == app.prefs.delay_s
                && self.auto_target == app.prefs.auto_target
                && self.plan == app.live.options(&app.prefs, pid),
            "The target or recording options changed."
        );
        #[cfg(windows)]
        if let Some(process) = &self.process {
            ensure!(process.running(), "The benchmark process exited.");
        }
        Ok(())
    }
}

/// The save queue and analysis queue finish independently. A successful save
/// on another record cannot release this one.
fn saved(plan: &Plan, record: &Record, selection: Selection) -> Result<()> {
    ensure!(selection.record == record.id, "The recording changed.");
    if !plan.saves() {
        return Ok(());
    }
    let report = record
        .data
        .metadata
        .get("capture")
        .context("Missing capture report.")?;
    ensure!(
        report["end"] == "complete"
            && report["pid"] == plan.pid
            && record
                .data
                .runs
                .get(selection.run)
                .is_some_and(|r| r.id.pid == plan.pid),
        "The recording ended early or the target changed."
    );
    ensure!(!record.unsaved, "The recording was not saved.");
    ensure!(
        record.path.as_deref().and_then(Path::parent) == Some(plan.directory.as_path()),
        "The recording destination changed."
    );
    Ok(())
}

impl Desktop {
    pub(super) fn arm_benchmark(&mut self, foreground: bool) -> Result<()> {
        let Some(budget) = self
            .series
            .repetitions()
            .filter(|_| !self.live.monitor_only || self.prefs.source == Source::Replay)
        else {
            return self.live.arm(&self.prefs);
        };
        let plan = self.live.plan(&self.prefs)?;
        #[cfg(not(windows))]
        ensure!(!plan.saves(), "Live repetitions require Windows.");
        #[cfg(windows)]
        self.live.disarm_detection();
        let repeat = Repeat {
            budget,
            hud: self.live.hud,
            auto_target: self.prefs.auto_target,
            delay_s: self.prefs.delay_s,
            foreground,
            review: None,
            #[cfg(windows)]
            process: plan
                .saves()
                .then(|| windows::Process::pin(plan.pid))
                .transpose()?,
            plan,
        };
        self.live
            .schedule(repeat.plan.clone(), Duration::from_secs(repeat.delay_s))?;
        self.live.repeat = Some(repeat);
        Ok(())
    }

    pub(super) fn advance_repetitions(&mut self) {
        let Some(mut repeat) = self.live.repeat.take() else {
            return;
        };
        match self.continue_series(&mut repeat) {
            Ok(true) => self.live.repeat = Some(repeat),
            Ok(false) => {}
            Err(error) => {
                // Never discard the current recording or hide a save error.
                self.live.countdown = None;
                if !self.notice.as_ref().is_some_and(|note| note.error) {
                    self.fail(error.context("Automatic repetitions stopped"));
                }
            }
        }
    }

    fn continue_series(&mut self, repeat: &mut Repeat) -> Result<bool> {
        ensure!(
            self.series.repetitions() == Some(repeat.budget),
            "The series changed."
        );
        // Keep checking for interruptions whenever another start is possible.
        // The last completed capture can outlive its target during review.
        let last = repeat.budget.completed + 1 == repeat.budget.total;
        if repeat.review.is_none() || !last {
            repeat.validate(self)?;
        }
        let Some(review) = &mut repeat.review else {
            return Ok(true);
        };
        ensure!(
            last || review.since.elapsed() < Duration::from_secs(60),
            "The last run took too long to verify."
        );
        let selection = review.selection;
        let record = self
            .find(selection.record)
            .context("The last recording was closed.")?;
        // Latch the original write's outcome. A subsequent manual save cannot
        // rescue a failed repetition while its measurement is still pending.
        if review.save.is_none() && !self.jobs.saving(selection.record) {
            review.save = Some(saved(&repeat.plan, record, selection));
        }
        if self.jobs.measuring(selection.record) {
            return Ok(true);
        }
        let Some(save) = review.save.take() else {
            return Ok(true);
        };
        save?;
        let measurement = review
            .measurement
            .take()
            .context("The benchmark measurement failed.")?;
        self.accept_repetition(measurement)?;
        if last {
            // Even if outlier replacement is enabled, all extra runs are manual.
            return Ok(false);
        }
        repeat.budget.completed += 1;
        // Reuse the normal folder check, fresh system snapshot and countdown.
        // The first start delay is not added to the pause.
        self.live
            .schedule(repeat.plan.clone(), repeat.budget.pause)?;
        repeat.review = None;
        Ok(true)
    }
}
