//! Graphs of several runs in one plot, to compare how they behave and not only their averages.
//!
//! - **L-shape**: the frames of a run from the fastest to the slowest, by percentile. The axis is
//!   logarithmic in the share of frames that are slower still, so the steps from P90 to P99 and on
//!   to P99.9 are equally wide and the rare slow frames get the room.
//! - **Frame time** and **FPS**: every frame over the time of the run.
//! - **FPS trend**: frames divided by the time they took, in a window that moves along the run.
//!
//! The intervals are those of [`analysis::series`], and percentiles interpolate as they do there:
//! P99 in a graph is the P99 in the table beside it.
//!
//! # Large recordings
//!
//! A run is prepared once per revision and timing: its intervals are sorted, summed up and indexed.
//! From then on a pixel column costs a few steps however long the run is, and the number of columns
//! in a plot has a limit. Frames that share a column become their average and a band from the
//! fastest to the slowest of them, so that a spike of a single frame is never lost.
//!
//! # Axes
//!
//! Every run starts at 0 with its first frame. An offset moves it along the time axis and changes
//! none of its numbers. A few extreme frames would flatten everything else, so the axis of values
//! ends before them and marks each at its upper edge, until the user asks for the full scale.
//!
//! # Holes
//!
//! Where frames are missing, a line breaks. Nothing is drawn or averaged across the hole.

use crate::analysis;
use crate::model::{Run, Timing};
use egui::emath::GuiRounding as _;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align2, Color32, CursorIcon, DragValue, FontId, Galley, LayerId, Mesh, Order, Painter,
    PointerButton, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, WidgetType, pos2, vec2,
};
use std::ops::Range;
use std::sync::Arc;

use crate::palette::{DARK, colors, for_painter};

/// The colors of the runs on a dark and on a light page, after the two that the page has itself,
/// trace and alternate. Curves cross each other, so any two of the first five should be far apart,
/// for color-blind readers too. No eight colors manage that; the others only differ clearly from
/// their neighbours in the list. The gold of a light page is made for text and too close to its
/// alternate, so the runs have a brighter one.
const ON_DARK: [Color32; 6] = [
    DARK.gold,
    Color32::from_rgb(255, 110, 199),
    Color32::from_rgb(31, 210, 199),
    Color32::from_rgb(61, 134, 255),
    Color32::from_rgb(232, 112, 58),
    Color32::from_rgb(180, 220, 98),
];
const ON_LIGHT: [Color32; 6] = [
    Color32::from_rgb(182, 116, 0),
    Color32::from_rgb(216, 68, 202),
    Color32::from_rgb(86, 50, 150),
    Color32::from_rgb(30, 74, 246),
    Color32::from_rgb(174, 40, 0),
    Color32::from_rgb(28, 152, 94),
];

/// How many runs have a color of their own.
const COLORS: usize = 2 + ON_DARK.len();

/// The most columns that all curves of a plot have together. A screen shows no more, and each of
/// them is painted anew in every pass.
const MAX_COLUMNS: usize = 16_000;

/// How many frames one pass prepares before it lets the window respond again.
const FRAMES_PER_PASS: usize = 250_000;

/// The most runs a readout lists.
const READOUT_ROWS: usize = 12;

/// How far a run can be moved along the time axis.
const MAX_OFFSET_S: f64 = 3600.0;

/// How far outside of the plot a point still keeps its place. Beyond, only the direction matters.
const FAR: f32 = 6000.0;

/// The lowest and the highest of some values.
type Span = (f64, f64);

/// No values at all. Widening it by one makes that one both ends.
const NOTHING: Span = (f64::INFINITY, f64::NEG_INFINITY);

fn widened(a: Span, b: Span) -> Span {
    (a.0.min(b.0), a.1.max(b.1))
}

/// What the user chose, and the runs as they are drawn. Keep it as long as the page exists.
#[derive(Default)]
pub struct Curves {
    options: Options,
    tracks: Vec<Track>,
    /// The revision, the timing and the number of the runs in `tracks`.
    source: Option<(u64, Timing, usize)>,
    /// The visible part of the time axis and of the percentile axis, None for all of it.
    zoom: [Option<Span>; 2],
    /// Where on the axis a drag began.
    drag: Option<f64>,
    /// The run that was clicked last in the legend, and which runs were hidden before.
    last_click: Option<(usize, Vec<bool>)>,
    scene: Option<Scene>,
}

/// Draws the graphs of `runs` with their controls and a legend, as wide as the layout allows.
///
/// `runs` holds a name and the data of every run. `revision` has to change with the list and with
/// any name in it. A new revision and another `timing` prepare the runs again, but whether a run is
/// hidden, its offset and its color stay with its name.
pub fn show(ui: &mut Ui, state: &mut Curves, runs: &[(&str, &Run)], timing: Timing, revision: u64) {
    ui.push_id("curves", |ui| state.show(ui, runs, timing, revision));
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    LShape,
    FrameTime,
    Fps,
    Trend,
}

impl View {
    const ALL: [Self; 4] = [Self::LShape, Self::FrameTime, Self::Fps, Self::Trend];

    fn label(self) -> &'static str {
        match self {
            Self::LShape => "L-shape",
            Self::FrameTime => "Frame time",
            Self::Fps => "FPS",
            Self::Trend => "FPS trend",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::LShape => {
                "The frames of each run from the fastest to the slowest. The axis stretches the \
                 rare slow ones, and a curve ends at the slowest frame of its run."
            }
            Self::FrameTime => {
                "Frame times over the run. Where frames share a pixel, the line is their average \
                 and the band reaches from the fastest to the slowest."
            }
            Self::Fps => {
                "1000 / frame time over the run. Where frames share a pixel, the line is their \
                 average and the band reaches from the slowest to the fastest."
            }
            Self::Trend => {
                "Frames divided by the time they took, in a window that moves along the run."
            }
        }
    }

    /// Which zoom belongs to the view. Those over time share theirs.
    fn axis(self) -> usize {
        usize::from(self == Self::LShape)
    }

    /// The narrowest part to zoom in on: half a decade of percentiles, or a few frames.
    fn closest(self) -> f64 {
        if self == Self::LShape { 0.5 } else { 0.02 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Unit {
    #[default]
    Ms,
    Fps,
}

impl Unit {
    fn label(self) -> &'static str {
        match self {
            Self::Ms => "ms",
            Self::Fps => "fps",
        }
    }

    /// An interval in this unit.
    fn of(self, ms: f64) -> f64 {
        match self {
            Self::Ms => ms,
            Self::Fps => 1000.0 / ms,
        }
    }

    /// How many times the usual level the axis of values reaches. A long frame is what one looks
    /// for, a high rate only the trace of a short one.
    fn headroom(self) -> f64 {
        match self {
            Self::Ms => 3.0,
            Self::Fps => 2.0,
        }
    }

    /// A value as the readout writes it.
    fn text(self, value: f64) -> String {
        let decimals = if self == Self::Ms { 2 } else { 1 };
        format!("{} {}", number(value, decimals), self.label())
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Options {
    view: View,
    /// The unit of the L-shape. The other views have one of their own.
    percentile_unit: Unit,
    /// The axis of values starts at zero and includes every peak.
    full_scale: bool,
    /// The length of the moving window.
    window_s: f64,
    /// The legend shows the offsets for editing.
    aligning: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            view: View::default(),
            percentile_unit: Unit::default(),
            full_scale: false,
            window_s: 1.0,
            aligning: false,
        }
    }
}

impl Options {
    fn unit(&self) -> Unit {
        match self.view {
            View::LShape => self.percentile_unit,
            View::FrameTime => Unit::Ms,
            View::Fps | View::Trend => Unit::Fps,
        }
    }
}

/// A run and what the user set for it.
struct Track {
    name: String,
    /// How many runs with the same name come before this one.
    twin: usize,
    /// The place in the palette. A run keeps it while others come and go.
    slot: usize,
    hidden: bool,
    offset_s: f64,
    /// None until the run is prepared.
    series: Option<Series>,
}

impl Track {
    /// The data to draw, unless the run is hidden, has none or is not prepared yet.
    fn shown(&self) -> Option<&Series> {
        let series = self.series.as_ref()?;
        (!self.hidden && !series.samples.is_empty()).then_some(series)
    }

    fn is_empty(&self) -> bool {
        self.series.as_ref().is_some_and(|s| s.samples.is_empty())
    }

    /// The second line of the tooltip in the legend.
    fn facts(&self) -> String {
        let Some(series) = &self.series else {
            return "Not prepared yet".to_owned();
        };
        let Some((first, last)) = series.extent() else {
            return "No intervals in this timing mode".to_owned();
        };
        let frames = number(series.samples.len() as f64, 0);
        let length = last - first;
        format!("{frames} frames, {}", time_text(length, clock(length), 1))
    }
}

/// The tracks for a new list of names. A run that was there before keeps what the user set and its
/// color, wherever it is in the list now. The others take the first colors that are free.
fn adopt<'a>(mut previous: Vec<Track>, names: impl IntoIterator<Item = &'a str>) -> Vec<Track> {
    let mut tracks: Vec<Track> = Vec::new();
    let mut added = Vec::new();
    for name in names {
        let twin = tracks.iter().filter(|track| track.name == name).count();
        let known = previous
            .iter()
            .position(|track| track.name == name && track.twin == twin);
        if let Some(index) = known {
            tracks.push(Track {
                series: None,
                ..previous.swap_remove(index)
            });
        } else {
            added.push(tracks.len());
            tracks.push(Track {
                name: name.to_owned(),
                twin,
                slot: usize::MAX,
                hidden: false,
                offset_s: 0.0,
                series: None,
            });
        }
    }
    for index in added {
        let is_free = |slot: &usize| tracks.iter().all(|track| track.slot != *slot);
        let free = (0..tracks.len()).find(is_free);
        tracks[index].slot = free.unwrap_or(index);
    }
    tracks
}

/// Shows a run alone, or all of them again if it already is.
fn isolate(tracks: &mut [Track], index: usize) {
    let is_alone = tracks
        .iter()
        .enumerate()
        .all(|(other, track)| track.hidden == (other != index));
    for (other, track) in tracks.iter_mut().enumerate() {
        track.hidden = !is_alone && other != index;
    }
}

/// The intervals of a run, arranged so that a stretch of any length is summed up in a few steps.
struct Series {
    /// Seconds since the first frame of the run, and the length in ms of the interval that ends
    /// there. In order of time.
    samples: Vec<Span>,
    /// How many ms the samples before each one took. One more entry holds the sum of all.
    elapsed: Vec<f64>,
    /// The intervals from the shortest to the longest.
    sorted: Vec<f64>,
    extremes: Extremes,
    /// The samples that come after a hole in the recording.
    gaps: Vec<usize>,
}

impl Series {
    fn new(run: &Run, timing: Timing) -> Self {
        // The first frame starts the clock even if this timing has no interval for it, so that a
        // run does not move when the timing changes.
        let start_s = run
            .frames
            .iter()
            .map(|frame| frame.time_s)
            .filter(|time_s| time_s.is_finite())
            .fold(f64::INFINITY, f64::min);
        Self::from_samples(analysis::series(run, timing, None), start_s)
    }

