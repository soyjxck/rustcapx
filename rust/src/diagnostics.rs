//! What a recorded stream shows beyond its FPS metrics: which readings exist, how its intervals
//! use a target period, how evenly presents and display changes follow each other, and where the
//! longest intervals are.
//!
//! Three kinds of evidence are kept apart and never stand in for each other: present intervals (a
//! frame was handed over), display intervals (the screen changed) and PresentMon's frame types
//! (who made the frame). Nothing is estimated: a reading that was not recorded stays `None`, and a
//! ratio only uses rows that carry both of its sides.

mod insights;
#[cfg(test)]
mod tests;

use std::cmp::{Ordering, Reverse};
use std::collections::BTreeMap;

use serde::Serialize;

use crate::model::{Frame, Run, Window};

/// Length of [`Diagnostics::slowest`].
const SLOWEST_FRAMES: usize = 10;

/// Up to this multiple of the period an interval is only [`Budget::slightly_over`]. The insights
/// call it "at most 10%".
const SLIGHTLY_OVER: f64 = 1.1;

/// The facts about the rows of one selection. A row is a recorded frame, generated and dropped ones
/// included.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Diagnostics {
    /// Frames in the selection.
    pub rows: usize,
    /// Rows flagged as dropped. While [`Coverage::dropped`] is 0, there was no such flag.
    pub dropped: usize,
    /// Rows whose type names a frame generation.
    pub generated: usize,
    /// Rows typed as application frames. Some sources cannot distinguish generated images.
    pub application: usize,
    /// Frames explicitly reported as repeated.
    pub repeated: usize,
    /// Rows whose type is missing or does not tell. The four counts add up to `rows`.
    pub unknown: usize,

    /// Rows with the timestamp of the row before. The frames of a frame generation pair share one,
    /// so these are not necessarily duplicates.
    pub repeated_timestamps: usize,
    /// Rows with an earlier timestamp than the row before.
    pub reversed_timestamps: usize,
    /// Rows without a finite timestamp. A selected range never contains them.
    pub invalid_timestamps: usize,
    /// Rows equal to the row before in every reading, a subset of `repeated_timestamps`.
    pub duplicate_rows: usize,
    /// Time between the earliest and the latest timestamp.
    pub span_s: Option<f64>,
    /// `span_s` less the present intervals after the first row: positive where rows or intervals
    /// are missing, negative where some count twice. A difference of about one interval is normal,
    /// because some sources stamp a frame at its start and others at its present. `None` while
    /// timestamps are out of order or invalid, and without present intervals.
    pub timeline_gap_ms: Option<f64>,
    /// How far `timeline_gap_ms` can be from 0 although nothing is missing, for the insights.
    #[serde(skip)]
    pub timeline_slack_ms: f64,

    /// The target in use; `None` when the given one was not a positive number.
    pub target_fps: Option<f64>,
    /// Length of one frame at the target.
    pub period_ms: Option<f64>,
    /// Rows with a present interval above 0, the base of the next three.
    pub valid_intervals: usize,
    /// Present intervals beyond the period plus the one-microsecond capture tolerance.
    pub over_budget: usize,
    /// `over_budget` as a percentage of `valid_intervals`.
    pub over_budget_pct: Option<f64>,
    /// Mean absolute difference between the present intervals and the period.
    pub interval_error_ms: Option<f64>,

    /// Mean recorded GPU busy time per row. Generated frames carry little or no work of their own
    /// and lower it; see [`BusyTime::application_ms`].
    pub gpu_busy_ms: Option<f64>,
    /// Mean recorded CPU busy time per row.
    pub cpu_busy_ms: Option<f64>,
    /// Mean of the recorded latencies, never derived from other timings.
    pub latency_ms: Option<f64>,

    /// How many rows carry each reading.
    pub coverage: Coverage,
    /// Every recorded frame type, the most frequent first.
    pub frame_types: Vec<FrameTypeCount>,
    /// The present intervals. Its budget is what `over_budget` sums up.
    pub present: Cadence,
    /// The display intervals, measured like the present intervals to compare the two.
    pub display: Cadence,
    /// GPU busy time against the present intervals and the target.
    pub gpu: BusyTime,
    /// CPU busy time against the present intervals and the target.
    pub cpu: BusyTime,
    /// The longest present intervals with a timestamp, the longest first.
    pub slowest: Vec<SlowFrame>,
}

/// Rows of the selection that carry each reading. 0 means that it was not recorded, which is
/// something else than a reading of 0.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Coverage {
    pub present: usize,
    pub display: usize,
    pub gpu_busy: usize,
    pub cpu_busy: usize,
    pub latency: usize,
    /// Rows that say whether the frame was dropped, either way.
    pub dropped: usize,
}

