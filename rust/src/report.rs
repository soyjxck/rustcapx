//! A table of runs: which ones fall out of line, which ones count, and what those amount to
//! together.
//!
//! - **An outlier** is further from the median of a figure than a limit, in percent of the median.
//!   That is CapFrameX's rule with its defaults, 3 % in P1. It needs three runs that have the
//!   figure, because two are always equally far from their median. A rule that flags every run has
//!   not found out which ones are off, so it leaves none out.
//! - **A choice by hand** wins over the rule. A run excluded by hand does not move the median
//!   either, as if it were not in the list. Choices belong to recordings: they follow them when the
//!   list changes and go with them.
//! - **Together** means one sample of all intervals of the included runs, in which every frame
//!   weighs the same. It is never an average of the runs' own figures. Only stutter is judged run by
//!   run and added up, because the pace of one run says nothing about a stutter in another.
//! - **Not available** is no number. A run without an interval of the timing does not move the
//!   median and cannot be included. A figure that an included run lacks has no value for all of
//!   them together.

use super::{Language, note, wrap};
use crate::desktop::{
    Desktop,
    input::{commit_field, number},
    library::library_tip as tip,
    records::Job,
    ui::*,
};
use gpui::{Context, Div, FontWeight, Hsla, Role, Toggled, div, prelude::*};
use std::cmp::Ordering;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use crate::analysis;
use crate::model::{Frame, Metrics, Run, Session, StreamId, Timing};

/// Fewer runs than this have no outlier.
const MIN_RUNS_FOR_OUTLIERS: usize = 3;

/// What rounding may add to a distance: 92.7 is 3.000000000000003 % more than 90.
const ROUNDING_PCT: f64 = 1e-9;

/// The longest name in characters. Titles come from files and can have any length.
const MAX_NAME: usize = 120;

/// Stands where a figure is not available.
const NO_VALUE: &str = "—";

/// Everything the panel keeps from one frame to the next.
#[derive(Default)]
pub struct Report {
    rule: Rule,
    columns: Columns,
    sort: Option<Sort>,
    /// Whether copied numbers have a decimal comma.
    decimal_comma: bool,
    picker: Option<Picker>,
    scroll: gpui::ScrollHandle,
    /// The revision and the timing the fields below stand for.
    source: Option<(u64, Timing)>,
    rows: Vec<Row>,
    /// The positions of the included runs and what those amount to together.
    together: (Vec<usize>, Tally),
}

/// Each refresh computes one set of inclusions for the summary, table and combined record.
/// The revision changes with the compared runs and their names.
pub(super) fn show(
    state: &mut Report,
    runs: &[(&str, &Run)],
    timing: Timing,
    revision: u64,
    sources: &[(Arc<Session>, usize)],
    lang: Language,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    state.refresh(runs, timing, revision);
    if runs.is_empty() {
        return card(p)
            .child(heading(lang.text("Runs"), p))
            .child(note(lang.text("Choose runs to see them side by side."), p));
    }
    let verdict = judge(&state.rows, state.rule);
    state.pool(runs, timing, &verdict);
    let summary = result(state, &verdict, timing, sources, lang, cx);
    let mut report = card(p)
        .child(table_controls(state, timing, lang, cx))
        .child(rule_controls(state, lang, cx));
    if let Some(picker) = state.picker {
        report = report.child(figure_picker(state, picker, lang, cx));
    }
    for (ink, message) in notes(&p, &state.rows, &verdict, state.rule, timing) {
        report = report.child(label(message, 13., ink));
    }
    col()
        .w_full()
        .child(summary)
        .child(report.child(table(state, &verdict, timing, lang, cx)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Columns,
    Outliers,
}

/// A column of the table, and what the outlier rule can compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Figure {
    Average,
    P1,
    P01,
    Low1,
    Low01,
    Mean,
    P99,
    P999,
    Shortest,
    Longest,
    StdDev,
    Stutter,
    Stutters,
    GpuBusy,
    CpuBusy,
    Latency,
    Duration,
    Intervals,
    Missing,
}

/// Every figure in the order of the columns, as the menu groups them.
static GROUPS: [(&str, &[Figure]); 5] = [
    (
        "Frame rate",
        &[
            Figure::Average,
            Figure::P1,
            Figure::P01,
            Figure::Low1,
            Figure::Low01,
        ],
    ),
    (
        "Frame time",
        &[
            Figure::Mean,
            Figure::P99,
            Figure::P999,
            Figure::Shortest,
            Figure::Longest,
            Figure::StdDev,
        ],
    ),
    ("Stutter", &[Figure::Stutter, Figure::Stutters]),
    (
        "Per frame",
        &[Figure::GpuBusy, Figure::CpuBusy, Figure::Latency],
    ),
    (
        "Data",
        &[Figure::Duration, Figure::Intervals, Figure::Missing],
    ),
];

impl Figure {
    fn all() -> impl Iterator<Item = Self> {
        GROUPS
            .iter()
            .flat_map(|(_, figures)| figures.iter().copied())
    }

    fn title(self) -> &'static str {
        match self {
            Self::Average => "Average",
            Self::P1 => "P1",
            Self::P01 => "P0.1",
            Self::Low1 => "1% low",
            Self::Low01 => "0.1% low",
            Self::Mean => "Mean",
            Self::P99 => "P99",
            Self::P999 => "P99.9",
            Self::Shortest => "Shortest",
            Self::Longest => "Longest",
            Self::StdDev => "Std. dev.",
            Self::Stutter => "Stutter",
            Self::Stutters => "Stutters",
            Self::GpuBusy => "GPU busy",
            Self::CpuBusy => "CPU busy",
            Self::Latency => "PC latency",
            Self::Duration => "Duration",
            Self::Intervals => "Intervals",
            Self::Missing => "Missing",
        }
    }

    /// Empty for a count.
    fn unit(self) -> &'static str {
        match self {
            Self::Average | Self::P1 | Self::P01 | Self::Low1 | Self::Low01 => "FPS",
            Self::Stutter => "% of time",
            Self::Duration => "s",
            Self::Stutters | Self::Intervals | Self::Missing => "",
            _ => "ms",
        }
    }

    fn decimals(self) -> usize {
        match self.unit() {
            "" => 0,
            "FPS" | "s" => 1,
            _ => 2,
        }
    }

    /// The title with its unit, which tells P1 of the frame rates from P99 of the frame times.
    fn name(self) -> String {
        self.translated_name(Language::English)
    }

    fn translated_name(self, lang: Language) -> String {
        format!("{} {}", lang.text(self.title()), lang.text(self.unit()))
            .trim_end()
            .to_owned()
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Average => "Frames divided by the time they took",
            Self::P1 => "The frame rate that 1 % of the frames fall below",
            Self::P01 => "The frame rate that 0.1 % of the frames fall below",
            Self::Low1 => "The average rate of the slowest 1 % of the frames",
            Self::Low01 => "The average rate of the slowest 0.1 % of the frames",
            Self::Mean => "The average interval",
            Self::P99 => "99 % of the intervals are not longer",
            Self::P999 => "99.9 % of the intervals are not longer",
            Self::Shortest => "The shortest interval",
            Self::Longest => "The longest interval",
            Self::StdDev => "The standard deviation of the intervals",
            Self::Stutter => "The share of the time spent in stutters, judged within each run",
            Self::Stutters => "The number of stutters, judged within each run",
            Self::GpuBusy => {
                "The average GPU busy time of the frames that have one, whatever the timing"
            }
            Self::CpuBusy => {
                "The average CPU busy time of the frames that have one, whatever the timing"
            }
            Self::Latency => {
                "The average PC latency of the frames that have one, whatever the timing"
            }
            Self::Duration => "The time from the first frame to the last, added up for all runs",
            Self::Intervals => {
                "The valid intervals of the timing, which the other figures describe"
            }
            Self::Missing => "Frames without a valid interval of the timing. No figure counts them",
        }
    }

    /// `None` where it is not available, which is something else than 0.
    fn of(self, tally: &Tally) -> Option<f64> {
        let metrics = tally.metrics.as_ref();
        let value = match self {
            Self::Average => metrics?.avg_fps,
            Self::P1 => metrics?.p1_fps,
            Self::P01 => metrics?.p01_fps,
            Self::Low1 => metrics?.low1_fps,
            Self::Low01 => metrics?.low01_fps,
            Self::Mean => metrics?.mean_ms,
            Self::P99 => metrics?.p99_ms,
            Self::P999 => metrics?.p999_ms,
            Self::Shortest => metrics?.min_ms,
            Self::Longest => metrics?.max_ms,
            Self::StdDev => metrics?.stddev_ms,
            Self::Stutter => metrics?.stutter_pct,
            Self::Stutters => metrics?.stutter_count as f64,
            Self::GpuBusy => tally.gpu_busy.mean_ms()?,
            Self::CpuBusy => tally.cpu_busy.mean_ms()?,
            Self::Latency => tally.latency.mean_ms()?,
            Self::Duration => tally.duration_s?,
            Self::Intervals => metrics?.valid as f64,
            Self::Missing => metrics?.missing as f64,
        };
        value.is_finite().then_some(value)
    }

    fn text(self, tally: &Tally) -> String {
        let decimals = self.decimals();
        self.of(tally).map_or_else(
            || NO_VALUE.to_owned(),
            |value| format!("{value:.decimals$}"),
        )
    }

    /// Whether a distance in percent means something. Good runs have almost no stutter, so any
    /// little more is a multiple, and the others grow with the length of a run.
    fn is_comparable(self) -> bool {
        !matches!(
            self,
            Self::Stutter | Self::Stutters | Self::Duration | Self::Intervals | Self::Missing
        )
    }
}

/// A reading that not every frame has to have, as its sum over those that do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Reading {
    frames: usize,
    sum_ms: f64,
}

impl Reading {
    /// Zeros throughout are no measurement: PresentMon writes them when it does not track the
    /// processor in question.
    fn of(run: &Run, read: fn(&Frame) -> Option<f64>) -> Self {
        let mut reading = Self::default();
        for ms in run.frames.iter().filter_map(read) {
            if ms.is_finite() && ms >= 0.0 {
                reading.frames += 1;
                reading.sum_ms += ms;
            }
        }
        if reading.sum_ms > 0.0 {
            reading
        } else {
            Self::default()
        }
    }

    fn mean_ms(self) -> Option<f64> {
        (self.frames > 0).then(|| self.sum_ms / self.frames as f64)
    }

    /// The frames of both, or nothing when one of them was not measured. The mean of the other
    /// alone would pass for that of both.
    fn and(self, other: Self) -> Self {
        if self.frames == 0 || other.frames == 0 {
            return Self::default();
        }
        Self {
            frames: self.frames + other.frames,
            sum_ms: self.sum_ms + other.sum_ms,
        }
    }
}

/// What a run amounts to in one timing, or several runs together.
#[derive(Clone, Debug, Default, PartialEq)]
struct Tally {
    /// All frames, whether the timing counts them or not.
    frames: usize,
    /// `None` without a valid interval.
    metrics: Option<Metrics>,
    duration_s: Option<f64>,
    gpu_busy: Reading,
    cpu_busy: Reading,
    latency: Reading,
}