    fn from_samples(mut samples: Vec<Span>, start_s: f64) -> Self {
        samples.retain(|&(time_s, ms)| time_s.is_finite() && ms.is_finite() && ms > 0.0);
        if !samples.is_sorted_by(|a, b| a.0 <= b.0) {
            samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        for sample in &mut samples {
            sample.0 -= start_s;
        }

        let mut total_ms = 0.0;
        let mut elapsed = Vec::with_capacity(samples.len() + 1);
        elapsed.push(total_ms);
        elapsed.extend(samples.iter().map(|sample| {
            total_ms += sample.1;
            total_ms
        }));
        let mut sorted: Vec<f64> = samples.iter().map(|sample| sample.1).collect();
        sorted.sort_unstable_by(f64::total_cmp);
        Self {
            extremes: Extremes::new(&samples),
            gaps: gaps(&samples),
            samples,
            elapsed,
            sorted,
        }
    }

    /// The times of the first and the last sample.
    fn extent(&self) -> Option<Span> {
        Some((self.samples.first()?.0, self.samples.last()?.0))
    }

    /// Whether nothing is missing between a sample and the one before it.
    fn follows(&self, index: usize) -> bool {
        self.gaps.binary_search(&index).is_err()
    }

    /// The samples between two times, both included.
    fn between(&self, from_s: f64, to_s: f64) -> Range<usize> {
        let first = self.samples.partition_point(|sample| sample.0 < from_s);
        let end = self.samples.partition_point(|sample| sample.0 <= to_s);
        first..end.max(first)
    }

    /// The samples within reach of a time, or the closest one if there are none and the line goes
    /// through there.
    fn near(&self, time_s: f64, reach_s: f64) -> Option<Range<usize>> {
        let within = self.between(time_s - reach_s, time_s + reach_s);
        if !within.is_empty() {
            return Some(within);
        }
        let next = within.start;
        let before = self.samples.get(next.checked_sub(1)?)?.0;
        let after = self.samples.get(next)?.0;
        if !self.follows(next) {
            return None;
        }
        let closest = if time_s - before <= after - time_s {
            next - 1
        } else {
            next
        };
        Some(closest..closest + 1)
    }

    /// The average of some samples, at least one, and the shortest and the longest of them.
    fn summary(&self, range: &Range<usize>) -> (f64, Span) {
        let took_ms = self.elapsed[range.end] - self.elapsed[range.start];
        let mean_ms = took_ms / range.len() as f64;
        (mean_ms, self.extremes.of(&self.samples, range))
    }

    /// The frames of a range for a plot with this many columns: one by one, or summed up by column
    /// where there are more of them.
    fn frames(&self, unit: Unit, range: Span, columns: usize) -> Vec<Mark> {
        let inside = self.between(range.0, range.1);
        if inside.len() <= columns {
            self.single_frames(unit, range, &inside)
        } else {
            self.columns(unit, range, inside, columns)
        }
    }

    fn single_frames(&self, unit: Unit, range: Span, inside: &Range<usize>) -> Vec<Mark> {
        // The neighbours outside lead the line to the edges of the plot.
        let first = inside.start.saturating_sub(1);
        let end = (inside.end + 1).min(self.samples.len());
        let mut marks: Vec<Mark> = (first..end)
            .map(|index| {
                let (time_s, ms) = self.samples[index];
                let joined = index > first && self.follows(index);
                Mark::point(time_s, unit.of(ms), ms, joined)
            })
            .collect();
        trim(&mut marks, range);
        marks
    }

    fn columns(
        &self,
        unit: Unit,
        (from_s, to_s): Span,
        inside: Range<usize>,
        columns: usize,
    ) -> Vec<Mark> {
        let width_s = (to_s - from_s) / columns as f64;
        let mut marks = Vec::with_capacity(columns);
        let mut start = inside.start;
        for column in 0..columns {
            let end = if column + 1 == columns {
                inside.end
            } else {
                let edge_s = from_s + width_s * (column + 1) as f64;
                let rest = &self.samples[start..inside.end];
                start + rest.partition_point(|sample| sample.0 < edge_s)
            };
            if start == end {
                continue;
            }
            let (mean_ms, (shortest_ms, longest_ms)) = self.summary(&(start..end));
            let (a, b) = (unit.of(shortest_ms), unit.of(longest_ms));
            marks.push(Mark {
                x: from_s + width_s * (column as f64 + 0.5),
                low: a.min(b),
                value: unit.of(mean_ms),
                high: a.max(b),
                weight: self.elapsed[end] - self.elapsed[start],
                joined: start > inside.start && self.follows(start),
            });
            start = end;
        }
        marks
    }

    /// The moving average of a range, once per column and at both ends of the run.
    fn trend(&self, window_s: f64, (from_s, to_s): Span, columns: usize) -> Vec<Mark> {
        let Some((first_s, last_s)) = self.extent() else {
            return Vec::new();
        };
        let (start_s, end_s) = (from_s.max(first_s), to_s.min(last_s));
        if start_s > end_s {
            return Vec::new();
        }
        let width_s = (to_s - from_s) / columns as f64;
        let edges = (0..=columns)
            .map(|column| from_s + width_s * column as f64)
            .filter(|time_s| *time_s > start_s && *time_s < end_s);
        let times = std::iter::once(start_s)
            .chain(edges)
            .chain((end_s > start_s).then_some(end_s));

        let mut marks = Vec::with_capacity(columns + 2);
        let mut joined = false;
        for time_s in times {
            let fps = self.rolling_fps(time_s, window_s);
            if let Some(fps) = fps {
                marks.push(Mark::point(time_s, fps, 1.0, joined));
            }
            joined = fps.is_some();
        }
        marks
    }

    /// The average FPS in a window around a time. None outside of the run and in its holes.
    ///
    /// Frames that reach into the window count with the part inside. So a pause that is longer than
    /// the window has the low rate it deserves instead of none.
    fn rolling_fps(&self, time_s: f64, window_s: f64) -> Option<f64> {
        let (first_s, last_s) = self.extent()?;
        if time_s < first_s || time_s > last_s || self.is_missing(time_s) {
            return None;
        }
        let (frames_before, ms_before) = self.progress(time_s - 0.5 * window_s);
        let (frames, ms) = self.progress(time_s + 0.5 * window_s);
        let took_ms = ms - ms_before;
        (took_ms > 1e-6).then(|| 1000.0 * (frames - frames_before) / took_ms)
    }

    /// Whether a time up to that of the last sample lies in a hole of the recording.
    fn is_missing(&self, time_s: f64) -> bool {
        let next = self.samples.partition_point(|sample| sample.0 < time_s);
        let start_s = |&(end_s, ms): &Span| end_s - ms / 1000.0;
        !self.follows(next) && self.samples.get(next).is_some_and(|s| time_s < start_s(s))
    }

    /// How many frames were done by a time and how many ms they took. The one under way counts with
    /// the part that has passed.
    fn progress(&self, time_s: f64) -> (f64, f64) {
        let done = self.samples.partition_point(|sample| sample.0 < time_s);
        let Some(&(end_s, ms)) = self.samples.get(done) else {
            return (done as f64, self.elapsed[done]);
        };
        let passed_ms = (ms - 1000.0 * (end_s - time_s)).max(0.0);
        (done as f64 + passed_ms / ms, self.elapsed[done] + passed_ms)
    }

    /// Where the curve of the L-shape ends. The percentiles beyond are all the slowest frame.
    fn depth(&self) -> f64 {
        (1.5 * self.sorted.len() as f64 + 0.5).log10()
    }

    /// The curve of the L-shape between two depths.
    fn percentiles(&self, unit: Unit, (from, to): Span, columns: usize) -> Vec<Mark> {
        let to = to.min(self.depth());
        if from > to || self.sorted.is_empty() {
            return Vec::new();
        }
        let step = (to - from) / columns as f64;
        (0..=columns)
            .map(|column| {
                let depth = from + step * column as f64;
                let beyond = if column < columns {
                    share(depth + step)
                } else {
                    0.0
                };
                let value = self.percentile(depth, unit);
                Mark::point(depth, value, share(depth) - beyond, column > 0)
            })
            .collect()
    }

    /// The percentile at a depth. At 2 that is the limit of the slowest 1 % of the frames: P99 of
    /// the frame times and P1 of the rates. There must be at least one sample.
    fn percentile(&self, depth: f64, unit: Unit) -> f64 {
        let count = self.sorted.len();
        let slower = share(depth);
        match unit {
            Unit::Ms => quantile(count, 1.0 - slower, |index| self.sorted[index]),
            // The lowest rate is that of the longest interval.
            Unit::Fps => quantile(count, slower, |index| {
                1000.0 / self.sorted[count - 1 - index]
            }),
        }
    }
}

/// The share of the frames that are slower than the percentile at a depth. Each step of 1 is ten
/// times rarer.
fn share(depth: f64) -> f64 {
    10_f64.powf(-depth)
}

/// The R-8 quantile of `count` values, which `at` returns in ascending order, as in [`analysis`].
fn quantile(count: usize, fraction: f64, at: impl Fn(usize) -> f64) -> f64 {
    let rank = (count as f64 + 1.0 / 3.0) * fraction + 1.0 / 3.0;
    let below = rank as usize;
    if below == 0 {
        at(0)
    } else if below >= count {
        at(count - 1)
    } else {
        let (low, high) = (at(below - 1), at(below));
        low + (rank - below as f64) * (high - low)
    }
}

/// The samples in front of which frames are missing.
///
/// An interval reaches back to the frame before. Where the clock went on for longer than that, the
/// frames between are unknown. The slack is for display times, which wander against the clock of
/// the frames, and for sources that only record a frame now and then.
fn gaps(samples: &[Span]) -> Vec<usize> {
    let [first, .., last] = samples else {
        return Vec::new();
    };
    let spacing_s = (last.0 - first.0) / (samples.len() - 1) as f64;
    let slack_s = 0.1 + 4.0 * spacing_s;
    let mut gaps = Vec::new();
    for (index, pair) in samples.windows(2).enumerate() {
        let covered_s = pair[0].1.max(pair[1].1) / 1000.0;
        if pair[1].0 - pair[0].0 > covered_s + slack_s {
            gaps.push(index + 1);
        }
    }
    gaps
}

/// Finds the shortest and the longest interval of any stretch without going through it.
///
/// A binary tree over blocks of samples. Its second half holds the blocks, and every node before
/// them covers the two at twice its index.
struct Extremes {
    nodes: Vec<Span>,
}

impl Extremes {
    const BLOCK: usize = 16;

    fn new(samples: &[Span]) -> Self {
        let blocks = samples.len().div_ceil(Self::BLOCK);
        let mut nodes = vec![NOTHING; 2 * blocks];
        for (node, block) in nodes[blocks..].iter_mut().zip(samples.chunks(Self::BLOCK)) {
            *node = Self::by_one(block);
        }
        for index in (1..blocks).rev() {
            nodes[index] = widened(nodes[2 * index], nodes[2 * index + 1]);
        }
        Self { nodes }
    }

    fn by_one(samples: &[Span]) -> Span {
        samples.iter().fold(NOTHING, |found, sample| {
            widened(found, (sample.1, sample.1))
        })
    }

    /// `samples` have to be those of the tree.
    fn of(&self, samples: &[Span], range: &Range<usize>) -> Span {
        let first = range.start.div_ceil(Self::BLOCK);
        let end = range.end / Self::BLOCK;
        if first >= end {
            return Self::by_one(&samples[range.clone()]);
        }
        let mut found = widened(
            Self::by_one(&samples[range.start..first * Self::BLOCK]),
            Self::by_one(&samples[end * Self::BLOCK..range.end]),
        );
        let blocks = self.nodes.len() / 2;
        let (mut left, mut right) = (first + blocks, end + blocks);
        while left < right {
            if left % 2 == 1 {
                found = widened(found, self.nodes[left]);
                left += 1;
            }
            if right % 2 == 1 {
                right -= 1;
                found = widened(found, self.nodes[right]);
            }
            left /= 2;
            right /= 2;
        }
        found
    }
}

/// A point of a curve, or a column of it that several frames share.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    /// Seconds or a depth.
    x: f64,
    low: f64,
    /// The average of the column.
    value: f64,
    high: f64,
    /// How much of the run it stands for: ms, or the share of the frames in the L-shape.
    weight: f64,
    /// Whether the line comes here from the mark before.
    joined: bool,
}

impl Mark {
    fn point(x: f64, value: f64, weight: f64, joined: bool) -> Self {
        Self {
            x,
            low: value,
            value,
            high: value,
            weight,
            joined,
        }
    }

    /// The point at `x` on the line to a later mark. It is no frame, so it has no weight.
    fn towards(&self, next: &Self, x: f64, joined: bool) -> Self {
        let share = (x - self.x) / (next.x - self.x);
        let value = self.value + share * (next.value - self.value);
        Self::point(x, value, 0.0, joined)
    }
}

/// Ends a line at the edges of a range where it would go on to a point beyond them.
fn trim(marks: &mut Vec<Mark>, (from, to): Span) {
    if let Some(last) = marks.last().copied()
        && last.x > to
    {
        marks.pop();
        if last.joined
            && let Some(before) = marks.last().copied()
        {
            marks.push(before.towards(&last, to, true));
        }
    }
    if let Some(first) = marks.first().copied()
        && first.x < from
    {
        if let Some(next) = marks.get(1).copied()
            && next.joined
        {
            marks[0] = first.towards(&next, from, false);
        } else {
            marks.remove(0);
        }
    }
}

struct Curve {
    /// Index of the run.
    track: usize,
    marks: Vec<Mark>,
}

impl Curve {
    fn has_band(&self) -> bool {
        self.marks.iter().any(|mark| mark.low < mark.high)
    }

    /// The level that the curve exceeds for only 2 % of its weight. A few extreme frames do not
    /// move it, no matter how extreme they are.
    fn usual_peak(&self) -> f64 {
        let mut order: Vec<Span> = self.marks.iter().map(|m| (m.value, m.weight)).collect();
        order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut rest = 0.02 * order.iter().map(|mark| mark.1).sum::<f64>();
        for (value, weight) in &order {
            rest -= weight;
            if rest <= 0.0 {
                return *value;
            }
        }
        order.last().map_or(0.0, |mark| mark.0)
    }
}

/// The values an axis covers to show all curves, and whether it leaves out peaks.
///
/// The full scale starts at zero and has room for everything. The usual one closes in on curves
/// that stay far from zero, but not so far that noise looks like a difference.
fn value_range(curves: &[Curve], unit: Unit, full_scale: bool) -> (Span, bool) {
    let (low, high) = curves
        .iter()
        .flat_map(|curve| &curve.marks)
        .fold(NOTHING, |found, mark| widened(found, (mark.low, mark.high)));
    if low > high {
        return ((0.0, 1.0), false);
    }
    let usual = curves.iter().map(Curve::usual_peak).fold(0.0, f64::max);
    let mut top = high;
    if !full_scale {
        top = top.min(unit.headroom() * usual);
    }
    let is_cut = top < high;
    let mut bottom = low;
    if full_scale || low <= 0.35 * top {
        bottom = 0.0;
    }
    let missing = 0.1 * top - (top - bottom);
    if missing > 0.0 {
        bottom -= 0.5 * missing;
        top += 0.5 * missing;
    }
    let room = 0.05 * (top - bottom);
    if bottom > 0.0 {
        bottom = (bottom - room).max(0.0);
    }
    if !is_cut {
        top += room;
    }
    ((bottom, top), is_cut)
}

/// Everything that a scene depends on, apart from the data.
#[derive(PartialEq)]
struct Key {
    options: Options,
    across: Span,
    width: usize,
    /// Whether each run is hidden, its offset and whether it is prepared.
    tracks: Vec<(bool, f64, bool)>,
}

