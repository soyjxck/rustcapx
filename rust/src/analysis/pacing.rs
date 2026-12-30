//! Evenness of delivery, which an average hides: 100 intervals of 10 ms and alternating 6 and
//! 14 ms are both 100 FPS.

use super::stats::{Share, is_interval, is_slower, nanoseconds, percentiles_ms, valid_intervals};
use serde::{Deserialize, Serialize};

/// The edges in milliseconds between the classes of [`step_counts`].
pub const STEP_EDGES_MS: [f64; 4] = [2.0, 4.0, 8.0, 12.0];

/// Which frames are stutters and which are merely slow.
///
/// A stutter takes more than `factor` times its moving baseline. The baseline is the mean of the
/// last `10 * sqrt(mean interval)` intervals up to and including the frame, 41 of them at 60 FPS.
/// An interval of more than three times its predecessor enters it with the predecessor's value, so
/// a single spike does not raise the baseline, neither its own nor that of the frames after it.
///
/// This is the rule of CapFrameX's analysis page. Its live overlay compares with a single mean and
/// finds no stutter in `10, 10, 40`, where this one finds the 40 ms.
///
/// Only the given intervals count: the first one is its own baseline and never a stutter. Do not
/// judge the presents of generated frames by it. They come in bursts, and nearly every interval
/// between two bursts exceeds the baseline. Display timing is right for those.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StutterRule {
    pub factor: f64,
    /// Frames below this rate are slow unless they are stutters.
    pub slow_fps: f64,
}

impl Default for StutterRule {
    /// CapFrameX's defaults.
    fn default() -> Self {
        Self {
            factor: 2.5,
            slow_fps: 25.0,
        }
    }
}

/// The class [`classify`] gives a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pace {
    Smooth,
    Slow,
    Stutter,
    /// Not a valid interval.
    Missing,
}

/// One baseline per interval, see [`StutterRule`].
fn moving_baseline(intervals: &[f64], window: usize) -> Vec<f64> {
    let without_spike = |index: usize| match index.checked_sub(1) {
        Some(previous) if intervals[index] > intervals[previous] * 3.0 => intervals[previous],
        _ => intervals[index],
    };
    let mut sum = 0.0;
    (0..intervals.len())
        .map(|index| {
            sum += without_spike(index);
            if index >= window {
                sum -= without_spike(index - window);
            }
            sum / window.min(index + 1) as f64
        })
        .collect()
}

/// The duration above which each valid interval is a stutter, for a line in a chart. Values that
/// are no interval have no limit, so pass the values of a [`series`](crate::analysis::series).
pub fn stutter_limits(values: &[f64], factor: f64) -> Vec<f64> {
    let intervals = valid_intervals(values);
    let mean = intervals.iter().sum::<f64>() / intervals.len() as f64;
    let window = (mean.sqrt() * 10.0).round_ties_even() as usize;
    moving_baseline(&intervals, window.max(1))
        .into_iter()
        .map(|baseline| factor * baseline)
        .collect()
}

/// The class of every value, in the order of the values.
pub fn classify(values: &[f64], rule: StutterRule) -> Vec<Pace> {
    let mut limits = stutter_limits(values, rule.factor).into_iter();
    values
        .iter()
        .map(|&ms| {
            if !is_interval(ms) {
                Pace::Missing
            } else if limits.next().is_some_and(|limit| ms > limit) {
                Pace::Stutter
            } else if is_slower(ms, rule.slow_fps) {
                Pace::Slow
            } else {
                Pace::Smooth
            }
        })
        .collect()
}

/// Valid intervals split by [`classify`]. The three parts add up to all of them, in frames as well
/// as in time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Breakdown {
    pub smooth: Share,
    pub slow: Share,
    pub stutter: Share,
}

