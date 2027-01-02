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
//! fastest to the slowest of them, so that a spike of a single frame is never lost. The moving
//! average is indexed once more for the length of its window, so that no drop of it is lost either.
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
use std::ops::Range;

use super::{Desktop, Language, note, report::fingerprint, wrap};
use crate::{
    desktop::ui::*,
    plots::{self, Chart, Gesture},
};
use gpui::{
    App, Bounds, Context, Div, HitboxBehavior, Hsla, Pixels, Window, canvas, fill, point,
    prelude::*, size,
};
use std::{
    cell::{Cell, Ref, RefCell},
    rc::Rc,
};

const COLORS: usize = 8;

/// A symbol distinguishes runs that share an ink after the first eight.
fn symbol(slot: usize) -> &'static str {
    ["●", "■", "◆", "✚"][(slot / COLORS) % 4]
}

fn color(slot: usize, p: Palette) -> Hsla {
    // All of them stand out from the accent without their hue as well, unlike the gold of the page.
    let extras = if p.bg.l < p.text.l {
        [0xf5b54a, 0xff6ec7, 0x1fd2c7, 0x3d86ff, 0xe8703a, 0xa4cd52]
    } else {
        [0x805000, 0xd844ca, 0x563296, 0x1e4af6, 0xae2800, 0x1c985e]
    };
    match slot % COLORS {
        0 => p.accent,
        1 => p.blue,
        index => gpui::rgb(extras[index - 2]).into(),
    }
}
/// The most columns that all curves of a plot have together. A screen shows no more, and each of
/// them is painted anew in every pass.
const MAX_COLUMNS: usize = 16_000;

/// How many frames one pass prepares before it lets the window respond again.
const FRAMES_PER_PASS: usize = 250_000;

/// The most runs a readout lists.
const READOUT_ROWS: usize = 12;

/// How far a run can be moved along the time axis.
const MAX_OFFSET_S: f64 = 3600.0;

/// The lowest and the highest of some values.
type Span = (f64, f64);

/// No values at all. Widening it by one makes that one both ends.
const NOTHING: Span = (f64::INFINITY, f64::NEG_INFINITY);

fn widened(a: Span, b: Span) -> Span {
    (a.0.min(b.0), a.1.max(b.1))
}

/// What the user chose, and the runs as they are drawn. Keep it as long as the page exists.
#[derive(Default, Clone)]
pub struct Curves {
    options: Options,
    tracks: Vec<Track>,
    /// The revision, the timing and the number of the runs in `tracks`.
    source: Option<(u64, Timing, usize)>,
    /// The visible part of the time axis and of the percentile axis, None for all of it.
    zoom: [Option<Span>; 2],
    gesture: Gesture,
    focus: Rc<Cell<Option<usize>>>,
    /// The run that was clicked last in the legend, and which runs were hidden before.
    last_click: Option<(usize, Vec<bool>)>,
    scene: Rc<RefCell<Option<Scene>>>,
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
                "Frames divided by the time they took, in a window that moves along the run. Where \
                 the rate changes within a pixel, the band reaches from the lowest to the highest."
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
#[derive(Clone)]
struct Track {
    name: String,
    /// The [`fingerprint`] of the recording. Several captures of a game can have one name.
    recording: u64,
    /// The place in the palette. A run keeps it while others come and go.
    slot: usize,
    hidden: bool,
    offset_s: f64,
    /// None until the run is prepared.
    series: Option<Rc<Series>>,
}

impl Track {
    /// The data to draw, unless the run is hidden, has none or is not prepared yet.
    fn shown(&self) -> Option<&Series> {
        let series = self.series.as_deref()?;
        (!self.hidden && !series.samples.is_empty()).then_some(series)
    }

    fn is_empty(&self) -> bool {
        self.series.as_ref().is_some_and(|s| s.samples.is_empty())
    }

