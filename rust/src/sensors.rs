//! What the sensor tracks of a run say: averages over time, energy, efficiency and chart series.
//!
//! A table, a chart and the efficiency of a run must not disagree about the watts of one track, so
//! one policy holds for every function here:
//!
//! - **Missing** is a sample whose value is not a finite number. It is counted and never filled in,
//!   neither with 0 nor with a neighbour, and changes nothing else.
//! - **Time** is the weight of a reading, which holds half-way to its neighbours. The rows of a log
//!   can be frames, or only the changes of a value: their plain average is not one over time.
//!   Evenly spaced readings weigh the same.
//! - **An outage** stays open. It is where the next reading was overdue, whether it was lost, failed
//!   or late, and the time beyond the ends of the track. The readings beside it hold for half their
//!   usual interval into it.
//! - **A range** selects the samples inside it, both ends included, and an infinite end is open.
//!   `None` is the whole track. A range without a reading has no result.
//! - **One track at a time**, on the timeline of its run. No function joins the readings of two
//!   sensors or two runs.
//!
//! The order of the samples does not matter. A sample without a finite time lies in no range.

use crate::model::{Run, Sample, SensorTrack, Window};
use serde::{Deserialize, Serialize};

pub(crate) mod gpus;
mod power;
#[cfg(test)]
mod tests;
mod timeline;

pub use power::gpu_power;
#[cfg(feature = "hud")]
pub(crate) use power::is_gpu_power;
pub(crate) use power::note as power_note;
use timeline::{Average, Timeline, limits};

/// The statistics of one track in a range, in the unit of the track.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SensorSummary {
    /// Samples with a value. The statistics describe these alone.
    pub valid: usize,
    /// Samples without one. That is not always a failed read: in a record that the original
    /// CapFrameX saved, a track can also have one wherever only another track was read.
    pub missing: usize,
    pub min: f64,
    pub max: f64,
    /// The average over time.
    pub mean: f64,
    /// The value that was not exceeded for 95 % of the time. For evenly spaced readings it is their
    /// R-8 percentile, as for frame times.
    pub p95: f64,
    /// For how many seconds of the range a reading holds.
    pub covered_s: f64,
    /// The same as a part of the range, 0 to 1. Without a range it is a part of the time from the
    /// first to the last sample, so a track that ends before its run needs the range to show it.
    pub coverage: f64,
    /// The longest part of the range for which no reading holds, in seconds.
    pub longest_gap_s: f64,
    /// The energy of the covered time in joules, for a track that measures power. It is not scaled
    /// up to the whole range. None when the readings hold for no time, such as a single one.
    pub energy_j: Option<f64>,
    /// Percentage of valid GPU core load observations rounding to at least 97%.
    /// This matches the legacy sample-count metric, separate from duration-weighted coverage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_load_limit_pct: Option<f64>,
}

/// Classify core activity conservatively. A fan, VRAM or video engine reading
/// may have exactly the same unit as graphics utilization.
pub fn is_gpu_load(track: &SensorTrack) -> bool {
    if track.unit.trim() != "%" {
        return false;
    }
    let name = track.name.to_ascii_lowercase();
    let key = track.key.to_ascii_lowercase();
    let gpu = name.contains("gpu") || key.contains("gpu") || key.contains("nvml");
    let activity = [
        "core",
        "load",
        "utilization",
        "utilisation",
        "usage",
        "busy",
        "3d",
    ]
    .iter()
    .any(|term| name.contains(term))
        || name.trim() == "gpu" && track.kind.eq_ignore_ascii_case("load");
    let other = [
        "memory",
        "vram",
        "controller",
        "compute",
        "copy",
        "encode",
        "decode",
        "video",
        "fan",
        "power",
        "limit",
        "voltage",
        "temperature",
        "thermal",
        "clock",
    ]
    .iter()
    .any(|term| name.contains(term) || key.contains(term));
    // "GPU Busy" is graphics activity. A PCI bus utilization reading has
    // the same unit and must not win adapter selection even at 100%.
    let bus = |label: &str| {
        label
            .match_indices("bus")
            .any(|(i, _)| !label[i + 3..].starts_with('y'))
    };
    gpu && activity && !other && !bus(&name) && !bus(&key)
}