impl Tally {
    fn of(run: &Run, timing: Timing) -> Self {
        // The frames may be out of order.
        let times = run
            .frames
            .iter()
            .map(|frame| frame.time_s)
            .filter(|time_s| time_s.is_finite());
        let first_s = times.clone().reduce(f64::min);
        let last_s = times.reduce(f64::max);
        Self {
            frames: run.frames.len(),
            metrics: analysis::analyze(run, timing, None),
            duration_s: first_s.zip(last_s).map(|(first, last)| last - first),
            gpu_busy: Reading::of(run, |frame| frame.gpu_busy_ms),
            cpu_busy: Reading::of(run, |frame| frame.cpu_busy_ms),
            // A latency of 0 stands for a frame without one.
            latency: Reading::of(run, |frame| frame.latency_ms.filter(|ms| *ms > 0.0)),
        }
    }

    /// Several runs as one sample. `intervals` are those of all of them.
    fn together(runs: &[&Self], intervals: &[f64]) -> Self {
        match runs {
            [] => return Self::default(),
            [only] => return (*only).clone(),
            _ => {}
        }
        let metrics = analysis::summarize(intervals).map(|pooled| {
            // Where one run follows another, the pace may change without a stutter.
            let parts = || runs.iter().filter_map(|run| run.metrics.as_ref());
            let stutter_ms: f64 = parts().map(|run| run.stutter_ms).sum();
            Metrics {
                missing: parts().map(|run| run.missing).sum(),
                stutter_count: parts().map(|run| run.stutter_count).sum(),
                stutter_ms,
                stutter_pct: 100.0 * stutter_ms / (pooled.mean_ms * pooled.valid as f64),
                ..pooled
            }
        });
        let reading = |of: fn(&Self) -> Reading| {
            let readings = runs.iter().map(|run| of(run));
            readings.reduce(Reading::and).unwrap_or_default()
        };
        Self {
            frames: runs.iter().map(|run| run.frames).sum(),
            metrics,
            duration_s: runs.iter().map(|run| run.duration_s).sum(),
            gpu_busy: reading(|run| run.gpu_busy),
            cpu_busy: reading(|run| run.cpu_busy),
            latency: reading(|run| run.latency),
        }
    }

    fn intervals(&self) -> usize {
        self.metrics.as_ref().map_or(0, |metrics| metrics.valid)
    }

    /// Frames the timing does not count, not even as missing: those the game did not render.
    fn uncounted(&self) -> usize {
        self.metrics.as_ref().map_or(0, |metrics| {
            self.frames.saturating_sub(metrics.valid + metrics.missing)
        })
    }
}

/// A run of the list.
struct Row {
    name: String,
    stream: StreamId,
    /// Recognizes the recording after the list has changed.
    recording: u64,
    tally: Tally,
    /// Whether the user included or excluded the run. `None` leaves it to the rule.
    choice: Option<bool>,
}

impl Row {
    fn new(index: usize, name: &str, run: &Run, timing: Timing) -> Self {
        let name = printable(name);
        Self {
            name: if name.is_empty() {
                format!("Run {}", index + 1)
            } else {
                name
            },
            stream: run.id.clone(),
            recording: fingerprint(run),
            tally: Tally::of(run, timing),
            choice: None,
        }
    }

    fn has_intervals(&self) -> bool {
        self.tally.metrics.is_some()
    }

    /// Whether the run counts, and why.
    fn status(&self, standing: Standing, timing: Timing, lang: Language) -> String {
        if !self.has_intervals() {
            return lang.message("No {} intervals", [lang.text(timing_name(timing)).into()]);
        }
        let status = match (standing.included, standing.outlier, self.choice) {
            (true, false, _) => "Included",
            (true, true, None) => "Outlier, included",
            (true, true, Some(_)) => "Outlier, included by hand",
            (false, _, None) => "Outlier, left out",
            (false, _, Some(_)) => "Excluded by hand",
        };
        lang.text(status).to_owned()
    }

    /// How many frames the figures describe, and how many they do not.
    fn counted(&self, timing: Timing, lang: Language) -> String {
        let name = lang.text(timing_name(timing));
        let mut text = amount(lang, self.tally.frames, "{} frame", "{} frames");
        let Some(metrics) = &self.tally.metrics else {
            text.push_str(&lang.message(", none with a valid {} interval", [name.into()]));
            return text;
        };
        text.push_str(&lang.message(
            ", {} valid {} intervals",
            [metrics.valid.to_string(), name.into()],
        ));
        if metrics.missing > 0 {
            text.push_str(&lang.message(", {} without one", [metrics.missing.to_string()]));
        }
        if self.tally.uncounted() > 0 {
            text.push_str(&lang.message(
                ", {} not known as rendered by the game",
                [self.tally.uncounted().to_string()],
            ));
        }
        text
    }

    /// Two swap chains of one process may have been recorded at the same time.
    fn is_sibling(&self, other: &Self) -> bool {
        let (own, other) = (&self.stream, &other.stream);
        own.pid != 0
            && own.pid == other.pid
            && own.application.eq_ignore_ascii_case(&other.application)
            && own.swap_chain != other.swap_chain
    }
}

/// Recognizes a recording whatever its name and its place in the list. Two recordings never agree
/// in the times of so many frames.
pub(super) fn fingerprint(run: &Run) -> u64 {
    let mut hasher = DefaultHasher::new();
    run.id.hash(&mut hasher);
    run.frames.len().hash(&mut hasher);
    for frame in run.frames.iter().step_by(run.frames.len() / 64 + 1) {
        frame.time_s.to_bits().hash(&mut hasher);
        frame.present_ms.map(f64::to_bits).hash(&mut hasher);
    }
    hasher.finish()
}

/// Hands the choices of the user on to the same recordings in a new list, in whatever place and
/// under whatever name they are now. The choice for a recording that is gone ends here.
fn keep_choices(old: &[Row], new: &mut [Row]) {
    let mut known: Vec<&Row> = old.iter().collect();
    let mut open: Vec<&mut Row> = new.iter_mut().collect();
    // A recording can be in the list twice. Then the names tell which one is meant.
    for same_name in [true, false] {
        open.retain_mut(|row| {
            let found = known.iter().position(|former| {
                former.recording == row.recording && (!same_name || former.name == row.name)
            });
            if let Some(index) = found {
                row.choice = known.remove(index).choice;
            }
            found.is_none()
        });
    }
}

/// Calls a run an outlier when its figure is further from the median than the limit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rule {
    figure: Figure,
    /// The largest accepted distance in percent of the median.
    limit_pct: f64,
    /// Whether outliers are left out or only marked.
    leave_out: bool,
}

impl Default for Rule {
    /// The defaults of CapFrameX. Nothing is left out before the user asks for it.
    fn default() -> Self {
        Self {
            figure: Figure::P1,
            limit_pct: 3.0,
            leave_out: false,
        }
    }
}

/// How a run stands to the others.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Standing {
    /// Distance from the median in percent, negative below it.
    distance_pct: Option<f64>,
    outlier: bool,
    included: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Verdict {
    median: Option<f64>,
    /// How many runs the median is taken from.
    judged: usize,
    /// All of them are outliers, so the rule leaves none out.
    split: bool,
    /// In the order of the list.
    runs: Vec<Standing>,
}

impl Verdict {
    /// The positions of the included runs, in ascending order.
    fn included(&self) -> Vec<usize> {
        let runs = self.runs.iter().enumerate();
        runs.filter(|(_, standing)| standing.included)
            .map(|(index, _)| index)
            .collect()
    }
}

/// Compares every run with the median and decides which ones count.
fn judge(rows: &[Row], rule: Rule) -> Verdict {
    // A distance in percent needs a median above 0.
    let value = |row: &Row| {
        let value = rule.figure.of(&row.tally);
        value.filter(|value| row.has_intervals() && *value > 0.0)
    };
    let is_judged = |row: &Row| row.choice != Some(false) && value(row).is_some();

    let judged: Vec<f64> = rows
        .iter()
        .filter(|row| is_judged(row))
        .filter_map(value)
        .collect();
    let median = median(&judged);
    let enough = judged.len() >= MIN_RUNS_FOR_OUTLIERS;
    let mut runs: Vec<Standing> = rows
        .iter()
        .map(|row| {
            let distance_pct = value(row)
                .zip(median)
                .map(|(value, median)| 100.0 * (value - median) / median);
            let beyond =
                distance_pct.is_some_and(|pct: f64| pct.abs() > rule.limit_pct + ROUNDING_PCT);
            Standing {
                distance_pct,
                outlier: enough && beyond,
                included: false,
            }
        })
        .collect();
    let split = enough
        && rows
            .iter()
            .zip(&runs)
            .all(|(row, standing)| standing.outlier || !is_judged(row));
    for (row, standing) in rows.iter().zip(&mut runs) {
        let by_rule = split || !rule.leave_out || !standing.outlier;
        standing.included = row.has_intervals() && row.choice.unwrap_or(by_rule);
    }
    Verdict {
        median,
        judged: judged.len(),
        split,
        runs,
    }
}

/// The value in the middle, or half-way between the two there.
fn median(values: &[f64]) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let upper = *sorted.get(sorted.len() / 2)?;
    let lower = sorted[(sorted.len() - 1) / 2];
    Some(lower.midpoint(upper))
}

/// How much of the list the result stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Coverage {
    runs: usize,
    included: usize,
    /// The omitted runs by reason.
    outliers: usize,
    by_hand: usize,
    without_intervals: usize,
    intervals: usize,
    included_intervals: usize,
}

impl Coverage {
    fn of(rows: &[Row], verdict: &Verdict) -> Self {
        let mut coverage = Self {
            runs: rows.len(),
            ..Self::default()
        };
        for (row, standing) in rows.iter().zip(&verdict.runs) {
            let intervals = row.tally.intervals();
            coverage.intervals += intervals;
            if standing.included {
                coverage.included += 1;
                coverage.included_intervals += intervals;
            } else if !row.has_intervals() {
                coverage.without_intervals += 1;
            } else if row.choice.is_some() {
                coverage.by_hand += 1;
            } else {
                coverage.outliers += 1;
            }
        }
        coverage
    }

    /// "5 of 7 runs"
    fn of_runs(&self, lang: Language) -> String {
        lang.message(
            "{} of {}",
            [
                self.included.to_string(),
                amount(lang, self.runs, "{} run", "{} runs"),
            ],
        )
    }

    /// Describe omissions alongside the total so the user knows which intervals were counted.
    fn text(&self, timing: Timing, lang: Language) -> String {
        let name = lang.text(timing_name(timing));
        let mut text = lang.message(
            "{} with {} of {} {} intervals.",
            [
                self.of_runs(lang),
                self.included_intervals.to_string(),
                self.intervals.to_string(),
                name.into(),
            ],
        );
        let reasons: Vec<String> = [
            (
                self.outliers,
                amount(lang, self.outliers, "{} outlier", "{} outliers"),
            ),
            (
                self.by_hand,
                lang.message("{} by hand", [self.by_hand.to_string()]),
            ),
            (
                self.without_intervals,
                lang.message(
                    "{} without {} intervals",
                    [self.without_intervals.to_string(), name.into()],
                ),
            ),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, reason)| reason)
        .collect();
        if !reasons.is_empty() {
            text.push_str(&lang.message(
                " {} omitted: {}.",
                [(self.runs - self.included).to_string(), reasons.join(", ")],
            ));
        }
        text
    }
}

