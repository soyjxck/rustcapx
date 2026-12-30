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

use std::cmp::Ordering;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{
    Align, Align2, Button, Checkbox, Color32, ComboBox, CursorIcon, DragValue, FontId, Id, Label,
    Layout, Painter, PopupCloseBehavior, Pos2, Rect, Response, RichText, ScrollArea, Sense, Shape,
    Stroke, StrokeKind, TextWrapMode, Ui, UiBuilder, WidgetInfo, WidgetType, pos2, vec2,
};

use crate::analysis;
use crate::model::{Frame, Metrics, Run, StreamId, Timing};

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
    /// When the table was copied last, in egui's time.
    copied_s: Option<f64>,
    /// The revision and the timing the fields below stand for.
    source: Option<(u64, Timing)>,
    rows: Vec<Row>,
    /// The positions of the included runs and what those amount to together.
    together: (Vec<usize>, Tally),
}

/// Shows the figures of runs side by side. When the user asks for a record of the included ones,
/// returns their positions in `runs`, in ascending order.
///
/// The runs are only measured again when `revision` or `timing` changes, so `revision` has to
/// change with the runs and their names.
pub fn show(
    ui: &mut Ui,
    state: &mut Report,
    runs: &[(&str, &Run)],
    timing: Timing,
    revision: u64,
) -> Option<Vec<usize>> {
    state.refresh(runs, timing, revision);
    if runs.is_empty() {
        title(ui, "Runs", |_| {});
        muted(
            ui,
            "Nothing to report yet. Choose runs to see them side by side.",
        );
        return None;
    }
    // One verdict decides everything in this frame. What the user changes in it counts from the
    // next one on, so the result, the table and the returned runs cannot disagree.
    let rule = state.rule;
    let verdict = judge(&state.rows, rule);
    state.pool(runs, timing, &verdict);

    let combine = result(ui, state, &verdict, timing);
    ui.separator();
    table_controls(ui, state, &verdict, timing);
    rule_controls(ui, state);
    for (color, note) in notes(colors(ui), &state.rows, &verdict, rule, timing) {
        ui.label(RichText::new(note).size(13.0).color(color));
    }
    if let Some(request) = table(ui, state, &verdict, rule, timing) {
        state.apply(request);
    }
    combine.then(|| verdict.included())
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
        format!("{} {}", self.title(), self.unit())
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
    fn status(&self, standing: Standing, timing: Timing) -> String {
        if !self.has_intervals() {
            return format!("No {} intervals", timing_name(timing));
        }
        let status = match (standing.included, standing.outlier, self.choice) {
            (true, false, _) => "Included",
            (true, true, None) => "Outlier, included",
            (true, true, Some(_)) => "Outlier, included by hand",
            (false, _, None) => "Outlier, left out",
            (false, _, Some(_)) => "Excluded by hand",
        };
        status.to_owned()
    }

    /// How many frames the figures describe, and how many they do not.
    fn counted(&self, timing: Timing) -> String {
        let name = timing_name(timing);
        let mut text = amount(self.tally.frames, "frame");
        let Some(metrics) = &self.tally.metrics else {
            text.push_str(&format!(", none with a valid {name} interval"));
            return text;
        };
        text.push_str(&format!(", {} valid {name} intervals", metrics.valid));
        if metrics.missing > 0 {
            text.push_str(&format!(", {} without one", metrics.missing));
        }
        if self.tally.uncounted() > 0 {
            text.push_str(&format!(
                ", {} not known as rendered by the game",
                self.tally.uncounted()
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
fn fingerprint(run: &Run) -> u64 {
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
    fn of_runs(&self) -> String {
        format!("{} of {}", self.included, amount(self.runs, "run"))
    }

    /// The whole and what is omitted from it, so that a result over a part does not pass for one
    /// over everything.
    fn text(&self, timing: Timing) -> String {
        let name = timing_name(timing);
        let mut text = format!(
            "{} with {} of {} {name} intervals.",
            self.of_runs(),
            self.included_intervals,
            self.intervals
        );
        let reasons: Vec<String> = [
            (self.outliers, amount(self.outliers, "outlier")),
            (self.by_hand, format!("{} by hand", self.by_hand)),
            (
                self.without_intervals,
                format!("{} without {name} intervals", self.without_intervals),
            ),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, reason)| reason)
        .collect();
        if !reasons.is_empty() {
            text.push_str(&format!(
                " {} omitted: {}.",
                self.runs - self.included,
                reasons.join(", ")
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
                row.status(standing, timing),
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
                coverage.of_runs(),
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
fn amount(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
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
) -> Vec<(Color32, String)> {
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
) -> String {
    let mut lines = vec![row.name.clone(), row.counted(timing)];
    if let Some((median, pct)) = verdict.median.zip(standing.distance_pct) {
        let decimals = rule.figure.decimals();
        let side = if pct < 0.0 { "below" } else { "above" };
        lines.push(format!(
            "{}: {:.2} % {side} the median of {median:.decimals$} {}",
            rule.figure.title(),
            pct.abs(),
            rule.figure.unit()
        ));
    }
    lines.push(row.status(standing, timing));
    lines.join("\n")
}

use crate::palette::{Palette, colors, for_painter};

/// The ground of the tiles. In the light theme the page is too dark for their small text.
fn ground(ui: &Ui) -> Color32 {
    let pal = colors(ui);
    if ui.visuals().dark_mode {
        pal.base
    } else {
        pal.deep
    }
}

/// A heading with controls at the right end of its line. They are added from right to left.
fn title(ui: &mut Ui, text: &str, controls: impl FnOnce(&mut Ui)) {
    let pal = colors(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).size(17.0).strong().color(pal.text));
        ui.with_layout(Layout::right_to_left(Align::Center), controls);
    });
}

fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(colors(ui).muted));
}

/// Words between two controls. They move to the next line as a whole.
fn words(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).color(colors(ui).text)).extend());
}

fn primary<'a>(ui: &Ui, text: &'a str) -> Button<'a> {
    Button::new(RichText::new(text).strong().color(ground(ui)))
        .fill(colors(ui).trace)
        .stroke(Stroke::NONE)
        .min_size(vec2(0.0, 32.0))
        .corner_radius(17)
}

