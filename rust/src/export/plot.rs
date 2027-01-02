//! The numbers behind the charts: axes, slices of time and bins.

use crate::model::Metrics;

/// A time on the run's timeline in seconds and what was measured there. For a frame that is its
/// interval in milliseconds.
pub(super) type Point = (f64, f64);

/// A pause between two valid frames is a gap when it is longer than this many of their intervals,
/// plus a margin for timestamps that were not taken where the interval ends.
const GAP_INTERVALS: f64 = 3.0;
const GAP_MARGIN_MS: f64 = 50.0;

/// Fewer bins make a chart that says nothing, more make bars too thin to point at. Round steps give
/// at least two fifths of the most.
const MIN_BINS: usize = 9;
const MAX_BINS: usize = 48;

/// The points a chart can show, in time order.
///
/// PresentMon can report frames out of order, and a series marks a frame without an interval by a
/// value that is none. A timestamp decades away can only come from a damaged file.
pub(super) fn in_order(points: &[Point]) -> Vec<Point> {
    let mut points: Vec<Point> = points
        .iter()
        .copied()
        .filter(|&(time_s, ms)| time_s.abs() < 1e9 && ms > 0.0 && ms.is_finite())
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    points
}

/// Whether frames are missing between two valid ones that follow each other.
///
/// A long frame is no gap: it is the time its interval says. Time that no interval covers is one.
fn is_gap(before: &Point, after: &Point) -> bool {
    let pause_ms = 1000.0 * (after.0 - before.0);
    pause_ms > GAP_INTERVALS * before.1.max(after.1) + GAP_MARGIN_MS
}

/// The stretches of a timeline without a gap. The points have to be in time order.
pub(super) fn segments(points: &[Point]) -> impl Iterator<Item = &[Point]> {
    points.chunk_by(|before, after| !is_gap(before, after))
}

/// How many gaps a timeline has and how many seconds they last together.
pub(super) fn gaps(points: &[Point]) -> (usize, f64) {
    points
        .windows(2)
        .filter(|pair| is_gap(&pair[0], &pair[1]))
        .fold((0, 0.0), |(count, seconds), pair| {
            (count + 1, seconds + pair[1].0 - pair[0].0)
        })
}

/// The smallest step of 1, 2 or 5 times a power of ten that divides `span` into at most `count`
/// parts.
pub(super) fn round_step(span: f64, count: usize) -> f64 {
    let least = span / count as f64;
    if !least.is_normal() || least < 0.0 {
        return 1.0;
    }
    let power = 10_f64.powf(least.log10().floor());
    let factor = [1.0, 2.0, 5.0]
        .into_iter()
        .find(|factor| factor * power >= least * (1.0 - 1e-9))
        .unwrap_or(10.0);
    factor * power
}

/// The end of an axis from 0 that holds `value` and has at most `count` round steps.
pub(super) fn round_end(value: f64, count: usize) -> f64 {
    let step = round_step(value, count);
    (value / step - 1e-9).ceil().max(1.0) * step
}

/// The multiples of a round step between `from` and `to`, at most `count` steps apart in all.
pub(super) fn ticks(from: f64, to: f64, count: usize) -> Vec<f64> {
    let step = round_step(to - from, count);
    let first = (from / step - 1e-9).ceil();
    (0..=count)
        .map(|index| (first + index as f64) * step)
        .take_while(|tick| *tick <= to + 1e-9 * step)
        .collect()
}

/// The decimals that write a multiple of `step` in full.
pub(super) fn decimals(step: f64) -> usize {
    (0..12_u8)
        .find(|&digits| {
            let scaled = step * 10_f64.powi(i32::from(digits));
            scaled >= 0.5 && (scaled - scaled.round()).abs() < 1e-6
        })
        .map_or(12, usize::from)
}

