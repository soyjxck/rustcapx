//! The readings of a track in time order, and the part of the run for which each of them holds.
//!
//! Only the readings decide that. A sample without a value can be a failed read. But a record that
//! the original CapFrameX saved keeps all tracks of a run on one time axis, and there a track also
//! has an empty sample wherever only another one was read. The two look the same.

use crate::model::{Sample, SensorTrack, Window};

/// After this many usual intervals the next reading is overdue: one was lost, failed or came late.
/// Jitter stays below it.
const OVERDUE_INTERVALS: f64 = 1.75;

/// No pause up to this many seconds is an outage. A log with one row per frame pauses with every
/// hitch of the game, while its sensors are read a few times per second and keep their last reading.
const SHORTEST_OUTAGE_S: f64 = 0.25;

/// Weights that differ by less than this part of the largest one differ by rounding.
const SAME_WEIGHT: f64 = 1e-6;

/// An average and the weight behind it. A reading is the average of itself.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Average {
    pub value: f64,
    pub weight: f64,
}

impl Average {
    /// The average of both. Weight is only ever added, so no rounding error can take its place.
    pub fn with(self, other: Self) -> Self {
        let weight = self.weight + other.weight;
        if weight > 0.0 {
            let share = other.weight / weight;
            Self {
                value: self.value + (other.value - self.value) * share,
                weight,
            }
        } else {
            self
        }
    }

    /// The value, if anything is behind it.
    pub fn known(self) -> Option<f64> {
        (self.weight > 0.0).then_some(self.value)
    }
}

/// A reading and the time for which it holds.
#[derive(Debug, Clone, Copy)]
pub(super) struct Held {
    pub time_s: f64,
    pub value: f64,
    pub span: Window,
}

impl Held {
    /// The reading, weighted with its time.
    pub fn weighted(&self) -> Average {
        Average {
            value: self.value,
            weight: self.span.end_s - self.span.start_s,
        }
    }

    /// The part of its time inside a range. None if there is none.
    pub fn part(&self, range: Window) -> Option<Window> {
        let part = Window {
            start_s: self.span.start_s.max(range.start_s),
            end_s: self.span.end_s.min(range.end_s),
        };
        (part.end_s > part.start_s).then_some(part)
    }
}

/// How much of a range the readings account for.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Cover {
    /// The time for which a reading holds.
    pub seconds: f64,
    /// That time as a part of the range, 0 to 1.
    pub share: f64,
    /// The longest time for which none does.
    pub longest_gap_s: f64,
    /// Every reading multiplied by its time, summed up.
    pub integral: f64,
}

pub(super) struct Timeline {
    /// In time order. A value that is not a finite number is none, and one without a finite time has
    /// no place here.
    pub readings: Vec<Held>,
    /// From the first to the last sample, whether they have a value or not.
    extent: Option<Window>,
    /// The usual time from one reading to the next, 0 without readings at two different times.
    interval_s: f64,
}