/// The curves as they are drawn, until something in the key changes.
struct Scene {
    key: Key,
    curves: Vec<Curve>,
    values: Span,
    is_cut: bool,
}

/// What a run shows at one place of the axis.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Reading {
    track: usize,
    x: f64,
    value: f64,
    /// The slowest frame, where several share the place.
    slowest: Option<f64>,
}

impl Curves {
    /// Returns the area of the plot.
    fn show(&mut self, ui: &mut Ui, runs: &[(&str, &Run)], timing: Timing, revision: u64) -> Rect {
        ui.spacing_mut().item_spacing.y = 6.0;
        if !self.prepare(runs, timing, revision) {
            ui.ctx().request_repaint();
        }
        if self.tracks.is_empty() {
            note(ui, "No runs to compare.");
            return Rect::NOTHING;
        }
        self.controls(ui);
        note(ui, self.options.view.description());

        let offered = ui.available_width();
        let width = if offered.is_finite() {
            offered.max(1.0)
        } else {
            800.0
        };
        let height = (0.42 * width).clamp(240.0, 400.0);
        let (_, chart) = ui.allocate_space(vec2(width, height));
        let response = ui
            .interact(chart, ui.id().with("plot"), Sense::CLICK | Sense::DRAG)
            .on_hover_cursor(CursorIcon::Crosshair);
        // The legend is below the plot but comes first, so that the plot follows it at once.
        let focus = self.legend(ui);
        note(
            ui,
            "Drag across the graph or hold Ctrl and turn the wheel to zoom, double-click to reset. \
             Click a run to hide it, double-click to show it alone.",
        );
        self.plot(ui, chart, &response, focus)
    }

    /// Takes over the runs and prepares some of them. Returns whether all are ready.
    fn prepare(&mut self, runs: &[(&str, &Run)], timing: Timing, revision: u64) -> bool {
        let source = (revision, timing, runs.len());
        if self.source != Some(source) {
            self.source = Some(source);
            let names = runs.iter().map(|run| run.0);
            self.tracks = adopt(std::mem::take(&mut self.tracks), names);
            self.last_click = None;
            self.scene = None;
        }
        let mut frames = 0;
        for (track, (_, run)) in self.tracks.iter_mut().zip(runs) {
            if track.series.is_none() && frames < FRAMES_PER_PASS {
                frames += run.frames.len();
                track.series = Some(Series::new(run, timing));
            }
        }
        self.tracks.iter().all(|track| track.series.is_some())
    }

    fn controls(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let options = &mut self.options;
            for view in View::ALL {
                let switch = option(ui, view.label(), options.view == view);
                if switch.on_hover_text(view.description()).clicked() {
                    options.view = view;
                    self.drag = None;
                }
            }
            ui.add_space(12.0);

            if options.view == View::LShape {
                for unit in [Unit::Ms, Unit::Fps] {
                    if option(ui, unit.label(), options.percentile_unit == unit).clicked() {
                        options.percentile_unit = unit;
                    }
                }
            }
            if options.view == View::Trend {
                ui.label(RichText::new("Window").size(13.0).color(colors(ui).muted));
                let length = DragValue::new(&mut options.window_s)
                    .range(0.1..=30.0)
                    .speed(0.02)
                    .max_decimals(2)
                    .suffix(" s");
                ui.add(length)
                    .on_hover_text("The time around each moment that its average covers");
            }
            let full = option(ui, "Full scale", options.full_scale).on_hover_text(
                "From zero to the highest peak. Without it the axis leaves out a few extreme \
                 frames and marks them at its upper edge.",
            );
            if full.clicked() {
                options.full_scale = !options.full_scale;
            }
            if options.view != View::LShape {
                let align = option(ui, "Offsets", options.aligning)
                    .on_hover_text("Move runs along the time axis to line up the same moment");
                if align.clicked() {
                    options.aligning = !options.aligning;
                }
                let has_offset = self.tracks.iter().any(|track| track.offset_s != 0.0);
                if has_offset && option(ui, "Reset offsets", false).clicked() {
                    for track in &mut self.tracks {
                        track.offset_s = 0.0;
                    }
                }
            }
            let has_hidden = self.tracks.iter().any(|track| track.hidden);
            if has_hidden && option(ui, "Show all runs", false).clicked() {
                for track in &mut self.tracks {
                    track.hidden = false;
                }
            }
            let zoom = &mut self.zoom[options.view.axis()];
            if zoom.is_some() && option(ui, "Reset zoom", false).clicked() {
                *zoom = None;
            }
        });
    }

    /// The runs in even columns, with their offsets while those are edited. Returns the run that
    /// the pointer or the keyboard is on.
    fn legend(&mut self, ui: &mut Ui) -> Option<usize> {
        const GAP: f32 = 6.0;
        const HEIGHT: f32 = 26.0;
        const OFFSET: f32 = 84.0;

        let aligning = self.options.aligning && self.options.view != View::LShape;
        let least = if aligning { 270.0 } else { 190.0 };
        let width = ui.available_width();
        let fitting = ((width + GAP) / (least + GAP)) as usize;
        let across = fitting.clamp(1, self.tracks.len().max(1));
        let cell = ((width + GAP) / across as f32 - GAP).min(340.0);

        let mut focus = None;
        let mut clicked = None;
        for (row, tracks) in self.tracks.chunks_mut(across).enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for (column, track) in tracks.iter_mut().enumerate() {
                    let index = row * across + column;
                    let room = if aligning { cell - OFFSET - GAP } else { cell };
                    let response = entry(ui, track, vec2(room.max(40.0), HEIGHT));
                    if response.hovered() || response.has_focus() {
                        focus = Some(index);
                    }
                    if response.clicked() {
                        let alone = ui.input(|input| input.modifiers.command);
                        clicked = Some((index, response.double_clicked(), alone));
                    }
                    if aligning {
                        let offset = DragValue::new(&mut track.offset_s)
                            .range(-MAX_OFFSET_S..=MAX_OFFSET_S)
                            .speed(0.01)
                            .max_decimals(3)
                            .suffix(" s");
                        ui.add_sized([OFFSET, HEIGHT], offset)
                            .on_hover_text("Positive offsets move the run to the right");
                    }
                }
            });
        }
        if let Some((index, is_double, alone)) = clicked {
            self.click(index, is_double, alone);
        }
        focus
    }

    /// A click hides a run or shows it again. A double click shows it alone, as does one with Ctrl.
    fn click(&mut self, index: usize, is_double: bool, alone: bool) {
        let last = self.last_click.take();
        if is_double && let Some((_, hidden)) = last.filter(|(clicked, _)| *clicked == index) {
            // The first of the two clicks already hid or showed the run. That does not count.
            for (track, hidden) in self.tracks.iter_mut().zip(hidden) {
                track.hidden = hidden;
            }
            isolate(&mut self.tracks, index);
        } else if alone {
            isolate(&mut self.tracks, index);
        } else {
            let hidden = self.tracks.iter().map(|track| track.hidden).collect();
            self.last_click = Some((index, hidden));
            let track = &mut self.tracks[index];
            track.hidden = !track.hidden;
        }
    }

    /// Everything the axis could show of the runs that are not hidden.
    fn whole(&self) -> Span {
        let is_l_shape = self.options.view == View::LShape;
        let mut whole = NOTHING;
        for track in &self.tracks {
            let Some(series) = track.shown() else {
                continue;
            };
            if is_l_shape {
                whole = widened(whole, (0.0, series.depth()));
            } else if let Some((first_s, last_s)) = series.extent() {
                let moved = (first_s + track.offset_s, last_s + track.offset_s);
                whole = widened(whole, moved);
            }
        }
        let (from, to) = whole;
        if from > to {
            (0.0, 1.0)
        } else if to - from < 1e-6 {
            // A single frame has no length.
            (from - 0.5, to + 0.5)
        } else {
            whole
        }
    }

    /// The part of the axis in sight. A zoom on a part that the shown runs do not have waits until
    /// they do.
    fn visible(&self, whole: Span) -> Span {
        let zoom = self.zoom[self.options.view.axis()];
        zoom.map(|(from, to)| (from.max(whole.0), to.min(whole.1)))
            .filter(|(from, to)| from < to)
            .unwrap_or(whole)
    }

    /// Zooms with a drag, the wheel and a double click. Returns the range of a drag that goes on.
    fn follow(&mut self, ui: &Ui, response: &Response, across: &Axis, whole: Span) -> Option<Span> {
        let closest = self.options.view.closest();
        let zoom = &mut self.zoom[self.options.view.axis()];
        let pointer = response.interact_pointer_pos();
        if response.drag_started_by(PointerButton::Primary)
            && let Some(pointer) = pointer
        {
            // A drag is only recognised after a few points. It began where the button went down.
            let moved = response.total_drag_delta().unwrap_or_default();
            self.drag = Some(across.value(pointer.x - moved.x));
        }
        let mut dragged = self.drag.zip(pointer).map(|(from, pointer)| {
            let to = across.value(pointer.x);
            (from.min(to), from.max(to))
        });
        if !response.dragged_by(PointerButton::Primary) {
            // Escape ends a drag as well, but only letting go of the button completes it.
            if let Some(range) = dragged
                && response.drag_stopped_by(PointerButton::Primary)
                && range.1 - range.0 >= 6.0 * across.per_point()
            {
                *zoom = Some(confined(range, whole, closest));
            }
            self.drag = None;
            dragged = None;
        }
        if response.double_clicked() {
            *zoom = None;
        }

        let Some(pointer) = response.hover_pos() else {
            return dragged;
        };
        let (factor, scrolled) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
        // Fingers that scroll the page never move quite straight.
        let is_sideways = scrolled.x.abs() > scrolled.y.abs();
        let shift = if is_sideways { scrolled.x } else { 0.0 };
        if factor != 1.0 || shift != 0.0 {
            let (from, to) = across.values;
            let length = (to - from) / f64::from(factor).max(1e-3);
            // The place under the pointer stays there.
            let fixed = across.value(pointer.x);
            let start = fixed - (fixed - from) / (to - from) * length;
            let start = start - f64::from(shift) * across.per_point();
            let range = confined((start, start + length), whole, closest);
            let is_part = range.1 - range.0 < 0.999 * (whole.1 - whole.0);
            *zoom = is_part.then_some(range);
        }
        dragged
    }

    /// Computes the curves again if anything that they depend on has changed.
    fn refresh(&mut self, across: Span, width: f32) {
        let options = self.options;
        let state = |track: &Track| (track.hidden, track.offset_s, track.series.is_some());
        let key = Key {
            options,
            across,
            width: width.round() as usize,
            tracks: self.tracks.iter().map(state).collect(),
        };
        if self.scene.as_ref().is_some_and(|scene| scene.key == key) {
            return;
        }

        let shown = self.tracks.iter().filter(|t| t.shown().is_some()).count();
        let columns = key.width.min(MAX_COLUMNS / shown.max(1)).max(2);
        let unit = options.unit();
        let curves: Vec<Curve> = self
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(index, track)| {
                let series = track.shown()?;
                let offset = track.offset_s;
                let range = (across.0 - offset, across.1 - offset);
                // Smooth curves need no more than every other column.
                let mut marks = match options.view {
                    View::LShape => {
                        return Some((index, series.percentiles(unit, across, columns / 2)));
                    }
                    View::Trend => series.trend(options.window_s, range, columns / 2),
                    View::FrameTime | View::Fps => series.frames(unit, range, columns),
                };
                for mark in &mut marks {
                    mark.x += offset;
                }
                Some((index, marks))
            })
            .filter(|(_, marks)| !marks.is_empty())
            .map(|(track, marks)| Curve { track, marks })
            .collect();
        let (values, is_cut) = value_range(&curves, unit, options.full_scale);
        self.scene = Some(Scene {
            key,
            curves,
            values,
            is_cut,
        });
    }

    /// What the shown runs read at a place of the axis, from the highest value to the lowest.
    /// `reach` is how far beside it a frame can be and still count.
    fn readings(&self, x: f64, reach: f64) -> Vec<Reading> {
        let options = self.options;
        let unit = options.unit();
        let read = |(track, run): (usize, &Track)| {
            let series = run.shown()?;
            let time_s = x - run.offset_s;
            let (x, value, slowest) = match options.view {
                View::LShape if x > series.depth() + 1e-9 => return None,
                View::LShape => (x, series.percentile(x, unit), None),
                View::Trend => (x, series.rolling_fps(time_s, options.window_s)?, None),
                View::FrameTime | View::Fps => {
                    let frames = series.near(time_s, reach)?;
                    let (mean_ms, (_, longest_ms)) = series.summary(&frames);
                    if frames.len() == 1 {
                        let own_s = series.samples[frames.start].0;
                        (own_s + run.offset_s, unit.of(mean_ms), None)
                    } else {
                        (x, unit.of(mean_ms), Some(unit.of(longest_ms)))
                    }
                }
            };
            Some(Reading {
                track,
                x,
                value,
                slowest,
            })
        };
        let mut readings: Vec<Reading> = self.tracks.iter().enumerate().filter_map(read).collect();
        readings.sort_by(|a, b| b.value.total_cmp(&a.value));
        readings
    }

    /// Why there is no curve in sight.
    fn reason(&self) -> &'static str {
        if self.tracks.iter().any(|track| track.series.is_none()) {
            "Preparing the runs…"
        } else if self.tracks.iter().all(Track::is_empty) {
            "No intervals in this timing mode."
        } else if self.tracks.iter().any(|track| track.shown().is_some()) {
            "No frames in this range."
        } else {
            "Every run with data is hidden."
        }
    }

    fn plot(&mut self, ui: &Ui, chart: Rect, response: &Response, focus: Option<usize>) -> Rect {
        let (painter, muted) = (ui.painter(), colors(ui).muted);
        // Room for the values at the left, the times below and the unit above.
        let min = chart.min + vec2(46.0, 20.0);
        let max = (chart.max - vec2(8.0, 22.0)).max(min + Vec2::splat(8.0));
        let area = Rect::from_min_max(min, max).round_to_pixels(painter.pixels_per_point());

        let whole = self.whole();
        let pixels = (area.left(), area.right());
        let across = Axis::new(self.visible(whole), pixels);
        let dragged = self.follow(ui, response, &across, whole);
        response.widget_info(|| {
            let shown = self.tracks.iter().filter(|t| t.shown().is_some()).count();
            let summary = format!("{} of {shown} runs", self.options.view.label());
            WidgetInfo::labeled(WidgetType::Image, ui.is_enabled(), summary)
        });
        if !ui.is_rect_visible(chart) {
            return area;
        }

        // The zoom may have changed just now.
        let across = Axis::new(self.visible(whole), pixels);
        self.refresh(across.values, area.width());
        let Some(scene) = &self.scene else {
            return area;
        };
        let canvas = Canvas {
            painter,
            chart,
            area,
            across,
            up: Axis::new(scene.values, (area.bottom(), area.top())),
            view: self.options.view,
            unit: self.options.unit(),
        };
        canvas.paint_grid();
        canvas.paint_curves(scene, &self.tracks, focus);
        if scene.is_cut {
            canvas.paint_cut(scene, &self.tracks);
        }
        if scene.curves.is_empty() {
            let (middle, center) = (area.center(), Align2::CENTER_CENTER);
            painter.text(middle, center, self.reason(), value_font(), muted);
        }
        let ready = self.tracks.iter().filter(|t| t.series.is_some()).count();
        if ready < self.tracks.len() {
            let text = format!("{ready} of {} runs are ready", self.tracks.len());
            let above = area.left_top() - vec2(0.0, 13.0);
            painter.text(above, Align2::LEFT_CENTER, text, label_font(), muted);
        }
        if let Some(range) = dragged {
            canvas.paint_range(range);
        } else if let Some(pointer) = response.hover_pos()
            && area.expand(4.0).contains(pointer)
        {
            self.paint_readout(ui, &canvas, response, pointer);
        }
        area
    }

    /// Paints a crosshair and what each run reads there.
    fn paint_readout(&self, ui: &Ui, canvas: &Canvas<'_>, response: &Response, pointer: Pos2) {
        let pal = colors(ui);
        let across = &canvas.across;
        let is_l_shape = self.options.view == View::LShape;
        let mut x = across.value(pointer.x);
        if is_l_shape {
            let is_close = |depth: &f64| (across.position(*depth) - pointer.x).abs() <= 5.0;
            x = landmarks(across.values).find(is_close).unwrap_or(x);
        }
        let place = across.position(x);
        let line = canvas.hairline(pal.muted.gamma_multiply(0.6));
        canvas.painter.vline(place, canvas.area.y_range(), line);

        let readings = self.readings(x, 2.5 * across.per_point());
        let level = canvas.up.value(pointer.y);
        let nearest = (0..readings.len()).min_by(|&a, &b| {
            let distance = |index: usize| (readings[index].value - level).abs();
            distance(a).total_cmp(&distance(b))
        });
        let Some(nearest) = nearest else {
            return;
        };
        for reading in &readings {
            if reading.value <= canvas.up.values.1 {
                let point = canvas.place(reading.x, reading.value);
                let color = Look::of(self.tracks[reading.track].slot, canvas.painter).color;
                let edge = Stroke::new(1.5_f32, pal.panel);
                canvas.painter.circle(point, 3.5, color, edge);
            }
        }

        let title = if is_l_shape {
            let slower = 100.0 * share(x);
            let slower = trimmed(slower, percent_decimals(slower));
            format!("{}  ·  slowest {slower} %", percentile_text(x, canvas.unit))
        } else {
            let decimals = decimals(across.per_point()).min(3);
            time_text(x, clock(across.values.1), decimals)
        };
        // With too many runs, those around the pointer count.
        let first = nearest
            .saturating_sub(READOUT_ROWS / 2)
            .min(readings.len().saturating_sub(READOUT_ROWS));
        let mut rows = Vec::new();
        if readings.iter().any(|reading| reading.slowest.is_some()) {
            rows.push(Row {
                value: "average".to_owned(),
                slowest: "slowest".to_owned(),
                ..Row::default()
            });
        }
        let listed = readings.iter().enumerate().skip(first).take(READOUT_ROWS);
        rows.extend(listed.map(|(index, reading)| {
            let track = &self.tracks[reading.track];
            let slowest = reading.slowest.map(|slowest| canvas.unit.text(slowest));
            Row {
                look: Some(Look::of(track.slot, canvas.painter)),
                name: track.name.clone(),
                value: canvas.unit.text(reading.value),
                slowest: slowest.unwrap_or_default(),
                is_nearest: index == nearest,
            }
        }));
        if readings.len() > READOUT_ROWS {
            rows.push(Row {
                name: format!("and {} more runs", readings.len() - READOUT_ROWS),
                ..Row::default()
            });
        }
        let layer = LayerId::new(Order::Tooltip, response.id);
        let anchor = pos2(place, pointer.y);
        paint_table(&ui.ctx().layer_painter(layer), anchor, title, &rows);
    }
}