fn secondary(text: &str) -> Button<'_> {
    Button::new(text)
        .min_size(vec2(0.0, 32.0))
        .corner_radius(17)
}

use crate::desktop::option;

/// What the included runs amount to. Returns whether the user asks for a record of them.
fn result(ui: &mut Ui, state: &Report, verdict: &Verdict, timing: Timing) -> bool {
    let pal = colors(ui);
    let coverage = Coverage::of(&state.rows, verdict);
    let mut combine = false;
    title(ui, "Included runs together", |ui| {
        let button = primary(ui, "Create combined record");
        combine = ui
            .add_enabled(coverage.included > 1, button)
            .on_hover_text("Copies the included runs into a new record, each as a run of its own")
            .on_disabled_hover_text("Include at least two runs")
            .clicked();
    });

    let included = verdict.included();
    let figures = [
        (Figure::Average, pal.trace),
        (Figure::P1, pal.alternate),
        (Figure::Low1, pal.gold),
        (Figure::P99, pal.neutral),
    ];
    let across = if ui.available_width() < 560.0 { 2 } else { 4 };
    for line in figures.chunks(across) {
        ui.columns(across, |columns| {
            for (ui, (figure, color)) in columns.iter_mut().zip(line) {
                let values = included
                    .iter()
                    .filter_map(|&index| figure.of(&state.rows[index].tally));
                tile(
                    ui,
                    *figure,
                    *color,
                    &state.together.1,
                    &spread(*figure, values),
                );
            }
        });
    }
    muted(ui, &coverage.text(timing));
    ui.label(
        RichText::new(
            "Measured over all their intervals as one sample, not averaged over the runs. The \
             small numbers are the lowest and the highest run.",
        )
        .size(12.0)
        .color(pal.muted),
    );
    combine
}

