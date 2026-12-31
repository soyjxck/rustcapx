//! Repeated benchmarks. Automatic runs require an explicit first start. This history
//! owns only IDs and small summaries, never duplicate frame or sensor buffers.
//! A cut-off or lossy recording stays open, but it is neither ranked nor combined.
mod quality;
pub(super) use quality::losses;
#[cfg(test)]
mod tests;

use super::{
    Desktop, Page,
    records::{Id, Job, Selection},
    settings::{Source, choice},
    theme::*,
};
use crate::{
    analysis,
    edit::{Metric, OutlierRule},
    model::{Metrics, Session},
};
use eframe::egui::{self, RichText, Ui};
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
    pub(super) fn history(&self, setup: Option<&Setup>) -> Vec<Metrics> {
        if !self.enabled
            || self
                .target
                .as_ref()
                .is_none_or(|target| setup.is_some_and(|setup| *setup != target.setup))
        {
            return Vec::new();
        }
        self.rows.iter().map(|row| row.metrics.clone()).collect()
    }

    fn reset(&mut self) {
        self.target = None;
        self.rows.clear();
        self.left_out.clear();
        self.note.clear();
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub fn forget(&mut self, id: Id) {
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

    /// Says why recordings do not count. Returns one to open.
    fn show_left_out(&self, ui: &mut Ui) -> Option<Selection> {
        if self.left_out.is_empty() {
            return None;
        }
        let mut view = None;
        let earlier = self.left_out.len().saturating_sub(LISTED_LEFT_OUT);
        for run in &self.left_out[earlier..] {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(colors(ui).gold, format!("Not counted  ·  {}", run.reason));
                if ui.small_button("View").clicked() {
                    view = Some(run.selection);
                }
            });
        }
        if earlier > 0 {
            small(ui, format!("{earlier} earlier ones do not count either."));
        }
        small(
            ui,
            "These recordings stay open. Repeat the run, or pin it in Compare to use it anyway.",
        );
        view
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

    pub(super) fn series_panel(&mut self, ui: &mut Ui, monitoring: bool) {
        let pal = colors(ui);
        let busy = self.live.busy();
        let mut compare = false;
        let mut combine = false;
        let mut view = None;
        let s = &mut self.series;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(!busy && !monitoring, |ui| {
                if choice(
                    ui,
                    "Benchmark series",
                    "Group repeated captures of one target. Each recording stays in the library.",
                    &mut s.enabled,
                ) {
                    s.epoch = s.epoch.wrapping_add(1);
                }
            });
            if !s.enabled {
                return;
            }
            if monitoring {
                small(ui, "Monitoring pauses the series. No run is added.");
            }
            if !monitoring && s.rows.len() < s.count {
                ui.add_enabled_ui(!busy, |ui| {
                    choice(
                        ui,
                        "Repeat automatically",
                        "Start once to fill the remaining runs on the same process. Stop cancels further runs. Replace outliers manually.",
                        &mut s.automatic,
                    );
                    if s.automatic {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Pause between runs");
                            ui.add(egui::DragValue::new(&mut s.pause_s).range(PAUSE).suffix(" s"));
                            small(ui, "The start delay applies only to the first run.");
                        });
                    }
                });
            }
            let ready = s.ready();
            ui.horizontal_wrapped(|ui| {
                badge(ui, &format!("{} of {} runs", s.rows.len(), s.count), if ready { pal.trace } else { pal.neutral });
                if ready {
                    badge(ui, "Complete", pal.trace);
                }
                if let Some(target) = &s.target {
                    small(ui, format!("{}  ·  {}  ·  {} s", target.setup.source.name(), target.application, target.setup.duration.as_secs()));
                    if s.allow_restart && target.setup.source != Source::Replay {
                        small(ui, "Restarts allowed");
                    }
                }
                if ui.add_enabled(!busy, secondary("Reset series")).on_hover_text("Clear only this history. Keep all records.").clicked() {
                    s.reset();
                }
            });
            if s.rows.is_empty() {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Runs");
                        ui.add(egui::DragValue::new(&mut s.count).range(RUNS));
                        ui.label("Mark deviations over");
                        ui.add(egui::DragValue::new(&mut s.rule.limit_pct).speed(0.1).range(0.1..=100.).suffix("%"));
                        ui.label("from median");
                        for (metric, label) in [(Metric::P1Fps, "P1 FPS"), (Metric::AvgFps, "Average"), (Metric::P99Ms, "P99 ms")] {
                            if option(ui, label, s.rule.metric == metric).clicked() {
                                s.rule.metric = metric;
                            }
                        }
                    });
                    choice(
                        ui,
                        "Replace outliers",
                        "When full, the next run replaces the largest deviation until every run is within the limit.",
                        &mut s.replace,
                    );
                    if choice(
                        ui,
                        "Allow game restarts",
                        "Match a new PID by executable name and runtime. Select the new window for each run. Different copies with the same name can match.",
                        &mut s.allow_restart,
                    ) {
                        s.epoch = s.epoch.wrapping_add(1);
                    }
                    choice(ui, "Combine when complete", "Open a new unsaved group with the selected streams. Save it after review.", &mut s.auto_combine);
                });
                small(ui, "Uses present intervals from the busiest stream by frame count. Keep the game, scene and settings consistent. Runs that end well before their duration or lose trace events do not count.");
            } else {
                let metric = match s.rule.metric {
                    Metric::AvgFps => "average FPS",
                    Metric::P99Ms => "P99 ms",
                    _ => "P1 FPS",
                };
                let policy = if s.replace { "replace outliers" } else { "mark only" };
                small(ui, format!("Present timing  ·  {}% from median {metric}  ·  {policy}", s.rule.limit_pct));
                egui::Grid::new("series readings").striped(true).spacing([18., 7.]).show(ui, |ui| {
                    for text in ["Run", "Length", "Average FPS", "P1 FPS", "P99 ms", "Deviation", ""] {
                        small(ui, text);
                    }
                    ui.end_row();
                    for (i, (row, delta)) in s.rows.iter().zip(s.deviations()).enumerate() {
                        let quality = &row.quality;
                        let flagged = s.outlier(delta);
                        let color = if flagged { pal.gold } else { pal.text };
                        let mut label = format!("#{}", i + 1);
                        if row.streams > 1 {
                            label.push_str(&format!("  ·  stream {}/{}", row.selection.run + 1, row.streams));
                        }
                        ui.colored_label(color, label);
                        let length = RichText::new(format!("{:.1} s", quality.length_s));
                        ui.monospace(length.color(if quality.ended_early { pal.gold } else { pal.text }))
                            .on_hover_text(&quality.basis);
                        for value in [row.metrics.avg_fps, row.metrics.p1_fps, row.metrics.p99_ms] {
                            ui.monospace(number(Some(value), 2));
                        }
                        let d = delta.map(|n| format!("{n:+.2}%")).unwrap_or_else(|| "—".into());
                        ui.colored_label(color, if flagged { format!("{d}  outlier") } else { d });
                        ui.horizontal(|ui| {
                            if ui.small_button("View").clicked() {
                                view = Some(row.selection);
                            }
                            let notes = match quality.notes.len() {
                                0 => return,
                                1 => "1 note".to_owned(),
                                count => format!("{count} notes"),
                            };
                            small(ui, notes).on_hover_text(quality.notes.join("\n"));
                        });
                        ui.end_row();
                    }
                });
                let bursts = s.rows.iter().filter(|r| r.quality.bursts).count();
                if bursts > 0 {
                    let runs = if bursts == 1 { "1 run shows".to_owned() } else { format!("{bursts} runs show") };
                    ui.colored_label(pal.gold, format!("{runs} bursts or frame generation. For visible stutter, compare measured display intervals."));
                }
                if !ready && s.rows.len() == s.count {
                    small(ui, "Start another run to replace the largest deviation.");
                }
                if ready {
                    small(ui, "Series complete. Reset to collect another set. Later captures stay separate.");
                }
                ui.horizontal_wrapped(|ui| {
                    compare = ui
                        .add_enabled(s.rows.len() >= 2, secondary(if self.pins.is_empty() { "Compare series" } else { "Replace pins and compare" }))
                        .clicked();
                    combine = ui.add_enabled(s.ready() && !self.jobs.busy(), action(ui, "Combine series")).clicked();
                });
            }
            view = s.show_left_out(ui).or(view);
            if !s.note.is_empty() {
                ui.colored_label(pal.gold, &s.note);
            }
        });
        if let Some(selection) = view {
            self.select(selection);
            self.navigate(Page::Analysis);
        }
        if compare {
            self.pins = self.series.rows.iter().map(|r| r.selection).collect();
            self.comparison = None;
            self.show_report();
        }
        if combine {
            self.combine_series();
        }
    }
}