/// A range of at least `least` within `whole`, around the middle of the given one.
fn confined((from, to): Span, whole: Span, least: f64) -> Span {
    let length = (to - from).max(least).min(whole.1 - whole.0);
    let start = 0.5 * (from + to - length);
    // Not `clamp`, which panics when rounding puts one end past the other.
    let start = start.min(whole.1 - length).max(whole.0);
    (start, start + length)
}

/// Maps values onto a stretch of the screen.
#[derive(Clone, Copy, Debug)]
struct Axis {
    values: Span,
    pixels: (f32, f32),
}

impl Axis {
    /// Both ranges must have a length.
    fn new(values: Span, pixels: (f32, f32)) -> Self {
        Self { values, pixels }
    }

    fn position(&self, value: f64) -> f32 {
        let share = (value - self.values.0) / (self.values.1 - self.values.0);
        let length = f64::from(self.pixels.1 - self.pixels.0);
        (f64::from(self.pixels.0) + share * length) as f32
    }

    /// The value at a position. Beyond either end it is the value of that end.
    fn value(&self, position: f32) -> f64 {
        let length = f64::from(self.pixels.1 - self.pixels.0);
        let share = (f64::from(position - self.pixels.0) / length).clamp(0.0, 1.0);
        self.values.0 + share * (self.values.1 - self.values.0)
    }

    /// How much one point on the screen stands for.
    fn per_point(&self) -> f64 {
        let length = f64::from(self.pixels.1 - self.pixels.0);
        ((self.values.1 - self.values.0) / length).abs()
    }
}

/// The plot with its axes, laid out for one pass.
struct Canvas<'a> {
    painter: &'a Painter,
    /// The plot together with its labels.
    chart: Rect,
    area: Rect,
    across: Axis,
    up: Axis,
    view: View,
    unit: Unit,
}

impl Canvas<'_> {
    fn place(&self, x: f64, value: f64) -> Pos2 {
        let y = self.up.position(value);
        let y = y.max(self.area.top() - FAR).min(self.area.bottom() + FAR);
        pos2(self.across.position(x), y)
    }

    /// A line one physical pixel wide.
    fn hairline(&self, color: Color32) -> Stroke {
        Stroke::new(1.0 / self.painter.pixels_per_point(), color)
    }

    fn paint_grid(&self) {
        let (painter, area) = (self.painter, self.area);
        let pal = for_painter(painter);
        let grid = self.hairline(pal.border);

        let rows = f64::from(area.height() / 40.0).clamp(2.0, 8.0);
        let step = round_step(self.up.values.1 - self.up.values.0, rows);
        let left = area.left() - 8.0;
        for value in multiples(self.up.values, step) {
            let y = self.up.position(value);
            painter.hline(area.x_range(), y, grid);
            let text = number(value, decimals(step));
            painter.text(
                pos2(left, y),
                Align2::RIGHT_CENTER,
                text,
                label_font(),
                pal.muted,
            );
        }
        let above = pos2(left, area.top() - 13.0);
        painter.text(
            above,
            Align2::RIGHT_CENTER,
            self.unit.label(),
            label_font(),
            pal.muted,
        );

        // Labels in the order of their importance. One that would touch another is left out.
        let labels: Vec<(f64, String)> = if self.view == View::LShape {
            landmarks(self.across.values)
                .map(|depth| (depth, percentile_text(depth, self.unit)))
                .collect()
        } else {
            let (from, to) = self.across.values;
            let most = f64::from(area.width() / 80.0).clamp(1.0, 12.0);
            let step = time_step(to - from, most);
            multiples((from, to), step)
                .map(|time_s| (time_s, time_text(time_s, clock(to), decimals(step))))
                .collect()
        };
        let mut taken: Vec<(f32, f32)> = Vec::new();
        for (value, text) in labels {
            let x = self.across.position(value);
            let galley = painter.layout_no_wrap(text, label_font(), pal.muted);
            let width = galley.size().x;
            let start = (x - 0.5 * width)
                .min(self.chart.right() - width)
                .max(self.chart.left());
            let end = start + width;
            if taken.iter().any(|t| start < t.1 + 10.0 && end > t.0 - 10.0) {
                continue;
            }
            taken.push((start, end));
            painter.vline(x, area.y_range(), grid);
            painter.galley(pos2(start, area.bottom() + 6.0), galley, pal.muted);
        }
        painter.hline(area.x_range(), area.bottom(), self.hairline(pal.axis));
    }

    fn paint_curves(&self, scene: &Scene, tracks: &[Track], focus: Option<usize>) {
        let painter = self.painter.with_clip_rect(self.area.expand(1.0));
        let count = scene.curves.len();
        let is_drawn = |index: &usize| scene.curves.iter().any(|c| c.track == *index);
        let focus = focus.filter(is_drawn);
        // The run in focus lies on top of the others.
        let mut order: Vec<&Curve> = scene.curves.iter().collect();
        order.sort_by_key(|curve| focus == Some(curve.track));

        let strength = |track: usize| match focus {
            Some(index) if index != track => 0.2,
            _ => 1.0,
        };
        // The more bands overlap, the fainter they are.
        let faint = (0.6 / (count as f32).sqrt()).clamp(0.16, 0.5);
        for curve in &order {
            if curve.has_band() {
                let color = Look::of(tracks[curve.track].slot, &painter).color;
                let is_focus = focus == Some(curve.track);
                let opacity = if is_focus { 0.5 } else { faint };
                let band = self.band(&curve.marks, color, opacity, strength(curve.track));
                painter.add(band);
            }
        }
        for curve in &order {
            let slot = tracks[curve.track].slot;
            let opacity = strength(curve.track);
            let width = match focus {
                Some(index) if index == curve.track => 2.4,
                _ if count > 12 => 1.2_f32,
                _ => 1.6,
            };
            let color = Look::of(slot, &painter).color.gamma_multiply(opacity);
            self.paint_line(&painter, &curve.marks, Stroke::new(width, color));
            if self.has_room_for_dots(&curve.marks) {
                for mark in &curve.marks {
                    painter.circle_filled(self.place(mark.x, mark.value), 2.0, color);
                }
            }
            self.paint_symbols(&painter, &curve.marks, slot, opacity);
        }
    }

    /// Whether these are single frames, far enough apart to give each of them a dot.
    fn has_room_for_dots(&self, marks: &[Mark]) -> bool {
        let is_frames = matches!(self.view, View::FrameTime | View::Fps);
        let [first, .., last] = marks else {
            return false;
        };
        let length = self.across.position(last.x) - self.across.position(first.x);
        is_frames && length >= 8.0 * (marks.len() - 1) as f32
    }

    /// The area from the fastest to the slowest frame of every column.
    ///
    /// Ordinary noise stays faint. The further the slowest frame is from the average of its column,
    /// the more solid is that edge, so that a single long frame stands out between the bands of the
    /// other runs. epaint only fills convex shapes, so this is a strip of triangles.
    fn band(&self, marks: &[Mark], color: Color32, faint: f32, strength: f32) -> Mesh {
        let feather = 1.0 / self.painter.pixels_per_point();
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(4 * marks.len());
        mesh.reserve_triangles(6 * marks.len());
        let mut add = |x: f32, mark: &Mark, joined: bool| {
            let ratio = match self.unit {
                Unit::Ms => mark.high / mark.value,
                Unit::Fps => mark.value / mark.low,
            };
            let solid = ((ratio - 1.4) / 1.1).clamp(0.0, 1.0) as f32;
            let slow = color.gamma_multiply(strength * (faint + (0.95 - faint) * solid));
            let fast = color.gamma_multiply(strength * faint);
            let (above, below) = match self.unit {
                Unit::Ms => (slow, fast),
                Unit::Fps => (fast, slow),
            };
            // Equal frames still make a line.
            let (top, bottom) = (self.place(mark.x, mark.high), self.place(mark.x, mark.low));
            let spare = (0.5 * (1.0 - (bottom.y - top.y))).max(0.0);
            let (top, bottom) = (top.y - spare, bottom.y + spare);

            let next = mesh.vertices.len() as u32;
            mesh.colored_vertex(pos2(x, top - feather), Color32::TRANSPARENT);
            mesh.colored_vertex(pos2(x, top), above);
            mesh.colored_vertex(pos2(x, bottom), below);
            mesh.colored_vertex(pos2(x, bottom + feather), Color32::TRANSPARENT);
            if joined {
                for corner in next - 4..next - 1 {
                    mesh.add_triangle(corner, corner + 1, corner + 4);
                    mesh.add_triangle(corner + 1, corner + 4, corner + 5);
                }
            }
        };
        for mark in marks {
            let x = self.across.position(mark.x);
            if mark.joined {
                add(x, mark, true);
            } else {
                // A column without neighbours still has a width.
                add(x - 0.5, mark, false);
                add(x + 0.5, mark, true);
            }
        }
        mesh
    }

    fn paint_line(&self, painter: &Painter, marks: &[Mark], stroke: Stroke) {
        for stretch in marks.chunk_by(|_, mark| mark.joined) {
            let mut points: Vec<Pos2> = stretch
                .iter()
                .map(|mark| self.place(mark.x, mark.value))
                .collect();
            // Equal points in a row have no direction, and epaint would turn them into NaN.
            points.dedup();
            if let [point] = points.as_slice() {
                painter.circle_filled(*point, stroke.width.max(2.0), stroke.color);
            } else {
                painter.line(points, stroke);
            }
        }
    }

    fn paint_symbols(&self, painter: &Painter, marks: &[Mark], slot: usize, opacity: f32) {
        const APART: f32 = 96.0;
        let look = Look::of(slot, painter);
        if look.symbol == Symbol::None {
            return;
        }
        // Each run begins elsewhere, so that the symbols of close curves do not hide each other.
        let mut x = self.area.left() + APART * ((slot * 5 % 13 + 1) as f32 / 14.0);
        let mut is_marked = false;
        while x < self.area.right() {
            let at = self.across.value(x);
            let next = marks.partition_point(|mark| mark.x < at);
            if let Some(mark) = marks.get(next) {
                let point = self.place(mark.x, mark.value);
                if point.x - x <= 6.0 {
                    look.paint_symbol(painter, point, opacity);
                    is_marked = true;
                }
            }
            x += APART;
        }
        // A curve that is shorter than the distance between two symbols needs one all the same.
        if !is_marked && let Some(mark) = marks.last() {
            look.paint_symbol(painter, self.place(mark.x, mark.value), opacity);
        }
    }

    /// Marks the peaks that the axis leaves out and writes where it ends.
    fn paint_cut(&self, scene: &Scene, tracks: &[Track]) {
        let muted = for_painter(self.painter).muted;
        let limit = self.up.values.1;
        let top = self.area.top();
        for curve in &scene.curves {
            let color = Look::of(tracks[curve.track].slot, self.painter).color;
            let mut free = f32::NEG_INFINITY;
            // Neighbouring columns beyond the edge are one peak.
            let is_same = |a: &Mark, b: &Mark| (a.high > limit) == (b.high > limit);
            for stretch in curve.marks.chunk_by(is_same) {
                let highest = stretch.iter().max_by(|a, b| a.high.total_cmp(&b.high));
                if let Some(peak) = highest.filter(|mark| mark.high > limit) {
                    let x = self.across.position(peak.x);
                    if x >= free {
                        self.painter.add(arrow(pos2(x, top), color));
                        free = x + 7.0;
                    }
                }
            }
        }
        let limit = number(limit, usize::from(limit < 100.0));
        let text = format!("peaks above {limit} {}", self.unit.label());
        let galley = self.painter.layout_no_wrap(text, label_font(), muted);
        let left = self.area.right() - galley.size().x;
        let middle = top - 13.0;
        self.painter
            .add(arrow(pos2(left - 9.0, middle - 3.0), muted));
        let corner = pos2(left, middle - 0.5 * galley.size().y);
        self.painter.galley(corner, galley, muted);
    }

    fn paint_range(&self, (from, to): Span) {
        let pal = for_painter(self.painter);
        let (left, right) = (self.across.position(from), self.across.position(to));
        let marked = Rect::from_x_y_ranges(left..=right, self.area.y_range());
        self.painter
            .rect_filled(marked, 0.0, pal.text.gamma_multiply(0.08));
        for x in [left, right] {
            self.painter
                .vline(x, self.area.y_range(), self.hairline(pal.muted));
        }
    }
}