/// The lowest and the highest value of a figure among runs.
fn spread(figure: Figure, values: impl Iterator<Item = f64>) -> String {
    let decimals = figure.decimals();
    let mut count = 0;
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for value in values {
        count += 1;
        low = low.min(value);
        high = high.max(value);
    }
    match count {
        0 => "No run".to_owned(),
        1 => "One run".to_owned(),
        _ => format!("{low:.decimals$} – {high:.decimals$}"),
    }
}

/// A figure of the result, large.
fn tile(ui: &mut Ui, figure: Figure, color: Color32, together: &Tally, spread: &str) {
    let size = vec2(ui.available_width(), 86.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let (painter, pal) = (ui.painter_at(rect), colors(ui));
    let border = Stroke::new(1.0_f32, pal.border);
    painter.rect(rect, 8, ground(ui), border, StrokeKind::Inside);
    let left = rect.left() + 14.0;
    let text = |x: f32, y: f32, text: &str, size: f32, color: Color32| {
        let place = pos2(x, rect.top() + y);
        painter.text(
            place,
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(size),
            color,
        )
    };
    text(left, 18.0, figure.title(), 13.0, pal.muted);
    let value = text(left, 44.0, &figure.text(together), 25.0, pal.text);
    text(value.right() + 6.0, 48.0, figure.unit(), 13.0, color);
    text(left, 69.0, spread, 12.0, pal.muted);
    response.on_hover_text(figure.hint());
}

/// How long the panel says that the table was copied.
const COPIED_S: f64 = 2.5;

fn table_controls(ui: &mut Ui, state: &mut Report, verdict: &Verdict, timing: Timing) {
    title(ui, "Runs", |ui| {
        for (comma, example) in [(true, "1,5"), (false, "1.5")] {
            let hint = "The decimal mark of copied numbers. With the other one a spreadsheet may \
                        read 12.5 as a date.";
            let active = state.decimal_comma == comma;
            if option(ui, example, active).on_hover_text(hint).clicked() {
                state.decimal_comma = comma;
            }
        }
        muted(ui, "Decimal mark");
        let now_s = ui.input(|input| input.time);
        // Nothing but this click writes to the clipboard.
        if ui
            .add(secondary("Copy table"))
            .on_hover_text("Copies the rows and columns below for a spreadsheet")
            .clicked()
        {
            ui.ctx().copy_text(state.tsv(verdict, timing));
            state.copied_s = Some(now_s);
        }
        column_menu(ui, &mut state.columns);
        let left_s = state.copied_s.map(|copied_s| copied_s + COPIED_S - now_s);
        if let Some(left_s) = left_s.filter(|left_s| *left_s > 0.0) {
            muted(ui, "Copied");
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(left_s));
        }
    });
}

fn column_menu(ui: &mut Ui, columns: &mut Columns) {
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    MenuButton::from_button(secondary("Columns…"))
        .config(config)
        .ui(ui, |ui| {
            ui.set_width(330.0);
            ui.columns(2, |sides| {
                for (index, (group, figures)) in GROUPS.iter().enumerate() {
                    let ui = &mut sides[index % 2];
                    muted(ui, group);
                    for &figure in figures.iter() {
                        let mut shown = columns.shows(figure);
                        let tick = ui.checkbox(&mut shown, figure.name());
                        if tick.on_hover_text(figure.hint()).changed() {
                            columns.set(figure, shown);
                        }
                    }
                    ui.add_space(6.0);
                }
            });
            if ui.button("Default columns").clicked() {
                *columns = Columns::default();
            }
        });
}