/// The frames within one stretch of time, whose median stands for the typical one.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Slice {
    pub from_s: f64,
    pub to_s: f64,
    pub frames: usize,
    pub fastest: f64,
    pub typical: f64,
    pub slowest: f64,
}

/// Sums up the points, which have to be in time order, over `count` slices of `width_s` from
/// `from_s` on. A slice without a frame is left out. The last slice includes its end.
pub(super) fn slices(points: &[Point], from_s: f64, width_s: f64, count: usize) -> Vec<Slice> {
    let last = count.saturating_sub(1) as f64;
    let index = |point: &Point| {
        ((point.0 - from_s) / width_s + 1e-9)
            .floor()
            .clamp(0.0, last)
    };
    points
        .chunk_by(|a, b| index(a) == index(b))
        .map(|frames| {
            let start_s = from_s + index(&frames[0]) * width_s;
            let mut values: Vec<f64> = frames.iter().map(|point| point.1).collect();
            values.sort_by(f64::total_cmp);
            let middle = values.len() / 2;
            Slice {
                from_s: start_s,
                to_s: start_s + width_s,
                frames: values.len(),
                fastest: values[0],
                typical: if values.len().is_multiple_of(2) {
                    (values[middle - 1] + values[middle]) / 2.0
                } else {
                    values[middle]
                },
                slowest: values[values.len() - 1],
            }
        })
        .collect()
}

/// The points over slices of a round length, at most `count` of them, for numbers that are read
/// one by one.
pub(super) fn round_slices(points: &[Point], count: usize) -> Vec<Slice> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    // One slice can be lost at either end, where the round length does not start or stop.
    let width_s = round_step(last.0 - first.0, count.saturating_sub(2).max(1));
    let from_s = (first.0 / width_s + 1e-9).floor() * width_s;
    let slices_needed = ((last.0 - from_s) / width_s - 1e-9).ceil().max(1.0);
    slices(points, from_s, width_s, slices_needed as usize)
}

/// Intervals counted in steps of one round length.
///
/// A bin holds its lower edge and not its upper one, so every frame is counted once: `bins` and
/// `slower` add up to the number of frames.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Histogram {
    pub width_ms: f64,
    /// How many times `width_ms` the first bin starts at.
    first: f64,
    pub bins: Vec<usize>,
    /// Frames beyond the last bin.
    pub slower: usize,
}

impl Histogram {
    /// The bulk of the frames makes the shape. Those far slower are counted in one bar.
    pub fn of(points: &[Point], metrics: &Metrics) -> Option<Self> {
        let limit_ms = metrics.p99_ms + 0.5 * (metrics.p99_ms - metrics.min_ms);
        Self::new(points, limit_ms)
    }

    /// Counts the points. Bins end near `limit_ms`, so that a few slow frames do not press all the
    /// others into one bar. `None` without a point.
    pub fn new(points: &[Point], limit_ms: f64) -> Option<Self> {
        let values = || points.iter().map(|point| point.1);
        let fastest = values().reduce(f64::min)?;
        let slowest = values().reduce(f64::max)?;
        let end_ms = if limit_ms.is_finite() {
            slowest.min(limit_ms).max(fastest)
        } else {
            slowest
        };

        // A thousandth of the frame time is finer than it can be measured.
        let mut width_ms = round_step(fastest, 1000);
        if end_ms > fastest {
            width_ms = width_ms.max(round_step(end_ms - fastest, MAX_BINS - 1));
        }
        let position = |ms: f64| (ms / width_ms + 1e-9).floor();
        let used = (position(end_ms) - position(fastest)) as usize + 1;
        // A steady run fills one or two bins, which look lost at the edge of a chart.
        let spare = MIN_BINS.saturating_sub(used);
        let before = ((spare / 2) as f64).min(position(fastest));
        let after = if slowest > end_ms {
            0
        } else {
            spare - before as usize
        };
        let first = position(fastest) - before;

        let mut bins = vec![0; before as usize + used + after];
        let mut slower = 0;
        for value in values() {
            match bins.get_mut((position(value) - first) as usize) {
                Some(bin) => *bin += 1,
                None => slower += 1,
            }
        }
        Some(Self {
            width_ms,
            first,
            bins,
            slower,
        })
    }