/// A small triangle that points up to `tip`.
fn arrow(tip: Pos2, color: Color32) -> Shape {
    let corners = vec![tip, tip + vec2(3.5, 6.0), tip + vec2(-3.5, 6.0)];
    Shape::convex_polygon(corners, color, Stroke::NONE)
}

/// Runs beyond the palette repeat its colors with a symbol on the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Symbol {
    None,
    Circle,
    Square,
    Triangle,
}

/// How a run looks in the plot, the legend and the readout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    color: Color32,
    symbol: Symbol,
}

impl Look {
    /// How the run in a slot looks on the page of `painter`. It keeps the slot in every theme.
    fn of(slot: usize, painter: &Painter) -> Self {
        const SYMBOLS: [Symbol; 4] = [
            Symbol::None,
            Symbol::Circle,
            Symbol::Square,
            Symbol::Triangle,
        ];
        let pal = for_painter(painter);
        let others = if is_dark(painter) { ON_DARK } else { ON_LIGHT };
        Self {
            color: match slot % COLORS {
                0 => pal.trace,
                1 => pal.alternate,
                index => others[index - 2],
            },
            symbol: SYMBOLS[slot / COLORS % SYMBOLS.len()],
        }
    }

    fn paint_symbol(self, painter: &Painter, center: Pos2, opacity: f32) {
        let fill = self.color.gamma_multiply(opacity);
        // An edge in the color of the card keeps the symbol apart from the lines below it.
        let edge = Stroke::new(1.5_f32, for_painter(painter).panel);
        match self.symbol {
            Symbol::None => {}
            Symbol::Circle => {
                painter.circle(center, 3.5, fill, edge);
            }
            Symbol::Square => {
                let square = Rect::from_center_size(center, Vec2::splat(6.5));
                painter.rect(square, 0.0, fill, edge, StrokeKind::Outside);
            }
            Symbol::Triangle => {
                let corners = [vec2(0.0, -4.5), vec2(4.5, 3.5), vec2(-4.5, 3.5)];
                let corners = corners.iter().map(|corner| center + *corner).collect();
                painter.add(Shape::convex_polygon(corners, fill, edge));
            }
        }
    }

    /// A short piece of the line, from `start` to the right.
    fn paint_key(self, painter: &Painter, start: Pos2, width: f32, opacity: f32) {
        let stroke = Stroke::new(2.5_f32, self.color.gamma_multiply(opacity));
        painter.hline(start.x..=start.x + width, start.y, stroke);
        self.paint_symbol(painter, start + vec2(0.5 * width, 0.0), opacity);
    }
}

/// A line of the readout.
#[derive(Default)]
struct Row {
    look: Option<Look>,
    name: String,
    value: String,
    slowest: String,
    is_nearest: bool,
}

/// Paints a table beside the pointer. Its painter is that of a layer above the page, so it may
/// leave the plot, but it stays in the window.
fn paint_table(painter: &Painter, pointer: Pos2, title: String, rows: &[Row]) {
    const PADDING: Vec2 = vec2(10.0, 8.0);
    const LINE: f32 = 17.0;
    const KEY: f32 = 22.0;
    const GAP: f32 = 14.0;

    let pal = for_painter(painter);
    let title = painter.layout_no_wrap(title, value_font(), pal.text);
    let cells: Vec<[Arc<Galley>; 3]> = rows
        .iter()
        .map(|row| {
            let ink = if row.is_nearest { pal.text } else { pal.muted };
            let value = if row.look.is_some() {
                pal.text
            } else {
                pal.muted
            };
            [
                truncated(painter, &row.name, label_font(), ink, 190.0),
                painter.layout_no_wrap(row.value.clone(), label_font(), value),
                painter.layout_no_wrap(row.slowest.clone(), label_font(), pal.muted),
            ]
        })
        .collect();
    let widths: [f32; 3] = std::array::from_fn(|column| {
        let widths = cells.iter().map(|line| line[column].size().x);
        widths.fold(0.0, f32::max)
    });
    // Where the numbers of both columns end.
    let value_end = KEY + widths[0] + GAP + widths[1];
    let slowest_end = value_end + GAP + widths[2];
    let end = if widths[2] > 0.0 {
        slowest_end
    } else {
        value_end
    };

    let head = title.size().y + 5.0;
    let size = vec2(end.max(title.size().x), head + LINE * rows.len() as f32);
    let window = painter.clip_rect().shrink(4.0);
    let frame = beside(pointer, size + 2.0 * PADDING, window);
    let (fill, edge) = if is_dark(painter) {
        (pal.base.gamma_multiply(0.96), pal.border)
    } else {
        // White on white needs a shadow, as below the tooltips of the other charts.
        let shadow = painter.ctx().style().visuals.popup_shadow;
        painter.add(shadow.as_shape(frame, 6.0));
        (pal.panel, pal.edge)
    };
    let edge = Stroke::new(1.0 / painter.pixels_per_point(), edge);
    painter.rect(frame, 6.0, fill, edge, StrokeKind::Inside);

    let origin = frame.min + PADDING;
    painter.galley(origin, title, pal.text);
    for (index, (row, line)) in rows.iter().zip(cells).enumerate() {
        let middle = origin.y + head + LINE * (index as f32 + 0.5);
        if let Some(look) = row.look {
            look.paint_key(painter, pos2(origin.x, middle), 14.0, 1.0);
        }
        let [name, value, slowest] = line;
        for (galley, x) in [
            (name, KEY),
            (value.clone(), value_end - value.size().x),
            (slowest.clone(), slowest_end - slowest.size().x),
        ] {
            let corner = pos2(origin.x + x, middle - 0.5 * galley.size().y);
            painter.galley(corner, galley, pal.text);
        }
    }
}

/// A place beside the pointer, at its right if there is room, and inside of the window.
fn beside(pointer: Pos2, size: Vec2, window: Rect) -> Rect {
    const GAP: f32 = 16.0;
    let right = pointer.x + GAP;
    let x = if right + size.x <= window.right() {
        right
    } else {
        pointer.x - GAP - size.x
    };
    let y = pointer.y - 0.5 * size.y;
    let min = pos2(
        x.min(window.right() - size.x).max(window.left()),
        y.min(window.bottom() - size.y).max(window.top()),
    );
    Rect::from_min_size(min, size)
}

/// A run in the legend.
fn entry(ui: &mut Ui, track: &Track, size: Vec2) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let (painter, pal) = (ui.painter_at(rect), colors(ui));
        if response.hovered() || response.has_focus() {
            painter.rect_filled(rect, 6.0, pal.above);
        }
        if response.has_focus() {
            let ring = Stroke::new(1.0_f32, pal.trace);
            painter.rect_stroke(rect, 6.0, ring, StrokeKind::Inside);
        }
        let is_off = track.hidden || track.is_empty();
        // Dark ink on white fades sooner than white on a dark card.
        let faded = if is_dark(&painter) { 0.35 } else { 0.5 };
        let opacity = if is_off { faded } else { 1.0 };
        let middle = rect.center().y;
        let start = pos2(rect.left() + 8.0, middle);
        Look::of(track.slot, &painter).paint_key(&painter, start, 18.0, opacity);

        let remark = if track.is_empty() {
            "no data".to_owned()
        } else if track.offset_s != 0.0 {
            let sign = if track.offset_s > 0.0 { "+" } else { "" };
            format!("{sign}{} s", trimmed(track.offset_s, 3))
        } else {
            String::new()
        };
        let remark = painter.layout_no_wrap(remark, label_font(), pal.muted);
        let left = rect.left() + 34.0;
        let end = rect.right() - 8.0 - remark.size().x;
        let ink = pal.text.gamma_multiply(opacity);
        let name = truncated(&painter, &track.name, value_font(), ink, end - 6.0 - left);
        painter.galley(pos2(left, middle - 0.5 * name.size().y), name, ink);
        painter.galley(pos2(end, middle - 0.5 * remark.size().y), remark, pal.muted);
    }
    response.widget_info(|| {
        let (is_shown, name) = (!track.hidden, track.name.as_str());
        WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), is_shown, name)
    });
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.label(track.name.as_str());
            let facts = RichText::new(track.facts()).size(12.0);
            ui.label(facts.color(colors(ui).muted));
        })
}

use crate::desktop::option;

fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(colors(ui).muted));
}

/// Whether the page of `painter` has its dark theme.
fn is_dark(painter: &Painter) -> bool {
    painter.ctx().style().visuals.dark_mode
}

fn label_font() -> FontId {
    FontId::proportional(11.0)
}

fn value_font() -> FontId {
    FontId::proportional(13.0)
}

/// A text in one line that ends with an ellipsis if it is too wide.
fn truncated(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(1.0));
    painter.layout_job(job)
}