fn rule_controls(ui: &mut Ui, state: &mut Report) {
    // A pair of alternatives is not torn apart at the end of a line.
    let is_narrow = ui.available_width() < 830.0;
    ui.horizontal_wrapped(|ui| {
        words(ui, "Outliers are more than");
        ui.add(
            DragValue::new(&mut state.rule.limit_pct)
                .range(0.1..=100.0)
                .speed(0.05)
                .fixed_decimals(1)
                .suffix(" %"),
        );
        words(ui, "away from the median");
        ComboBox::from_id_salt("report_rule_figure")
            .selected_text(state.rule.figure.name())
            .show_ui(ui, |ui| {
                for figure in Figure::all().filter(|figure| figure.is_comparable()) {
                    ui.selectable_value(&mut state.rule.figure, figure, figure.name());
                }
            });
        if is_narrow {
            ui.end_row();
        }
        for (leave_out, text, hint) in [
            (false, "Mark only", "Outliers count until you exclude them"),
            (
                true,
                "Leave out",
                "Outliers do not count unless you include them",
            ),
        ] {
            let active = state.rule.leave_out == leave_out;
            if option(ui, text, active).on_hover_text(hint).clicked() {
                state.rule.leave_out = leave_out;
            }
        }
        if state.rows.iter().any(|row| row.choice.is_some())
            && ui
                .button("Undo choices")
                .on_hover_text("Leaves every run to the rule again")
                .clicked()
        {
            state.forget_choices();
        }
    });
}

/// Height of the head of the table and of a line below it.
const HEAD: f32 = 44.0;
const LINE: f32 = 31.0;
/// Width of the number before a name, and of the distance from the median behind it.
const NUMBER: f32 = 28.0;
const DISTANCE: f32 = 146.0;
/// Least width of a figure.
const CELL: f32 = 84.0;
/// Between a number and the right end of its cell.
const PAD: f32 = 12.0;
const NAME_SIZE: f32 = 13.5;