pub use crate::model::FrameKind;

/// One frame type as PresentMon wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FrameTypeCount {
    pub name: String,
    pub kind: FrameKind,
    pub rows: usize,
}

/// One stream of intervals.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Cadence {
    pub mean_ms: Option<f64>,
    /// Mean change from one interval to the next: 0 for a perfectly even stream at any rate.
    pub step_ms: Option<f64>,
    /// Mean absolute difference from the target period.
    pub interval_error_ms: Option<f64>,
    /// `None` without a target or without intervals.
    pub budget: Option<Budget>,
}

/// How the intervals of a stream use the target period.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Budget {
    /// Intervals up to one period plus one microsecond. Other cutoffs use the same tolerance.
    pub within: usize,
    /// Over by at most 10%. A frame rate capped at the target jitters into this group.
    pub slightly_over: usize,
    /// Over by more than 10%, up to two periods long.
    pub over: usize,
    /// Longer than two periods.
    pub far_over: usize,
    /// Time by which all these intervals together exceed one period each.
    pub excess_ms: f64,
}

/// A busy time against the present intervals and the target.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BusyTime {
    /// Rows with both the busy time and a present interval, the base of `share_pct`.
    pub rows: usize,
    /// Summed busy time over the summed present intervals of these rows. The sums keep it right
    /// with frame generation, where one row carries the work of its pair. Frames that overlap can
    /// take it above 100.
    pub share_pct: Option<f64>,
    /// Mean busy time per row over the target period.
    pub budget_pct: Option<f64>,
    /// Mean busy time of the rows typed as application frames.
    pub application_ms: Option<f64>,
}

/// One of the longest present intervals, with the other readings of its row. The work that delayed
/// a present may be recorded with a neighbouring frame.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SlowFrame {
    /// Position in [`Run::frames`].
    pub index: usize,
    pub time_s: f64,
    pub present_ms: f64,
    /// Time beyond the target period; `None` within it and without a target.
    pub over_ms: Option<f64>,
    pub display_ms: Option<f64>,
    pub gpu_busy_ms: Option<f64>,
    pub cpu_busy_ms: Option<f64>,
    pub latency_ms: Option<f64>,
    pub kind: FrameKind,
    pub dropped: Option<bool>,
}