/// None without a valid interval.
pub fn breakdown(values: &[f64], rule: StutterRule) -> Option<Breakdown> {
    let intervals = valid_intervals(values);
    if intervals.is_empty() {
        return None;
    }
    let classes = classify(&intervals, rule);
    let share = |class: Pace| {
        let of_class = intervals.iter().zip(&classes);
        let part = of_class.filter_map(|(&ms, &found)| (found == class).then_some(ms));
        Share::of(&intervals, part)
    };
    Some(Breakdown {
        smooth: share(Pace::Smooth),
        slow: share(Pace::Slow),
        stutter: share(Pace::Stutter),
    })
}

/// Changes from one valid interval to the next, counted by their size: below 2 ms, from 2, from 4
/// and from 8 ms, and 12 ms or more ([`STEP_EDGES_MS`]).
///
/// Every change is in one class, and one of exactly an edge in the class above it. Count the runs
/// of a record one by one and add up, so that the seam between two runs is no change.
pub fn step_counts(values: &[f64]) -> [usize; 5] {
    let mut counts = [0; 5];
    for pair in valid_intervals(values).windows(2) {
        // In whole nanoseconds, because 8.2 - 6.2 is less than 2 in doubles.
        let step = nanoseconds(pair[1]).abs_diff(nanoseconds(pair[0]));
        counts[STEP_EDGES_MS.partition_point(|&edge| nanoseconds(edge) <= step)] += 1;
    }
    counts
}

/// Presents per burst, a sign of frame generation that no label reports.
///
/// Frame generation often presents the frames of a group back to back, as in 11 ms, 0.2 ms, 11 ms,
/// 0.2 ms. A present belongs to the burst of the one before it if it follows within a tenth of the
/// 90 % percentile. Recordings of frame generation at 2x and 6x give 2 and 6 that way, and one
/// without it gives 1. The rate of the bursts is about the rate of the game.
///
/// This is a hint and nothing else is derived from it. A runtime that spaces its presents evenly
/// also gives 1. None without a valid interval.
pub fn presents_per_burst(present_ms: &[f64]) -> Option<f64> {
    burst_stats(present_ms).map(|(mean, _)| mean)
}