/// The runs with their figures, and the included ones together in the last line. The names stay
/// where they are while the figures scroll.
fn table(
    ui: &mut Ui,
    state: &Report,
    verdict: &Verdict,
    rule: Rule,
    timing: Timing,
) -> Option<Request> {
    let figures = state.columns.shown();
    let order = state.order(verdict);
    let sort = state.sort();
    let coverage = Coverage::of(&state.rows, verdict);
    let mut request = None;

    // The names take the room they need, but not more than half of it with what belongs to them.
    let width = ui.available_width().floor().max(400.0);
    let tick = ui.spacing().icon_width + ui.spacing().icon_spacing;
    let longest = state
        .rows
        .iter()
        .map(|row| name_width(ui, &row.name))
        .fold(0.0, f32::max);
    let fixed = (NUMBER + tick + longest.ceil() + 2.0 + PAD + DISTANCE)
        .min(0.5 * width)
        .max(280.0)
        .floor();
    let columns = figures.len().max(1) as f32;
    let step = ((width - fixed) / columns).floor().clamp(CELL, 2.0 * CELL);
    let scroll_bar = if step * columns > width - fixed {
        12.0
    } else {
        0.0
    };
    let height = HEAD + LINE * (order.len() + 1) as f32 + scroll_bar;
    let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());

    let id = ui.id().with("report_table");
    let (painter, pal) = (ui.painter().clone(), colors(ui));
    let left = area.left();
    let head = Rect::from_min_size(area.min, vec2(width, HEAD));
    let line = |index: usize| {
        let top = head.bottom() + LINE * index as f32;
        Rect::from_min_size(pos2(left, top), vec2(width, LINE))
    };
    let total = line(order.len());
    for index in 0..order.len() {
        let place = line(index);
        if ui.rect_contains_pointer(place) {
            painter.rect_filled(place, 4, pal.above);
        } else if index % 2 == 1 {
            painter.rect_filled(place, 4, pal.stripe);
        }
    }
    let border = Stroke::new(1.0_f32, pal.border);
    painter.hline(area.x_range(), head.bottom(), border);
    painter.hline(area.x_range(), total.top(), border);
    painter.vline(left + fixed, area.top()..=total.bottom(), border);

    // The names and how far each run is from the median.
    let names = |line: Rect| {
        let end = left + fixed - DISTANCE - PAD;
        Rect::from_x_y_ranges(left + NUMBER..=end, line.y_range())
    };
    let distances =
        |line: Rect| Rect::from_x_y_ranges(left + fixed - DISTANCE..=left + fixed, line.y_range());
    let available = state.rows.iter().filter(|row| row.has_intervals()).count();
    let mut all = available > 0 && coverage.included == available;
    let some = coverage.included > 0 && !all;
    let mut corner = part(ui, id.with("all"), names(head));
    let response = corner
        .add_enabled(
            available > 0,
            Checkbox::without_text(&mut all).indeterminate(some),
        )
        .on_hover_text("Include every run or none");
    if response.changed() {
        request = Some(Request::IncludeAll(all));
    }
    let mut name_head = names(head);
    name_head.min.x += tick;
    if column_head(ui, name_head, Key::Name, "Run", "", sort)
        .on_hover_text("Sort by name")
        .clicked()
    {
        request = Some(Request::Sort(Key::Name));
    }
    let hint = format!(
        "How far {} is from the median of the runs that you did not exclude",
        rule.figure.name()
    );
    let distance_head = distances(head);
    if column_head(
        ui,
        distance_head,
        Key::Distance,
        "vs. median",
        &rule.figure.name(),
        sort,
    )
    .on_hover_text(hint)
    .clicked()
    {
        request = Some(Request::Sort(Key::Distance));
    }

    for (index, &run) in order.iter().enumerate() {
        let (row, standing, place) = (&state.rows[run], verdict.runs[run], line(index));
        let middle = place.center().y;
        let color = if standing.included {
            pal.text
        } else {
            pal.muted
        };
        painter.text(
            pos2(left + NUMBER - 8.0, middle),
            Align2::RIGHT_CENTER,
            run + 1,
            FontId::monospace(11.0),
            pal.muted,
        );

        // The id belongs to the run, so the keyboard focus stays with it in another order.
        let mut cell = part(ui, id.with(("run", run)), names(place));
        cell.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
        let mut included = standing.included;
        let name = RichText::new(&row.name).size(NAME_SIZE).color(color);
        let details = |ui: &mut Ui| {
            ui.label(describe(row, standing, verdict, rule, timing));
        };
        let response = cell
            .add_enabled(row.has_intervals(), Checkbox::new(&mut included, name))
            .on_hover_ui(details)
            .on_disabled_hover_ui(details);
        if response.changed() {
            request = Some(Request::Include(run, included));
        }

        let (word, color) = if !row.has_intervals() {
            ("No data", pal.gold)
        } else if row.choice == Some(false) {
            ("Excluded", pal.muted)
        } else if standing.outlier {
            ("Outlier", pal.red)
        } else {
            ("", color)
        };
        let place = distances(place);
        painter.text(
            pos2(place.left(), middle),
            Align2::LEFT_CENTER,
            word,
            FontId::proportional(12.0),
            color,
        );
        painter.text(
            pos2(place.right() - PAD, middle),
            Align2::RIGHT_CENTER,
            signed_pct(standing.distance_pct),
            FontId::monospace(13.0),
            color,
        );
    }
    painter.text(
        pos2(left + NUMBER, total.center().y),
        Align2::LEFT_CENTER,
        "Included runs together",
        FontId::proportional(NAME_SIZE),
        pal.trace,
    );
    painter.text(
        pos2(left + fixed - PAD, total.center().y),
        Align2::RIGHT_CENTER,
        coverage.of_runs(),
        FontId::proportional(12.0),
        pal.muted,
    );

    // The figures.
    let room = Rect::from_min_max(pos2(left + fixed + 1.0, area.top()), area.right_bottom());
    let mut room = ui.new_child(
        UiBuilder::new()
            .id(id.with("figures"))
            .max_rect(room)
            .layout(Layout::top_down(Align::Min)),
    );
    ScrollArea::horizontal()
        .auto_shrink([false, false])
        .show(&mut room, |ui| {
            let size = vec2(step * figures.len() as f32, height);
            let (content, _) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter().clone();
            for (column, &figure) in figures.iter().enumerate() {
                let start = content.left() + step * column as f32;
                let place = Rect::from_x_y_ranges(start..=start + step, head.y_range());
                let key = Key::Figure(figure);
                if column_head(ui, place, key, figure.title(), figure.unit(), sort)
                    .on_hover_text(figure.hint())
                    .clicked()
                {
                    request = Some(Request::Sort(key));
                }
                let number = |line: Rect, tally: &Tally, color: Color32| {
                    painter.text(
                        pos2(place.right() - PAD, line.center().y),
                        Align2::RIGHT_CENTER,
                        figure.text(tally),
                        FontId::monospace(13.0),
                        color,
                    );
                };
                for (index, &run) in order.iter().enumerate() {
                    let color = if verdict.runs[run].included {
                        pal.text
                    } else {
                        pal.muted
                    };
                    number(line(index), &state.rows[run].tally, color);
                }
                number(total, &state.together.1, pal.trace);
            }
        });
    request
}