    /// The lower edge of a bin, or the end of the last one.
    pub fn edge(&self, index: usize) -> f64 {
        (self.first + index as f64) * self.width_ms
    }

    pub fn end_ms(&self) -> f64 {
        self.edge(self.bins.len())
    }

    pub fn frames(&self) -> usize {
        self.bins.iter().sum::<usize>() + self.slower
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(found: f64, expected: f64) -> bool {
        (found - expected).abs() < 1e-9 * expected.abs().max(1.0)
    }

    /// `count` frames of `ms`, starting at `from_s`.
    fn steady(from_s: f64, count: u32, ms: f64) -> Vec<Point> {
        (0..count)
            .map(|index| (from_s + f64::from(index) * ms / 1000.0, ms))
            .collect()
    }

    #[test]
    fn steps_and_ends_are_round() {
        for (span, count, step) in [
            (60.0, 10, 10.0),
            (60.0, 5, 20.0),
            (0.7, 10, 0.1),
            (22.0, 5, 5.0),
            (143.0, 5, 50.0),
            (1.0, 1, 1.0),
        ] {
            assert!(close(round_step(span, count), step), "{span} / {count}");
        }
        for span in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            assert_eq!(round_step(span, 5), 1.0);
        }
        assert!(close(round_end(22.0, 5), 25.0));
        assert!(close(round_end(25.0, 5), 25.0));
        assert!(close(round_end(0.0, 5), 1.0));
    }

    #[test]
    fn ticks_lie_within_the_axis() {
        for (from, to, count, expected) in [
            (0.0, 60.0, 6, &[0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0][..]),
            (3.2, 9.9, 7, &[4.0, 5.0, 6.0, 7.0, 8.0, 9.0]),
            (-1.5, 1.5, 3, &[-1.0, 0.0, 1.0]),
            (0.0, 0.5, 5, &[0.0, 0.1, 0.2, 0.3, 0.4, 0.5]),
        ] {
            let found = ticks(from, to, count);
            assert_eq!(found.len(), expected.len(), "{found:?}");
            let mut pairs = found.iter().zip(expected);
            assert!(pairs.all(|(a, b)| close(*a, *b)), "{found:?}");
        }
    }

    #[test]
    fn decimals_follow_the_step() {
        for (step, expected) in [
            (50.0, 0),
            (1.0, 0),
            (0.5, 1),
            (0.02, 2),
            (round_step(0.0007, 5), 4),
        ] {
            assert_eq!(decimals(step), expected, "{step}");
        }
    }

    #[test]
    fn only_valid_points_are_drawn_and_in_order() {
        let points = [
            (0.02, 10.0),
            (0.01, 10.0),
            (0.03, f64::NAN),
            (f64::NAN, 10.0),
            (0.04, 0.0),
            (1e12, 10.0),
            (0.05, f64::INFINITY),
        ];
        assert_eq!(in_order(&points), [(0.01, 10.0), (0.02, 10.0)]);
    }

    #[test]
    fn a_gap_is_time_that_no_interval_covers() {
        let mut points = steady(0.0, 100, 10.0);
        assert_eq!(gaps(&points), (0, 0.0));
        assert_eq!(segments(&points).count(), 1);

        // A frame of half a second is slow, but nothing is missing.
        points.push((1.49, 500.0));
        points.push((1.5, 10.0));
        assert_eq!(gaps(&points).0, 0);

        // Two seconds later the frames go on as if nothing had happened.
        points.extend(steady(3.5, 10, 10.0));
        let (count, seconds) = gaps(&points);
        assert_eq!(count, 1);
        assert!(close(seconds, 2.0), "{seconds}");
        let lengths: Vec<usize> = segments(&points).map(<[Point]>::len).collect();
        assert_eq!(lengths, [102, 10]);
        assert_eq!(segments(&[]).count(), 0);
    }