/// Inspects the frames of `run` in `range`, or all of them, against `target_fps`. A target that is
/// not a positive number leaves everything that needs one `None` or 0.
pub fn inspect(run: &Run, range: Option<Window>, target_fps: f64) -> Diagnostics {
    let period_ms = Some(1000.0 / target_fps).filter(|ms| ms.is_finite() && *ms > 0.0);
    let gpu_tracked = run
        .frames
        .iter()
        .any(|frame| positive(frame.gpu_busy_ms).is_some());
    let cpu_tracked = run
        .frames
        .iter()
        .any(|frame| positive(frame.cpu_busy_ms).is_some());

    let mut report = Diagnostics {
        target_fps: period_ms.map(|_| target_fps),
        period_ms,
        ..Diagnostics::default()
    };
    let mut present = Intervals::default();
    let mut display = Intervals::default();
    let mut gpu = Busy::default();
    let mut cpu = Busy::default();
    let mut latency = Mean::default();
    let mut types: BTreeMap<&str, (FrameKind, usize)> = BTreeMap::new();
    let mut previous: Option<&Frame> = None;
    let mut previous_time: Option<f64> = None;
    let (mut earliest, mut latest) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut covered_ms = 0.0;

    for (index, frame) in run.frames.iter().enumerate() {
        if range.is_some_and(|window| !window.contains(frame.time_s)) {
            continue;
        }

        if frame.time_s.is_finite() {
            match previous_time.and_then(|time_s| frame.time_s.partial_cmp(&time_s)) {
                Some(Ordering::Equal) => report.repeated_timestamps += 1,
                Some(Ordering::Less) => report.reversed_timestamps += 1,
                _ => {}
            }
            previous_time = Some(frame.time_s);
            earliest = earliest.min(frame.time_s);
            latest = latest.max(frame.time_s);
        } else {
            report.invalid_timestamps += 1;
        }
        report.duplicate_rows += usize::from(previous == Some(frame));
        previous = Some(frame);

        let kind = FrameKind::of(frame);
        match kind {
            FrameKind::Application => report.application += 1,
            FrameKind::Generated => report.generated += 1,
            FrameKind::Repeated => report.repeated += 1,
            FrameKind::Unknown => report.unknown += 1,
        }
        if let Some(name) = recorded_type(frame) {
            types.entry(name).or_insert((kind, 0)).1 += 1;
        }
        report.dropped += usize::from(frame.dropped == Some(true));
        report.coverage.dropped += usize::from(frame.dropped.is_some());

        let present_ms = positive(frame.present_ms);
        let display_ms = positive(frame.display_ms);
        let gpu_busy_ms = busy(frame.gpu_busy_ms, gpu_tracked);
        let cpu_busy_ms = busy(frame.cpu_busy_ms, cpu_tracked);
        let latency_ms = positive(frame.latency_ms);

        if let Some(ms) = present_ms {
            present.push(ms, period_ms);
            // The first interval ends at the first timestamp, so it lies before the timeline.
            if report.rows > 0 {
                covered_ms += ms;
            }
            if frame.time_s.is_finite() {
                let slow = SlowFrame {
                    index,
                    time_s: frame.time_s,
                    present_ms: ms,
                    over_ms: period_ms
                        .filter(|&p| crate::analysis::exceeds_period(ms, p))
                        .map(|p| ms - p),
                    display_ms,
                    gpu_busy_ms,
                    cpu_busy_ms,
                    latency_ms,
                    kind,
                    dropped: frame.dropped,
                };
                keep_slowest(&mut report.slowest, slow);
            }
        } else {
            // The next present interval does not follow the last recorded one.
            present.previous = None;
        }
        // A display interval reaches back to the last display change, whatever rows lie between.
        if let Some(ms) = display_ms {
            display.push(ms, period_ms);
        }
        if let Some(ms) = gpu_busy_ms {
            gpu.push(ms, present_ms, kind);
        }
        if let Some(ms) = cpu_busy_ms {
            cpu.push(ms, present_ms, kind);
        }
        if let Some(ms) = latency_ms {
            latency.push(ms);
        }
        report.rows += 1;
    }

    report.valid_intervals = present.length.count;
    report.coverage.present = present.length.count;
    report.coverage.display = display.length.count;
    report.coverage.gpu_busy = gpu.all.count;
    report.coverage.cpu_busy = cpu.all.count;
    report.coverage.latency = latency.count;

    report.span_s = Some(latest - earliest).filter(|span_s| span_s.is_finite() && *span_s >= 0.0);
    let in_order = report.reversed_timestamps == 0 && report.invalid_timestamps == 0;
    if in_order
        && report.valid_intervals > 0
        && let Some(span_s) = report.span_s
    {
        report.timeline_gap_ms = Some(1000.0 * span_s - covered_ms);
        report.timeline_slack_ms =
            end_intervals_ms(run, range, latest) + clock_slack_ms(span_s, report.rows);
    }

    report.gpu_busy_ms = gpu.all.mean();
    report.cpu_busy_ms = cpu.all.mean();
    report.latency_ms = latency.mean();
    report.gpu = gpu.finish(period_ms);
    report.cpu = cpu.finish(period_ms);

    report.present = present.finish();
    report.display = display.finish();
    report.interval_error_ms = report.present.interval_error_ms;
    if let Some(budget) = &report.present.budget {
        report.over_budget = budget.over_budget();
        report.over_budget_pct = percent(report.over_budget as f64, report.valid_intervals as f64);
    }

    report.frame_types = types
        .into_iter()
        .map(|(name, (kind, rows))| FrameTypeCount {
            name: name.to_owned(),
            kind,
            rows,
        })
        .collect();
    report.frame_types.sort_by_key(|entry| Reverse(entry.rows));
    report
}

/// The first and the last present interval. Each can lie on either side of its timestamp, because
/// a frame is stamped at its present or at the start of its work.
fn end_intervals_ms(run: &Run, range: Option<Window>, latest_s: f64) -> f64 {
    let in_range = |frame: &&Frame| range.is_none_or(|window| window.contains(frame.time_s));
    let interval = |frame: &Frame| positive(frame.present_ms);
    let frames = run.frames.iter().filter(in_range);
    let first_ms = frames.clone().find_map(interval).unwrap_or(0.0);
    // The frames of a frame generation group share the start of their work, give or take 0.1 ms.
    // One of them has the interval of the group.
    let last_ms = frames
        .rev()
        .take_while(|frame| latest_s - frame.time_s < 1e-3)
        .filter_map(interval)
        .fold(0.0, f64::max);
    first_ms + last_ms
}