/// Room for a widget at a place of its own, with an id that does not depend on the place.
fn part(ui: &mut Ui, id: Id, place: Rect) -> Ui {
    ui.new_child(
        UiBuilder::new()
            .id(id)
            .max_rect(place)
            .layout(Layout::left_to_right(Align::Center)),
    )
}

/// The width of a name in the table. egui remembers the layout of a text it needed in the last
/// frame.
fn name_width(ui: &Ui, name: &str) -> f32 {
    let font = FontId::proportional(NAME_SIZE);
    let ink = Color32::PLACEHOLDER;
    let name = ui.painter().layout_no_wrap(name.to_owned(), font, ink);
    name.size().x
}

/// The head of a column. A click on it sorts the runs.
fn column_head(
    ui: &Ui,
    place: Rect,
    key: Key,
    title: &str,
    unit: &str,
    sort: Option<Sort>,
) -> Response {
    let response = ui
        .interact(place, ui.id().with(key), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), title));

    let (painter, pal) = (ui.painter(), colors(ui));
    if response.has_focus() {
        let focus = Stroke::new(1.0_f32, pal.trace);
        painter.rect_stroke(place.shrink(3.0), 4, focus, StrokeKind::Inside);
    }
    let sort = sort.filter(|sort| sort.key == key);
    let color = if sort.is_some() {
        pal.trace
    } else if response.hovered() {
        pal.text
    } else {
        pal.muted
    };
    // Heads stand like what is below them, names at the left and numbers at the right.
    let is_name = key == Key::Name;
    let (x, align) = if is_name {
        (place.left(), Align2::LEFT_CENTER)
    } else {
        (place.right() - PAD, Align2::RIGHT_CENTER)
    };
    let y = if unit.is_empty() {
        place.center().y
    } else {
        place.top() + 15.0
    };
    let title = painter.text(pos2(x, y), align, title, FontId::proportional(13.0), color);
    let below = pos2(x, place.top() + 31.0);
    painter.text(below, align, unit, FontId::proportional(11.0), pal.muted);
    if let Some(sort) = sort {
        let x = if is_name {
            title.right() + 10.0
        } else {
            title.left() - 10.0
        };
        arrow(painter, pos2(x, title.center().y), sort.descending);
    }
    response
}