impl Timeline {
    pub fn new(track: &SensorTrack) -> Self {
        let samples = || {
            track
                .samples
                .iter()
                .filter(|sample| sample.time_s.is_finite())
        };
        let extent = limits(samples().map(|sample| sample.time_s));
        let mut readings: Vec<Held> = samples()
            .filter_map(|sample| {
                let time_s = sample.time_s;
                Some(Held {
                    time_s,
                    value: sample.value.filter(|value| value.is_finite())?,
                    span: Window {
                        start_s: time_s,
                        end_s: time_s,
                    },
                })
            })
            .collect();
        // Recorders stamp samples with clocks that can be set back.
        readings.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));

        let steps = readings
            .windows(2)
            .map(|pair| pair[1].time_s - pair[0].time_s);
        let interval_s = median(steps).unwrap_or(0.0);
        let mut timeline = Self {
            readings,
            extent: extent.map(|(start_s, end_s)| Window { start_s, end_s }),
            interval_s,
        };
        timeline.spread();
        timeline
    }

    /// Gives every reading its time: half-way to its neighbours, but only half a usual interval
    /// into an outage and beyond the ends of the track.
    fn spread(&mut self) {
        let reach_s = self.interval_s / 2.0;
        for held in &mut self.readings {
            held.span.start_s = held.time_s - reach_s;
            held.span.end_s = held.time_s + reach_s;
        }
        for next in 1..self.readings.len() {
            let time_s = self.readings[next - 1].time_s;
            let next_s = self.readings[next].time_s;
            if !self.is_overdue(next_s - time_s) {
                let border_s = time_s.midpoint(next_s);
                self.readings[next - 1].span.end_s = border_s;
                self.readings[next].span.start_s = border_s;
            }
        }
    }

    /// Whether the next reading should have come before so many seconds had passed.
    pub fn is_overdue(&self, seconds: f64) -> bool {
        seconds > (OVERDUE_INTERVALS * self.interval_s).max(SHORTEST_OUTAGE_S)
    }

    /// The readings in the range, each weighted with its time.
    ///
    /// Those of an even grid weigh exactly the same, although its times are rounded, so they have
    /// their plain average. So do readings that hold for no time, such as a single one.
    pub fn weighted(&self, range: Option<Window>) -> Vec<Average> {
        let mut readings: Vec<Average> = self
            .readings
            .iter()
            .filter(|held| range.is_none_or(|range| range.contains(held.time_s)))
            .map(Held::weighted)
            .collect();
        let weights = limits(readings.iter().map(|reading| reading.weight));
        if weights.is_some_and(|(least, most)| most - least <= SAME_WEIGHT * most) {
            for reading in &mut readings {
                reading.weight = 1.0;
            }
        }
        readings
    }

    /// The range with its open ends at the first and the last sample. None without a sample.
    pub fn close(&self, range: Option<Window>) -> Option<Window> {
        let mut closed = self.extent?;
        // An end that is not a number is no open one. It leaves a range without length.
        if let Some(range) = range {
            if range.start_s != f64::NEG_INFINITY {
                closed.start_s = range.start_s;
            }
            if range.end_s != f64::INFINITY {
                closed.end_s = range.end_s;
            }
        }
        Some(closed)
    }

    /// How far the readings cover the range. At its ends that includes readings just outside, for
    /// the part of their time that lies in it.
    pub fn cover(&self, range: Option<Window>) -> Option<Cover> {
        let range = self.close(range)?;
        let mut cover = Cover::default();
        let mut reached_s = range.start_s;
        for held in &self.readings {
            let Some(part) = held.part(range) else {
                continue;
            };
            let seconds = part.end_s - part.start_s;
            cover.seconds += seconds;
            cover.integral += held.value * seconds;
            cover.longest_gap_s = cover.longest_gap_s.max(part.start_s - reached_s);
            reached_s = part.end_s;
        }
        cover.longest_gap_s = cover.longest_gap_s.max(range.end_s - reached_s);
        let length_s = range.end_s - range.start_s;
        if length_s > 0.0 {
            cover.share = (cover.seconds / length_s).min(1.0);
        }
        Some(cover)
    }

    /// The line of a chart through one value per reading, with an empty sample in every outage.
    pub fn line(&self, values: impl IntoIterator<Item = f64>) -> Vec<Sample> {
        let mut line = Vec::with_capacity(self.readings.len());
        let mut reached_s: Option<f64> = None;
        for (held, value) in self.readings.iter().zip(values) {
            if let Some(end_s) = reached_s
                && held.span.start_s > end_s
            {
                line.push(Sample {
                    time_s: end_s.midpoint(held.span.start_s),
                    value: None,
                });
            }
            line.push(Sample {
                time_s: held.time_s,
                value: Some(value),
            });
            reached_s = Some(held.span.end_s);
        }
        line
    }
}

/// The smallest and the largest of some numbers.
pub(super) fn limits(numbers: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    numbers
        .map(|number| (number, number))
        .reduce(|(min, max), (number, _)| (min.min(number), max.max(number)))
}

/// The median of the numbers above 0, the lower one of two.
fn median(numbers: impl Iterator<Item = f64>) -> Option<f64> {
    let mut numbers: Vec<f64> = numbers.filter(|&number| number > 0.0).collect();
    let middle = numbers.len().checked_sub(1)? / 2;
    let (_, median, _) = numbers.select_nth_unstable_by(middle, f64::total_cmp);
    Some(*median)
}