/// The smallest step of 1, 2 or 5 times a power of ten that divides `length` into at most `most`
/// parts.
fn round_step(length: f64, most: f64) -> f64 {
    let least = length / most;
    let magnitude = 10_f64.powf(least.log10().floor());
    [1.0, 2.0, 5.0]
        .into_iter()
        .map(|factor| factor * magnitude)
        .find(|step| *step >= least * (1.0 - 1e-9))
        .unwrap_or(10.0 * magnitude)
}

/// [`round_step`] for seconds. Above five of them it takes the steps of a clock.
fn time_step(length_s: f64, most: f64) -> f64 {
    const CLOCK: [f64; 11] = [
        10.0, 15.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0,
    ];
    let least = length_s / most;
    if least <= 5.0 {
        return round_step(length_s, most);
    }
    CLOCK
        .into_iter()
        .find(|step| *step >= least)
        .unwrap_or_else(|| 3600.0 * round_step(length_s / 3600.0, most))
}

/// The multiples of a step in a range, at most a hundred.
fn multiples((from, to): Span, step: f64) -> impl Iterator<Item = f64> {
    let first = (from / step - 1e-9).ceil();
    let further = (to / step + 1e-9).floor() - first;
    let count = if further >= 0.0 {
        further.min(99.0) as u32 + 1
    } else {
        0
    };
    (0..count).map(move |index| (first + f64::from(index)) * step)
}

/// How many decimals the multiples of a step need.
fn decimals(step: f64) -> usize {
    (-(step.log10() + 1e-9).floor()).clamp(0.0, 6.0) as usize
}

/// The depths that deserve a label, the more important ones first: whole decades, then their halves
/// and fifths. For frame times those are P0, P90, P99, ..., then P50, P95, ..., then P80, P98, ...
fn landmarks((from, to): Span) -> impl Iterator<Item = f64> {
    [1.0_f64, 0.5, 0.2]
        .into_iter()
        .flat_map(|part| (0..10).map(move |decade| f64::from(decade) - part.log10()))
        .filter(move |depth| (from - 1e-9..=to + 1e-9).contains(depth))
}

/// The name of the percentile at a depth. Long frame times are high percentiles, low rates are low
/// ones.
fn percentile_text(depth: f64, unit: Unit) -> String {
    let slower = 100.0 * share(depth);
    let decimals = percent_decimals(slower);
    let percent = match unit {
        Unit::Ms => 100.0 - slower,
        Unit::Fps => slower,
    };
    format!("P{}", trimmed(percent, decimals))
}

/// Decimals for two digits of a small percentage.
fn percent_decimals(percent: f64) -> usize {
    (1.0 - percent.log10().floor()).clamp(0.0, 7.0) as usize
}