/// Points the way the numbers go from the top down.
fn arrow(painter: &Painter, center: Pos2, down: bool) {
    let tip = if down { 3.0 } else { -3.0 };
    let corners = vec![
        center + vec2(-4.0, -tip),
        center + vec2(4.0, -tip),
        center + vec2(0.0, tip),
    ];
    let color = for_painter(painter).trace;
    painter.add(Shape::convex_polygon(corners, color, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::{DARK, LIGHT, for_context};
    use egui::{
        CentralPanel, Context, Event, FullOutput, Modifiers, OutputCommand, PointerButton,
        RawInput, TextStyle, Theme,
    };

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
        let notes = notes(&DARK, &report.rows, &found, report.rule, Timing::Present);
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
            coverage.text(Timing::Present),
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
            let notes = notes(&DARK, &report.rows, &verdict(&report), report.rule, timing);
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
            row(Timing::Present).counted(Timing::Present),
            "6 frames, 6 valid present intervals"
        );
        assert_eq!(
            row(Timing::Application).counted(Timing::Application),
            "6 frames, 2 valid application intervals, 1 without one, \
             3 not known as rendered by the game"
        );
        assert_eq!(
            row(Timing::Display).counted(Timing::Display),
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
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[2], "P1: 20.00 % below the median of 100.0 FPS");
        assert_eq!(lines[3], "Outlier, left out");
    }

    /// The panel without a window, in the spacing of the desktop.
    struct Stage {
        ctx: Context,
        time_s: f64,
        width: f32,
        report: Report,
    }

    impl Stage {
        fn new(width: f32) -> Self {
            let ctx = Context::default();
            ctx.all_styles_mut(|style| {
                style.spacing.item_spacing = vec2(9.0, 10.0);
                style.spacing.interact_size = vec2(36.0, 28.0);
                style.spacing.button_padding = vec2(12.0, 6.0);
                for text in [TextStyle::Body, TextStyle::Button] {
                    style.text_styles.insert(text, FontId::proportional(14.0));
                }
            });
            Self {
                ctx,
                time_s: 1.0,
                width,
                report: Report::default(),
            }
        }

        /// Shows the panel once. Fails if it needs more room than it was given.
        fn frame(
            &mut self,
            runs: &[(&str, &Run)],
            events: Vec<Event>,
        ) -> (FullOutput, Option<Vec<usize>>) {
            self.time_s += 1.0 / 60.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 3000.0))),
                time: Some(self.time_s),
                events,
                ..RawInput::default()
            };
            let width = self.width;
            let report = &mut self.report;
            let mut combined = None;
            let output = self.ctx.run(input, |ctx| {
                CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        ui.allocate_ui(vec2(width, 100.0), |ui| {
                            let asked = show(ui, report, runs, Timing::Present, 1);
                            combined = combined.take().or(asked);
                            let used = ui.min_rect().width();
                            assert!(used <= width + 0.5, "{used} instead of {width}");
                        });
                    });
            });
            (output, combined)
        }

        /// Presses and releases the primary button on a text.
        fn click(&mut self, runs: &[(&str, &Run)], text: &str) -> (FullOutput, Option<Vec<usize>>) {
            let (output, _) = self.frame(runs, vec![]);
            let place = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    Shape::Text(drawn) if drawn.galley.text() == text => {
                        Some(drawn.visual_bounding_rect().center())
                    }
                    _ => None,
                });
            let pos = place.unwrap_or_else(|| panic!("{text} is not on the panel"));
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let (output, asked) = self.frame(runs, vec![Event::PointerMoved(pos), button(true)]);
            assert!(output.platform_output.commands.is_empty() && asked.is_none());
            self.frame(runs, vec![button(false)])
        }
    }

    #[test]
    fn any_number_of_runs_fits_and_nothing_happens_by_itself() {
        let long = "A recording with a name that is much too long for its column ".repeat(4);
        let runs: Vec<Run> = (0..32)
            .map(|index| steady(50, 10.0 + f64::from(index)))
            .collect();
        for width in [660.0, 702.0, 1040.0] {
            for count in [0, 1, 32] {
                let list: Vec<(&str, &Run)> = runs[..count]
                    .iter()
                    .map(|run| (long.as_str(), run))
                    .collect();
                let mut stage = Stage::new(width);
                for _ in 0..3 {
                    let (output, asked) = stage.frame(&list, vec![]);
                    assert!(!output.shapes.is_empty());
                    assert!(output.platform_output.commands.is_empty() && asked.is_none());
                }
            }
        }
    }

    #[test]
    fn every_text_follows_the_theme() {
        // One outlier, and a note about the copies.
        let runs = [100.0, 100.0, 100.0, 80.0].map(|fps| steady(100, 1000.0 / fps));
        let list = named(&runs);
        let mut stage = Stage::new(900.0);
        for (theme, on_button) in [(Theme::Dark, DARK.base), (Theme::Light, LIGHT.deep)] {
            stage.ctx.set_theme(theme);
            let pal = for_context(&stage.ctx);
            let (output, _) = stage.frame(&list, vec![]);
            let texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    // Debug builds of egui mark uneven layouts with a text of their own.
                    Shape::Text(text) if text.galley.text() != "Unaligned" => Some(&text.galley),
                    _ => None,
                });
            let inks: Vec<Color32> = texts
                .flat_map(|galley| {
                    galley
                        .job
                        .sections
                        .iter()
                        .map(|section| section.format.color)
                })
                .collect();
            let own = [
                pal.text,
                pal.muted,
                pal.alternate,
                pal.gold,
                pal.red,
                on_button,
            ];
            assert!(
                own.iter().all(|ink| inks.contains(ink)),
                "{theme:?}: {inks:?}"
            );
            // The controls of egui and the options bring their own ink.
            let is_known = |ink: &Color32| own.contains(ink) || *ink == Color32::PLACEHOLDER;
            assert!(inks.iter().all(is_known), "{theme:?}: {inks:?}");
        }
    }

    #[test]
    fn a_name_is_only_cut_when_it_has_to_be() {
        let run = steady(100, 10.0);
        let long = "A recording with a name that is too long ".repeat(3);
        let long = printable(&long);
        let mut stage = Stage::new(900.0);
        for (name, is_cut) in [("Harbor flythrough / 1", false), (long.as_str(), true)] {
            stage.report = Report::default();
            let (output, _) = stage.frame(&[(name, &run)], vec![]);
            let cut = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    Shape::Text(drawn) if drawn.galley.text() == name => Some(drawn.galley.elided),
                    _ => None,
                });
            assert_eq!(cut, Some(is_cut), "{name}");
        }
    }

    #[test]
    fn only_a_click_copies_the_table() {
        let runs = [steady(300, 10.0), steady(100, 40.0)];
        let list = named(&runs);
        let mut stage = Stage::new(900.0);

        let (output, asked) = stage.click(&list, "Copy table");

        let table = stage.report.tsv(&verdict(&stage.report), Timing::Present);
        assert_eq!(
            output.platform_output.commands,
            [OutputCommand::CopyText(table)]
        );
        assert_eq!(asked, None);
        let (output, _) = stage.frame(&list, vec![]);
        assert!(output.platform_output.commands.is_empty());
    }

    #[test]
    fn a_combined_record_gets_the_included_runs_in_the_order_of_the_list() {
        let runs = [steady(100, 20.0), steady(100, 10.0), steady(100, 15.0)];
        let list = named(&runs);
        let mut stage = Stage::new(900.0);
        let button = "Create combined record";
        stage.report.sort = next_sort(None, Key::Figure(Figure::Average));
        assert_eq!(stage.click(&list, button).1, Some(vec![0, 1, 2]));

        // The box of a run has its name.
        stage.click(&list, "B");
        assert_eq!(stage.click(&list, button).1, Some(vec![0, 2]));
        // One run is nothing to combine.
        stage.click(&list, "C");
        assert_eq!(stage.click(&list, button).1, None);
        stage.click(&list, "B");
        assert_eq!(stage.click(&list, button).1, Some(vec![0, 1]));
    }

    #[test]
    fn controls_change_the_rule_and_the_order() {
        let runs = [100.0, 100.0, 100.0, 80.0].map(|fps| steady(100, 1000.0 / fps));
        let list = named(&runs);
        let mut stage = Stage::new(900.0);
        stage.click(&list, "Leave out");
        assert_eq!(included(&stage.report), [0, 1, 2]);
        stage.click(&list, "D");
        assert_eq!(included(&stage.report), [0, 1, 2, 3]);
        stage.click(&list, "Undo choices");
        assert_eq!(included(&stage.report), [0, 1, 2]);
        stage.click(&list, "Mark only");
        assert_eq!(included(&stage.report), [0, 1, 2, 3]);

        stage.click(&list, "vs. median");
        let highest_first = Sort {
            key: Key::Distance,
            descending: true,
        };
        assert_eq!(stage.report.sort, Some(highest_first));
        stage.click(&list, "1,5");
        assert!(stage.report.decimal_comma);
    }
}