/// The figures that have a column, in no particular order.
struct Columns(Vec<Figure>);

impl Default for Columns {
    fn default() -> Self {
        Self(vec![
            Figure::Average,
            Figure::P1,
            Figure::Low1,
            Figure::P99,
            Figure::Stutter,
            Figure::Intervals,
        ])
    }
}

impl Columns {
    fn shows(&self, figure: Figure) -> bool {
        self.0.contains(&figure)
    }

    fn set(&mut self, figure: Figure, shown: bool) {
        self.0.retain(|other| *other != figure);
        if shown {
            self.0.push(figure);
        }
    }

    /// From left to right.
    fn shown(&self) -> Vec<Figure> {
        Figure::all().filter(|figure| self.shows(*figure)).collect()
    }
}

/// What the table can be sorted by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Name,
    /// From the median.
    Distance,
    Figure(Figure),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sort {
    key: Key,
    descending: bool,
}

/// What a click on the head of a column leads to: numbers from the highest down and names from A to
/// Z, then the other way round, then the order of the list again.
fn next_sort(current: Option<Sort>, key: Key) -> Option<Sort> {
    let descending = key != Key::Name;
    match current.filter(|sort| sort.key == key) {
        None => Some(Sort { key, descending }),
        Some(sort) if sort.descending == descending => Some(Sort {
            key,
            descending: !descending,
        }),
        Some(_) => None,
    }
}

/// What names are sorted by: "Run 10" comes after "Run 9".
fn natural(name: &str) -> String {
    let name = name.to_lowercase();
    let mut key = String::new();
    let mut rest = name.as_str();
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let (text, number) = rest.split_at(start);
        let end = number
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(number.len());
        let (digits, others) = number.split_at(end);
        key.push_str(text);
        key.push_str(&format!("{digits:0>12}"));
        rest = others;
    }
    key.push_str(rest);
    key
}

/// What a click in the table asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Request {
    Include(usize, bool),
    IncludeAll(bool),
    Sort(Key),
}

impl Report {
    /// Measures the runs, unless these were measured before.
    fn refresh(&mut self, runs: &[(&str, &Run)], timing: Timing, revision: u64) {
        if self.source == Some((revision, timing)) && self.rows.len() == runs.len() {
            return;
        }
        let mut rows: Vec<Row> = runs
            .iter()
            .enumerate()
            .map(|(index, (name, run))| Row::new(index, name, run, timing))
            .collect();
        keep_choices(&self.rows, &mut rows);
        self.rows = rows;
        self.source = Some((revision, timing));
        self.together = Default::default();
    }

    /// Measures the included runs together, unless the same ones were before.
    fn pool(&mut self, runs: &[(&str, &Run)], timing: Timing, verdict: &Verdict) {
        let included = verdict.included();
        if included == self.together.0 {
            return;
        }
        let intervals: Vec<f64> = included
            .iter()
            .flat_map(|&index| analysis::series(runs[index].1, timing, None))
            .map(|(_, ms)| ms)
            .collect();
        let parts: Vec<&Tally> = included
            .iter()
            .map(|&index| &self.rows[index].tally)
            .collect();
        let tally = Tally::together(&parts, &intervals);
        self.together = (included, tally);
    }

    fn apply(&mut self, request: Request) {
        match request {
            Request::Include(index, included) => self.choose(index, included),
            Request::IncludeAll(included) => self.choose_all(included),
            Request::Sort(key) => self.sort = next_sort(self.sort(), key),
        }
    }

    /// Includes or excludes a run by hand. What the rule decides by itself is not kept as a choice,
    /// so a second click takes the first one back.
    fn choose(&mut self, index: usize, included: bool) {
        self.rows[index].choice = None;
        // The run may move the median now, so the rule has to look at all of them again.
        if judge(&self.rows, self.rule).runs[index].included != included {
            self.rows[index].choice = Some(included);
        }
    }

    fn choose_all(&mut self, included: bool) {
        self.forget_choices();
        let verdict = judge(&self.rows, self.rule);
        for (row, standing) in self.rows.iter_mut().zip(&verdict.runs) {
            // An outlier has to be excluded by hand as well. Once the others are, it is none.
            if row.has_intervals() && !(included && standing.included) {
                row.choice = Some(included);
            }
        }
    }

    fn forget_choices(&mut self) {
        for row in &mut self.rows {
            row.choice = None;
        }
    }

    /// A column that is hidden no longer sorts the table, since nothing would show why.
    fn sort(&self) -> Option<Sort> {
        self.sort.filter(|sort| match sort.key {
            Key::Name | Key::Distance => true,
            Key::Figure(figure) => self.columns.shows(figure),
        })
    }

    /// The positions of the runs from the top of the table to its end.
    fn order(&self, verdict: &Verdict) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        let Some(sort) = self.sort() else {
            return order;
        };
        let value = |index: usize| match sort.key {
            Key::Name => None,
            Key::Distance => verdict.runs[index].distance_pct,
            Key::Figure(figure) => figure.of(&self.rows[index].tally),
        };
        let name = |index: usize| (sort.key == Key::Name).then(|| natural(&self.rows[index].name));
        order.sort_by(|&a, &b| {
            let ascending = match (value(a), value(b)) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                // A run without the figure comes last either way.
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => name(a).cmp(&name(b)),
            };
            if sort.descending {
                ascending.reverse()
            } else {
                ascending
            }
        });
        order
    }

    /// The table as on screen for a spreadsheet, with a tab between two cells.
    ///
    /// Every row names its timing and whether it counts, because a pasted table has lost its
    /// surroundings. A figure that is not available is an empty cell, which no formula takes for 0.
    fn tsv(&self, verdict: &Verdict, timing: Timing) -> String {
        let figures = self.columns.shown();
        let number =
            |value: Option<f64>, decimals: usize| number_cell(value, decimals, self.decimal_comma);
        let numbers = |tally: &Tally| -> Vec<String> {
            let decimals = |figure: Figure| if figure.decimals() == 0 { 0 } else { 3 };
            figures
                .iter()
                .map(|&figure| number(figure.of(tally), decimals(figure)))
                .collect()
        };

        let mut head = vec![
            "No.".to_owned(),
            "Run".to_owned(),
            "Timing".to_owned(),
            "Status".to_owned(),
            format!("{} vs. median (%)", self.rule.figure.name()),
        ];
        head.extend(figures.iter().map(|figure| match figure.unit() {
            "" => figure.title().to_owned(),
            unit => format!("{} ({unit})", figure.title()),
        }));
        let mut lines = vec![head];
        for index in self.order(verdict) {
            let (row, standing) = (&self.rows[index], verdict.runs[index]);
            let mut line = vec![
                (index + 1).to_string(),
                text_cell(&row.name),
                timing_name(timing).to_owned(),
                row.status(standing, timing, Language::English),
                number(standing.distance_pct, 3),
            ];
            line.extend(numbers(&row.tally));
            lines.push(line);
        }
        let coverage = Coverage::of(&self.rows, verdict);
        if coverage.included > 0 {
            let mut line = vec![
                String::new(),
                "Included runs together".to_owned(),
                timing_name(timing).to_owned(),
                coverage.of_runs(Language::English),
                String::new(),
            ];
            line.extend(numbers(&self.together.1));
            lines.push(line);
        }
        lines.iter().map(|line| line.join("\t") + "\r\n").collect()
    }
}

/// What spreadsheets take for the start of a formula, in both widths.
const FORMULA_STARTS: [char; 8] = [
    '=', '+', '-', '@', '\u{FF1D}', '\u{FF0B}', '\u{FF0D}', '\u{FF20}',
];

/// A name as one cell of a spreadsheet, whatever is in it. It never becomes a formula and never
/// ends its cell or its row early.
fn text_cell(text: &str) -> String {
    let mut cell = printable(text);
    if cell.starts_with(FORMULA_STARTS) {
        cell.insert(0, '\'');
    }
    if cell.contains('"') {
        cell = format!("\"{}\"", cell.replace('"', "\"\""));
    }
    cell
}

/// A number the way the user's spreadsheet reads it. The sign of a negative one is no formula.
fn number_cell(value: Option<f64>, decimals: usize, decimal_comma: bool) -> String {
    let cell = value.map_or_else(String::new, |value| format!("{value:.decimals$}"));
    if decimal_comma {
        cell.replace('.', ",")
    } else {
        cell
    }
}

/// A name from a file as one line of text, not longer than [`MAX_NAME`].
///
/// Line breaks and control characters become spaces. Characters nobody sees are left out, above all
/// those that turn the reading direction and make a name read like another one.
fn printable(text: &str) -> String {
    let is_hidden = |c: char| {
        matches!(
            c,
            '\u{AD}'
                | '\u{61C}'
                | '\u{200B}'
                | '\u{200E}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
                | '\u{E0000}'..='\u{E007F}'
        )
    };
    let seen: String = text.chars().filter(|c| !is_hidden(*c)).collect();
    let words: Vec<&str> = seen
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let line = words.join(" ");
    let end = line.char_indices().nth(MAX_NAME).map(|(end, _)| end);
    match end {
        Some(end) => format!("{}…", &line[..end]),
        None => line,
    }
}

fn timing_name(timing: Timing) -> &'static str {
    match timing {
        Timing::Present => "present",
        Timing::Display => "display",
        Timing::Application => "application",
    }
}

/// "1 run", "2 runs"
fn amount(lang: Language, count: usize, singular: &'static str, plural: &'static str) -> String {
    lang.message(
        if count == 1 { singular } else { plural },
        [count.to_string()],
    )
}

/// "+1.24 %", without a sign for what rounds to nothing.
fn signed_pct(pct: Option<f64>) -> String {
    match pct {
        Some(pct) if pct.abs() < 0.005 => "0.00 %".to_owned(),
        Some(pct) => format!("{pct:+.2} %"),
        None => NO_VALUE.to_owned(),
    }
}

