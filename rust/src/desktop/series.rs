//! Repeated benchmarks. Automatic runs require an explicit first start. This history
//! owns only IDs and small summaries, never duplicate frame or sensor buffers.
//! A cut-off or lossy recording stays open, but it is neither ranked nor combined.
mod controls;
mod quality;
pub(super) use quality::losses;
#[cfg(test)]
mod tests;

use super::{
    Desktop, Page,
    records::{Id, Job, Selection},
    settings::Source,
};
use crate::{
    analysis,
    edit::{Metric, OutlierRule},
    model::{Metrics, Run, Session},
};
use quality::Quality;
use std::{sync::Arc, time::Duration};

const OTHER_TARGET: &str =
    "Different target, duration or recording options. Reset to begin a new series.";
/// How many of the recordings that do not count the panel lists, the latest ones.
const LISTED_LEFT_OUT: usize = 3;
const RUNS: std::ops::RangeInclusive<usize> = 3..=10;
const PAUSE: std::ops::RangeInclusive<u64> = 1..=300;

/// A fixed budget. Rejected runs and outlier replacements never extend it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Repetitions {
    epoch: u64,
    pub completed: usize,
    pub total: usize,
    pub pause: Duration,
    rule: OutlierRule,
    replace: bool,
    allow_restart: bool,
    auto_combine: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Setup {
    pub source: Source,
    pub pid: u32,
    pub duration: Duration,
    pub sensors: Option<crate::recording::Sampling>,
    pub pc_latency: bool,
    /// None when the HUD was switched during this measurement.
    pub hud_requested: Option<bool>,
    pub obs_requested: bool,
    pub console: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    setup: Setup,
    application: String,
    runtime: String,
}

impl Target {
    // Matching by executable name is a series grouping preference, never
    // authorization to capture. Each recording still needs a selected PID.
    fn compatible(&self, next: &Self, allow_restart: bool) -> bool {
        if self == next {
            return true;
        }
        if !allow_restart
            || self.setup.source == Source::Replay
            || self.setup.pid == 0
            || next.setup.pid == 0
            || self.setup.pid == next.setup.pid
            || self.runtime != next.runtime
            || self.application.len() <= 4
            || !self.application.to_ascii_lowercase().ends_with(".exe")
            || !self.application.eq_ignore_ascii_case(&next.application)
        {
            return false;
        }
        let mut expected = self.setup.clone();
        expected.pid = next.setup.pid;
        expected == next.setup
    }
}

/// A live session whose HUD may show the completed runs.
pub(super) struct Viewer<'a> {
    pub setup: Setup,
    /// A monitor is no run, so its options say nothing about the next one.
    pub monitor: bool,
    /// The newest frames, which name the executable and its runtime.
    pub stream: Option<&'a Run>,
}

impl Viewer<'_> {
    /// Whether a recording of this session would join the series.
    fn sees(&self, target: &Target, allow_restart: bool) -> bool {
        let mut setup = self.setup.clone();
        if self.monitor {
            setup = Setup {
                pid: setup.pid,
                ..target.setup.clone()
            };
        }
        // The same process. Its busiest stream of the moment may use another runtime.
        if setup == target.setup {
            return true;
        }
        self.stream.is_some_and(|run| {
            let next = Target {
                setup,
                application: run.id.application.clone(),
                runtime: run.runtime.clone(),
            };
            target.compatible(&next, allow_restart)
        })
    }
}

pub(super) struct Measure {
    epoch: u64,
    target: Target,
    pub(super) selection: Selection,
    automatic: bool,
    data: Arc<Session>,
}

pub(super) struct Measured {
    epoch: u64,
    target: Target,
    pub(super) selection: Selection,
    automatic: bool,
    streams: usize,
    /// The figures of a full repetition, or why the recording is none.
    outcome: Result<(Metrics, Quality), String>,
}

impl Measure {
    pub fn run(self) -> Measured {
        let requested = self.target.setup.duration;
        Measured {
            epoch: self.epoch,
            outcome: if self.target.setup.hud_requested.is_none() {
                Err(
                    "Overlay toggled during the run. Keep it on or off for the full measurement."
                        .into(),
                )
            } else {
                quality::inspect(&self.data, self.selection.run, requested)
            },
            target: self.target,
            selection: self.selection,
            automatic: self.automatic,
            streams: self.data.runs.len(),
        }
    }
}