/// Timestamps with four digits, as the Intel PresentMon app writes them, are off by up to a
/// thousandth of the time. Every interval can have been rounded to a microsecond.
fn clock_slack_ms(span_s: f64, rows: usize) -> f64 {
    span_s.min(100.0) + 1e-3 * rows as f64
}

impl Budget {
    fn push(&mut self, ms: f64, period_ms: f64) {
        if !crate::analysis::exceeds_period(ms, period_ms) {
            self.within += 1;
            return;
        }
        self.excess_ms += ms - period_ms;
        if !crate::analysis::exceeds_period(ms, SLIGHTLY_OVER * period_ms) {
            self.slightly_over += 1;
        } else if !crate::analysis::exceeds_period(ms, 2.0 * period_ms) {
            self.over += 1;
        } else {
            self.far_over += 1;
        }
    }

    /// All intervals longer than the period.
    pub fn over_budget(&self) -> usize {
        self.slightly_over + self.over + self.far_over
    }
}

/// The recorded frame type. PresentMon writes "NA" for a value it does not have.
fn recorded_type(frame: &Frame) -> Option<&str> {
    frame
        .frame_type
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("NA"))
}

/// An interval or a latency. Captures store 0 where there is none, for example as the display
/// interval of a dropped frame.
fn positive(reading: Option<f64>) -> Option<f64> {
    reading.filter(|ms| ms.is_finite() && *ms > 0.0)
}

/// A busy time, where 0 is a reading. Captures without this tracking store 0 for every frame, so
/// it only counts in a run with a busy time above 0 somewhere.
fn busy(reading: Option<f64>, tracked: bool) -> Option<f64> {
    reading.filter(|ms| tracked && ms.is_finite() && *ms >= 0.0)
}

/// `None` for an empty base.
fn percent(part: f64, whole: f64) -> Option<f64> {
    Some(100.0 * part / whole).filter(|pct| pct.is_finite())
}

/// Keeps the longest intervals sorted; of equal ones the earlier row stays ahead.
fn keep_slowest(slowest: &mut Vec<SlowFrame>, frame: SlowFrame) {
    let place = slowest.partition_point(|kept| kept.present_ms >= frame.present_ms);
    if place < SLOWEST_FRAMES {
        slowest.insert(place, frame);
        slowest.truncate(SLOWEST_FRAMES);
    }
}

#[derive(Default)]
struct Mean {
    sum: f64,
    count: usize,
}

impl Mean {
    fn push(&mut self, value: f64) {
        self.sum += value;
        self.count += 1;
    }

    /// `None` without values.
    fn mean(&self) -> Option<f64> {
        Some(self.sum / self.count as f64).filter(|mean| mean.is_finite())
    }
}

/// Collects the intervals of one stream in recorded order.
#[derive(Default)]
struct Intervals {
    length: Mean,
    step: Mean,
    error: Mean,
    budget: Option<Budget>,
    /// The interval the next one is compared with.
    previous: Option<f64>,
}

impl Intervals {
    fn push(&mut self, ms: f64, period_ms: Option<f64>) {
        self.length.push(ms);
        if let Some(previous) = self.previous.replace(ms) {
            self.step.push((ms - previous).abs());
        }
        if let Some(period_ms) = period_ms {
            self.error.push((ms - period_ms).abs());
            self.budget.get_or_insert_default().push(ms, period_ms);
        }
    }

    fn finish(self) -> Cadence {
        Cadence {
            mean_ms: self.length.mean(),
            step_ms: self.step.mean(),
            interval_error_ms: self.error.mean(),
            budget: self.budget,
        }
    }
}

/// Collects one busy time.
#[derive(Default)]
struct Busy {
    all: Mean,
    application: Mean,
    paired_rows: usize,
    paired_busy_ms: f64,
    paired_present_ms: f64,
}

impl Busy {
    fn push(&mut self, busy_ms: f64, present_ms: Option<f64>, kind: FrameKind) {
        self.all.push(busy_ms);
        if kind == FrameKind::Application {
            self.application.push(busy_ms);
        }
        if let Some(present_ms) = present_ms {
            self.paired_rows += 1;
            self.paired_busy_ms += busy_ms;
            self.paired_present_ms += present_ms;
        }
    }

    fn finish(self, period_ms: Option<f64>) -> BusyTime {
        BusyTime {
            rows: self.paired_rows,
            share_pct: percent(self.paired_busy_ms, self.paired_present_ms),
            budget_pct: self
                .all
                .mean()
                .zip(period_ms)
                .and_then(|(mean_ms, period_ms)| percent(mean_ms, period_ms)),
            application_ms: self.application.mean(),
        }
    }
}