/// What to know before trusting the result, each with its color.
fn notes(
    pal: &Palette,
    rows: &[Row],
    verdict: &Verdict,
    rule: Rule,
    timing: Timing,
) -> Vec<(Hsla, String)> {
    if !rows.iter().any(Row::has_intervals) {
        let name = timing_name(timing);
        let note = format!("None of the runs has {name} intervals. Another timing may have some.");
        return vec![(pal.gold, note)];
    }
    let mut notes = Vec::new();
    if verdict.split {
        let note = format!(
            "Each of the {} runs is more than {:.1} % away from their median, which does not show \
             the ones that are off. The rule leaves none out, so exclude them by hand.",
            verdict.judged, rule.limit_pct
        );
        notes.push((pal.gold, note));
    } else if verdict.judged < MIN_RUNS_FOR_OUTLIERS {
        let note = format!(
            "An outlier only shows among {MIN_RUNS_FOR_OUTLIERS} or more runs with {}. Counted \
             here: {}.",
            rule.figure.name(),
            verdict.judged
        );
        notes.push((pal.muted, note));
    }

    // The table numbers the runs from 1.
    let included: Vec<(usize, &Row)> = verdict
        .included()
        .into_iter()
        .map(|index| (index + 1, &rows[index]))
        .collect();
    let mut applications: Vec<String> = Vec::new();
    for (_, row) in &included {
        let name = printable(&row.stream.application);
        if !name.is_empty()
            && !applications
                .iter()
                .any(|known| known.to_lowercase() == name.to_lowercase())
        {
            applications.push(name);
        }
    }
    if applications.len() > 1 {
        let more = if applications.len() > 4 { ", …" } else { "" };
        applications.truncate(4);
        let note = format!(
            "The included runs come from different applications: {}{more}. One figure for all of \
             them says little.",
            applications.join(", ")
        );
        notes.push((pal.gold, note));
    }
    let siblings = numbers_of(&included, |number, row| {
        included
            .iter()
            .any(|(other, sibling)| *other != number && row.is_sibling(sibling))
    });
    if let Some(runs) = siblings {
        let note = format!(
            "{runs}: different swap chains of one process. If they were recorded at the same time, \
             their frames do not add up to a frame rate."
        );
        notes.push((pal.gold, note));
    }
    let copies = numbers_of(&included, |number, row| {
        included
            .iter()
            .any(|(other, copy)| *other != number && row.recording == copy.recording)
    });
    if let Some(runs) = copies {
        let note =
            format!("{runs}: the same recording more than once. Its frames count each time.");
        notes.push((pal.gold, note));
    }
    if timing == Timing::Application {
        // Then this timing is the present timing.
        let unlabelled = numbers_of(&included, |_, row| row.tally.uncounted() == 0);
        if let Some(runs) = unlabelled {
            let note = format!(
                "{runs}: no frame is labelled as generated or repeated, so every present counts as \
                 an application frame."
            );
            notes.push((pal.muted, note));
        }
    }
    notes
}

/// "Run 2" or "Runs 1, 3" for the runs that are `wanted`, by their number in the table.
fn numbers_of(runs: &[(usize, &Row)], wanted: impl Fn(usize, &Row) -> bool) -> Option<String> {
    let numbers: Vec<String> = runs
        .iter()
        .filter(|(number, row)| wanted(*number, row))
        .map(|(number, _)| number.to_string())
        .collect();
    match numbers.len() {
        0 => None,
        1 => Some(format!("Run {}", numbers[0])),
        _ => Some(format!("Runs {}", numbers.join(", "))),
    }
}

/// What the table has no room for: the whole name, what was counted and why the run is in or out.
fn describe(
    row: &Row,
    standing: Standing,
    verdict: &Verdict,
    rule: Rule,
    timing: Timing,
    lang: Language,
) -> String {
    let mut lines = vec![row.name.clone(), row.counted(timing, lang)];
    if let Some((median, pct)) = verdict.median.zip(standing.distance_pct) {
        let decimals = rule.figure.decimals();
        let message = if pct < 0.0 {
            "{}: {} % below the median of {} {}"
        } else {
            "{}: {} % above the median of {} {}"
        };
        lines.push(lang.message(
            message,
            [
                lang.text(rule.figure.title()).into(),
                format!("{:.2}", pct.abs()),
                format!("{median:.decimals$}"),
                lang.text(rule.figure.unit()).into(),
            ],
        ));
    }
    lines.push(row.status(standing, timing, lang));
    lines.join("\n")
}

/// The lowest and the highest value of a figure among runs.
fn spread(figure: Figure, values: impl Iterator<Item = f64>, lang: Language) -> String {
    let decimals = figure.decimals();
    let mut count = 0;
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for value in values {
        count += 1;
        low = low.min(value);
        high = high.max(value);
    }
    match count {
        0 => lang.text("No run").to_owned(),
        1 => lang.text("One run").to_owned(),
        _ => format!("{low:.decimals$} – {high:.decimals$}"),
    }
}

type Part = (Arc<Session>, usize);

/// Keep run identity independent of the current table ordering. A partial selection
/// would produce a different record from the one summarized above the button.
fn combined(verdict: &Verdict, sources: &[Part]) -> Option<Vec<Part>> {
    let selected = verdict.included();
    if selected.len() < 2 || verdict.runs.len() != sources.len() {
        return None;
    }
    selected
        .into_iter()
        .map(|index| {
            let (session, run) = &sources[index];
            session.runs.get(*run).map(|_| (Arc::clone(session), *run))
        })
        .collect()
}

fn result(
    state: &Report,
    verdict: &Verdict,
    timing: Timing,
    sources: &[Part],
    lang: Language,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let selection = combined(verdict, sources);
    let source = state.source;
    let included = state.together.0.clone();
    let hint = if selection.is_some() {
        "Copy each included run into a new record in its original order"
    } else {
        "Include at least two runs to create a combined record"
    };
    let create = button(
        "report-merge",
        lang.text("Create combined record"),
        true,
        selection.is_some(),
        cx,
        move |s| {
            if let Some(parts) = &selection {
                let report = &s.charts.report;
                if report.source != source
                    || judge(&report.rows, report.rule).included() != included
                {
                    s.inform(
                        s.prefs
                            .language
                            .text("The report changed. Review the updated rows before combining."),
                    );
                    return;
                }
                s.jobs.push(Job::Merge(parts.clone()));
            }
        },
    )
    .debug_selector(|| "report-merge".into())
    .tooltip(tip(lang.text(hint), p));

    let mut tiles = wrap();
    for (figure, ink) in [
        (Figure::Average, p.green),
        (Figure::P1, p.blue),
        (Figure::Low1, p.gold),
        (Figure::P99, p.text),
    ] {
        let values = state
            .together
            .0
            .iter()
            .filter_map(|&i| figure.of(&state.rows[i].tally));
        tiles = tiles.child(
            col()
                .id(("report-stat", figure as usize))
                .flex_1()
                .min_w(px(132.))
                .p(px(12.))
                .rounded(px(9.))
                .gap(px(5.))
                .bg(p.tile)
                .child(note(lang.text(figure.title()), p))
                .child(
                    row()
                        .gap(px(5.))
                        .child(
                            label(figure.text(&state.together.1), 23., p.text)
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        )
                        .child(label(lang.text(figure.unit()), 12., ink)),
                )
                .child(note(spread(figure, values, lang), p))
                .tooltip(tip(lang.text(figure.hint()), p)),
        );
    }
    card(p)
        .child(wrap().justify_between().child(heading(lang.text("Included runs together"), p)).child(create))
        .child(tiles)
        .child(label(Coverage::of(&state.rows, verdict).text(timing, lang), 13., p.text))
        .child(note(lang.text("Each interval carries equal weight. The range below each value shows the lowest and highest run."),p))
}

fn table_controls(
    state: &Report,
    timing: Timing,
    lang: Language,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let source = state.source;
    let mut controls = wrap()
        .child(
            button(
                "report-columns",
                lang.text("Columns"),
                state.picker == Some(Picker::Columns),
                true,
                cx,
                |s| {
                    s.charts.report.toggle_picker(Picker::Columns);
                },
            )
            .aria_expanded(state.picker == Some(Picker::Columns))
            .debug_selector(|| "report-columns".into()),
        )
        .child(note(lang.text("Decimal mark"), p));
    for (comma, name) in [(false, "1.5"), (true, "1,5")] {
        controls = controls.child(
            button(
                ("report-decimal", usize::from(comma)),
                name,
                state.decimal_comma == comma,
                true,
                cx,
                move |s| s.charts.report.decimal_comma = comma,
            )
            .debug_selector(move || format!("report-decimal-{name}"))
            .tooltip(tip(
                lang.text("Use this decimal mark when copying to a spreadsheet"),
                p,
            )),
        );
    }
    let copy = button_with_context(
        "report-copy",
        lang.text("Copy table"),
        false,
        true,
        cx,
        move |s, cx| {
            let report = &s.charts.report;
            let current = judge(&report.rows, report.rule);
            // A field may just have committed on focus loss. Never combine updated
            // rows with a total from the previous frame.
            if report.source != source || current.included() != report.together.0 {
                s.inform(
                    s.prefs
                        .language
                        .text("The report changed. Review the updated rows before copying."),
                );
                return;
            }
            cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                gpui::ClipboardItem::new_string(report.tsv(&current, timing)),
            );
            s.inform(
                s.prefs
                    .language
                    .text("Copied the report as a tab-separated table."),
            );
        },
    )
    .debug_selector(|| "report-copy".into())
    .tooltip(tip(
        lang.text("Copy the visible columns and all rows in their current order"),
        p,
    ));
    wrap()
        .justify_between()
        .child(heading(lang.text("Runs"), p))
        .child(controls.child(copy))
}

impl Report {
    fn toggle_picker(&mut self, picker: Picker) {
        self.picker = (self.picker != Some(picker)).then_some(picker);
    }

    fn set_limit(&mut self, text: &str) -> bool {
        let Some(value) = number::<f64>(text.trim().trim_end_matches('%')) else {
            return false;
        };
        if !value.is_finite() {
            return false;
        }
        self.rule.limit_pct = (value.clamp(0.1, 100.) * 10.).round() / 10.;
        true
    }
}

fn rule_controls(state: &Report, lang: Language, cx: &mut Context<Desktop>) -> Div {
    let p = colors(cx);
    let rule = state.rule;
    let mut out = wrap()
        .child(note(lang.text("Flag runs more than"), p))
        .child(commit_field(
            "report-limit",
            format!("{:.1}", rule.limit_pct),
            (lang.text("Flag runs more than (%)"), "3.0"),
            68.,
            cx,
            |s, text| {
                if !s.charts.report.set_limit(&text) {
                    s.inform(
                        s.prefs
                            .language
                            .text("Enter a percentage between 0.1 and 100."),
                    );
                }
            },
        ))
        .child(note(lang.text("% from the median"), p))
        .child(
            button(
                "report-rule",
                rule.figure.translated_name(lang),
                state.picker == Some(Picker::Outliers),
                true,
                cx,
                |s| {
                    s.charts.report.toggle_picker(Picker::Outliers);
                },
            )
            .debug_selector(|| "report-rule".into())
            .aria_expanded(state.picker == Some(Picker::Outliers))
            .tooltip(tip(
                lang.text("Choose the metric used to detect outlying runs"),
                p,
            )),
        );
    for (leave_out, title, hint) in [
        (false, "Mark only", "Count outliers until you exclude them"),
        (
            true,
            "Leave out",
            "Exclude outliers unless you include them",
        ),
    ] {
        out = out.child(
            button(
                ("report-policy", usize::from(leave_out)),
                lang.text(title),
                rule.leave_out == leave_out,
                true,
                cx,
                move |s| s.charts.report.rule.leave_out = leave_out,
            )
            .debug_selector(move || format!("report-policy-{leave_out}"))
            .tooltip(tip(lang.text(hint), p)),
        );
    }
    if state.rows.iter().any(|r| r.choice.is_some()) {
        out = out.child(
            button(
                "report-undo",
                lang.text("Undo choices"),
                false,
                true,
                cx,
                |s| s.charts.report.forget_choices(),
            )
            .debug_selector(|| "report-undo".into())
            .tooltip(tip(lang.text("Use the rule again for every run"), p)),
        );
    }
    out
}