struct Row {
    selection: Selection,
    metrics: Metrics,
    quality: Quality,
    streams: usize,
}

/// A recording without a place in the series. It stays open like every other one.
struct LeftOut {
    selection: Selection,
    reason: String,
}

pub(super) struct Series {
    enabled: bool,
    count: usize,
    rule: OutlierRule,
    replace: bool,
    auto_combine: bool,
    allow_restart: bool,
    automatic: bool,
    pause_s: u64,
    target: Option<Target>,
    epoch: u64,
    rows: Vec<Row>,
    left_out: Vec<LeftOut>,
    note: String,
    expanded: Option<Selection>,
}

impl Default for Series {
    fn default() -> Self {
        Self {
            enabled: false,
            count: 3,
            rule: OutlierRule::default(),
            replace: false,
            auto_combine: false,
            allow_restart: false,
            automatic: false,
            pause_s: 5,
            target: None,
            epoch: 0,
            rows: Vec::new(),
            left_out: Vec::new(),
            note: String::new(),
            expanded: None,
        }
    }
}

impl Series {
    pub(super) fn repetitions(&self) -> Option<Repetitions> {
        (self.enabled
            && self.automatic
            && RUNS.contains(&self.count)
            && PAUSE.contains(&self.pause_s)
            && self.rows.len() < self.count)
            .then_some(Repetitions {
                epoch: self.epoch,
                completed: self.rows.len(),
                total: self.count,
                pause: Duration::from_secs(self.pause_s),
                rule: self.rule,
                replace: self.replace,
                allow_restart: self.allow_restart,
                auto_combine: self.auto_combine,
            })
    }

    /// Only display completed runs of the current benchmark. The inactive
    /// editor previews the enabled series. Other targets do not inherit it.
    pub(super) fn history(&self, live: Option<&Viewer>) -> Vec<Metrics> {
        let shown = |target: &Target| live.is_none_or(|v| v.sees(target, self.allow_restart));
        if !self.enabled || !self.target.as_ref().is_some_and(shown) {
            return Vec::new();
        }
        self.rows.iter().map(|row| row.metrics.clone()).collect()
    }

    /// Automatic repetitions ended early. The reason stays in the panel until the next run.
    pub(super) fn stopped(&mut self, reason: &str) {
        self.note = format!("Automatic repetitions stopped. {reason}");
    }

    pub(super) fn resumed(&mut self) {
        self.note.clear();
    }

    #[cfg(test)]
    pub(super) fn note(&self) -> &str {
        &self.note
    }

    fn reset(&mut self) {
        self.target = None;
        self.rows.clear();
        self.left_out.clear();
        self.note.clear();
        self.expanded = None;
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub fn forget(&mut self, id: Id) {
        if self.expanded.is_some_and(|s| s.record == id) {
            self.expanded = None;
        }
        self.rows.retain(|r| r.selection.record != id);
        self.left_out.retain(|r| r.selection.record != id);
        if self.rows.is_empty() {
            self.target = None;
        }
    }

    fn deviations(&self) -> Vec<Option<f64>> {
        let values: Vec<_> = self
            .rows
            .iter()
            .map(|r| Some(self.rule.metric.of(&r.metrics)))
            .collect();
        analysis::deviations_pct(&values)
    }

    fn outlier(&self, deviation: Option<f64>) -> bool {
        self.rows.len() >= 3 && deviation.is_some_and(|n| n.abs() > self.rule.limit_pct)
    }

    fn worst(&self) -> Option<usize> {
        self.deviations()
            .into_iter()
            .enumerate()
            .filter_map(|(i, d)| d.filter(|_| self.outlier(d)).map(|d| (i, d.abs())))
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(i, _)| i)
    }

    fn ready(&self) -> bool {
        self.rows.len() == self.count && (!self.replace || self.worst().is_none())
    }