    #[test]
    fn slices_keep_the_slowest_frame() {
        let points = [
            (0.0, 10.0),
            (0.2, 12.0),
            (0.4, 50.0),
            (0.6, 11.0),
            (2.0, 9.0),
            (3.0, 8.0),
        ];
        let found = slices(&points, 0.0, 1.0, 3);
        let expected = Slice {
            from_s: 0.0,
            to_s: 1.0,
            frames: 4,
            fastest: 10.0,
            typical: 11.5,
            slowest: 50.0,
        };
        assert_eq!(found[0], expected);
        // Nothing lies between 1 and 2 s, and the last slice includes its end.
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[1].from_s, found[1].frames, found[1].typical),
            (2.0, 2, 8.5)
        );
    }

    #[test]
    fn slices_survive_frames_without_a_distance() {
        let points = [(5.0, 10.0); 4];
        assert_eq!(slices(&points, 5.0, 1e-9, 400).len(), 1);
        assert_eq!(round_slices(&points, 60).len(), 1);
        assert!(round_slices(&[], 60).is_empty());
    }

    #[test]
    fn round_slices_start_at_round_times() {
        let points = steady(0.4, 6000, 10.0);
        let found = round_slices(&points, 60);
        assert!(found.len() <= 60, "{}", found.len());
        assert_eq!((found[0].from_s, found[0].to_s), (0.0, 2.0));
        assert_eq!(
            found.iter().map(|slice| slice.frames).sum::<usize>(),
            points.len()
        );
    }

    #[test]
    fn a_histogram_counts_every_frame_once() {
        let mut points: Vec<Point> = (0..500)
            .map(|index| (f64::from(index), 5.0 + f64::from(index % 50) / 10.0))
            .collect();
        points.push((500.0, 400.0));
        let histogram = Histogram::new(&points, 15.0).unwrap();
        assert_eq!(histogram.frames(), points.len());
        assert_eq!(histogram.slower, 1);
        assert!(histogram.bins.len() <= MAX_BINS, "{histogram:?}");
        // An edge belongs to the bin above it.
        assert!(close(histogram.edge(0), 5.0), "{histogram:?}");
        assert!(close(histogram.width_ms, 0.5), "{histogram:?}");
        assert_eq!(histogram.bins[..10], [50; 10]);
    }

    #[test]
    fn a_steady_run_stands_in_the_middle() {
        let histogram = Histogram::new(&steady(0.0, 100, 10.0), 15.0).unwrap();
        assert_eq!(histogram.bins.iter().filter(|bin| **bin > 0).count(), 1);
        assert_eq!((histogram.frames(), histogram.slower), (100, 0));
        let filled = histogram.bins.iter().position(|bin| *bin > 0).unwrap();
        assert_eq!((filled, histogram.bins.len()), (MIN_BINS / 2, MIN_BINS));
        assert!(close(histogram.edge(filled), 10.0), "{histogram:?}");
    }

    #[test]
    fn a_histogram_takes_any_values() {
        assert_eq!(Histogram::new(&[], 15.0), None);
        for (points, limit) in [
            (vec![(0.0, 10.0), (0.0, 20.0)], f64::NAN),
            (vec![(0.0, 10.0), (0.0, 20.0)], 0.0),
            (vec![(0.0, 1e-6), (0.0, 86_400_000.0)], 1e-6),
            (vec![(0.0, 1e-6), (0.0, 86_400_000.0)], 86_400_000.0),
        ] {
            let histogram = Histogram::new(&points, limit).unwrap();
            assert_eq!(histogram.frames(), 2, "{histogram:?}");
            assert!(histogram.bins.len() <= MAX_BINS, "{histogram:?}");
        }
    }
}