fn figure_picker(state: &Report, picker: Picker, lang: Language, cx: &mut Context<Desktop>) -> Div {
    let p = colors(cx);
    let columns = picker == Picker::Columns;
    let mut panel = col().bg(p.bg).rounded(px(10.)).p(px(12.));
    for &(title, figures) in &GROUPS {
        let mut group = wrap().child(note(lang.text(title), p).min_w(px(92.)));
        let mut any = false;
        for &figure in figures {
            if !columns && !figure.is_comparable() {
                continue;
            }
            any = true;
            let selected = if columns {
                state.columns.shows(figure)
            } else {
                state.rule.figure == figure
            };
            group = group.child(
                button(
                    ("report-pick", figure as usize),
                    figure.translated_name(lang),
                    selected,
                    true,
                    cx,
                    move |s| {
                        let state = &mut s.charts.report;
                        if columns {
                            state.columns.set(figure, !selected);
                        } else {
                            state.rule.figure = figure;
                            state.picker = None;
                        }
                    },
                )
                .aria_selected(selected)
                .debug_selector(move || format!("report-pick-{figure:?}"))
                .tooltip(tip(lang.text(figure.hint()), p)),
            );
        }
        if any {
            panel = panel.child(group);
        }
    }
    let mut footer = wrap();
    if columns {
        footer = footer.child(
            button(
                "report-defaults",
                lang.text("Default columns"),
                false,
                true,
                cx,
                |s| {
                    s.charts.report.columns = Columns::default();
                },
            )
            .debug_selector(|| "report-defaults".into()),
        );
    }
    panel.child(
        footer.child(
            button("report-done", lang.text("Done"), false, true, cx, |s| {
                s.charts.report.picker = None
            })
            .debug_selector(|| "report-done".into()),
        ),
    )
}

const CELL: f32 = 100.;
const LINE: f32 = 36.;
const HEAD: f32 = 50.;

fn sort_button(
    key: Key,
    sort: Option<Sort>,
    sub: &str,
    hint: &'static str,
    lang: Language,
    cx: &mut Context<Desktop>,
) -> gpui::Stateful<Div> {
    let p = colors(cx);
    let (index, name) = match key {
        Key::Name => (0, "Run"),
        Key::Distance => (1, "vs. median"),
        Key::Figure(figure) => (2 + figure as usize, figure.title()),
    };
    let name = lang.text(name);
    let direction = sort
        .filter(|s| s.key == key)
        .map(|s| if s.descending { " ↓" } else { " ↑" });
    let mut head = col()
        .id(("report-sort", index))
        .gap(px(1.))
        .px(px(6.))
        .h(px(HEAD))
        .justify_center()
        .rounded(px(6.))
        .role(Role::Button)
        .aria_label(lang.message("Sort by {} {}", [name.into(), sub.into()]))
        .reachable(p)
        .cursor_pointer()
        .hover(move |h| h.bg(p.hover))
        .child(
            label(
                format!("{name}{}", direction.unwrap_or_default()),
                12.,
                if direction.is_some() { p.blue } else { p.text },
            )
            .font_weight(FontWeight::SEMIBOLD)
            .truncate(),
        )
        .debug_selector(move || format!("report-sort-{index}"))
        .tooltip(tip(lang.text(hint), p))
        .on_click(cx.listener(move |s, _, _, cx| {
            s.charts.report.apply(Request::Sort(key));
            cx.notify();
        }));
    if !sub.is_empty() {
        head = head.child(note(sub.to_owned(), p).truncate());
    }
    head.children(focus::mark(cx))
}

fn tick(value: Toggled, p: Palette) -> Div {
    let active = value != Toggled::False;
    let glyph = match value {
        Toggled::True => "✓",
        Toggled::Mixed => "−",
        Toggled::False => "",
    };
    row()
        .size(px(17.))
        .flex_none()
        .justify_center()
        .rounded(px(5.))
        .border_1()
        .border_color(if active { p.accent } else { p.muted })
        .when(active, |cell| cell.bg(p.accent))
        .child(label(glyph, 12., p.on_selected))
}

fn status(data: &Row, standing: Standing, p: Palette) -> (&'static str, Hsla) {
    if !data.has_intervals() {
        ("No data", p.gold)
    } else if data.choice == Some(false) {
        ("Excluded", p.muted)
    } else if standing.outlier {
        ("Outlier", p.red)
    } else {
        ("", p.text)
    }
}

fn run_row(index: usize, p: Palette) -> Div {
    row()
        .gap(px(0.))
        .h(px(LINE))
        .flex_none()
        .when(index % 2 == 1, |r| r.bg(p.bg))
}

fn total_row(p: Palette) -> Div {
    row()
        .gap(px(0.))
        .h(px(LINE))
        .flex_none()
        .border_t_1()
        .border_color(p.border)
}

fn numbers(tally: &Tally, figures: &[Figure], color: Hsla, line: Div) -> Div {
    line.children(figures.iter().map(|figure| {
        row()
            .w(px(CELL))
            .flex_none()
            .justify_end()
            .pr(px(8.))
            .child(label(figure.text(tally), 13., color).truncate())
    }))
}