    fn measure(&self, setup: Setup, selection: Selection, data: Arc<Session>) -> Option<Measure> {
        if !self.enabled || self.ready() {
            return None;
        }
        let run = data.runs.get(selection.run)?;
        let target = Target {
            setup,
            application: run.id.application.clone(),
            runtime: run.runtime.clone(),
        };
        Some(Measure {
            epoch: self.epoch,
            target,
            selection,
            automatic: false,
            data,
        })
    }

    /// Returns true only on transition into the completed state. Never discard
    /// an original recording, even when a late sample replaces an outlier.
    fn accept(&mut self, sample: Measured) -> bool {
        let record = sample.selection.record;
        if !self.enabled
            || sample.epoch != self.epoch
            || self.ready()
            || self.rows.iter().any(|r| r.selection.record == record)
            || self.left_out.iter().any(|r| r.selection.record == record)
        {
            return false;
        }
        let outcome = if self
            .target
            .as_ref()
            .is_some_and(|t| !t.compatible(&sample.target, self.allow_restart))
        {
            Err(OTHER_TARGET.to_owned())
        } else if sample.automatic
            && sample
                .outcome
                .as_ref()
                .is_ok_and(|(_, quality)| quality.ended_early)
        {
            Err("The last run ended early.".to_owned())
        } else {
            sample.outcome
        };
        let (metrics, quality) = match outcome {
            Ok(measured) => measured,
            // Neither the target nor the ranking may depend on such a run.
            Err(reason) => {
                self.left_out.push(LeftOut {
                    selection: sample.selection,
                    reason,
                });
                return false;
            }
        };
        self.target = Some(sample.target);
        self.note.clear();
        if self.rows.len() == self.count {
            let Some(worst) = self.worst() else {
                return false;
            };
            self.rows.remove(worst);
            self.note =
                "Replaced the largest deviation. The previous run remains in the library.".into();
        }
        self.rows.push(Row {
            selection: sample.selection,
            metrics,
            quality,
            streams: sample.streams,
        });
        self.ready()
    }
}

impl Desktop {
    pub(super) fn queue_series(&mut self, setup: Setup) {
        let automatic = self.live.review_repetition(self.current);
        if let Some(mut request) =
            self.series
                .measure(setup, self.current, self.selected().data.clone())
        {
            request.automatic = automatic;
            self.jobs.push(Job::Measure(request));
            self.select_page(Page::Capture);
        }
    }

    pub(super) fn series_measured(&mut self, sample: Measured) {
        // A late result from a cancelled sequence must never become a manual run.
        if sample.automatic {
            self.live.repetition_measured(sample);
            return;
        }
        self.apply_measurement(sample);
    }

    pub(super) fn accept_repetition(&mut self, sample: Measured) -> anyhow::Result<()> {
        let selection = sample.selection;
        self.apply_measurement(sample);
        if let Some(excluded) = self
            .series
            .left_out
            .last()
            .filter(|row| row.selection == selection)
        {
            anyhow::bail!("{}", excluded.reason);
        }
        anyhow::ensure!(
            self.series
                .rows
                .last()
                .is_some_and(|row| row.selection == selection),
            "The last run did not pass the benchmark checks."
        );
        Ok(())
    }

    fn apply_measurement(&mut self, sample: Measured) {
        if self.find(sample.selection.record).is_none() {
            return;
        }
        let previous = self.series.left_out.len();
        let ready = self.series.accept(sample);
        if self.series.left_out.len() > previous
            && let Some(run) = self.series.left_out.last()
            && !self.notice.as_ref().is_some_and(|note| note.error)
        {
            self.inform(format!("Excluded from benchmark series. {}", run.reason));
        }
        if ready && self.series.auto_combine {
            self.combine_series();
        }
    }

    fn combine_series(&mut self) {
        let selected: Vec<_> = self
            .series
            .rows
            .iter()
            .filter_map(|r| {
                self.find(r.selection.record)
                    .map(|s| (s.data.clone(), r.selection.run))
            })
            .collect();
        if selected.len() == self.series.rows.len() && selected.len() >= 2 {
            self.jobs.push(Job::Merge(selected));
        }
    }
}