/// A number without the zeros at the end of its decimals.
fn trimmed(value: f64, decimals: usize) -> String {
    let text = number(value, decimals);
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// A number with grouped thousands and a proper minus sign.
fn number(value: f64, decimals: usize) -> String {
    let digits = format!("{:.decimals$}", value.abs());
    let whole = digits.find('.').unwrap_or(digits.len());
    let mut text = String::with_capacity(digits.len() + 4);
    // A value that rounds to zero has no sign.
    if value < 0.0 && digits.contains(|digit| matches!(digit, '1'..='9')) {
        text.push('\u{2212}');
    }
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && index < whole && (whole - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Whether times up to this one read better as `2:05` than as `125 s`.
fn clock(end_s: f64) -> bool {
    end_s >= 120.0
}

fn time_text(seconds: f64, clock: bool, decimals: usize) -> String {
    if !clock {
        return format!("{} s", number(seconds, decimals));
    }
    // Counting in the smallest unit shown carries a rounded 59.99 over into the next minute.
    let per_second = 10_u64.pow(decimals as u32);
    let units = (seconds.abs() * per_second as f64).round() as u64;
    let (whole, fraction) = (units / per_second, units % per_second);
    let (hours, minutes, rest) = (whole / 3600, whole / 60 % 60, whole % 60);
    let sign = if seconds < 0.0 && units > 0 {
        "\u{2212}"
    } else {
        ""
    };
    let mut text = if hours > 0 {
        format!("{sign}{hours}:{minutes:02}:{rest:02}")
    } else {
        format!("{sign}{minutes}:{rest:02}")
    };
    if decimals > 0 {
        text += &format!(".{fraction:0decimals$}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Frame;
    use egui::epaint::Primitive;
    use egui::{CentralPanel, Context, Event, Modifiers, RawInput, Rgba, Theme};

    /// Equal but for the rounding of double operations.
    #[track_caller]
    fn assert_close(actual: f64, expected: f64) {
        let slack = 1e-9 * expected.abs().max(1.0);
        assert!(
            (actual - expected).abs() <= slack,
            "{actual} instead of {expected}"
        );
    }

    /// A run of these intervals, each frame at the end of its own. The first one is at 0 s.
    fn run(intervals: &[f64]) -> Run {
        let mut time_s = 0.0;
        let frames = intervals.iter().enumerate().map(|(index, ms)| {
            if index > 0 {
                time_s += ms / 1000.0;
            }
            Frame {
                time_s,
                present_ms: Some(*ms),
                ..Frame::default()
            }
        });
        Run {
            frames: frames.collect(),
            ..Run::default()
        }
    }

    fn series(intervals: &[f64]) -> Series {
        Series::new(&run(intervals), Timing::Present)
    }

    /// Intervals of 6 to 10 ms with a spike now and then, the same on every machine.
    fn jittered(count: usize) -> Vec<f64> {
        let mut state = 2026_u32;
        (0..count)
            .map(|index| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let ms = 6.0 + 4.0 * f64::from(state >> 16) / 65_536.0;
                if index % 700 == 350 { 4.0 * ms } else { ms }
            })
            .collect()
    }

    fn curve(values: &[f64]) -> Curve {
        let mark =
            |(index, value): (usize, &f64)| Mark::point(index as f64, *value, 1.0, index > 0);
        Curve {
            track: 0,
            marks: values.iter().enumerate().map(mark).collect(),
        }
    }

    #[test]
    fn the_l_shape_goes_through_the_percentiles_of_the_analysis() {
        let run = run(&jittered(5000));
        let metrics = analysis::analyze(&run, Timing::Present, None).unwrap();
        let series = Series::new(&run, Timing::Present);
        assert_close(series.percentile(2.0, Unit::Ms), metrics.p99_ms);
        assert_close(series.percentile(3.0, Unit::Ms), metrics.p999_ms);
        assert_close(series.percentile(2.0, Unit::Fps), metrics.p1_fps);
        assert_close(series.percentile(3.0, Unit::Fps), metrics.p01_fps);
        assert_close(series.percentile(0.0, Unit::Ms), metrics.min_ms);
        assert_close(series.percentile(series.depth(), Unit::Ms), metrics.max_ms);
        assert_close(
            series.percentile(series.depth(), Unit::Fps),
            1000.0 / metrics.max_ms,
        );
    }

    #[test]
    fn percentiles_interpolate_as_r8() {
        // R: quantile(1:10, 0.25, type = 8) is 2.916667.
        let ten: Vec<f64> = (1..=10).map(f64::from).collect();
        let at = |fraction| quantile(ten.len(), fraction, |index| ten[index]);
        assert_close(at(0.25), 35.0 / 12.0);
        assert_close(at(0.5), 5.5);
        assert_eq!((at(0.0), at(1.0)), (1.0, 10.0));
    }

    #[test]
    fn the_curve_of_the_l_shape_ends_at_the_slowest_frame() {
        let series = series(&[10.0, 30.0, 20.0, 10.0]);
        let marks = series.percentiles(Unit::Ms, (0.0, 9.0), 40);
        assert_eq!(marks.len(), 41);
        assert_eq!((marks[0].x, marks[0].value), (0.0, 10.0));
        assert_close(marks[40].x, 6.5_f64.log10());
        assert_close(marks[40].value, 30.0);
        assert!(marks.windows(2).all(|pair| pair[0].value <= pair[1].value));
        assert_close(marks.iter().map(|mark| mark.weight).sum(), 1.0);
        // The rates fall where the times rise.
        let rates = series.percentiles(Unit::Fps, (0.0, 9.0), 40);
        assert!(rates.windows(2).all(|pair| pair[0].value >= pair[1].value));
        // A part beyond the end of a short run has no curve.
        assert!(series.percentiles(Unit::Ms, (2.0, 3.0), 40).is_empty());
    }

    #[test]
    fn every_stretch_has_the_extremes_that_counting_finds() {
        for count in [1, 2, 15, 16, 17, 31, 33, 100, 257] {
            let samples: Vec<Span> = jittered(count).into_iter().map(|ms| (0.0, ms)).collect();
            let extremes = Extremes::new(&samples);
            for start in 0..count {
                for end in start + 1..=count {
                    let counted = Extremes::by_one(&samples[start..end]);
                    let found = extremes.of(&samples, &(start..end));
                    assert_eq!(found, counted, "{start}..{end} of {count}");
                }
            }
        }
    }

    #[test]
    fn a_spike_of_one_frame_survives_in_a_long_recording() {
        let mut intervals = vec![8.0; 200_000];
        intervals[50_001] = 0.5;
        intervals[123_456] = 95.0;
        let series = series(&intervals);
        let marks = series.frames(Unit::Ms, series.extent().unwrap(), 500);
        assert!(marks.len() <= 500, "{} marks", marks.len());
        let (low, high) = marks
            .iter()
            .fold(NOTHING, |found, mark| widened(found, (mark.low, mark.high)));
        assert_eq!((low, high), (0.5, 95.0));
        assert!(marks.windows(2).all(|pair| pair[0].x < pair[1].x));
        assert!(!marks[0].joined && marks[1..].iter().all(|mark| mark.joined));
        // Every frame is in one column.
        let weight: f64 = marks.iter().map(|mark| mark.weight).sum();
        assert!((weight - intervals.iter().sum::<f64>()).abs() < 1e-3);

        // As rates the long frame is the low end, and the average is that of the frames.
        let marks = series.frames(Unit::Fps, series.extent().unwrap(), 500);
        let lowest = marks.iter().map(|mark| mark.low).fold(f64::MAX, f64::min);
        assert_close(lowest, 1000.0 / 95.0);
        assert_close(marks[1].value, 125.0);
    }

    #[test]
    fn frames_with_room_are_drawn_one_by_one_up_to_the_edges() {
        let series = series(&[10.0, 10.0, 20.0, 10.0, 10.0]);
        let all = series.frames(Unit::Ms, series.extent().unwrap(), 5);
        assert_eq!(all.len(), 5);
        assert_eq!(all[2].value, 20.0);

        // Frames at 10, 30 and 40 ms. The range ends halfway between two of them on both sides.
        let part = series.frames(Unit::Ms, (0.02, 0.035), 100);
        assert_eq!(part.len(), 3);
        assert_close(part[0].x, 0.02);
        assert_close(part[0].value, 15.0);
        assert_close(part[1].value, 20.0);
        assert_close(part[2].x, 0.035);
        assert_close(part[2].value, 15.0);
        assert_eq!((part[0].weight, part[2].weight), (0.0, 0.0));
        assert!(!part[0].joined && part[1].joined && part[2].joined);

        // Between two frames only the line that connects them is left.
        let between = series.frames(Unit::Ms, (0.015, 0.025), 100);
        assert_eq!(between.len(), 2);
        assert_close(between[0].value, 12.5);
        assert_close(between[1].value, 17.5);
    }

    #[test]
    fn a_hole_in_the_recording_breaks_the_line_but_a_long_frame_does_not() {
        let steady = |from: f64| (0..100).map(move |index| (from + f64::from(index) * 0.01, 10.0));
        let mut samples: Vec<Span> = steady(0.0).collect();
        // Two seconds later the recording goes on. The first interval does not cover them.
        samples.extend(steady(3.0));
        let holed = Series::from_samples(samples.clone(), 0.0);
        assert_eq!(holed.gaps, [100]);
        let marks = holed.frames(Unit::Ms, (0.0, 4.0), 50);
        assert_eq!(marks.iter().filter(|mark| !mark.joined).count(), 2);
        assert_eq!(holed.near(2.0, 0.01), None);
        assert_eq!(holed.rolling_fps(2.0, 5.0), None);
        let trend = holed.trend(0.5, (0.0, 4.0), 100);
        assert!(trend.iter().all(|mark| !(1.0..2.98).contains(&mark.x)));
        assert_eq!(trend.iter().filter(|mark| !mark.joined).count(), 2);

        samples[100].1 = 2010.0;
        let paused = Series::from_samples(samples, 0.0);
        assert!(paused.gaps.is_empty());
        assert!(paused.near(2.0, 0.01).is_some());
        // A window inside of the pause has the rate of the pause.
        assert_close(paused.rolling_fps(2.0, 0.5).unwrap(), 1000.0 / 2010.0);
    }

    #[test]
    fn sources_with_few_samples_are_no_row_of_holes() {
        let samples = (0..60).map(|second| (f64::from(second), 16.0)).collect();
        assert!(Series::from_samples(samples, 0.0).gaps.is_empty());
    }

    #[test]
    fn a_steady_run_has_a_level_trend_up_to_both_ends() {
        let series = series(&[10.0; 1000]);
        let marks = series.trend(1.0, series.extent().unwrap(), 200);
        assert_eq!(marks.first().map(|mark| mark.x), Some(0.0));
        assert_close(marks.last().unwrap().x, 9.99);
        for mark in &marks {
            assert!((mark.value - 100.0).abs() < 1e-6, "{mark:?}");
        }
        assert_eq!(series.rolling_fps(-0.1, 1.0), None);
        assert_eq!(series.rolling_fps(11.0, 1.0), None);
    }

    #[test]
    fn the_trend_divides_frames_by_the_time_they_took() {
        // One second at 100 FPS and one at 50 FPS. The window covers half of each.
        let intervals = [vec![10.0; 101], vec![20.0; 50]].concat();
        let series = series(&intervals);
        let fps = series.rolling_fps(1.0, 1.0).unwrap();
        assert!((fps - 75.0).abs() < 1e-6, "{fps}");
        assert!((series.rolling_fps(0.25, 0.2).unwrap() - 100.0).abs() < 1e-6);
        assert!((series.rolling_fps(1.75, 0.2).unwrap() - 50.0).abs() < 1e-6);
    }

    #[test]
    fn broken_values_are_left_out_and_late_rows_sorted_in() {
        let samples = vec![
            (5.02, 10.0),
            (f64::NAN, 10.0),
            (5.0, 20.0),
            (5.03, f64::INFINITY),
            (5.01, 0.0),
            (5.04, -3.0),
            (5.01, 15.0),
        ];
        let series = Series::from_samples(samples, 5.0);
        assert_eq!(series.samples.len(), 3);
        assert_eq!(series.samples[0], (0.0, 20.0));
        assert!(series.samples.is_sorted_by(|a, b| a.0 < b.0));
        assert_eq!(series.elapsed, [0.0, 20.0, 35.0, 45.0]);
        assert_eq!(series.sorted, [10.0, 15.0, 20.0]);
    }

    #[test]
    fn nothing_and_a_single_frame_are_ordinary_runs() {
        let empty = series(&[]);
        assert_eq!(empty.extent(), None);
        assert!(empty.frames(Unit::Ms, (0.0, 1.0), 10).is_empty());
        assert!(empty.trend(1.0, (0.0, 1.0), 10).is_empty());
        assert!(empty.percentiles(Unit::Ms, (0.0, 1.0), 10).is_empty());
        assert_eq!(empty.near(0.0, 1.0), None);
        assert_eq!(value_range(&[], Unit::Ms, false), ((0.0, 1.0), false));

        let single = series(&[20.0]);
        assert_eq!(single.extent(), Some((0.0, 0.0)));
        let marks = single.frames(Unit::Fps, (-0.5, 0.5), 10);
        assert_eq!(marks, [Mark::point(0.0, 50.0, 20.0, false)]);
        let trend = single.trend(1.0, (-0.5, 0.5), 10);
        assert_eq!(trend.len(), 1);
        assert_close(trend[0].value, 50.0);
        let marks = single.percentiles(Unit::Ms, (0.0, single.depth()), 4);
        assert!(marks.iter().all(|mark| mark.value == 20.0));
        assert_eq!(single.near(0.0, 0.1), Some(0..1));
        assert_eq!(single.near(0.4, 0.1), None);
    }

    #[test]
    fn a_few_extreme_frames_do_not_flatten_the_rest() {
        let mut frames = vec![8.0; 1000];
        frames[500] = 500.0;
        let spiked = [curve(&frames)];
        let ((bottom, top), is_cut) = value_range(&spiked, Unit::Ms, false);
        assert_eq!((bottom, top, is_cut), (0.0, 24.0, true));
        let ((bottom, top), is_cut) = value_range(&spiked, Unit::Ms, true);
        assert!(bottom == 0.0 && top > 500.0 && !is_cut);

        // Peaks up to three times the usual level fit, and so does a run that is slow throughout.
        frames[500] = 20.0;
        let ((_, top), is_cut) = value_range(&[curve(&frames)], Unit::Ms, false);
        assert!(top > 20.0 && !is_cut);
        let slow = [curve(&frames), curve(&[90.0; 10])];
        let ((_, top), is_cut) = value_range(&slow, Unit::Ms, false);
        assert!(top > 90.0 && !is_cut);
    }

    #[test]
    fn the_axis_closes_in_on_curves_but_not_on_noise() {
        let ((bottom, top), _) = value_range(&[curve(&[140.0, 150.0, 165.0])], Unit::Fps, false);
        assert!(bottom > 130.0 && bottom < 140.0 && top > 165.0 && top < 170.0);
        let ((bottom, top), _) = value_range(&[curve(&[16.67, 16.68])], Unit::Ms, false);
        assert!(top - bottom > 1.6 && bottom < 16.67 && top > 16.68);
        let ((bottom, _), _) = value_range(&[curve(&[30.0, 150.0])], Unit::Fps, false);
        assert_eq!(bottom, 0.0);
        let ((bottom, _), _) = value_range(&[curve(&[140.0, 150.0])], Unit::Fps, true);
        assert_eq!(bottom, 0.0);
    }

    #[test]
    fn a_run_keeps_its_color_and_settings_while_others_come_and_go() {
        fn slots(tracks: &[Track]) -> Vec<usize> {
            tracks.iter().map(|track| track.slot).collect()
        }
        let mut tracks = adopt(Vec::new(), ["a", "b", "b", "c"]);
        assert_eq!(slots(&tracks), [0, 1, 2, 3]);
        tracks[2].hidden = true;
        tracks[3].offset_s = 1.5;

        let tracks = adopt(tracks, ["new", "c", "b", "b"]);
        assert_eq!(slots(&tracks), [0, 3, 1, 2]);
        assert_eq!(tracks[1].offset_s, 1.5);
        let hidden: Vec<bool> = tracks.iter().map(|track| track.hidden).collect();
        assert_eq!(hidden, [false, false, false, true]);

        let many: Vec<String> = (0..32).map(|index| format!("run {index}")).collect();
        let tracks = adopt(tracks, many.iter().map(String::as_str));
        assert_eq!(slots(&tracks), (0..32).collect::<Vec<usize>>());
        let ctx = Context::default();
        let painter = ctx.debug_painter();
        for theme in [Theme::Dark, Theme::Light] {
            ctx.set_theme(theme);
            let looks = tracks.iter().map(|track| Look::of(track.slot, &painter));
            let looks: Vec<Look> = looks.collect();
            for (index, look) in looks.iter().enumerate() {
                assert!(!looks[..index].contains(look), "{index} looks like another");
            }
        }
    }

    #[test]
    fn a_double_click_shows_a_run_alone_and_the_next_one_all_again() {
        let mut curves = Curves {
            tracks: adopt(Vec::new(), ["a", "b", "c"]),
            ..Curves::default()
        };
        let hidden = |curves: &Curves| {
            let hidden = curves.tracks.iter().map(|track| track.hidden);
            hidden.collect::<Vec<bool>>()
        };
        curves.click(1, false, false);
        assert_eq!(hidden(&curves), [false, true, false]);
        curves.click(1, false, false);
        assert_eq!(hidden(&curves), [false; 3]);

        // Both clicks of a double click arrive.
        curves.click(1, false, false);
        curves.click(1, true, false);
        assert_eq!(hidden(&curves), [true, false, true]);
        curves.click(1, false, false);
        curves.click(1, true, false);
        assert_eq!(hidden(&curves), [false; 3]);

        // Two quick clicks on different runs are no double click.
        curves.click(0, false, false);
        curves.click(2, true, false);
        assert_eq!(hidden(&curves), [true, false, true]);
        curves.click(0, false, true);
        assert_eq!(hidden(&curves), [false, true, true]);
    }

    #[test]
    fn a_zoom_stays_within_the_runs() {
        assert_eq!(confined((2.0, 5.0), (0.0, 10.0), 0.5), (2.0, 5.0));
        assert_eq!(confined((8.0, 14.0), (0.0, 10.0), 0.5), (4.0, 10.0));
        assert_eq!(confined((3.0, 3.0), (0.0, 10.0), 1.0), (2.5, 3.5));
        assert_eq!(confined((-5.0, 50.0), (0.0, 10.0), 0.5), (0.0, 10.0));
        // Rounding must not put the ends of the allowed range in the wrong order.
        let (from, to) = confined((0.0, 1.0), (0.1, 0.4), 0.02);
        assert!((from - 0.1).abs() < 1e-12 && (to - 0.4).abs() < 1e-12);
    }

    #[test]
    fn offsets_move_a_run_and_change_no_number() {
        let (fast, slow) = (run(&[10.0; 200]), run(&[20.0; 200]));
        let runs = [("fast", &fast), ("slow", &slow)];
        let mut curves = Curves::default();
        assert!(curves.prepare(&runs, Timing::Present, 1));
        curves.options.view = View::FrameTime;
        let whole = curves.whole();
        assert_eq!(whole.0, 0.0);
        assert_close(whole.1, 3.98);
        let values = |curves: &Curves, x| {
            let readings = curves.readings(x, 1e-4);
            readings
                .iter()
                .map(|r| (r.track, r.value))
                .collect::<Vec<_>>()
        };
        assert_eq!(values(&curves, 1.0), [(1, 20.0), (0, 10.0)]);
        assert_eq!(values(&curves, 3.0), [(1, 20.0)]);

        curves.tracks[0].offset_s = 2.0;
        assert_eq!(values(&curves, 3.0), [(1, 20.0), (0, 10.0)]);
        assert_eq!(values(&curves, 1.0), [(1, 20.0)]);
        curves.tracks[1].offset_s = -1.0;
        assert_close(curves.whole().0, -1.0);
        // The percentile axis has no time to move along.
        curves.options.view = View::LShape;
        assert_eq!(curves.whole().0, 0.0);
    }

    #[test]
    fn frames_under_the_pointer_read_as_average_and_slowest() {
        let run = run(&[10.0, 10.0, 30.0, 10.0, 10.0]);
        let mut curves = Curves::default();
        curves.prepare(&[("run", &run)], Timing::Present, 1);
        curves.options.view = View::FrameTime;
        // Frames at 0, 10, 40, 50 and 60 ms.
        let single = curves.readings(0.042, 0.003);
        assert_eq!(single.len(), 1);
        assert_eq!((single[0].value, single[0].slowest), (30.0, None));
        assert_close(single[0].x, 0.04);
        let several = curves.readings(0.045, 0.006);
        assert_close(several[0].value, 20.0);
        assert_eq!(several[0].slowest, Some(30.0));
        // Between two frames the closer one counts, beyond the last there is none.
        assert_eq!(curves.readings(0.03, 0.001)[0].value, 30.0);
        assert!(curves.readings(0.2, 0.001).is_empty());

        curves.options.view = View::Fps;
        let several = curves.readings(0.045, 0.006);
        assert_close(several[0].value, 50.0);
        assert_close(several[0].slowest.unwrap(), 1000.0 / 30.0);
    }

    #[test]
    fn a_new_revision_or_timing_prepares_the_runs_again() {
        let mut slow = run(&[20.0; 50]);
        let fast = run(&[10.0; 50]);
        for frame in &mut slow.frames {
            frame.display_ms = Some(40.0);
        }
        let longest = |curves: &Curves| {
            let series = curves.tracks[0].series.as_ref().unwrap();
            series.sorted.last().copied()
        };
        let mut curves = Curves::default();
        curves.prepare(&[("run", &slow)], Timing::Present, 1);
        assert_eq!(longest(&curves), Some(20.0));
        curves.prepare(&[("run", &fast)], Timing::Present, 1);
        assert_eq!(
            longest(&curves),
            Some(20.0),
            "the same revision is not read again"
        );
        curves.prepare(&[("run", &fast)], Timing::Present, 2);
        assert_eq!(longest(&curves), Some(10.0));
        curves.prepare(&[("run", &slow)], Timing::Display, 2);
        assert_eq!(longest(&curves), Some(40.0));
        // No timing takes the place of another that has no data.
        curves.prepare(&[("run", &fast)], Timing::Display, 3);
        assert_eq!(longest(&curves), None);
        assert_eq!(curves.reason(), "No intervals in this timing mode.");
    }

    #[test]
    fn steps_and_labels_are_round() {
        assert_eq!(round_step(18.0, 4.0), 5.0);
        assert_eq!(round_step(100.0, 10.0), 10.0);
        assert_eq!(round_step(1000.0, 4.0), 500.0);
        assert_close(round_step(0.9, 5.0), 0.2);
        assert_eq!(time_step(60.0, 10.0), 10.0);
        assert_eq!(time_step(90.0, 6.0), 15.0);
        assert_eq!(time_step(8.0, 8.0), 1.0);
        assert_eq!(time_step(72_000.0, 10.0), 7200.0);

        let all = |range, step| multiples(range, step).collect::<Vec<_>>();
        assert_eq!(all((0.0, 18.0), 5.0), [0.0, 5.0, 10.0, 15.0]);
        assert_eq!(all((-1.0, 1.0), 0.5), [-1.0, -0.5, 0.0, 0.5, 1.0]);
        assert!(all((0.1, 0.2), 1.0).is_empty());
        assert!(all((0.0, 1.0), 0.0).is_empty());
        assert_eq!(all((0.0, 1e9), 1.0).len(), 100);
        for (step, expected) in [(20.0, 0), (1.0, 0), (0.5, 1), (0.1, 1), (0.02, 2)] {
            assert_eq!(decimals(step), expected, "{step}");
        }
    }

    #[test]
    fn numbers_and_times_are_written_as_on_the_other_charts() {
        assert_eq!(number(1_234_567.891, 1), "1,234,567.9");
        assert_eq!(number(999.0, 0), "999");
        assert_eq!(number(-1234.5, 1), "\u{2212}1,234.5");
        assert_eq!(number(-0.004, 2), "0.00");
        assert_eq!(trimmed(1.5, 2), "1.5");
        assert_eq!(trimmed(100.0, 0), "100");
        assert_eq!(trimmed(2.0, 3), "2");
        assert_eq!(time_text(12.5, false, 1), "12.5 s");
        assert_eq!(time_text(125.0, true, 0), "2:05");
        assert_eq!(time_text(59.996, true, 2), "1:00.00");
        assert_eq!(time_text(3725.25, true, 2), "1:02:05.25");
        assert_eq!(time_text(-5.0, true, 0), "\u{2212}0:05");
    }

    #[test]
    fn percentiles_are_named_by_their_unit() {
        let names = |unit| {
            let depths = [0.0, 0.5_f64.log10().abs(), 1.0, 2.0, 3.0, 4.0];
            depths.map(|depth| percentile_text(depth, unit))
        };
        let times = ["P0", "P50", "P90", "P99", "P99.9", "P99.99"];
        assert_eq!(names(Unit::Ms), times);
        let rates = ["P100", "P50", "P10", "P1", "P0.1", "P0.01"];
        assert_eq!(names(Unit::Fps), rates);
        assert_eq!(percentile_text(1.9, Unit::Ms), "P98.7");

        let labelled: Vec<f64> = landmarks((0.0, 2.0)).collect();
        assert_eq!(labelled[..3], [0.0, 1.0, 2.0]);
        assert_eq!(labelled.len(), 7);
        // Wherever one zooms in, there is a label.
        for start in 0..40 {
            let from = f64::from(start) * 0.1;
            let part = (from, from + View::LShape.closest());
            assert!(landmarks(part).next().is_some(), "{part:?}");
        }
    }

    #[test]
    fn a_readout_stays_in_the_window_and_off_the_pointer() {
        let window = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0));
        let size = vec2(100.0, 40.0);
        assert!(beside(pos2(100.0, 100.0), size, window).left() > 100.0);
        assert!(beside(pos2(380.0, 100.0), size, window).right() < 380.0);
        assert_eq!(beside(pos2(100.0, 2.0), size, window).top(), 0.0);
        let tiny = Rect::from_min_size(Pos2::ZERO, vec2(90.0, 30.0));
        assert_eq!(beside(pos2(45.0, 15.0), size, tiny).min, Pos2::ZERO);
    }

    /// Shows the graphs without a window. egui decides from the pass before what the pointer is
    /// over, so everything has to be shown once before it reacts.
    struct Stage {
        ctx: Context,
        curves: Curves,
        time: f64,
        width: f32,
    }

    /// What a pass painted.
    struct Painted {
        area: Rect,
        texts: Vec<String>,
        inks: Vec<Color32>,
        circles: usize,
        vertices: usize,
    }

    impl Stage {
        fn new(width: f32) -> Self {
            Self {
                ctx: Context::default(),
                curves: Curves::default(),
                time: 1.0,
                width,
            }
        }

        fn view(&mut self, view: View) {
            self.curves.options.view = view;
        }

        /// Fails if anything would reach the screen without a proper place.
        fn show(&mut self, runs: &[(&str, &Run)], events: Vec<Event>) -> Painted {
            self.time += 1.0 / 60.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 1600.0))),
                time: Some(self.time),
                events,
                ..RawInput::default()
            };
            let (curves, width) = (&mut self.curves, self.width);
            let mut area = Rect::NOTHING;
            let output = self.ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(width);
                    area = curves.show(ui, runs, Timing::Present, 1);
                });
            });
            let texts = output.shapes.iter().filter_map(|clipped| {
                if let Shape::Text(text) = &clipped.shape {
                    Some(text.galley.text().to_owned())
                } else {
                    None
                }
            });
            let texts = texts.collect();
            let mut inks = Vec::new();
            for clipped in &output.shapes {
                // Debug builds of egui mark uneven layouts with a text of their own.
                if let Shape::Text(text) = &clipped.shape
                    && text.galley.text() != "Unaligned"
                {
                    let sections = text.galley.job.sections.iter();
                    inks.extend(sections.map(|section| section.format.color));
                }
            }
            let is_circle =
                |clipped: &&egui::epaint::ClippedShape| matches!(clipped.shape, Shape::Circle(_));
            let circles = output.shapes.iter().filter(is_circle).count();
            let mut vertices = 0;
            for clipped in self.ctx.tessellate(output.shapes, output.pixels_per_point) {
                if let Primitive::Mesh(mesh) = clipped.primitive {
                    vertices += mesh.vertices.len();
                    let is_placed = mesh.vertices.iter().all(|v| v.pos.is_finite());
                    assert!(is_placed, "a vertex without a place at width {width}");
                }
            }
            Painted {
                area,
                texts,
                inks,
                circles,
                vertices,
            }
        }
    }

    fn moved(position: Pos2) -> Event {
        Event::PointerMoved(position)
    }

    fn button(position: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn any_runs_paint_in_every_view_at_any_width() {
        let empty = Run::default();
        let single = run(&[16.0]);
        let level = run(&[16.67; 40]);
        let normal = run(&jittered(3000));
        let mut broken = run(&jittered(40));
        broken.frames[3].present_ms = None;
        broken.frames[4].present_ms = Some(f64::NAN);
        broken.frames[5].time_s = f64::INFINITY;
        broken.frames[6].time_s = 900.0;
        broken.frames[7].present_ms = Some(1e-6);
        broken.frames[8].present_ms = Some(86_400_000.0);
        let lists: [Vec<(&str, &Run)>; 5] = [
            vec![],
            vec![("empty", &empty)],
            vec![("single", &single)],
            vec![("broken", &broken), ("empty", &empty)],
            vec![
                ("normal", &normal),
                ("level", &level),
                ("single", &single),
                (
                    "a name that is much too long for any legend, \nwith a new line",
                    &normal,
                ),
            ],
        ];
        for runs in &lists {
            for view in View::ALL {
                for width in [1.0, 90.0, 660.0, 1040.0] {
                    let mut stage = Stage::new(width);
                    stage.view(view);
                    stage.curves.options.aligning = true;
                    let area = stage.show(runs, vec![]).area;
                    assert_eq!(area == Rect::NOTHING, runs.is_empty());
                    if !runs.is_empty() {
                        for share in [0.0, 0.4, 1.0] {
                            let x = area.left() + share * area.width();
                            stage.show(runs, vec![moved(pos2(x, area.center().y))]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn many_long_runs_stay_cheap_to_paint() {
        let long = run(&jittered(30_000));
        let names: Vec<String> = (0..32).map(|index| format!("run {index}")).collect();
        let runs: Vec<(&str, &Run)> = names.iter().map(|name| (name.as_str(), &long)).collect();
        let mut stage = Stage::new(1040.0);
        for view in View::ALL {
            stage.view(view);
            // It takes a few passes to prepare them.
            for _ in 0..5 {
                stage.show(&runs, vec![]);
            }
            let is_ready = |track: &Track| track.series.is_some();
            assert!(stage.curves.tracks.iter().all(is_ready));
            let scene = stage.curves.scene.as_ref().unwrap();
            assert_eq!(scene.curves.len(), 32);
            let marks: usize = scene.curves.iter().map(|curve| curve.marks.len()).sum();
            assert!(marks <= MAX_COLUMNS + 2 * 32, "{view:?}: {marks} marks");
            let painted = stage.show(&runs, vec![]);
            assert!(painted.vertices < 400_000, "{} vertices", painted.vertices);
        }
    }

    #[test]
    fn the_readout_lists_the_runs_under_the_pointer() {
        let (fast, slow) = (run(&[10.0; 3000]), run(&[20.0; 1500]));
        let runs = [("fast", &fast), ("slow", &slow)];
        let mut stage = Stage::new(900.0);
        let expected = [
            (View::LShape, ["10.00 ms", "20.00 ms"]),
            (View::FrameTime, ["10.00 ms", "20.00 ms"]),
            (View::Fps, ["100.0 fps", "50.0 fps"]),
            (View::Trend, ["100.0 fps", "50.0 fps"]),
        ];
        for (view, values) in expected {
            stage.view(view);
            let area = stage.show(&runs, vec![]).area;
            let painted = stage.show(&runs, vec![moved(area.center())]);
            for value in values {
                let is_listed = painted.texts.iter().any(|text| text == value);
                assert!(is_listed, "{view:?} without {value}: {:?}", painted.texts);
            }
        }
        // A hidden run is not listed, and the pointer beside the plot asks for nothing.
        stage.curves.tracks[1].hidden = true;
        let area = stage.show(&runs, vec![]).area;
        let painted = stage.show(&runs, vec![moved(area.center())]);
        assert!(painted.texts.iter().any(|text| text == "100.0 fps"));
        assert!(!painted.texts.iter().any(|text| text == "50.0 fps"));
        stage.show(&runs, vec![moved(pos2(1300.0, 1500.0))]);
        let painted = stage.show(&runs, vec![]);
        assert!(!painted.texts.iter().any(|text| text == "100.0 fps"));
    }

    /// The contrast of two colors, as WCAG defines it.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |color: Color32| {
            let color = Rgba::from(color);
            0.2126 * color.r() + 0.7152 * color.g() + 0.0722 * color.b()
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn runs_and_texts_stand_out_in_both_themes() {
        let (fast, slow) = (run(&[10.0; 3000]), run(&[20.0; 1500]));
        let runs = [("fast", &fast), ("slow", &slow)];
        let mut stage = Stage::new(900.0);
        // There and back, since the curves and the layouts of the texts are kept.
        for theme in [Theme::Dark, Theme::Light, Theme::Dark] {
            stage.ctx.set_theme(theme);
            let painter = stage.ctx.debug_painter();
            let pal = for_painter(&painter);
            for slot in 0..COLORS {
                let ink = Look::of(slot, &painter).color;
                let ratio = contrast(ink, pal.panel);
                assert!(ratio >= 3.5, "{theme:?}: {ratio} for run {slot}");
                // The first series uses neutral ink. Keep the unmarked
                // comparison lines distinct from it, even in grayscale.
                if slot > 0 {
                    assert!(contrast(ink, pal.trace) >= 1.5, "{theme:?}: run {slot}");
                }
            }

            let area = stage.show(&runs, vec![]).area;
            let painted = stage.show(&runs, vec![moved(area.center())]);
            assert!(painted.texts.iter().any(|text| text == "10.00 ms"));
            // The options bring their own ink.
            let inks = [pal.text, pal.muted, Color32::PLACEHOLDER];
            let is_known = painted.inks.iter().all(|ink| inks.contains(ink));
            assert!(is_known, "{theme:?}: {:?}", painted.inks);
        }
    }

    #[test]
    fn frames_get_dots_only_where_they_have_room() {
        let (short, long) = (run(&[10.0; 100]), run(&[10.0; 6001]));
        let runs = [("short", &short), ("long", &long)];
        let mut stage = Stage::new(900.0);
        stage.view(View::FrameTime);
        // All frames of the short run lie within a few points.
        assert_eq!(stage.show(&runs, vec![]).circles, 0);
        stage.curves.zoom[0] = Some((0.0, 0.5));
        assert!(stage.show(&runs, vec![]).circles >= 100);
    }

    #[test]
    fn a_drag_zooms_in_and_a_double_click_shows_everything_again() {
        let run = run(&[10.0; 6001]);
        let runs = [("run", &run)];
        let mut stage = Stage::new(900.0);
        stage.view(View::FrameTime);
        let area = stage.show(&runs, vec![]).area;
        let at = |share: f32| pos2(area.left() + share * area.width(), area.center().y);
        stage.show(&runs, vec![moved(at(0.25))]);
        stage.show(&runs, vec![button(at(0.25), true)]);
        stage.show(&runs, vec![moved(at(0.4))]);
        stage.show(&runs, vec![moved(at(0.5))]);
        assert_eq!(stage.curves.zoom, [None, None]);
        stage.show(&runs, vec![button(at(0.5), false)]);
        let (from, to) = stage.curves.zoom[0].expect("a zoom");
        assert!(
            (from - 15.0).abs() < 0.2 && (to - 30.0).abs() < 0.2,
            "{from} to {to}"
        );

        // Far enough from the drag in time to count as clicks of their own.
        stage.time += 5.0;
        for pressed in [true, false, true, false] {
            assert!(stage.curves.zoom[0].is_some());
            stage.show(&runs, vec![button(at(0.5), pressed)]);
        }
        assert_eq!(stage.curves.zoom, [None, None]);
    }

    #[test]
    fn the_wheel_with_ctrl_zooms_around_the_pointer() {
        let run = run(&[10.0; 6001]);
        let runs = [("run", &run)];
        let mut stage = Stage::new(900.0);
        stage.view(View::Trend);
        let area = stage.show(&runs, vec![]).area;
        let quarter = pos2(area.left() + 0.25 * area.width(), area.center().y);
        stage.show(&runs, vec![moved(quarter)]);
        stage.show(&runs, vec![Event::Zoom(2.0)]);
        let (from, to) = stage.curves.zoom[0].expect("a zoom");
        // Of 60 s, 30 are left, and the moment at 15 s stays a quarter from the left.
        assert!((to - from - 30.0).abs() < 0.1, "{from} to {to}");
        assert!((from - 7.5).abs() < 0.2, "{from} to {to}");
        stage.show(&runs, vec![Event::Zoom(0.1)]);
        assert_eq!(stage.curves.zoom[0], None);
    }
}