/// The run identifiers and the median comparison stay pinned. The remaining
/// columns share one horizontal scroll handle, including headers and totals.
fn table(
    state: &Report,
    verdict: &Verdict,
    timing: Timing,
    lang: Language,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let coverage = Coverage::of(&state.rows, verdict);
    let available = coverage.runs - coverage.without_intervals;
    let all = available > 0 && coverage.included == available;
    let value = if coverage.included > 0 && !all {
        Toggled::Mixed
    } else {
        all.into()
    };
    let sort = state.sort();
    let figures = state.columns.shown();

    let choose = row()
        .id("report-all")
        .w(px(36.))
        .h(px(HEAD))
        .flex_none()
        .justify_center()
        .role(Role::CheckBox)
        .aria_label(lang.text("Include every run"))
        .aria_toggled(value)
        .aria_disabled(available == 0)
        .child(tick(value, p))
        .debug_selector(|| "report-all".into())
        .tooltip(tip(lang.text("Include every available run or none"), p))
        .when(available > 0, |c| {
            c.reachable(p)
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.charts.report.apply(Request::IncludeAll(!all));
                    cx.notify();
                }))
        })
        .children(focus::mark(cx));
    let fixed_head = row()
        .gap(px(0.))
        .h(px(HEAD))
        .flex_none()
        .child(choose)
        .child(
            sort_button(Key::Name, sort, "", "Sort by run name", lang, cx)
                .flex_1()
                .min_w(px(0.)),
        )
        .child(
            sort_button(
                Key::Distance,
                sort,
                &state.rule.figure.translated_name(lang),
                "Distance from the median of the runs you did not exclude",
                lang,
                cx,
            )
            .w(px(144.))
            .flex_none(),
        );
    let mut fixed = col()
        .gap(px(0.))
        .w(px(376.))
        .max_w(gpui::relative(0.62))
        .flex_none()
        .border_r_1()
        .border_color(p.border)
        .child(fixed_head);
    let mut head = row().h(px(HEAD)).gap(px(0.)).flex_none();
    for &figure in &figures {
        head = head.child(
            sort_button(
                Key::Figure(figure),
                sort,
                lang.text(figure.unit()),
                figure.hint(),
                lang,
                cx,
            )
            .w(px(CELL))
            .flex_none()
            .items_end(),
        );
    }
    let mut values = col()
        .gap(px(0.))
        .w(px(CELL * figures.len() as f32))
        .flex_none()
        .child(head);
    for (pos, index) in state.order(verdict).into_iter().enumerate() {
        let data = &state.rows[index];
        let standing = verdict.runs[index];
        let ink = if standing.included { p.text } else { p.muted };
        let (reason, color) = status(data, standing, p);
        let details = describe(data, standing, verdict, state.rule, timing, lang);
        let enabled = data.has_intervals();
        let recording = data.recording;
        let run = run_row(pos, p)
            .id(("report-run", index))
            .px(px(5.))
            .gap(px(5.))
            .role(Role::CheckBox)
            .aria_label(data.name.clone())
            .aria_description(details.clone())
            .aria_toggled(standing.included.into())
            .aria_disabled(!enabled)
            .debug_selector(move || format!("report-run-{index}"))
            .tooltip(tip(details, p))
            .child(
                label((index + 1).to_string(), 11., p.muted)
                    .w(px(18.))
                    .flex_none(),
            )
            .child(tick(standing.included.into(), p))
            .child(
                // The end of a name can be all that tells two recordings apart.
                label(data.name.clone(), 13., ink)
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2),
            )
            .child(
                row()
                    .w(px(132.))
                    .flex_none()
                    .justify_between()
                    .child(label(lang.text(reason), 12., color))
                    .child(label(signed_pct(standing.distance_pct), 12., color).truncate()),
            )
            .when(enabled, |r| {
                r.reachable(p)
                    .cursor_pointer()
                    .hover(move |h| h.bg(p.hover))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let report = &mut s.charts.report;
                        if report
                            .rows
                            .get(index)
                            .is_some_and(|row| row.recording == recording)
                        {
                            report.apply(Request::Include(index, !standing.included));
                            cx.notify();
                        }
                    }))
            })
            .children(focus::mark(cx));
        fixed = fixed.child(run);
        values = values.child(numbers(&data.tally, &figures, ink, run_row(pos, p)));
    }
    fixed = fixed.child(
        total_row(p)
            .justify_between()
            .px(px(8.))
            .child(label(lang.text("Included runs together"), 13., p.green).truncate())
            .child(note(coverage.of_runs(lang), p)),
    );
    values = values.child(numbers(&state.together.1, &figures, p.green, total_row(p)));
    let mut body = row().gap(px(0.)).w_full().items_start().child(fixed);
    if figures.is_empty() {
        return body
            .child(note(lang.text("Select metrics in Columns to show them here."), p).p(px(12.)));
    }
    focus::area(&state.scroll, cx);
    body = body.child(
        div()
            .id("report-table")
            .flex_1()
            .min_w(px(0.))
            .overflow_x_scroll()
            .track_scroll(&state.scroll)
            .child(values),
    );
    let mut content = col().gap(px(6.)).w_full().child(body);
    if figures.len() > 1 && state.scroll.bounds().size.width < px(CELL * figures.len() as f32) {
        let mut controls = row()
            .justify_end()
            .child(note(lang.text("Scroll columns"), p));
        for (id, caption, dir) in [("report-prev", "←", 1.), ("report-next", "→", -1.)] {
            let handle = state.scroll.clone();
            controls = controls.child(
                button(id, caption, false, true, cx, move |_| {
                    let x =
                        (handle.offset().x + px(dir * CELL)).clamp(-handle.max_offset().x, px(0.));
                    handle.set_offset(gpui::point(x, px(0.)));
                })
                .debug_selector(move || id.into())
                .aria_label(if dir > 0. {
                    lang.text("Previous column")
                } else {
                    lang.text("Next column")
                }),
            );
        }
        content = content.child(controls);
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Appearance;

    /// A run whose frames all take the same time.
    fn steady(frames: usize, ms: f64) -> Run {
        let frames = (0..frames).map(|index| Frame {
            time_s: index as f64 * ms / 1000.0,
            present_ms: Some(ms),
            ..Frame::default()
        });
        Run {
            frames: frames.collect(),
            ..Run::default()
        }
    }

    fn named(runs: &[Run]) -> Vec<(&str, &Run)> {
        ["A", "B", "C", "D", "E"].into_iter().zip(runs).collect()
    }

    /// A row that is known by its P1 alone.
    fn row(p1_fps: f64) -> Row {
        let metrics = Metrics {
            valid: 100,
            p1_fps,
            ..Metrics::default()
        };
        Row {
            name: "Game".to_owned(),
            stream: StreamId::default(),
            recording: p1_fps.to_bits(),
            tally: Tally {
                frames: 100,
                metrics: Some(metrics),
                ..Tally::default()
            },
            choice: None,
        }
    }

    /// Runs with these values of P1, of which outliers are left out.
    fn report(p1_fps: &[f64]) -> Report {
        Report {
            rule: Rule {
                leave_out: true,
                ..Rule::default()
            },
            rows: p1_fps.iter().copied().map(row).collect(),
            ..Report::default()
        }
    }

    fn verdict(report: &Report) -> Verdict {
        judge(&report.rows, report.rule)
    }

    fn included(report: &Report) -> Vec<usize> {
        verdict(report).included()
    }

    /// Measured runs with their result.
    fn measured(runs: &[(&str, &Run)], timing: Timing) -> Report {
        let mut report = Report::default();
        report.refresh(runs, timing, 1);
        let verdict = verdict(&report);
        report.pool(runs, timing, &verdict);
        report
    }

    #[track_caller]
    fn assert_close(found: Option<f64>, expected: f64) {
        let found = found.expect("a value");
        assert!(
            (found - expected).abs() < 1e-9,
            "{found} instead of {expected}"
        );
    }

    #[test]
    fn a_median_does_not_depend_on_the_order() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[5.0]), Some(5.0));
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 100.0, 2.0]), Some(3.0));
    }

    #[test]
    fn a_run_beyond_the_limit_is_an_outlier() {
        let mut report = report(&[100.0, 101.0, 100.0, 80.0]);

        let found = verdict(&report);

        assert_eq!((found.median, found.judged), (Some(100.0), 4));
        let distances: Vec<_> = found.runs.iter().map(|run| run.distance_pct).collect();
        assert_eq!(distances, [Some(0.0), Some(1.0), Some(0.0), Some(-20.0)]);
        assert_eq!(found.included(), [0, 1, 2]);
        // Marked is not left out.
        report.rule.leave_out = false;
        assert!(verdict(&report).runs[3].outlier);
        assert_eq!(included(&report), [0, 1, 2, 3]);
    }

    #[test]
    fn a_run_exactly_at_the_limit_is_no_outlier() {
        // In doubles 92.7 is 3.000000000000003 % above 90.
        assert_eq!(included(&report(&[90.0, 90.0, 92.7])), [0, 1, 2]);
        assert_eq!(included(&report(&[90.0, 90.0, 92.71])), [0, 1]);
        assert_eq!(included(&report(&[90.0, 90.0, 87.29])), [0, 1]);
    }

    #[test]
    fn two_runs_have_no_outlier() {
        let found = verdict(&report(&[100.0, 50.0]));

        assert_close(found.runs[0].distance_pct, 100.0 / 3.0);
        assert_close(found.runs[1].distance_pct, -100.0 / 3.0);
        assert!(found.runs.iter().all(|run| run.included && !run.outlier));
        assert!(!found.split);
    }

    #[test]
    fn a_rule_that_flags_every_run_leaves_none_out() {
        let mut report = report(&[100.0, 101.0, 60.0, 62.0]);

        let found = verdict(&report);

        assert!(found.split && found.runs.iter().all(|run| run.outlier));
        assert_eq!(found.included(), [0, 1, 2, 3]);
        let notes = notes(
            &Palette::new(Appearance::Dark),
            &report.rows,
            &found,
            report.rule,
            Timing::Present,
        );
        assert!(
            notes[0]
                .1
                .starts_with("Each of the 4 runs is more than 3.0 %")
        );
        // Without one of the slow runs the others have a middle, and the rule finds the last one.
        report.choose(2, false);
        assert_eq!(verdict(&report).median, Some(100.0));
        assert_eq!(included(&report), [0, 1]);
    }

    #[test]
    fn a_run_excluded_by_hand_does_not_move_the_median() {
        let mut report = report(&[100.0, 101.0, 102.0, 60.0, 61.0, 62.0]);
        for row in &mut report.rows[3..] {
            row.choice = Some(false);
        }

        let found = verdict(&report);

        assert_eq!((found.median, found.judged), (Some(101.0), 3));
        assert_eq!(found.included(), [0, 1, 2]);
        // It is still compared with the others.
        assert!(found.runs[3].distance_pct.is_some_and(|pct| pct < -40.0));
    }

    #[test]
    fn a_choice_by_hand_wins_and_a_second_click_takes_it_back() {
        let mut report = report(&[100.0, 100.0, 100.0, 80.0]);
        report.choose(3, true);
        assert_eq!(included(&report), [0, 1, 2, 3]);
        assert_eq!(report.rows[3].choice, Some(true));
        report.choose(0, false);
        assert_eq!(included(&report), [1, 2, 3]);

        report.choose(3, false);
        report.choose(0, true);

        assert_eq!(included(&report), [0, 1, 2]);
        assert!(report.rows.iter().all(|row| row.choice.is_none()));
    }

    #[test]
    fn a_run_is_included_when_the_user_says_so_even_if_that_makes_it_an_outlier() {
        // Without the last run the rule finds no middle and leaves none out. With it, it does.
        let mut report = report(&[60.0, 62.0, 100.0, 101.0, 50.0]);
        report.rows[4].choice = Some(false);
        assert!(verdict(&report).split);

        report.choose(4, true);

        assert!(verdict(&report).runs[4].outlier);
        assert!(included(&report).contains(&4));
    }

    #[test]
    fn all_runs_are_included_or_excluded_at_once() {
        let mut report = report(&[100.0, 100.0, 100.0, 80.0]);
        report.rows.push(row(100.0));
        report.rows[4].tally.metrics = None;

        report.choose_all(true);
        assert_eq!(included(&report), [0, 1, 2, 3]);
        report.choose_all(false);
        assert!(included(&report).is_empty());
        report.forget_choices();
        assert_eq!(included(&report), [0, 1, 2]);
    }

    #[test]
    fn a_run_without_intervals_takes_no_part() {
        let mut report = report(&[100.0, 100.0, 100.0]);
        let mut empty = row(10.0);
        empty.tally.metrics = None;
        // Known, but nothing to include the run with.
        empty.tally.gpu_busy = Reading {
            frames: 100,
            sum_ms: 500.0,
        };
        empty.choice = Some(true);
        report.rows.push(empty);

        let found = verdict(&report);

        assert_eq!((found.judged, found.median), (3, Some(100.0)));
        assert_eq!(found.runs[3], Standing::default());
        assert_eq!(Figure::P1.of(&report.rows[3].tally), None);
        assert_eq!(Figure::P1.text(&report.rows[3].tally), NO_VALUE);
        assert_eq!(Figure::GpuBusy.text(&report.rows[3].tally), "5.00");
        report.rule.figure = Figure::GpuBusy;
        assert_eq!(verdict(&report).judged, 0);
    }

    #[test]
    fn the_result_is_no_average_of_averages() {
        // 300 frames in 3 seconds and 100 frames in 4.
        let runs = [steady(300, 10.0), steady(100, 40.0)];
        let list = named(&runs);

        let report = measured(&list, Timing::Present);

        let (included, together) = &report.together;
        assert_eq!(included, &[0, 1]);
        assert_eq!((together.frames, together.intervals()), (400, 400));
        // The average of 100 and 25 FPS would be 62.5.
        assert_close(Figure::Average.of(together), 400.0 / 7.0);
        assert_close(Figure::Mean.of(together), 17.5);
        assert_close(Figure::P1.of(together), 25.0);
        assert_close(Figure::Duration.of(together), 2.99 + 3.96);
        // End to end, the first slow frames of the second run would be stutters.
        let joined: Vec<f64> = [vec![10.0; 300], vec![40.0; 100]].concat();
        assert!(analysis::summarize(&joined).unwrap().stutter_count > 0);
        assert_eq!(Figure::Stutters.of(together), Some(0.0));
        assert_eq!(Figure::Stutter.of(together), Some(0.0));
    }

    #[test]
    fn stutter_and_missing_frames_add_up() {
        let mut runs = [steady(200, 10.0), steady(200, 20.0)];
        runs[0].frames[150].present_ms = Some(100.0);
        runs[0].frames[60].present_ms = None;
        runs[1].frames[150].present_ms = Some(300.0);
        runs[1].frames[60].present_ms = None;
        let list = named(&runs);

        let report = measured(&list, Timing::Present);

        let together = report.together.1.metrics.as_ref().unwrap();
        assert_eq!((together.valid, together.missing), (398, 2));
        assert_eq!(together.stutter_count, 2);
        assert_close(Some(together.stutter_ms), 400.0);
        let elapsed_ms = 198.0 * 10.0 + 100.0 + 198.0 * 20.0 + 300.0;
        assert_close(Some(together.stutter_pct), 100.0 * 400.0 / elapsed_ms);
    }

    #[test]
    fn one_included_run_keeps_its_own_figures() {
        let runs = [steady(300, 10.0)];
        let report = measured(&named(&runs), Timing::Present);
        assert_eq!(report.together, (vec![0], report.rows[0].tally.clone()));
        let nothing = measured(&named(&runs), Timing::Display);
        assert_eq!(nothing.together, (vec![], Tally::default()));
    }

    #[test]
    fn a_reading_that_one_run_lacks_is_not_available_for_both() {
        let mut runs = [steady(300, 10.0), steady(100, 40.0)];
        for frame in &mut runs[0].frames {
            frame.gpu_busy_ms = Some(5.0);
            frame.cpu_busy_ms = Some(5.0);
            // Not tracked.
            frame.latency_ms = Some(0.0);
        }
        for frame in &mut runs[1].frames {
            frame.gpu_busy_ms = Some(20.0);
            frame.cpu_busy_ms = Some(0.0);
        }
        let report = measured(&named(&runs), Timing::Present);
        let of = |figure: Figure| {
            let [a, b] = [0, 1].map(|index| figure.of(&report.rows[index].tally));
            (a, b, figure.of(&report.together.1))
        };

        // Every frame weighs the same: the average of 5 and 20 ms would be 12.5.
        assert_eq!(of(Figure::GpuBusy), (Some(5.0), Some(20.0), Some(8.75)));
        assert_eq!(of(Figure::CpuBusy), (Some(5.0), None, None));
        assert_eq!(of(Figure::Latency), (None, None, None));
    }

    #[test]
    fn coverage_names_what_is_omitted() {
        let mut report = report(&[100.0, 100.0, 100.0, 80.0, 100.0]);
        report.rows[4].choice = Some(false);
        report.rows.push(row(100.0));
        report.rows[5].tally.metrics = None;

        let coverage = Coverage::of(&report.rows, &verdict(&report));

        assert_eq!(
            coverage,
            Coverage {
                runs: 6,
                included: 3,
                outliers: 1,
                by_hand: 1,
                without_intervals: 1,
                intervals: 500,
                included_intervals: 300,
            }
        );
        assert_eq!(
            coverage.text(Timing::Present, Language::English),
            "3 of 6 runs with 300 of 500 present intervals. \
             3 omitted: 1 outlier, 1 by hand, 1 without present intervals."
        );
    }

    #[test]
    fn choices_follow_their_recordings() {
        let runs = [steady(100, 10.0), steady(100, 11.0), steady(100, 12.0)];
        let [a, b, c] = &runs;
        let mut report = Report::default();
        report.refresh(&[("a", a), ("b", b), ("c", c)], Timing::Present, 1);
        report.choose(1, false);
        assert_eq!(included(&report), [0, 2]);

        // Moved and renamed.
        report.refresh(&[("c", c), ("a", a), ("title", b)], Timing::Present, 2);
        assert_eq!(included(&report), [0, 1]);
        // Its place belongs to another run now.
        report.refresh(&[("c", c), ("d", a)], Timing::Present, 3);
        assert_eq!(included(&report), [0, 1]);
        // It comes back without the choice.
        report.refresh(&[("b", b), ("c", c), ("a", a)], Timing::Present, 4);
        assert_eq!(included(&report), [0, 1, 2]);
    }

    #[test]
    fn a_choice_does_not_move_on_to_a_copy() {
        let run = steady(100, 10.0);
        let mut report = Report::default();
        report.refresh(&[("original", &run), ("copy", &run)], Timing::Present, 1);
        report.choose(0, false);

        report.refresh(&[("copy", &run), ("original", &run)], Timing::Present, 2);
        assert_eq!(included(&report), [0]);
        report.refresh(&[("copy", &run)], Timing::Present, 3);
        assert_eq!(included(&report), [0]);
    }

    #[test]
    fn a_choice_outlasts_a_timing_the_run_does_not_have() {
        let runs = [steady(100, 10.0), steady(100, 11.0)];
        let list = named(&runs);
        let mut report = Report::default();
        report.refresh(&list, Timing::Present, 1);
        report.choose(0, false);

        report.refresh(&list, Timing::Display, 1);
        assert!(included(&report).is_empty());
        report.refresh(&list, Timing::Present, 1);
        assert_eq!(included(&report), [1]);
    }

    #[test]
    fn runs_are_only_measured_again_for_a_new_revision() {
        let before = [steady(100, 10.0), steady(100, 10.0)];
        let after = [steady(100, 20.0), steady(100, 20.0)];
        let mut report = measured(&named(&before), Timing::Present);
        let average = |report: &Report| {
            let [row, together] = [&report.rows[0].tally, &report.together.1];
            (Figure::Average.of(row), Figure::Average.of(together))
        };

        let list = named(&after);
        report.refresh(&list, Timing::Present, 1);
        let decided = verdict(&report);
        report.pool(&list, Timing::Present, &decided);
        assert_eq!(average(&report), (Some(100.0), Some(100.0)));

        report.refresh(&list, Timing::Present, 2);
        report.pool(&list, Timing::Present, &decided);
        assert_eq!(average(&report), (Some(50.0), Some(50.0)));
    }

    #[test]
    fn the_table_is_sorted_with_missing_figures_last() {
        let mut report = report(&[90.0, 100.0, 110.0, 100.0]);
        report.rows[0].tally.metrics = None;
        let key = Key::Figure(Figure::P1);
        let order = |report: &Report| report.order(&verdict(report));
        assert_eq!(order(&report), [0, 1, 2, 3]);

        // Equal values keep the order of the list.
        report.apply(Request::Sort(key));
        assert_eq!(order(&report), [2, 1, 3, 0]);
        report.apply(Request::Sort(key));
        assert_eq!(order(&report), [1, 3, 2, 0]);
        // The runs are returned in the order of the list all the same.
        assert_eq!(included(&report), [1, 3]);
        // A hidden column sorts nothing.
        report.columns.set(Figure::P1, false);
        assert_eq!(order(&report), [0, 1, 2, 3]);
        report.columns.set(Figure::P1, true);
        report.apply(Request::Sort(key));
        assert_eq!((report.sort, order(&report)), (None, vec![0, 1, 2, 3]));
    }

    #[test]
    fn numbers_in_names_are_sorted_by_value() {
        let mut report = report(&[1.0, 1.0, 1.0, 1.0]);
        for (row, name) in
            report
                .rows
                .iter_mut()
                .zip(["Game / 10", "game / 9", "Arena 2", "Game / 1"])
        {
            row.name = name.to_owned();
        }
        report.apply(Request::Sort(Key::Name));
        assert_eq!(report.order(&verdict(&report)), [2, 3, 1, 0]);
        report.apply(Request::Sort(Key::Name));
        assert_eq!(report.order(&verdict(&report)), [0, 1, 3, 2]);
    }

    #[test]
    fn columns_keep_their_order() {
        let mut columns = Columns::default();
        columns.set(Figure::Average, false);
        columns.set(Figure::Missing, true);
        columns.set(Figure::Average, true);
        columns.set(Figure::Average, true);
        let shown = columns.shown();
        assert_eq!((shown[0], shown.len()), (Figure::Average, 7));
        assert_eq!(shown[6], Figure::Missing);
        assert_eq!(Figure::all().count(), 19);
        // The rule starts with a figure it offers.
        assert!(Rule::default().figure.is_comparable());
    }

    #[test]
    fn names_become_one_printable_line() {
        assert_eq!(printable("  a\tb\r\n\u{0}c\u{1B}[2Jd  "), "a b c [2Jd");
        assert_eq!(printable("\u{202E}exe.\u{200B}game\u{2066}"), "exe.game");
        assert_eq!(printable("게임 / 1"), "게임 / 1");
        let long = printable(&"é".repeat(500));
        assert_eq!(long.chars().count(), MAX_NAME + 1);
        assert!(long.ends_with('…'));
        assert_eq!(printable(&long), long);
        let row = Row::new(2, "\u{200B}\n", &Run::default(), Timing::Present);
        assert_eq!(row.name, "Run 3");
    }

    #[test]
    fn a_name_never_becomes_a_formula() {
        for (name, cell) in [
            ("=1+1", "'=1+1"),
            ("+1", "'+1"),
            ("-2", "'-2"),
            ("@SUM(A1:A9)", "'@SUM(A1:A9)"),
            // Hidden behind what a spreadsheet may drop.
            (" \t=1+1", "'=1+1"),
            ("\u{200B}\u{202E}=1+1", "'=1+1"),
            ("\u{FF1D}1+1", "'\u{FF1D}1+1"),
            ("=cmd|' /C calc'!A0", "'=cmd|' /C calc'!A0"),
            (
                "=HYPERLINK(\"http://a\",\"b\")",
                "\"'=HYPERLINK(\"\"http://a\"\",\"\"b\"\")\"",
            ),
            // A quote at the start would swallow the cells behind it.
            ("\"open", "\"\"\"open\""),
            ("a\tb\nc", "a b c"),
            ("Game / 1 = fast", "Game / 1 = fast"),
        ] {
            assert_eq!(text_cell(name), cell);
        }
    }

    #[test]
    fn numbers_are_copied_as_numbers() {
        assert_eq!(number_cell(Some(-9.25), 3, false), "-9.250");
        assert_eq!(number_cell(Some(1234.5), 3, true), "1234,500");
        assert_eq!(number_cell(Some(12.0), 0, true), "12");
        assert_eq!(number_cell(None, 3, true), "");
        assert_eq!(signed_pct(Some(-0.004)), "0.00 %");
        assert_eq!(signed_pct(Some(1.236)), "+1.24 %");
        assert_eq!(signed_pct(None), NO_VALUE);
    }

    #[test]
    fn the_copied_table_shows_what_is_missing_and_omitted() {
        let empty = Run {
            frames: vec![Frame::default(); 5],
            ..Run::default()
        };
        let runs = [steady(300, 10.0), steady(100, 40.0), empty];
        let list = [
            ("=A1\t\"x\"", &runs[0]),
            ("Second\nline", &runs[1]),
            ("No times", &runs[2]),
        ];
        let mut report = measured(&list, Timing::Present);
        report.columns = Columns(vec![Figure::Average, Figure::GpuBusy, Figure::Intervals]);
        report.apply(Request::Sort(Key::Figure(Figure::Average)));
        report.apply(Request::Sort(Key::Figure(Figure::Average)));

        let text = report.tsv(&verdict(&report), Timing::Present);

        let expected = [
            "No.\tRun\tTiming\tStatus\tP1 FPS vs. median (%)\tAverage (FPS)\tGPU busy (ms)\tIntervals",
            "2\tSecond line\tpresent\tIncluded\t-60.000\t25.000\t\t100",
            "1\t\"'=A1 \"\"x\"\"\"\tpresent\tIncluded\t60.000\t100.000\t\t300",
            "3\tNo times\tpresent\tNo present intervals\t\t\t\t",
            "\tIncluded runs together\tpresent\t2 of 3 runs\t\t57.143\t\t400",
        ];
        assert_eq!(text.lines().collect::<Vec<_>>(), expected);
        assert!(text.ends_with("\r\n"));

        report.decimal_comma = true;
        let text = report.tsv(&verdict(&report), Timing::Present);
        assert!(text.contains("\t57,143\t") && !text.contains("57.143"));
        // Nothing passes for a result when no run is included.
        report.choose_all(false);
        let text = report.tsv(&verdict(&report), Timing::Present);
        assert_eq!(text.lines().count(), 4);
        assert!(!text.contains("together"));
    }

    #[test]
    fn notes_warn_about_runs_that_do_not_belong_together() {
        let mut runs = [steady(100, 10.0), steady(100, 11.0), steady(100, 12.0)];
        for run in &mut runs {
            run.id.application = "game.exe".to_owned();
        }
        let found = |runs: &[Run], timing: Timing| -> Vec<String> {
            let report = measured(&named(runs), timing);
            let notes = notes(
                &Palette::new(Appearance::Dark),
                &report.rows,
                &verdict(&report),
                report.rule,
                timing,
            );
            notes.into_iter().map(|(_, note)| note).collect()
        };
        assert!(found(&runs, Timing::Present).is_empty());

        let few = found(&runs[..2], Timing::Present);
        assert_eq!(
            few,
            ["An outlier only shows among 3 or more runs with P1 FPS. Counted here: 2."]
        );
        let none = found(&runs, Timing::Display);
        assert!(none.len() == 1 && none[0].contains("display intervals"));
        // Nothing separates the frames of the game, so this is present timing.
        let presents = found(&runs, Timing::Application);
        assert!(presents.len() == 1 && presents[0].starts_with("Runs 1, 2, 3: no frame"));

        runs[1].id.application = "GAME.EXE".to_owned();
        assert!(found(&runs, Timing::Present).is_empty());
        runs[1].id.application = "other.exe".to_owned();
        let applications = found(&runs, Timing::Present);
        assert!(applications.len() == 1 && applications[0].contains("game.exe, other.exe."));

        runs[1].id = runs[0].id.clone();
        for (run, swap_chain) in runs.iter_mut().zip(["0x1", "0x2"]) {
            run.id.pid = 7;
            run.id.swap_chain = swap_chain.to_owned();
        }
        let chains = found(&runs, Timing::Present);
        assert!(chains.len() == 1 && chains[0].starts_with("Runs 1, 2: different swap"));

        runs[1] = runs[2].clone();
        let copies = found(&runs, Timing::Present);
        assert!(copies.len() == 1 && copies[0].starts_with("Runs 2, 3: the same recording"));
    }

    #[test]
    fn a_tooltip_accounts_for_every_frame() {
        let mut run = steady(6, 10.0);
        for (frame, kind) in run
            .frames
            .iter_mut()
            .zip(["Application", "AMD AFMF"].repeat(3))
        {
            frame.frame_type = Some(kind.to_owned());
        }
        let row = |timing| Row::new(0, "Game", &run, timing);
        assert_eq!(
            row(Timing::Present).counted(Timing::Present, Language::English),
            "6 frames, 6 valid present intervals"
        );
        assert_eq!(
            row(Timing::Application).counted(Timing::Application, Language::English),
            "6 frames, 2 valid application intervals, 1 without one, \
             3 not known as rendered by the game"
        );
        assert_eq!(
            row(Timing::Display).counted(Timing::Display, Language::English),
            "6 frames, none with a valid display interval"
        );

        let report = report(&[100.0, 100.0, 80.0]);
        let verdict = verdict(&report);
        let text = describe(
            &report.rows[2],
            verdict.runs[2],
            &verdict,
            report.rule,
            Timing::Present,
            Language::English,
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[2], "P1: 20.00 % below the median of 100.0 FPS");
        assert_eq!(lines[3], "Outlier, left out");
    }

    fn parts(runs: &[Run]) -> Vec<Part> {
        let session = Arc::new(Session {
            runs: runs.to_vec(),
            ..Default::default()
        });
        (0..runs.len()).map(|i| (Arc::clone(&session), i)).collect()
    }

    #[test]
    fn a_combined_record_gets_the_included_runs_in_the_order_of_the_list() {
        let runs = [steady(100, 20.), steady(100, 10.), steady(100, 15.)];
        let sources = parts(&runs);
        let mut state = measured(&named(&runs), Timing::Present);
        state.apply(Request::Sort(Key::Figure(Figure::Average)));
        let selected = |s: &Report| {
            combined(&verdict(s), &sources)
                .map(|chosen| chosen.into_iter().map(|(_, i)| i).collect::<Vec<_>>())
        };
        assert_eq!(state.order(&verdict(&state)), [1, 2, 0]);
        assert_eq!(selected(&state), Some(vec![0, 1, 2]));
        state.apply(Request::Include(1, false));
        assert_eq!(selected(&state), Some(vec![0, 2]));
        state.apply(Request::Include(2, false));
        assert_eq!(selected(&state), None);
        state.apply(Request::Include(1, true));
        assert_eq!(selected(&state), Some(vec![0, 1]));
        assert!(combined(&verdict(&state), &sources[1..]).is_none());
        let mut invalid = sources;
        invalid[0].1 = usize::MAX;
        assert!(combined(&verdict(&state), &invalid).is_none());
    }

    #[test]
    fn threshold_commits_are_bounded_and_accept_decimal_commas() {
        let mut state = Report::default();
        assert!(state.set_limit(" 1,25 %"));
        assert_eq!(state.rule.limit_pct, 1.3);
        for malformed in ["", "1.2.3", "infinite", "NaN", "inf", "1e999"] {
            assert!(!state.set_limit(malformed));
            assert_eq!(state.rule.limit_pct, 1.3);
        }
        assert!(state.set_limit("0"));
        assert_eq!(state.rule.limit_pct, 0.1);
        assert!(state.set_limit("900"));
        assert_eq!(state.rule.limit_pct, 100.);
    }

    #[test]
    fn outliers_and_omissions_use_the_active_theme() {
        let runs = [100., 100., 100., 80.].map(|fps| steady(100, 1000. / fps));
        let mut state = measured(&named(&runs), Timing::Present);
        for mode in [Appearance::Dark, Appearance::Light] {
            let p = Palette::new(mode);
            let found = verdict(&state);
            assert_eq!(status(&state.rows[0], found.runs[0], p), ("", p.text));
            assert_eq!(status(&state.rows[3], found.runs[3], p), ("Outlier", p.red));
            assert!(
                notes(&p, &state.rows, &found, state.rule, Timing::Present)
                    .iter()
                    .any(|(ink, _)| *ink == p.gold)
            );
            state.choose(3, false);
            assert_eq!(
                status(&state.rows[3], verdict(&state).runs[3], p),
                ("Excluded", p.muted)
            );
            state.forget_choices();
            let missing = Row::new(0, "Empty", &Run::default(), Timing::Display);
            assert_eq!(
                status(&missing, Standing::default(), p),
                ("No data", p.gold)
            );
        }
    }

    #[test]
    fn truncating_the_name_cell_does_not_shorten_its_tooltip_or_copy() {
        let run = steady(100, 10.);
        let long = "A recording with a name that is too long ".repeat(3);
        for name in ["Harbor flythrough / 1", long.as_str()] {
            let state = measured(&[(name, &run)], Timing::Present);
            let found = verdict(&state);
            let full = printable(name);
            assert_eq!(state.rows[0].name, full);
            assert_eq!(
                describe(
                    &state.rows[0],
                    found.runs[0],
                    &found,
                    state.rule,
                    Timing::Present,
                    Language::English,
                )
                .lines()
                .next(),
                Some(full.as_str())
            );
            assert!(state.tsv(&found, Timing::Present).contains(&full));
        }
    }

    #[gpui::test]
    fn creating_the_report_for_any_number_of_runs_is_inert(cx: &mut gpui::TestAppContext) {
        let app = cx.new(|_| Desktop::default());
        let runs: Vec<_> = (0..32).map(|i| steady(50, 10. + f64::from(i))).collect();
        let sources = parts(&runs);
        let long = "A long recording name ".repeat(10);
        let list: Vec<_> = runs.iter().map(|r| (long.as_str(), r)).collect();
        app.update(cx, |s, cx| {
            for mode in [Appearance::Dark, Appearance::Light] {
                begin_frame(Palette::new(mode), cx);
                for n in [0, 1, 32] {
                    for picker in [None, Some(Picker::Columns), Some(Picker::Outliers)] {
                        s.charts.report.picker = picker;
                        let _ = show(
                            &mut s.charts.report,
                            &list[..n],
                            Timing::Present,
                            n as u64,
                            &sources[..n],
                            s.prefs.language,
                            cx,
                        );
                        assert_eq!(s.charts.report.rows.len(), n);
                        assert!(!s.jobs.busy());
                        assert!(cx.read_clipboard(gpui::ClipboardKind::Standard).is_none());
                    }
                }
            }
        });
    }

    // GPUI uses a test window and an in-memory clipboard. DirectWrite supplies
    // text metrics to exercise the actual native layout and event handlers.
    #[cfg(debug_assertions)]
    #[test]
    fn native_controls_change_the_same_report_that_is_copied_and_combined() {
        use gpui::{Entity, Modifiers, TestAppContext, Window, size};
        struct Panel(Entity<Desktop>, Vec<Part>);
        impl Render for Panel {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let names = [
                    "A",
                    "B",
                    "C",
                    "A long name that must leave room for the median column",
                ];
                let list: Vec<_> = names
                    .into_iter()
                    .zip(self.1.iter().map(|(s, i)| &s.runs[*i]))
                    .collect();
                self.0.update(cx, |s, cx| {
                    begin_frame(Palette::new(s.prefs.appearance), cx);
                    show(
                        &mut s.charts.report,
                        &list,
                        Timing::Present,
                        1,
                        &self.1,
                        s.prefs.language,
                        cx,
                    )
                })
            }
        }
        let mut test = TestAppContext::builder()
            .with_seed(0)
            .with_text_system(
                gpui_platform_windows::text_system().expect("DirectWrite initialization"),
            )
            .build();
        let app = test.new(|_| Desktop::default());
        let view = app.clone();
        let sources = parts(&[100., 100., 100., 80.].map(|fps| steady(100, 1000. / fps)));
        let (_, mut window) = test.add_window_view(move |_, cx| {
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            Panel(view, sources)
        });
        for width in [660., 702., 1040.] {
            window.simulate_resize(size(px(width), px(2400.)));
            test.run_until_parked_with_frame();
            for id in [
                "report-copy",
                "report-merge",
                "report-run-3",
                "report-sort-1",
            ] {
                let bounds = window.debug_bounds(id).expect(id);
                assert!(
                    bounds.left() >= px(0.) && bounds.right() <= px(width),
                    "{id}: {bounds:?}"
                );
            }
        }
        let mut click = |id: &'static str| {
            let at = window.debug_bounds(id).expect(id).center();
            window.simulate_mouse_move(at, None, Modifiers::none());
            window.simulate_click(at, Modifiers::none());
            test.run_until_parked_with_frame();
        };
        let selection = || app.read_with(&test, |s, _| included(&s.charts.report));
        click("report-columns");
        click("report-pick-Latency");
        assert!(app.read_with(&test, |s, _| s.charts.report.columns.shows(Figure::Latency)));
        click("report-defaults");
        assert!(!app.read_with(&test, |s, _| s.charts.report.columns.shows(Figure::Latency)));
        click("report-done");
        click("report-rule");
        click("report-pick-Average");
        assert_eq!(
            app.read_with(&test, |s, _| s.charts.report.rule.figure),
            Figure::Average
        );
        click("report-policy-true");
        assert_eq!(selection(), [0, 1, 2]);
        click("report-run-3");
        assert_eq!(selection(), [0, 1, 2, 3]);
        click("report-undo");
        assert_eq!(selection(), [0, 1, 2]);
        click("report-policy-false");
        click("report-sort-1");
        click("report-decimal-1,5");
        assert_eq!(selection(), [0, 1, 2, 3]);
        test.update(|cx| assert!(cx.read_clipboard(gpui::ClipboardKind::Standard).is_none()));
        click("report-copy");
        app.read_with(&test, |s, cx| {
            let state = &s.charts.report;
            assert!(state.decimal_comma);
            assert_eq!(
                state.sort(),
                Some(Sort {
                    key: Key::Distance,
                    descending: true
                })
            );
            assert_eq!(
                cx.read_clipboard(gpui::ClipboardKind::Standard)
                    .and_then(|item| item.text()),
                Some(state.tsv(&verdict(state), Timing::Present))
            );
            assert!(!s.jobs.busy());
        });
        click("report-all");
        assert!(selection().is_empty());
        click("report-merge");
        assert!(!app.read_with(&test, |s, _| s.jobs.busy()));
        click("report-run-0");
        click("report-run-2");
        click("report-merge");
        assert!(app.read_with(&test, |s, _| s.jobs.busy()));
        test.quit();
        test.run_until_parked();
    }
}