/// Average group size and number of observed long-to-short transitions.
/// A single stall can raise the percentile in a short selection. Requiring
/// repeated transitions keeps that case out of user-facing warnings.
pub(super) fn burst_stats(present_ms: &[f64]) -> Option<(f64, usize)> {
    let threshold = percentiles_ms(present_ms, &[0.9])?[0] / 10.0;
    let intervals = valid_intervals(present_ms);
    let bursts = intervals.iter().filter(|&&ms| ms > threshold).count();
    let transitions = intervals
        .windows(2)
        .filter(|pair| pair[0] > threshold && pair[1] <= threshold)
        .count();
    Some((intervals.len() as f64 / bursts as f64, transitions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::testing::assert_close;

    #[test]
    fn a_spike_enters_the_baseline_with_its_predecessor() {
        // 50 is more than three times 10 and counts as 10, 30 is not and counts as itself.
        let found = moving_baseline(&[10.0, 30.0, 10.0, 50.0, 10.0], 3);
        let expected = [10.0, 20.0, 50.0 / 3.0, 50.0 / 3.0, 10.0];
        assert_eq!(found.len(), expected.len());
        for (found, expected) in found.into_iter().zip(expected) {
            assert_close(found, expected);
        }
    }

    #[test]
    fn the_baseline_window_grows_with_the_frame_time() {
        // At 16 ms the window is 40 frames. A second level enters it one frame at a time.
        let values = [[12.0; 60], [20.0; 60]].concat();
        let limits = stutter_limits(&values, 1.0);
        assert_close(limits[59], 12.0);
        assert_close(limits[69], 14.0);
        assert_close(limits[99], 20.0);
        assert!(stutter_limits(&[0.0], 2.5).is_empty());
    }

    #[test]
    fn one_rule_gives_classes_time_and_share() {
        let values = [10.0, 10.0, 40.0];
        let rule = StutterRule::default();
        assert_eq!(
            classify(&values, rule),
            [Pace::Smooth, Pace::Smooth, Pace::Stutter]
        );
        let parts = breakdown(&values, rule).unwrap();
        // The whole 40 ms, not 30 ms as in the pie chart that left out the first frame's time.
        assert_eq!((parts.stutter.frames, parts.stutter.ms), (1, 40.0));
        assert_close(parts.stutter.time_pct, 200.0 / 3.0);
        assert_close(parts.stutter.frames_pct, 100.0 / 3.0);
        assert_eq!((parts.smooth.frames, parts.smooth.ms), (2, 20.0));
        assert_eq!(parts.slow, Share::default());
    }

    #[test]
    fn slow_frames_are_no_stutters() {
        let rule = StutterRule::default();
        assert_eq!(classify(&[50.0; 3], rule), [Pace::Slow; 3]);
        // 25 FPS is not below 25 FPS.
        assert_eq!(classify(&[40.0; 3], rule), [Pace::Smooth; 3]);
        // A stutter below the limit stays a stutter.
        let parts = breakdown(&[10.0, 10.0, 100.0], rule).unwrap();
        assert_eq!((parts.slow.frames, parts.stutter.frames), (0, 1));
    }

    #[test]
    fn missing_values_keep_their_place_and_change_nothing() {
        let rule = StutterRule::default();
        let found = classify(&[10.0, 0.0, 10.0, f64::NAN, 40.0], rule);
        let expected = [
            Pace::Smooth,
            Pace::Missing,
            Pace::Smooth,
            Pace::Missing,
            Pace::Stutter,
        ];
        assert_eq!(found, expected);
        assert_eq!(
            breakdown(&[10.0, 0.0, 10.0, f64::NAN, 40.0], rule),
            breakdown(&[10.0, 10.0, 40.0], rule)
        );
        assert_eq!(breakdown(&[0.0], rule), None);
        assert!(classify(&[], rule).is_empty());
    }

    #[test]
    fn steps_are_counted_once_and_within_the_selection() {
        assert_eq!(step_counts(&[10.0, 10.0, 40.0]), [1, 0, 0, 0, 1]);
        assert_eq!(step_counts(&[10.0, 10.0]), [1, 0, 0, 0, 0]);
        // An undisplayed frame is no change of 10 ms and back.
        assert_eq!(step_counts(&[10.0, 0.0, 10.0]), [1, 0, 0, 0, 0]);
        assert_eq!(step_counts(&[10.0]), [0; 5]);
        // Steps of 2, 4, 8 and 12 ms, then the same in fractions that doubles round down.
        assert_eq!(
            step_counts(&[10.0, 12.0, 16.0, 24.0, 36.0]),
            [0, 1, 1, 1, 1]
        );
        for (from, to, class) in [(6.2, 8.2, 1), (4.2, 8.2, 2), (4.2, 12.2, 3), (4.4, 16.4, 4)] {
            assert_eq!(step_counts(&[from, to])[class], 1, "{from} to {to}");
        }
    }

    #[test]
    fn unlabelled_frame_generation_shows_in_bursts() {
        // Recorded with DLSS frame generation at 2x.
        let dlss = [0.324, 11.472, 0.234, 10.038, 0.205, 13.978, 0.293, 8.075];
        assert_close(presents_per_burst(&dlss).unwrap(), 2.0);
        let six = [20.1, 0.3, 0.2, 0.3, 0.2, 0.3].repeat(20);
        assert_close(presents_per_burst(&six).unwrap(), 6.0);
        // Uneven pacing, a stall and a very high frame rate are no bursts.
        assert_close(presents_per_burst(&[6.0, 14.0].repeat(50)).unwrap(), 1.0);
        let mut stall = vec![10.0; 99];
        stall.push(22_728.036_9);
        assert_close(presents_per_burst(&stall).unwrap(), 1.0);
        assert_close(presents_per_burst(&[0.5; 50]).unwrap(), 1.0);
        assert_eq!(presents_per_burst(&[0.0]), None);
    }
}