fn gpu_limit(track: &SensorTrack, readings: &[Average]) -> Option<f64> {
    if !is_gpu_load(track) {
        return None;
    }
    let (mut valid, mut high) = (0usize, 0usize);
    for reading in readings {
        if (0.0..=100.0).contains(&reading.value) {
            valid += 1;
            // The original SensorReport converts raw readings with Convert.ToInt32.
            high += usize::from(reading.value.round_ties_even() >= 97.);
        }
    }
    (valid > 0).then(|| (100. * high as f64 / valid as f64).round())
}

/// Summarizes the readings of a track in a range. None without a reading in it.
pub fn summarize(track: &SensorTrack, range: Option<Window>) -> Option<SensorSummary> {
    let timeline = Timeline::new(track);
    let readings = timeline.weighted(range);
    let (min, max) = limits(readings.iter().map(|reading| reading.value))?;
    let mean = mean(&readings)?;
    let cover = timeline.cover(range)?;
    let samples = track
        .samples
        .iter()
        .filter(|sample| range.is_none_or(|range| range.contains(sample.time_s)))
        .count();
    Some(SensorSummary {
        valid: readings.len(),
        missing: samples - readings.len(),
        min,
        max,
        mean,
        gpu_load_limit_pct: gpu_limit(track, &readings),
        p95: percentile(readings, 0.95),
        covered_s: cover.seconds,
        coverage: cover.share,
        longest_gap_s: cover.longest_gap_s,
        energy_j: power::watts_per_unit(track)
            .filter(|_| cover.seconds > 0.0)
            .map(|watts| watts * cover.integral),
    })
}

/// Frames per second for every 10 W of the GPU that rendered them: `avg_fps` over the average of
/// [`gpu_power`] in the range. 100 FPS at 250 W are 4.
///
/// Compare it only between runs whose [`gpu_power`] is the same kind of reading. None when the run
/// has no such track, the range has no reading, or the power or `avg_fps` is not above 0.
pub fn fps_per_10w(run: &Run, range: Option<Window>, avg_fps: f64) -> Option<f64> {
    efficiency(gpu_power(run)?, range, avg_fps)
}

/// The same as [`fps_per_10w`] for a power track of the caller's choice, such as the CPU package.
pub fn efficiency(track: &SensorTrack, range: Option<Window>, avg_fps: f64) -> Option<f64> {
    let watts_per_unit = power::watts_per_unit(track)?;
    let watts = mean(&Timeline::new(track).weighted(range))? * watts_per_unit;
    let usable = |number: f64| number.is_finite() && number > 0.0;
    (usable(watts) && usable(avg_fps)).then(|| 10.0 * avg_fps / watts)
}

/// The readings as the line of a chart: in time order, with one empty sample in every outage. The
/// empty samples of the track itself would also break the line where only another track was read.
pub fn series(track: &SensorTrack) -> Vec<Sample> {
    let timeline = Timeline::new(track);
    timeline.line(timeline.readings.iter().map(|held| held.value))
}

/// The average over the last `window_s` seconds at each reading, with the times of [`series`].
///
/// The window counts time, whatever the track measures and however often. At the start of the track
/// it holds what there is, and after an outage longer than itself only what came since.
pub fn moving_average(track: &SensorTrack, window_s: f64) -> Vec<Sample> {
    let timeline = Timeline::new(track);
    let readings = &timeline.readings;
    // Also if it is not a number.
    let window_s = window_s.max(0.0);

    // The window is made of two averages: `older[first]` reaches from its first reading to `split`
    // and `newer` from there on. Taking readings out of a running sum instead would leave their
    // rounding errors in it, and a single absurd reading would spoil the rest of the line.
    let mut older = vec![Average::default(); readings.len()];
    let mut newer = Average::default();
    let mut first = 0;
    let mut split = 0;
    let mut averages = Vec::with_capacity(readings.len());
    for (index, held) in readings.iter().enumerate() {
        while first < index && readings[first].time_s <= held.time_s - window_s {
            first += 1;
        }
        newer = newer.with(held.weighted());
        if first >= split {
            let mut average = Average::default();
            for inside in (first..=index).rev() {
                average = average.with(readings[inside].weighted());
                older[inside] = average;
            }
            newer = Average::default();
            split = index + 1;
        }
        let average = older[first].with(newer);
        averages.push(average.known().unwrap_or(held.value));
    }
    timeline.line(averages)
}