    /// The second line of the tooltip in the legend.
    fn facts(&self, lang: Language) -> String {
        let Some(series) = &self.series else {
            return lang.text("Not prepared yet").to_owned();
        };
        let Some((first, last)) = series.extent() else {
            return lang.text("No intervals in this timing mode.").to_owned();
        };
        let frames = number(series.samples.len() as f64, 0);
        let length = last - first;
        lang.message(
            "{} frames, {}",
            [frames, time_text(length, clock(length), 1)],
        )
    }
}

/// The tracks for a new list of names and recordings. A recording that was there before keeps what
/// the user set and its color, wherever it is in the list and whatever its name is now. The others
/// take the first colors that are free.
fn adopt<'a>(
    mut previous: Vec<Track>,
    runs: impl IntoIterator<Item = (&'a str, u64)>,
) -> Vec<Track> {
    let runs: Vec<(&str, u64)> = runs.into_iter().collect();
    let mut known: Vec<Option<Track>> = runs.iter().map(|_| None).collect();
    // A recording can be in the list twice. Then the names tell which one is meant.
    for same_name in [true, false] {
        for (found, &(name, recording)) in known.iter_mut().zip(&runs) {
            if found.is_none() {
                let is_it = |track: &Track| {
                    track.recording == recording && (!same_name || track.name == name)
                };
                let index = previous.iter().position(is_it);
                *found = index.map(|index| previous.remove(index));
            }
        }
    }

    let mut slots: Vec<usize> = known.iter().flatten().map(|track| track.slot).collect();
    let mut tracks = Vec::with_capacity(runs.len());
    for (known, (name, recording)) in known.into_iter().zip(runs) {
        let (slot, hidden, offset_s) = known.map_or_else(
            || {
                let free = (0..slots.len()).find(|slot| !slots.contains(slot));
                let slot = free.unwrap_or(slots.len());
                slots.push(slot);
                (slot, false, 0.0)
            },
            |track| (track.slot, track.hidden, track.offset_s),
        );
        tracks.push(Track {
            name: name.to_owned(),
            recording,
            slot,
            hidden,
            offset_s,
            series: None,
        });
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
    /// Seconds since the first frame of the run, and the length of the interval in ms, by row. In
    /// order of time.
    samples: Vec<Span>,
    /// When each interval ends, in seconds. Its row can have the time of its start.
    ends: Vec<f64>,
    /// How many ms the samples before each one took. One more entry holds the sum of all.
    elapsed: Vec<f64>,
    /// The intervals from the shortest to the longest.
    sorted: Vec<f64>,
    extremes: Extremes,
    /// The samples that come after a hole in the recording.
    gaps: Vec<usize>,
    /// The turns of the moving average for the window that was in use last.
    turns: RefCell<Option<Turns>>,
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
        let mut ends = Vec::with_capacity(samples.len());
        let mut gaps = Vec::new();
        for (index, placed) in analysis::place(&samples).enumerate() {
            ends.push(placed.end_s);
            if placed.after_hole {
                gaps.push(index);
            }
        }
        Self {
            extremes: Extremes::new(&samples),
            samples,
            ends,
            elapsed,
            sorted,
            gaps,
            turns: RefCell::default(),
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

    /// The samples within reach of a time, or the closest one if there are none and the line goes
    /// through there.
    fn near(&self, time_s: f64, reach_s: f64) -> Option<Range<usize>> {
        let within = between(&self.samples, time_s - reach_s, time_s + reach_s);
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
        let inside = between(&self.samples, range.0, range.1);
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

    /// The moving average of a range, once per column and at both ends of the run, each time with
    /// the lowest and the highest one around there.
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

        let turns = self.turns(window_s);
        let mut marks = Vec::with_capacity(columns + 2);
        let mut holes_before = None;
        for time_s in times {
            let around = between(
                &turns.points,
                time_s - 0.5 * width_s,
                time_s + 0.5 * width_s,
            );
            let average = self.rolling_fps(time_s, window_s);
            // In a hole, the closest time that has an average stands for the column.
            let place = average.map(|fps| (time_s, fps));
            let Some((x, value)) = place.or_else(|| turns.closest(&around, time_s)) else {
                continue;
            };
            let (low, high) = widened((value, value), turns.range(&around));
            let holes = self.holes_until(x);
            marks.push(Mark {
                x,
                low,
                value,
                high,
                weight: 1.0,
                joined: holes_before == Some(holes),
            });
            holes_before = Some(holes);
        }
        marks
    }

    /// How many holes of the recording lie before a time.
    fn holes_until(&self, time_s: f64) -> usize {
        let next = self.ends.partition_point(|end_s| *end_s < time_s);
        self.gaps.partition_point(|gap| *gap <= next)
    }

    /// The turns for a window of this length. They stay until another one is asked for.
    fn turns(&self, window_s: f64) -> Ref<'_, Turns> {
        let is_other = |turns: &Turns| turns.window_s != window_s;
        if self.turns.borrow().as_ref().is_none_or(is_other) {
            self.turns.replace(Some(self.find_turns(window_s)));
        }
        Ref::map(self.turns.borrow(), |turns| {
            turns.as_ref().expect("they were found above")
        })
    }

    /// One walk along the run.
    fn find_turns(&self, window_s: f64) -> Turns {
        let (first_s, last_s) = self.extent().unwrap_or(NOTHING);
        // A frame begins where the one before it ends, except for the first one and those that
        // come after a hole.
        let firsts = std::iter::once(0).chain(self.gaps.iter().copied());
        let begins = firsts.filter_map(|index| {
            let end_s = self.ends.get(index)?;
            Some(end_s - self.samples[index].1 / 1000.0)
        });
        let edges = self.ends.iter().copied().chain(begins);
        let mut times: Vec<f64> = [0.5 * window_s, -0.5 * window_s]
            .into_iter()
            .flat_map(|by_s| edges.clone().map(move |edge_s| edge_s + by_s))
            .filter(|time_s| (first_s..=last_s).contains(time_s))
            .collect();
        // Two long stretches are in order already, and this only merges them.
        times.sort_by(f64::total_cmp);
        let mut done = [0; 3];
        let average = |time_s: f64| {
            for (done, place_s) in done.iter_mut().zip(places(time_s, window_s)) {
                while *done < self.ends.len() && self.ends[*done] < place_s {
                    *done += 1;
                }
            }
            Some((time_s, self.average(time_s, window_s, done)?))
        };
        let points: Vec<Span> = times.into_iter().filter_map(average).collect();
        Turns {
            window_s,
            extremes: Extremes::new(&points),
            points,
        }
    }

    /// The lowest moving average at a turn between two times, infinite if there is none.
    fn lowest(&self, window_s: f64, from_s: f64, to_s: f64) -> f64 {
        let turns = self.turns(window_s);
        turns.range(&between(&turns.points, from_s, to_s)).0
    }

    /// The average FPS in a window around a time. None outside of the run and in its holes.
    ///
    /// Frames that reach into the window count with the part inside. So a pause that is longer than
    /// the window has the low rate it deserves instead of none.
    fn rolling_fps(&self, time_s: f64, window_s: f64) -> Option<f64> {
        let done = places(time_s, window_s)
            .map(|place_s| self.ends.partition_point(|end_s| *end_s < place_s));
        self.average(time_s, window_s, done)
    }

    /// [`Self::rolling_fps`] from the number of frames that are done at each of its [`places`].
    fn average(&self, time_s: f64, window_s: f64, done: [usize; 3]) -> Option<f64> {
        let (first_s, last_s) = self.extent()?;
        let [begin_s, _, end_s] = places(time_s, window_s);
        if time_s < first_s || time_s > last_s || self.is_missing(time_s, done[1]) {
            return None;
        }
        let (frames_before, ms_before) = self.progress(begin_s, done[0]);
        let (frames, ms) = self.progress(end_s, done[2]);
        let took_ms = ms - ms_before;
        (took_ms > 1e-6).then(|| 1000.0 * (frames - frames_before) / took_ms)
    }

    /// Whether a time before the end of the next interval lies in a hole of the recording.
    fn is_missing(&self, time_s: f64, next: usize) -> bool {
        !self.follows(next) && time_s < self.ends[next] - self.samples[next].1 / 1000.0
    }

    /// How many frames were done by a time and how many ms they took. The one under way after the
    /// first `done` counts with the part that has passed.
    fn progress(&self, time_s: f64, done: usize) -> (f64, f64) {
        let Some(&(_, ms)) = self.samples.get(done) else {
            return (done as f64, self.elapsed[done]);
        };
        let passed_ms = (ms - 1000.0 * (self.ends[done] - time_s)).max(0.0);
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

/// Where a window around a time begins, the time itself and where the window ends.
fn places(time_s: f64, window_s: f64) -> [f64; 3] {
    [time_s - 0.5 * window_s, time_s, time_s + 0.5 * window_s]
}

/// The samples between two times, both included. They have to be in order of time.
fn between(samples: &[Span], from_s: f64, to_s: f64) -> Range<usize> {
    let first = samples.partition_point(|sample| sample.0 < from_s);
    let end = samples.partition_point(|sample| sample.0 <= to_s);
    first..end.max(first)
}

/// The times at which a moving average can turn, with its value there.
///
/// These are the times at which an edge of the window meets that of a frame. Between two of them
/// the average only rises or only falls, so it never leaves the values they have.
struct Turns {
    window_s: f64,
    points: Vec<Span>,
    extremes: Extremes,
}

impl Turns {
    /// The lowest and the highest of some turns.
    fn range(&self, around: &Range<usize>) -> Span {
        self.extremes.of(&self.points, around)
    }

    /// The closest of some turns to a time.
    fn closest(&self, around: &Range<usize>, time_s: f64) -> Option<Span> {
        let around = &self.points[around.clone()];
        let next = around.partition_point(|turn| turn.0 < time_s);
        let sides = [next.checked_sub(1), Some(next)].into_iter().flatten();
        let sides = sides.filter_map(|index| around.get(index).copied());
        sides.min_by(|a, b| (a.0 - time_s).abs().total_cmp(&(b.0 - time_s).abs()))
    }
}

/// Finds the lowest and the highest value of any stretch of samples without going through it.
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
    /// The slowest frame where several share the place, or the lowest average where it changes
    /// within the place.
    slowest: Option<f64>,
}

/// Which readings a list with room for `most` of them shows, and which one is the closest to
/// `level`. With too many, those around the closest count.
fn listed(readings: &[Reading], level: f64, most: usize) -> Option<(Range<usize>, usize)> {
    let distance = |index: &usize| (readings[*index].value - level).abs();
    let closest = (0..readings.len()).min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
    let first = closest
        .saturating_sub(most / 2)
        .min(readings.len().saturating_sub(most));
    Some((first..readings.len().min(first + most), closest))
}

impl Curves {
    /// Takes over the runs and prepares some of them. Returns whether all are ready.
    fn prepare(&mut self, runs: &[(&str, &Run)], timing: Timing, revision: u64) -> bool {
        let source = (revision, timing, runs.len());
        if self.source != Some(source) {
            self.source = Some(source);
            let names = runs.iter().map(|(name, run)| (*name, fingerprint(run)));
            self.tracks = adopt(std::mem::take(&mut self.tracks), names);
            self.last_click = None;
            self.scene = Default::default();
            self.gesture = Default::default();
            self.focus.set(None);
        }
        let mut frames = 0;
        for (track, (_, run)) in self.tracks.iter_mut().zip(runs) {
            if track.series.is_none() && frames < FRAMES_PER_PASS {
                frames += run.frames.len();
                track.series = Some(Rc::new(Series::new(run, timing)));
            }
        }
        self.tracks.iter().all(|track| track.series.is_some())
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

    /// Computes the curves again if anything that they depend on has changed.
    fn refresh(&self, across: Span, width: f32) {
        let options = self.options;
        let state = |track: &Track| (track.hidden, track.offset_s, track.series.is_some());
        let key = Key {
            options,
            across,
            width: width.round() as usize,
            tracks: self.tracks.iter().map(state).collect(),
        };
        if self
            .scene
            .borrow()
            .as_ref()
            .is_some_and(|scene| scene.key == key)
        {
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
                let mut marks = match options.view {
                    // A smooth curve needs no more than every other column.
                    View::LShape => {
                        return Some((index, series.percentiles(unit, across, columns / 2)));
                    }
                    View::Trend => series.trend(options.window_s, range, columns),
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
        *self.scene.borrow_mut() = Some(Scene {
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
                View::Trend => {
                    let window_s = options.window_s;
                    let fps = series.rolling_fps(time_s, window_s)?;
                    let is_coarse = 2.0 * reach > window_s;
                    let lowest = || series.lowest(window_s, time_s - reach, time_s + reach);
                    (x, fps, is_coarse.then(|| lowest().min(fps)))
                }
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

    fn zoom(&mut self, range: Option<Span>) {
        let view = self.options.view;
        let whole = self.whole();
        self.zoom[view.axis()] = range
            .map(|r| confined(r, whole, view.closest()))
            .filter(|(a, b)| b - a < 0.999 * (whole.1 - whole.0));
    }

    fn scroll(&mut self, fixed: f64, factor: f64, shift: f64) {
        let (from, to) = self.visible(self.whole());
        let length = (to - from) / factor.clamp(0.01, 100.);
        let start = fixed - (fixed - from) / (to - from) * length - shift * (to - from);
        self.zoom(Some((start, start + length)));
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        hovered: bool,
        lang: Language,
        w: &mut Window,
        cx: &mut App,
    ) {
        let p = colors(cx);
        let view = self.options.view;
        let unit = self.options.unit();
        let across = self.visible(self.whole());
        let width = (f32::from(bounds.size.width) - 102.).max(1.);
        self.refresh(across, width * w.scale_factor());
        let cache = self.scene.borrow();
        let Some(scene) = cache.as_ref() else { return };
        let Some(chart) = Chart::new(bounds, across, scene.values) else {
            return;
        };
        if scene.curves.is_empty() {
            self.gesture.clear();
            plots::bubble(
                chart.rect,
                chart.rect.center(),
                lang.text(self.reason()).into(),
                p,
                w,
                cx,
            );
            return;
        }
        chart.grid(unit.label(), p, w, cx);
        let mut used = Vec::<f32>::new();
        if view == View::LShape {
            for x in landmarks(across) {
                let pos = chart.x.position(x);
                if used.iter().all(|other| (other - pos).abs() > 60.) {
                    chart.tick(x, percentile_text(x, unit), p, w, cx);
                    used.push(pos);
                }
            }
        } else {
            let step = time_step(across.1 - across.0, f64::from(width / 95.).max(1.));
            for x in multiples(across, step) {
                chart.tick(x, time_text(x, clock(across.1), decimals(step)), p, w, cx);
            }
        }
        let focus = self
            .focus
            .get()
            .filter(|&i| self.tracks.get(i).is_some_and(|t| t.shown().is_some()));
        for curve in &scene.curves {
            let track = &self.tracks[curve.track];
            let color = color(track.slot, p);
            let color = if focus.is_some_and(|i| i != curve.track) {
                color.opacity(0.18)
            } else {
                color
            };
            paint_curve(chart, curve, scene.values, track.slot, color, w);
        }
        if scene.is_cut {
            plots::bubble(
                chart.rect,
                point(
                    if unit == Unit::Ms {
                        chart.rect.left()
                    } else {
                        chart.rect.right()
                    },
                    chart.rect.top(),
                ),
                "Peaks clipped  ·  Use Full scale".into(),
                p,
                w,
                cx,
            );
        }
        self.gesture.paint(chart, w, p.blue);
        let mouse = w.mouse_position();
        if let Some((a, b)) = self.gesture.selection(mouse.x) {
            let text = if view == View::LShape {
                format!(
                    "{} – {}",
                    percentile_text(a, unit),
                    percentile_text(b, unit)
                )
            } else {
                format!(
                    "{} – {}   ·   {:.3} s",
                    time_text(a, clock(across.1), 3),
                    time_text(b, clock(across.1), 3),
                    b - a
                )
            };
            plots::bubble(
                chart.rect,
                point(
                    gpui::px(chart.x.position((a + b) * 0.5)),
                    chart.rect.bottom(),
                ),
                text,
                p,
                w,
                cx,
            );
        } else if hovered && chart.rect.contains(&mouse) {
            let x = if view == View::LShape {
                snapped(chart, across, mouse.x)
            } else {
                chart.x.value(mouse.x.into())
            };
            let reach = (across.1 - across.0) / f64::from(width) * 1.5;
            let rows = self.readings(x, reach);
            // The title and the rows are bubbles of 26 px, one below the other.
            let room = ((chart.rect.size.height - gpui::px(4.)) / gpui::px(27.)) as usize;
            let most = room.saturating_sub(1).clamp(1, READOUT_ROWS);
            let Some((visible, closest)) = listed(&rows, chart.y.value(mouse.y.into()), most)
            else {
                return;
            };
            let place = gpui::px(chart.x.position(x));
            w.paint_quad(fill(
                Bounds::new(
                    point(place, chart.rect.top()),
                    size(gpui::px(1.), chart.rect.size.height),
                ),
                p.muted.opacity(0.65),
            ));
            let mut title = if view == View::LShape {
                percentile_title(x, unit, lang)
            } else {
                time_text(x, clock(across.1), 3)
            };
            if rows.len() > visible.len() {
                title += &lang.message(
                    "  ·  {} of {} runs",
                    [visible.len().to_string(), rows.len().to_string()],
                );
            }
            let right = place < chart.rect.center().x;
            let left = if right {
                place + gpui::px(12.)
            } else {
                chart.rect.left()
            };
            let limit = if right {
                chart.rect.right()
            } else {
                place - gpui::px(12.)
            };
            let area = Bounds::from_corners(
                point(left, chart.rect.top()),
                point(limit, chart.rect.bottom()),
            );
            let row_at =
                |i: usize| point(area.center().x, area.top() + gpui::px(37. + i as f32 * 27.));
            plots::bubble(area, row_at(0), title, p, w, cx);
            for (i, index) in visible.enumerate() {
                let reading = &rows[index];
                let track = &self.tracks[reading.track];
                let ink = color(track.slot, p);
                let marker = chart.at(reading.x, reading.value.min(scene.values.1));
                w.paint_quad(
                    fill(
                        Bounds::new(
                            marker - point(gpui::px(3.), gpui::px(3.)),
                            size(gpui::px(6.), gpui::px(6.)),
                        ),
                        ink,
                    )
                    .corner_radii(gpui::px(3.)),
                );
                let name = super::shorten(&track.name.replace("  ", " "), 9, 23);
                let mut text = format!(
                    "{}  {name}   ·   {}",
                    reading.track + 1,
                    unit.text(reading.value)
                );
                if let Some(slowest) = reading.slowest {
                    text += &lang.message("   ·   slowest {}", [unit.text(slowest)]);
                }
                // The run at the pointer has an edge in its color.
                let border = if index == closest { ink } else { p.border };
                plots::bubble(area, row_at(i + 1), text, Palette { border, ..p }, w, cx);
            }
        }
    }
}

/// The depth at the pointer, or that of a label a few pixels beside it. Nobody hits P99 exactly.
fn snapped(chart: Chart, across: Span, pointer: Pixels) -> f64 {
    let pointer = f32::from(pointer);
    let is_close = |depth: &f64| (chart.x.position(*depth) - pointer).abs() <= 5.0;
    let label = landmarks(across).find(is_close);
    label.unwrap_or_else(|| chart.x.value(pointer))
}

fn crossing(a: Mark, b: Mark, limit: f64) -> Option<f64> {
    if (a.value > limit) == (b.value > limit) {
        return None;
    }
    let fraction = (limit - a.value) / (b.value - a.value);
    Some(a.x + (b.x - a.x) * fraction)
}

/// Keep the line broken at each gap. All extremes are retained in the band,
/// even when a single very slow frame shares its pixel with many neighbours.
fn paint_curve(
    chart: Chart,
    curve: &Curve,
    values: Span,
    slot: usize,
    color: Hsla,
    w: &mut Window,
) {
    let band = curve.has_band();
    let mut points = Vec::new();
    let dots = f32::from(chart.rect.size.width) > curve.marks.len() as f32 * 8.;
    let every = (curve.marks.len() / 12).max(1);
    let mut marker_x = chart.rect.left() - gpui::px(12.);
    for (index, mark) in curve.marks.iter().enumerate() {
        if !mark.joined && !points.is_empty() {
            plots::trace(&points, color, w);
            points.clear();
        }
        let pt = chart.at(mark.x, mark.value.clamp(values.0, values.1));
        if band && mark.high > mark.low && mark.low < values.1 {
            let top = chart.at(mark.x, mark.high.min(values.1));
            let bottom = chart.at(mark.x, mark.low.min(values.1));
            // The line on top hides a band that is no higher than itself.
            if bottom.y - top.y > gpui::px(1.6) {
                w.paint_quad(fill(
                    Bounds::new(top, size(gpui::px(1.6), bottom.y - top.y)),
                    color.opacity(0.4),
                ));
            }
        }
        if mark.high > values.1 && pt.x - marker_x >= gpui::px(12.) {
            marker_x = pt.x;
            let top = point(pt.x, chart.rect.top());
            plots::trace(
                &[
                    top + point(gpui::px(-3.), gpui::px(4.)),
                    top,
                    top + point(gpui::px(3.), gpui::px(4.)),
                ],
                color,
                w,
            );
        }
        // A clipped plateau would look like a measured value. End each
        // segment where it crosses the limit, resuming only on re-entry.
        if index > 0
            && mark.joined
            && let Some(x) = crossing(curve.marks[index - 1], *mark, values.1)
        {
            points.push(chart.at(x, values.1));
        }
        if mark.value > values.1 {
            plots::trace(&points, color, w);
            points.clear();
            continue;
        }
        if dots || (slot >= COLORS && index % every == 0) {
            let square = |x: f32, y: f32, width: f32, height: f32| {
                fill(
                    Bounds::new(
                        pt - point(gpui::px(x), gpui::px(y)),
                        size(gpui::px(width), gpui::px(height)),
                    ),
                    color,
                )
            };
            match symbol(slot) {
                "●" => plots::trace(&[pt], color, w),
                "■" => w.paint_quad(square(2.5, 2.5, 5., 5.)),
                "◆" => {
                    plots::trace(
                        &[
                            pt - point(gpui::px(0.), gpui::px(3.)),
                            pt + point(gpui::px(3.), gpui::px(0.)),
                            pt + point(gpui::px(0.), gpui::px(3.)),
                            pt - point(gpui::px(3.), gpui::px(0.)),
                            pt - point(gpui::px(0.), gpui::px(3.)),
                        ],
                        color,
                        w,
                    );
                }
                _ => {
                    w.paint_quad(square(3., 1., 6., 2.));
                    w.paint_quad(square(1., 3., 2., 6.));
                }
            }
        }
        points.push(pt);
    }
    plots::trace(&points, color, w);
}

pub(super) fn show(
    state: &mut Curves,
    runs: &[(&str, &Run)],
    timing: Timing,
    revision: u64,
    lang: Language,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let ready = state.prepare(runs, timing, revision);
    if !ready {
        cx.notify();
    }
    if state.tracks.is_empty() {
        return note(lang.text("No runs to compare."), p);
    }
    let opts = state.options;
    let mut controls = wrap();
    for view in View::ALL {
        controls = controls.child(button(
            view.label(),
            lang.text(view.label()),
            view == opts.view,
            true,
            cx,
            move |s| {
                s.charts.curves.options.view = view;
                s.charts.curves.gesture = Default::default();
            },
        ));
    }
    if opts.view == View::LShape {
        for unit in [Unit::Ms, Unit::Fps] {
            controls = controls.child(button(
                unit.label(),
                lang.text(match unit {
                    Unit::Ms => "Show as ms",
                    Unit::Fps => "Show as FPS",
                }),
                unit == opts.percentile_unit,
                true,
                cx,
                move |s| s.charts.curves.options.percentile_unit = unit,
            ));
        }
    } else {
        controls = controls.child(button(
            "offsets",
            lang.text("Offsets"),
            opts.aligning,
            true,
            cx,
            |s| {
                let opts = &mut s.charts.curves.options;
                opts.aligning = !opts.aligning;
            },
        ));
        if state.tracks.iter().any(|track| track.offset_s != 0.) {
            controls = controls.child(button(
                "reset-offsets",
                lang.text("Reset offsets"),
                false,
                true,
                cx,
                |s| {
                    for t in &mut s.charts.curves.tracks {
                        t.offset_s = 0.;
                    }
                },
            ));
        }
    }
    if opts.view == View::Trend {
        controls = controls.child(note(lang.text("Window (s)"), p)).child(
            crate::desktop::input::commit_field(
                "trend-window",
                opts.window_s.to_string(),
                (lang.text("Window (s)"), "0.1–30"),
                92.,
                cx,
                |s, value| {
                    if let Some(window) = s.typed_number(&value, 0.1..=30.) {
                        s.charts.curves.options.window_s = window;
                    }
                },
            ),
        );
    }
    controls = controls.child(
        button(
            "full-scale",
            lang.text("Full scale"),
            opts.full_scale,
            true,
            cx,
            |s| {
                let options = &mut s.charts.curves.options;
                options.full_scale = !options.full_scale;
            },
        )
        .tooltip(tip(lang.text(
            "Include every peak on the vertical axis, even the slowest frames.",
        ))),
    );
    if state.tracks.iter().any(|t| t.hidden) {
        controls = controls.child(button(
            "show-all-curves",
            lang.text("Show all runs"),
            false,
            true,
            cx,
            |s| {
                for t in &mut s.charts.curves.tracks {
                    t.hidden = false;
                }
            },
        ));
    }
    if state.zoom[opts.view.axis()].is_some() {
        controls = controls.child(button(
            "reset-zoom",
            lang.text("Reset zoom"),
            false,
            true,
            cx,
            |s| s.charts.curves.zoom(None),
        ));
    }
    let mut legend = wrap();
    for (index, track) in state.tracks.iter().enumerate() {
        let title = format!("{}  ·  {}", index + 1, track.name);
        let focus = state.focus.clone();
        let mut item = row().gap(px(7.)).min_w(px(250.)).flex_1().child(
            row()
                .id(("legend", index))
                .role(gpui::Role::Button)
                .aria_label(title.clone())
                .reachable(p)
                .cursor_pointer()
                .rounded(px(7.))
                .p(px(7.))
                .flex_1()
                .min_w(px(0.))
                .hover(move |h| h.bg(p.hover))
                .when(track.hidden, |r| r.opacity(0.55))
                .on_hover(move |over, w, _| {
                    if *over {
                        focus.set(Some(index));
                    } else if focus.get() == Some(index) {
                        focus.set(None);
                    }
                    w.refresh();
                })
                .on_click(cx.listener(move |s, e: &gpui::ClickEvent, _, cx| {
                    if s.charts.curves.tracks.len() > index {
                        let alone = e.modifiers().control;
                        s.charts.curves.click(index, e.click_count() == 2, alone);
                        cx.notify();
                    }
                }))
                .child(label(symbol(track.slot), 14., color(track.slot, p)))
                .child(
                    col()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(2.))
                        .child(label(title, 13., p.text))
                        .child(note(track.facts(lang), p)),
                )
                .children(focus::mark(cx)),
        );
        if opts.aligning && opts.view != View::LShape {
            item = item
                .child(crate::desktop::input::commit_field(
                    ("track-offset", index),
                    track.offset_s.to_string(),
                    (
                        lang.message("Offset of run {} (s)", [(index + 1).to_string()]),
                        "0",
                    ),
                    84.,
                    cx,
                    move |s, value| {
                        if let Some(offset) = s.typed_number(&value, -MAX_OFFSET_S..=MAX_OFFSET_S)
                            && let Some(t) = s.charts.curves.tracks.get_mut(index)
                        {
                            t.offset_s = offset;
                        }
                    },
                ))
                .child(note("s", p));
        }
        legend = legend.child(item);
    }
    let snapshot = state.clone();
    let wheel = state.gesture.clone();
    let chart = plots::brush("comparison-plot", &state.gesture, cx, |s, r| {
        s.charts.curves.zoom(r)
    })
    .on_scroll(cx.listener(move |s, event: &gpui::ScrollEvent, _, cx| {
        let Some(plot) = wheel.chart() else { return };
        let delta = event.delta.pixel_delta(px(26.), plot.rect.size);
        let sideways = delta.x.abs() > delta.y.abs();
        if !plot.rect.contains(&event.position) || (!event.modifiers.control && !sideways) {
            return;
        }
        let fixed = plot.x.value(event.position.x.into());
        let factor = if event.modifiers.control {
            (f64::from(f32::from(delta.y)) * 0.006).exp()
        } else {
            1.
        };
        let shift = if sideways {
            f64::from(delta.x / plot.rect.size.width)
        } else {
            0.
        };
        s.charts.curves.scroll(fixed, factor, shift);
        cx.stop_propagation();
        cx.notify();
    }))
    .child(plots::Fitted::new(
        398.,
        canvas(
            |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hit, w, cx| {
                snapshot.paint(bounds, hit.is_hovered(w), lang, w, cx);
            },
        )
        .size_full(),
    ));
    card(p).child(controls).child(note(lang.text(opts.view.description()),p)).child(chart)
    .child(note(lang.text("Drag or Ctrl + scroll to zoom. Double-click to reset. Click a run to hide it. Double-click or Ctrl + click to isolate it."),p))
    .child(legend)
}
/// A range of at least `least` within `whole`, around the middle of the given one.
fn confined((from, to): Span, whole: Span, least: f64) -> Span {
    let length = (to - from).max(least).min(whole.1 - whole.0);
    let start = 0.5 * (from + to - length);
    // Not `clamp`, which panics when rounding puts one end past the other.
    let start = start.min(whole.1 - length).max(whole.0);
    (start, start + length)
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

/// [`percentile_text`] with the share of the frames beyond it, which is the same in both units.
fn percentile_title(depth: f64, unit: Unit, lang: Language) -> String {
    let slower = 100.0 * share(depth);
    let slower = trimmed(slower, percent_decimals(slower));
    let name = percentile_text(depth, unit);
    lang.message("{}  ·  {}% of the frames are slower", [name, slower])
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

    /// The same intervals, each frame at the start of its own. CapFrameX and PresentMon 2 stamp a
    /// row with the start of the CPU work.
    fn started(intervals: &[f64]) -> Series {
        let mut time_s = 0.0;
        let samples = intervals.iter().map(|ms| {
            let sample = (time_s, *ms);
            time_s += ms / 1000.0;
            sample
        });
        Series::from_samples(samples.collect(), 0.0)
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
    fn a_freeze_has_its_low_rate_when_a_row_carries_the_start_of_its_frame() {
        let mut intervals = vec![10.0; 1000];
        intervals[500] = 3000.0;
        // The game stands still from 5 to 8 s, whichever end of an interval the source stamps.
        for series in [started(&intervals), series(&intervals)] {
            assert!(series.gaps.is_empty());
            assert!((series.rolling_fps(4.25, 1.0).unwrap() - 100.0).abs() < 1.0);
            assert!((series.rolling_fps(4.75, 1.0).unwrap() - 75.0).abs() < 1.0);
            assert!(series.rolling_fps(6.5, 1.0).is_some_and(|fps| fps < 1.0));
            assert!(series.rolling_fps(7.75, 1.0).unwrap() < 30.0);
            assert!((series.rolling_fps(8.75, 1.0).unwrap() - 100.0).abs() < 1.0);
            // The curve has no hole, and its bottom is as long as the freeze less the window.
            let marks = series.trend(1.0, series.extent().unwrap(), 500);
            assert!(marks[1..].iter().all(|mark| mark.joined));
            let low = marks.iter().filter(|mark| mark.value < 1.0);
            let low: Vec<f64> = low.map(|mark| mark.x).collect();
            assert!((low[0] - 5.5).abs() < 0.1 && (low[low.len() - 1] - 7.5).abs() < 0.1);
        }
    }

    #[test]
    fn a_freeze_of_a_frame_generation_pair_is_where_it_was() {
        // Both frames of a pair have the start of the rendered one, which CapFrameX spreads.
        let mut start_s = 0.0;
        let mut samples = Vec::new();
        for pair in 0..400 {
            let work_ms = if pair == 200 { 3000.0 } else { 20.0 };
            samples.extend([(start_s, work_ms - 0.1), (start_s + 1e-4, 0.1)]);
            start_s += work_ms / 1000.0;
        }
        let series = Series::from_samples(samples, 0.0);
        assert!(series.gaps.is_empty());
        assert!((series.rolling_fps(3.4, 1.0).unwrap() - 100.0).abs() < 1.0);
        assert!(series.rolling_fps(5.5, 1.0).is_some_and(|fps| fps < 1.0));
        assert!((series.rolling_fps(7.6, 1.0).unwrap() - 100.0).abs() < 1.0);
    }

    #[test]
    fn a_drop_shows_in_the_trend_of_a_long_run() {
        for at in [60_100, 60_150, 60_350] {
            let mut intervals = vec![10.0; 120_000];
            intervals[at] = 500.0;
            let series = series(&intervals);
            let marks = series.trend(1.0, series.extent().unwrap(), 464);
            assert!(marks.len() <= 466);
            let (lowest, highest) = marks
                .iter()
                .fold(NOTHING, |found, mark| widened(found, (mark.low, mark.high)));
            // Half of the window stands still, and the frame itself counts as well.
            assert!((lowest - 51.0).abs() < 1e-6, "frame {at}: {lowest} FPS");
            assert!((highest - 100.0).abs() < 1e-6);
            assert!(
                marks
                    .iter()
                    .all(|mark| mark.low <= mark.value && mark.value <= mark.high)
            );
        }
    }

    #[test]
    fn the_moving_average_never_leaves_the_values_of_its_turns() {
        let intervals = jittered(6000);
        for series in [series(&intervals), started(&intervals)] {
            for window_s in [0.1, 1.0, 7.0] {
                let (from_s, to_s) = series.extent().unwrap();
                let marks = series.trend(window_s, (from_s, to_s), 23);
                let (lowest, highest) = marks
                    .iter()
                    .fold(NOTHING, |found, mark| widened(found, (mark.low, mark.high)));
                let sampled = (0..50_000).filter_map(|step| {
                    let time_s = from_s + (to_s - from_s) * f64::from(step) / 49_999.0;
                    series.rolling_fps(time_s, window_s)
                });
                let (low, high) = sampled.fold(NOTHING, |found, fps| widened(found, (fps, fps)));
                assert!(
                    lowest <= low + 1e-6 && highest >= high - 1e-6,
                    "{window_s} s"
                );
                // Nor is any of them an invention.
                assert!(low - lowest < 1.5 && highest - high < 1.5, "{window_s} s");
            }
        }
    }

    #[test]
    fn zooming_does_not_walk_along_the_run_again() {
        let series = series(&jittered(20_000));
        let (from_s, to_s) = series.extent().unwrap();
        let _ = series.trend(1.0, (from_s, to_s), 900);
        let known = series.turns(1.0).points.as_ptr();
        for part in 2..50 {
            let end_s = from_s + (to_s - from_s) / f64::from(part);
            assert!(!series.trend(1.0, (from_s, end_s), 900).is_empty());
            assert_eq!(series.turns(1.0).points.as_ptr(), known);
        }
        // Another window has other turns.
        let _ = series.trend(2.0, (from_s, to_s), 900);
        assert_eq!(series.turns(2.0).window_s, 2.0);
    }

    #[test]
    fn a_hole_narrower_than_a_column_breaks_the_trend_and_hides_no_drop() {
        // 20 minutes at 100 FPS without the time from 600 to 602 s, and 20 ms frames before it.
        let mut samples = Vec::new();
        let mut time_s = 0.0;
        while time_s < 1200.0 {
            let ms = if (599.5..600.0).contains(&time_s) {
                20.0
            } else {
                10.0
            };
            time_s += ms / 1000.0;
            if (599.995..601.995).contains(&time_s) {
                time_s += 2.0;
            }
            samples.push((time_s, ms));
        }
        let series = Series::from_samples(samples, 0.0);
        assert_eq!(series.gaps.len(), 1);
        for columns in [100, 200, 464, 1200] {
            let marks = series.trend(1.0, series.extent().unwrap(), columns);
            assert!(marks.is_sorted_by(|a, b| a.x <= b.x));
            assert_eq!(marks.iter().filter(|mark| !mark.joined).count(), 2);
            assert!(marks.iter().all(|mark| !(600.01..601.97).contains(&mark.x)));
            let lowest = marks.iter().map(|mark| mark.low).fold(f64::MAX, f64::min);
            assert!(lowest < 67.0, "{columns} columns: {lowest} FPS");
        }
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
        let mut tracks = adopt(Vec::new(), [("a", 1), ("b", 2), ("b", 3), ("c", 4)]);
        assert_eq!(slots(&tracks), [0, 1, 2, 3]);
        tracks[2].hidden = true;
        tracks[3].offset_s = 1.5;

        let tracks = adopt(tracks, [("new", 5), ("c", 4), ("b", 2), ("b", 3)]);
        assert_eq!(slots(&tracks), [0, 3, 1, 2]);
        assert_eq!(tracks[1].offset_s, 1.5);
        let hidden: Vec<bool> = tracks.iter().map(|track| track.hidden).collect();
        assert_eq!(hidden, [false, false, false, true]);

        let tracks = adopt(tracks, (10..42).map(|recording| ("run", recording)));
        assert_eq!(slots(&tracks), (0..32).collect::<Vec<usize>>());
        for mode in [
            crate::desktop::Appearance::Dark,
            crate::desktop::Appearance::Light,
        ] {
            let p = Palette::new(mode);
            let looks: Vec<_> = tracks
                .iter()
                .map(|track| (color(track.slot, p), symbol(track.slot)))
                .collect();
            for (index, look) in looks.iter().enumerate() {
                assert!(!looks[..index].contains(look), "{index} looks like another");
            }
        }
    }

    #[test]
    fn an_offset_stays_with_its_recording_when_two_have_the_same_label() {
        let (first, second) = (run(&[10.0; 200]), run(&[20.0; 200]));
        let label = "Game  /  1";
        let mut curves = Curves::default();
        assert!(curves.prepare(&[(label, &first), (label, &second)], Timing::Present, 1));
        curves.tracks[0].offset_s = 2.0;
        curves.tracks[0].hidden = true;
        let settings = |curves: &Curves| {
            let tracks = curves.tracks.iter();
            let tracks = tracks.map(|track| (track.offset_s, track.hidden, track.slot));
            tracks.collect::<Vec<_>>()
        };
        // "Use as baseline" on the second one.
        assert!(curves.prepare(&[(label, &second), (label, &first)], Timing::Present, 2));
        assert_eq!(settings(&curves), [(0.0, false, 1), (2.0, true, 0)]);
        // Another timing and another name change nothing.
        let renamed = [(label, &second), ("Before the update", &first)];
        assert!(curves.prepare(&renamed, Timing::Display, 3));
        assert_eq!(settings(&curves), [(0.0, false, 1), (2.0, true, 0)]);
        assert_eq!(curves.tracks[1].name, "Before the update");
        // The first one is unpinned.
        assert!(curves.prepare(&[(label, &second)], Timing::Present, 4));
        assert_eq!(settings(&curves), [(0.0, false, 1)]);
    }

    #[test]
    fn a_recording_that_is_in_the_list_twice_goes_by_its_name() {
        let mut tracks = adopt(Vec::new(), [("original", 1), ("copy", 1)]);
        tracks[0].offset_s = 1.0;
        tracks[1].offset_s = 2.0;
        let offsets =
            |tracks: &[Track]| -> Vec<f64> { tracks.iter().map(|track| track.offset_s).collect() };
        let tracks = adopt(tracks, [("copy", 1), ("original", 1)]);
        assert_eq!(offsets(&tracks), [2.0, 1.0]);
        // With new names they keep their order.
        let tracks = adopt(tracks, [("a", 1), ("b", 1), ("c", 1)]);
        assert_eq!(offsets(&tracks), [2.0, 1.0, 0.0]);
    }

    #[test]
    fn a_double_click_shows_a_run_alone_and_the_next_one_all_again() {
        let mut curves = Curves {
            tracks: adopt(Vec::new(), [("a", 1), ("b", 2), ("c", 3)]),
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
    fn a_list_without_room_for_all_runs_shows_those_at_the_pointer() {
        let reading = |track: usize| Reading {
            track,
            x: 0.0,
            value: 100.0 - track as f64,
            slowest: None,
        };
        let readings: Vec<Reading> = (0..20).map(reading).collect();
        let listed = |level, most| listed(&readings, level, most).unwrap();
        assert_eq!(listed(200.0, 12), (0..12, 0));
        assert_eq!(listed(90.2, 12), (4..16, 10));
        assert_eq!(listed(0.0, 12), (8..20, 19));
        assert_eq!(listed(81.0, 1), (19..20, 19));
        // All of them fit.
        assert_eq!(listed(90.2, 20), (0..20, 10));
        assert_eq!(listed(90.2, 50), (0..20, 10));
        assert_eq!(super::listed(&[], 1.0, 12), None);
    }

    #[test]
    fn the_pointer_of_the_l_shape_snaps_to_a_label() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(398.)));
        let across = (0.0, 4.0);
        let chart = Chart::new(bounds, across, (0.0, 50.0)).unwrap();
        let p99 = px(chart.x.position(2.0));
        assert_eq!(snapped(chart, across, p99 + px(4.)), 2.0);
        assert_eq!(snapped(chart, across, p99 - px(4.)), 2.0);
        assert_eq!(
            percentile_title(2.0, Unit::Ms, Language::English),
            "P99  ·  1% of the frames are slower"
        );
        assert_eq!(
            percentile_title(2.0, Unit::Fps, Language::English),
            "P1  ·  1% of the frames are slower"
        );
        assert_eq!(
            percentile_title(3.0, Unit::Ms, Language::English),
            "P99.9  ·  0.1% of the frames are slower"
        );
        // Further away the pointer has a place of its own.
        let beside = snapped(chart, across, p99 - px(20.));
        assert!((1.9..1.95).contains(&beside), "{beside}");
        assert_eq!(
            percentile_title(beside, Unit::Ms, Language::English),
            "P98.8  ·  1.2% of the frames are slower"
        );
    }

    #[test]
    fn the_readout_of_a_long_trend_names_the_drop_in_its_pixel() {
        let mut intervals = vec![10.0; 120_000];
        intervals[60_150] = 500.0;
        let run = run(&intervals);
        let mut curves = Curves::default();
        curves.prepare(&[("run", &run)], Timing::Present, 1);
        curves.options.view = View::Trend;
        let at = |x: f64, reach: f64| {
            let reading = curves.readings(x, reach)[0];
            (reading.value.round(), reading.slowest.map(f64::round))
        };
        // The freeze lies between 601.5 and 602 s.
        assert_eq!(at(599.5, 2.0), (100.0, Some(51.0)));
        assert_eq!(at(590.0, 2.0), (100.0, Some(100.0)));
        // Zoomed in, the average at the pointer says it all.
        assert_eq!(at(601.75, 0.1), (51.0, None));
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
    fn many_long_runs_stay_cheap_to_paint() {
        let long = run(&jittered(30_000));
        let names: Vec<String> = (0..32).map(|i| format!("run {i}")).collect();
        let runs: Vec<(&str, &Run)> = names.iter().map(|n| (n.as_str(), &long)).collect();
        let mut state = Curves::default();
        for view in View::ALL {
            state.options.view = view;
            for _ in 0..5 {
                state.prepare(&runs, Timing::Present, 1);
            }
            assert!(state.tracks.iter().all(|track| track.series.is_some()));
            let across = state.visible(state.whole());
            state.refresh(across, 1040.);
            let cache = state.scene.borrow();
            let scene = cache.as_ref().unwrap();
            let marks: usize = scene.curves.iter().map(|c| c.marks.len()).sum();
            assert_eq!(scene.curves.len(), 32);
            assert!(marks <= MAX_COLUMNS + 2 * 32, "{view:?}: {marks} marks");
        }
    }

    /// The graphs of some runs in a window that is only simulated.
    #[cfg(debug_assertions)]
    struct Panel(gpui::Entity<Desktop>, Vec<Run>);

    #[cfg(debug_assertions)]
    impl gpui::Render for Panel {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let names = (1..=self.1.len()).map(|number| format!("run {number}"));
            let names: Vec<String> = names.collect();
            let runs: Vec<(&str, &Run)> = names.iter().map(String::as_str).zip(&self.1).collect();
            self.0.update(cx, |s, cx| {
                begin_frame(Palette::new(crate::desktop::Appearance::Dark), cx);
                show(
                    &mut s.charts.curves,
                    &runs,
                    Timing::Present,
                    1,
                    s.prefs.language,
                    cx,
                )
            })
        }
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn the_readout_lists_the_runs_at_the_pointer_and_ctrl_shows_one_alone(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::Modifiers;
        let app = cx.new(|_| Desktop::default());
        app.update(cx, |s, _| s.charts.curves.options.view = View::FrameTime);
        let runs = (0..20)
            .map(|track| run(&[10.0 + f64::from(track); 300]))
            .collect();
        let view = app.clone();
        let (_, mut window) = cx.add_window_view(move |_, cx| {
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            Panel(view, runs)
        });
        let p = Palette::new(crate::desktop::Appearance::Dark);
        for (height, listed) in [(852., READOUT_ROWS), (640., 8)] {
            window.simulate_resize(size(px(1100.), px(height)));
            cx.run_until_parked_with_frame();
            for track in [0_usize, 10, 19] {
                let chart = app.read_with(cx, |s, _| s.charts.curves.gesture.chart());
                let run = chart.unwrap().at(1.0, 10.0 + track as f64);
                window.simulate_mouse_move(run, None, Modifiers::none());
                cx.run_until_parked_with_frame();
                let mut bubbles: Vec<_> = window.update(|window, _| {
                    let height = px(26.).scale(window.scale_factor());
                    let quads = window.painted_quads().into_iter();
                    let bubbles = quads.filter(|quad| {
                        quad.background.as_solid() == Some(p.panel)
                            && quad.bounds.size.height == height
                    });
                    bubbles
                        .map(|quad| (quad.bounds.origin.y, quad.border_color))
                        .collect()
                });
                // Each of them consists of several quads.
                bubbles.sort_by_key(|bubble| bubble.0);
                bubbles.dedup();
                let edges: Vec<Hsla> = bubbles.into_iter().map(|bubble| bubble.1).collect();
                // A title and the rows, one of which has the color of the run at the pointer.
                assert_eq!(edges.len(), listed + 1, "run {track} at {height}");
                let marked: Vec<_> = edges.iter().filter(|edge| **edge != p.border).collect();
                assert_eq!(marked, [&color(track, p)]);
            }
        }

        let third = window
            .debug_bounds("3  ·  run 3")
            .expect("a legend")
            .center();
        let control = Modifiers {
            control: true,
            ..Modifiers::none()
        };
        let mut click = |modifiers| {
            window.simulate_click(third, modifiers);
            cx.run_until_parked_with_frame();
            app.read_with(cx, |s, _| {
                let tracks = s.charts.curves.tracks.iter().enumerate();
                let shown = tracks.filter(|(_, track)| !track.hidden);
                shown.map(|(index, _)| index).collect::<Vec<usize>>()
            })
        };
        assert_eq!(click(control), [2]);
        assert_eq!(click(control), (0..20).collect::<Vec<usize>>());
        assert_eq!(click(Modifiers::none()).len(), 19);
    }

    #[test]
    fn wheel_zoom_fixes_the_pointer_and_reset_restores_the_extent() {
        let run = run(&[10.; 101]);
        let mut state = Curves::default();
        state.prepare(&[("run", &run)], Timing::Present, 1);
        state.options.view = View::FrameTime;
        state.scroll(0.25, 2., 0.);
        let (from, to) = state.visible(state.whole());
        assert_close(from, 0.125);
        assert_close(to, 0.625);
        state.zoom(None);
        assert_eq!(state.visible(state.whole()), state.whole());
    }

    #[test]
    fn clipped_curves_meet_the_edge_without_drawing_false_plateaus() {
        let a = Mark::point(5., 10., 1., true);
        let b = Mark::point(7., 30., 1., true);
        assert_eq!(crossing(a, b, 20.), Some(6.));
        assert_eq!(crossing(b, a, 20.), Some(6.));
        assert_eq!(crossing(a, b, 5.), None);
        assert_eq!(crossing(a, b, 35.), None);
    }

    #[test]
    fn the_runs_stand_out_from_the_page_and_from_the_first_one() {
        // As WCAG defines it.
        fn luminance(color: Hsla) -> f32 {
            let linear = |part: f32| {
                if part <= 0.04045 {
                    part / 12.92
                } else {
                    ((part + 0.055) / 1.055).powf(2.4)
                }
            };
            let color = color.to_rgb();
            0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
        }
        fn contrast(a: Hsla, b: Hsla) -> f32 {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }
        for mode in [
            crate::desktop::Appearance::Dark,
            crate::desktop::Appearance::Light,
        ] {
            let p = Palette::new(mode);
            for slot in 0..COLORS {
                let ink = color(slot, p);
                assert!(contrast(ink, p.panel) >= 3.5, "{mode:?}: run {slot}");
                let first = contrast(ink, color(0, p));
                assert!(slot == 0 || first >= 1.5, "{mode:?}: run {slot}, {first}");
            }
        }
    }
}