/// The track on an even grid: the range in `count` equal slots, each a sample at its middle with the
/// average over the time of the slot. A slot in which no reading holds has no value.
///
/// For a chart with fewer points than readings, and to set two tracks side by side, which share a
/// grid when they share the range. The averages are no readings: statistics belong to the track
/// itself. Empty when the range has no length.
pub fn resample(track: &SensorTrack, range: Option<Window>, count: usize) -> Vec<Sample> {
    let timeline = Timeline::new(track);
    let Some(range) = timeline
        .close(range)
        .filter(|range| range.end_s > range.start_s)
    else {
        return Vec::new();
    };
    let width_s = (range.end_s - range.start_s) / count as f64;
    let edge = |index: usize| range.start_s + width_s * index as f64;
    // The readings before this one end before the current slot.
    let mut first = 0;
    (0..count)
        .map(|index| {
            let slot = Window {
                start_s: edge(index),
                end_s: edge(index + 1),
            };
            let mut average = Average::default();
            for held in &timeline.readings[first..] {
                if held.span.start_s >= slot.end_s {
                    break;
                }
                if held.span.end_s <= slot.start_s {
                    first += 1;
                } else if let Some(part) = held.part(slot) {
                    average = average.with(Average {
                        value: held.value,
                        weight: part.end_s - part.start_s,
                    });
                }
            }
            Sample {
                time_s: slot.start_s.midpoint(slot.end_s),
                value: average.known(),
            }
        })
        .collect()
}

/// The last reading at some instant, with its age.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub value: f64,
    /// When it was taken.
    pub time_s: f64,
    /// How many seconds before the instant that was.
    pub age_s: f64,
    /// False once the next reading is overdue. The value must not look like a live one then.
    pub current: bool,
}

/// The last reading at or before an instant, for a live value or the cursor of a chart. None before
/// the first one.
pub fn reading_at(track: &SensorTrack, time_s: f64) -> Option<Reading> {
    let timeline = Timeline::new(track);
    let known = timeline
        .readings
        .partition_point(|held| held.time_s <= time_s);
    let last = timeline.readings[..known].last()?;
    let age_s = time_s - last.time_s;
    Some(Reading {
        value: last.value,
        time_s: last.time_s,
        age_s,
        current: !timeline.is_overdue(age_s),
    })
}

/// The average of the readings, kept between the smallest and the largest of them, which rounding
/// could miss by a digit. None without a reading.
fn mean(readings: &[Average]) -> Option<f64> {
    let (min, max) = limits(readings.iter().map(|reading| reading.value))?;
    let weight: f64 = readings.iter().map(|reading| reading.weight).sum();
    let sum: f64 = readings
        .iter()
        .map(|reading| reading.value * reading.weight)
        .sum();
    Some((sum / weight).clamp(min, max))
}

/// The value that the readings do not exceed for `share` of their weight.
///
/// The quantile R-8 puts the k-th of n values at (k - 1/3) / (n + 1/3) and interpolates between
/// them. Here a reading counts as often as its weight says, so equal weights give R-8 itself.
fn percentile(mut readings: Vec<Average>, share: f64) -> f64 {
    readings.sort_unstable_by(|a, b| a.value.total_cmp(&b.value));
    let weight: f64 = readings.iter().map(|reading| reading.weight).sum();
    let target = share * (weight + weight / readings.len() as f64 / 3.0);
    let mut below = 0.0;
    let mut previous: Option<(f64, f64)> = None;
    for reading in &readings {
        let position = below + reading.weight * 2.0 / 3.0;
        if position >= target {
            return match previous {
                Some((start, value)) if position > start => {
                    let part = (target - start) / (position - start);
                    (value + (reading.value - value) * part).min(reading.value)
                }
                _ => reading.value,
            };
        }
        previous = Some((position, reading.value));
        below += reading.weight;
    }
    readings.last().map_or(f64::NAN, |reading| reading.value)
}
