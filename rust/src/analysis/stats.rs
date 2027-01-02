//! The definitions every statistic shares: which intervals are valid, how percentiles interpolate
//! and what the lows mean.

use serde::{Deserialize, Serialize};

/// The most bins [`histogram`] makes, whatever the caller asks for.
pub const MAX_BINS: usize = 65_536;

/// Whether a value can be the time between two frames: one nanosecond to one day. No recorder has a
/// finer clock, and a longer gap is a difference of timestamps that ran backwards.
pub fn is_interval(ms: f64) -> bool {
    (1e-6..=86_400_000.0).contains(&ms)
}

/// The valid intervals in their order.
pub(super) fn valid_intervals(values: &[f64]) -> Vec<f64> {
    values
        .iter()
        .copied()
        .filter(|&ms| is_interval(ms))
        .collect()
}

/// The valid intervals from the shortest to the longest. None if there are none.
pub(super) fn ascending(values: &[f64]) -> Option<Vec<f64>> {
    let mut sorted = valid_intervals(values);
    sorted.sort_unstable_by(f64::total_cmp);
    (!sorted.is_empty()).then_some(sorted)
}

/// Whole nanoseconds, for decisions that must not depend on how a decimal fraction rounds.
pub(super) fn nanoseconds(ms: f64) -> u64 {
    (ms * 1e6).round() as u64
}

/// Capture files commonly round durations or timestamps to a microsecond.
/// Differencing two rounded timestamps can add one full unit of uncertainty.
/// This affects only threshold decisions. Keep all original observations for statistics.
pub const BUDGET_TOLERANCE_MS: f64 = 0.001;

pub(crate) fn exceeds_period(ms: f64, period_ms: f64) -> bool {
    nanoseconds(ms) > nanoseconds(period_ms).saturating_add(nanoseconds(BUDGET_TOLERANCE_MS))
}

/// A rounded 16.667 ms sample is on target at 60 FPS.
pub(super) fn is_slower(ms: f64, fps: f64) -> bool {
    fps > 0.0 && exceeds_period(ms, 1000.0 / fps)
}

/// Frames per second when `frames` took `ms` altogether.
pub(super) fn rate(frames: usize, ms: f64) -> f64 {
    1000.0 * frames as f64 / ms
}

/// The R-8 quantile (Hyndman and Fan, type 8) of `count` values, which `at` returns in ascending
/// order. There must be at least one.
pub(super) fn quantile(count: usize, fraction: f64, at: impl Fn(usize) -> f64) -> f64 {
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

/// The frame rate `index` places above the lowest. Rates rise as durations fall, so it belongs to
/// the `index`-th longest of the ascending durations.
pub(super) fn rate_at(sorted: &[f64], index: usize) -> f64 {
    1000.0 / sorted[sorted.len() - 1 - index]
}

/// Mean of the slowest `fraction` of the ascending durations, at least one of them.
///
/// The R-8 rank says how many that are. If all durations differ, they are the ones at or above the
/// percentile. At a frame limit most frames last exactly as long as the percentile, and comparing
/// with it would count nearly the whole run.
pub(super) fn slowest_mean_ms(sorted: &[f64], fraction: f64) -> f64 {
    let count = sorted.len();
    // The double closest to 0.002 is a little off. A rank that is a whole number stays one.
    let rank = (count as f64 + 1.0 / 3.0) * fraction + 1.0 / 3.0 + 1e-9;
    let slowest = &sorted[count - (rank as usize).clamp(1, count)..];
    slowest.iter().sum::<f64>() / slowest.len() as f64
}

fn is_share(fraction: f64) -> bool {
    fraction > 0.0 && fraction <= 1.0
}

fn percentiles(
    values: &[f64],
    fractions: &[f64],
    at: fn(&[f64], usize) -> f64,
) -> Option<Vec<f64>> {
    let sorted = ascending(values)?;
    fractions
        .iter()
        .map(|&fraction| {
            (0.0..=1.0)
                .contains(&fraction)
                .then(|| quantile(sorted.len(), fraction, |index| at(&sorted, index)))
        })
        .collect()
}

/// R-8 percentiles of the durations in milliseconds, 0.5 being the median. None without a valid
/// interval or with a fraction outside `0..=1`.
pub fn percentiles_ms(values: &[f64], fractions: &[f64]) -> Option<Vec<f64>> {
    percentiles(values, fractions, |sorted, index| sorted[index])
}

/// R-8 percentiles of the frame rates `1000 / ms`, 0.01 being P1. None as in [`percentiles_ms`].
pub fn percentiles_fps(values: &[f64], fractions: &[f64]) -> Option<Vec<f64>> {
    percentiles(values, fractions, rate_at)
}

/// The "x% low average": 1000 divided by the mean duration of the slowest `fraction` of the frames.
/// `low1_fps` is the one for 0.01.
///
/// None without a valid interval or with a fraction outside `0 < fraction <= 1`.
pub fn low_average_fps(values: &[f64], fraction: f64) -> Option<f64> {
    let sorted = ascending(values)?;
    is_share(fraction).then(|| 1000.0 / slowest_mean_ms(&sorted, fraction))
}

/// The "x% low integral" of MSI Afterburner: the rate of the frame with which the slowest frames,
/// longest first, have taken up `fraction` of the total time.
///
/// The frame that reaches the share exactly is the answer. Both sides are whole numbers of
/// nanoseconds and billionths, so rounding cannot skip it: of 198 frames of 5 ms and one of 10 ms
/// the long one is exactly 1 % of the second, and the result is 100 FPS.
///
/// None without a valid interval or with a fraction outside `0 < fraction <= 1`.
pub fn low_integral_fps(values: &[f64], fraction: f64) -> Option<f64> {
    const WHOLE: u128 = 1_000_000_000;
    if !is_share(fraction) {
        return None;
    }
    let sorted = ascending(values)?;
    let total: u128 = sorted.iter().map(|&ms| u128::from(nanoseconds(ms))).sum();
    // The double closest to 0.01 is a little more than 1 %. Billionths make it 1 % again.
    let share = (fraction * WHOLE as f64).round() as u128;
    let mut elapsed = 0_u128;
    let reached = sorted.iter().rev().find(|&&ms| {
        elapsed += u128::from(nanoseconds(ms));
        elapsed * WHOLE >= total * share
    });
    reached.map(|&ms| 1000.0 / ms)
}

/// Valid intervals counted in `bins` equal classes as `(low, high, count)`, in milliseconds.
///
/// A class includes its lower edge, and only the last one its upper edge, so every interval is in
/// one class and the counts add up to the valid intervals. Equal intervals make a single class
/// without width. Without a valid interval, or for no bins, the result is empty.
pub fn histogram(values: &[f64], bins: usize) -> Vec<(f64, f64, usize)> {
    let Some(sorted) = ascending(values) else {
        return Vec::new();
    };
    let (low, high) = (sorted[0], sorted[sorted.len() - 1]);
    let bins = bins.min(if low == high { 1 } else { MAX_BINS });
    let edge = |index: usize| {
        if index == bins {
            high
        } else {
            low + (high - low) * index as f64 / bins as f64
        }
    };
    let mut start = 0;
    (0..bins)
        .map(|bin| {
            let (from, to) = (edge(bin), edge(bin + 1));
            let end = if bin + 1 == bins {
                sorted.len()
            } else {
                sorted.partition_point(|&ms| ms < to)
            };
            let count = end - start;
            start = end;
            (from, to, count)
        })
        .collect()
}

/// Part of a set of intervals in every unit it can be reported in, so that no label has to guess.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub frames: usize,
    pub ms: f64,
    /// Percentage of all frames.
    pub frames_pct: f64,
    /// Percentage of the time all frames took.
    pub time_pct: f64,
}

impl Share {
    /// `all` holds the valid intervals, at least one, and `part` some of them.
    pub(super) fn of(all: &[f64], part: impl IntoIterator<Item = f64>) -> Self {
        let (mut frames, mut ms) = (0_usize, 0.0);
        for interval in part {
            frames += 1;
            ms += interval;
        }
        Self {
            frames,
            ms,
            frames_pct: 100.0 * frames as f64 / all.len() as f64,
            time_pct: 100.0 * ms / all.iter().sum::<f64>(),
        }
    }
}

/// The frames slower than `fps`. None without a valid interval or for a limit that is no rate.
pub fn below_fps(values: &[f64], fps: f64) -> Option<Share> {
    let intervals = valid_intervals(values);
    if intervals.is_empty() || !is_interval(1000.0 / fps) {
        return None;
    }
    let slower = intervals.iter().copied().filter(|&ms| is_slower(ms, fps));
    Some(Share::of(&intervals, slower))
}

/// Standard deviation of the frame rate from its own average over the last `window_ms`, the
/// "adaptive STDEV" of CapFrameX, which uses 500 ms. A scene that slowly gets heavier raises
/// `stddev_ms` but hardly this. None with fewer than two valid intervals.
pub fn adaptive_stddev_fps(values: &[f64], window_ms: f64) -> Option<f64> {
    let intervals = valid_intervals(values);
    if intervals.len() < 2 {
        return None;
    }
    let (mut start, mut span_ms, mut rates, mut squares) = (0, 0.0, 0.0, 0.0);
    for (index, &ms) in intervals.iter().enumerate() {
        span_ms += ms;
        rates += 1000.0 / ms;
        while start < index && span_ms - intervals[start] >= window_ms {
            span_ms -= intervals[start];
            rates -= 1000.0 / intervals[start];
            start += 1;
        }
        let average = rates / (index - start + 1) as f64;
        squares += (1000.0 / ms - average).powi(2);
    }
    Some((squares / (intervals.len() - 1) as f64).sqrt())
}

/// The average FPS of the last `window_ms` at every valid point of a
/// [`series`](crate::analysis::series), for a readable curve. Like `avg_fps` it divides frames by
/// the time they took.
pub fn rolling_fps(points: &[(f64, f64)], window_ms: f64) -> Vec<(f64, f64)> {
    let points: Vec<(f64, f64)> = points
        .iter()
        .copied()
        .filter(|&(_, ms)| is_interval(ms))
        .collect();
    let (mut start, mut span_ms) = (0, 0.0);
    points
        .iter()
        .enumerate()
        .map(|(index, &(time_s, ms))| {
            span_ms += ms;
            while start < index && span_ms - points[start].1 >= window_ms {
                span_ms -= points[start].1;
                start += 1;
            }
            (time_s, rate(index - start + 1, span_ms))
        })
        .collect()
}

/// How far each run's result lies from the median of all results, in percent, to find outliers
/// among repeated runs. A run without a positive result has no deviation and does not move the
/// median.
pub fn deviations_pct(results: &[Option<f64>]) -> Vec<Option<f64>> {
    let usable = |result: Option<f64>| result.filter(|&value| value > 0.0 && value.is_finite());
    let mut sorted: Vec<f64> = results.iter().copied().filter_map(usable).collect();
    if sorted.is_empty() {
        return vec![None; results.len()];
    }
    sorted.sort_unstable_by(f64::total_cmp);
    let median = quantile(sorted.len(), 0.5, |index| sorted[index]);
    results
        .iter()
        .map(|&result| usable(result).map(|value| 100.0 * (value - median) / median))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::testing::assert_close;

    #[test]
    fn intervals_last_from_a_nanosecond_to_a_day() {
        for ms in [1e-6, 0.0001, 16.7, 22_728.036_9, 86_400_000.0] {
            assert!(is_interval(ms), "{ms}");
        }
        for ms in [
            0.0,
            -0.0,
            -10.0,
            1e-7,
            86_400_001.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert!(!is_interval(ms), "{ms}");
        }
    }

    #[test]
    fn percentiles_interpolate_as_r8() {
        // R: quantile(1:10, 0.25, type = 8) is 2.916667.
        let ten: Vec<f64> = (1_u32..=10).map(f64::from).collect();
        let found = percentiles_ms(&ten, &[0.0, 0.25, 0.5, 1.0]).unwrap();
        for (found, expected) in found.into_iter().zip([1.0, 35.0 / 12.0, 5.5, 10.0]) {
            assert_close(found, expected);
        }
        let hundred: Vec<f64> = (1_u32..=100).rev().map(f64::from).collect();
        let found = percentiles_ms(&hundred, &[0.01, 0.99]).unwrap();
        assert_close(found[0], 4.01 / 3.0);
        assert_close(found[1], 298.99 / 3.0);
    }

    #[test]
    fn rate_percentiles_are_not_reciprocal_durations() {
        let mut values = vec![10.0; 99];
        values.push(20.0);
        let fps = percentiles_fps(&values, &[0.01]).unwrap()[0];
        let ms = percentiles_ms(&values, &[0.99]).unwrap()[0];
        assert_close(fps, 200.5 / 3.0); // 66.833, and 1000 / ms would be 60.12
        assert_close(ms, 49.9 / 3.0);
        // The fastest frame has the highest rate.
        assert_eq!(
            percentiles_fps(&values, &[0.0, 1.0]),
            Some(vec![50.0, 100.0])
        );
    }

    #[test]
    fn percentiles_refuse_what_they_cannot_answer() {
        assert_eq!(percentiles_ms(&[], &[0.5]), None);
        assert_eq!(percentiles_ms(&[0.0, f64::NAN], &[0.5]), None);
        assert_eq!(percentiles_fps(&[10.0], &[0.5, 1.5]), None);
        assert_eq!(percentiles_fps(&[10.0], &[f64::NAN]), None);
        assert_eq!(percentiles_ms(&[10.0], &[]), Some(Vec::new()));
    }

    #[test]
    fn low_average_is_the_rate_of_the_mean_duration() {
        // One percent of 200 frames are the two of 30 and 40 ms: 28.57 FPS. The mean of their
        // rates would be 29.17 FPS.
        let mut values = vec![10.0; 197];
        values.extend([20.0, 30.0, 40.0]);
        assert_close(low_average_fps(&values, 0.01).unwrap(), 2000.0 / 70.0);
        assert_close(low_average_fps(&values, 0.001).unwrap(), 25.0);
        assert_close(low_average_fps(&values, 1.0).unwrap(), 200_000.0 / 2060.0);
        assert_close(low_average_fps(&[10.0; 7], 0.01).unwrap(), 100.0);
    }

    #[test]
    fn low_average_takes_one_percent_of_the_frames_even_if_p99_is_the_common_duration() {
        // 4,000 frames at a limit, 20 of them 60 ms long. The slowest 1 % are those 20 and 20 of
        // 10 ms. All 4,000 are at or above P99, and their average would be 97.56 FPS.
        let mut values = vec![10.0; 3980];
        values.extend([60.0; 20]);
        assert_close(low_average_fps(&values, 0.01).unwrap(), 40_000.0 / 1400.0);
        assert_close(low_average_fps(&values, 0.001).unwrap(), 1000.0 / 60.0);
        assert_close(low_average_fps(&values, 1.0).unwrap(), 4e6 / 41_000.0);
    }

    #[test]
    fn without_equal_durations_the_low_average_takes_the_frames_from_the_percentile_on() {
        for fraction in [0.01, 0.002, 0.001, 0.05, 0.5, 1.0] {
            for count in [1, 2, 3, 49, 50, 99, 100, 167, 333, 500, 833, 1000, 3049] {
                let values: Vec<f64> = (1..=count).map(f64::from).collect();
                let limit = percentiles_ms(&values, &[1.0 - fraction]).unwrap()[0];
                // The percentile of 833 values at 99.8 % is the 832nd, but for the last digits.
                let slowest = values.iter().filter(|&&ms| ms >= limit - 1e-6);
                let (frames, ms) = slowest.fold((0.0, 0.0), |(n, sum), ms| (n + 1.0, sum + ms));
                assert_close(
                    low_average_fps(&values, fraction).unwrap(),
                    1000.0 * frames / ms,
                );
            }
        }
    }

    #[test]
    fn low_integral_takes_the_frame_at_the_exact_cutoff() {
        // 10 ms are exactly 1 %, 0.2 % and 0.1 % of these totals.
        for (total_ms, fraction) in [(1000, 0.01), (5000, 0.002), (10_000, 0.001)] {
            let with_slowest = |ms: f64| {
                let mut values = vec![5.0; (total_ms - 10) / 5];
                values.insert(values.len() / 2, ms);
                low_integral_fps(&values, fraction).unwrap()
            };
            assert_close(with_slowest(10.0), 100.0);
            assert_close(with_slowest(9.999_999), 200.0);
            assert_close(with_slowest(10.000_001), 1000.0 / 10.000_001);
            assert_close(with_slowest(10.001), 1000.0 / 10.001);
        }
    }

    #[test]
    fn low_integral_weighs_by_time() {
        let low = |values: &[f64], fraction| low_integral_fps(values, fraction);
        assert_eq!(low(&[10.0, 100.0, 10.0, 10.0, 10.0], 0.01), Some(10.0));
        // From the slowest, 40 and 30 ms are exactly half of the 140 ms.
        let values = [10.0, 20.0, 40.0, 20.0, 10.0, 30.0, 10.0];
        assert_eq!(low(&values, 0.5), Some(1000.0 / 30.0));
        assert_eq!(low(&values, 0.51), Some(50.0));
        assert_eq!(low(&values, 1.0), Some(100.0));
        for fraction in [0.0, -0.01, 1.01, f64::NAN] {
            assert_eq!(low(&values, fraction), None);
            assert_eq!(low_average_fps(&values, fraction), None);
        }
        assert_eq!(low(&[0.0, f64::INFINITY], 0.01), None);
    }

    #[test]
    fn histogram_counts_every_interval_once() {
        let values: Vec<f64> = (1_u32..=11).map(f64::from).collect();
        // 6 lies on an edge and belongs to the class above it.
        let expected = [(1.0, 3.5, 3), (3.5, 6.0, 2), (6.0, 8.5, 3), (8.5, 11.0, 3)];
        assert_eq!(histogram(&values, 4), expected);
        for bins in [1, 2, 3, 7, 10, 1000] {
            let classes = histogram(&values, bins);
            assert_eq!(classes.len(), bins);
            assert_eq!(classes.iter().map(|class| class.2).sum::<usize>(), 11);
            assert!(classes.windows(2).all(|pair| pair[0].1 == pair[1].0));
        }
    }

    #[test]
    fn histogram_of_equal_or_missing_intervals() {
        assert_eq!(histogram(&[10.0; 3], 4), [(10.0, 10.0, 3)]);
        assert_eq!(
            histogram(&[10.0, 0.0, f64::NAN, 20.0], 1),
            [(10.0, 20.0, 2)]
        );
        assert!(histogram(&[0.0; 3], 4).is_empty());
        assert!(histogram(&[], 4).is_empty());
        assert!(histogram(&[10.0, 20.0], 0).is_empty());
        assert!(histogram(&[10.0; 3], 0).is_empty());
        assert_eq!(histogram(&[10.0, 20.0], usize::MAX).len(), MAX_BINS);
        // Neighbouring doubles leave most classes without width, but lose nothing.
        let next = f64::from_bits(10.0_f64.to_bits() + 1);
        let classes = histogram(&[10.0, next, next], 8);
        assert_eq!(classes.iter().map(|class| class.2).sum::<usize>(), 3);
    }

    #[test]
    fn a_rate_does_not_overflow_with_many_frames() {
        // One frame more than a 32-bit count of milliseconds holds.
        assert_eq!(rate(2_147_484, 21_474_840.0), 100.0);
    }

    #[test]
    fn a_share_names_frames_and_time() {
        let share = below_fps(&[10.0, 10.0, 0.0, 40.0], 60.0).unwrap();
        assert_eq!((share.frames, share.ms), (1, 40.0));
        assert_close(share.frames_pct, 100.0 / 3.0);
        assert_close(share.time_pct, 200.0 / 3.0);
        for fps in 1_u32..=500 {
            let fps = f64::from(fps);
            // A frame at the limit is not below it.
            assert_eq!(below_fps(&[1000.0 / fps], fps), Some(Share::default()));
        }
        assert_eq!(below_fps(&[], 60.0), None);
        for fps in [0.0, -60.0, f64::NAN, f64::INFINITY] {
            assert_eq!(below_fps(&[10.0], fps), None);
        }
    }

    #[test]
    fn adaptive_deviation_follows_the_scene() {
        assert_close(
            adaptive_stddev_fps(&[400.0, 100.0, 400.0], 500.0).unwrap(),
            3.75,
        );
        assert_eq!(adaptive_stddev_fps(&[10.0; 90], 500.0), Some(0.0));
        assert_eq!(adaptive_stddev_fps(&[10.0, 0.0], 500.0), None);
    }

    #[test]
    fn rolling_rate_averages_the_last_window() {
        let intervals = [vec![10.0; 100], vec![0.0], vec![20.0; 50]].concat();
        let points: Vec<(f64, f64)> = (0_u32..).map(f64::from).zip(intervals).collect();
        let curve = rolling_fps(&points, 500.0);
        assert_eq!(curve.len(), 150);
        assert_close(curve[0].1, 100.0);
        assert_close(curve[99].1, 100.0);
        // Five frames of 20 ms and 40 of 10 ms are the last 500 ms.
        assert_eq!(curve[104].0, 105.0);
        assert_close(curve[104].1, 90.0);
        assert_close(curve[149].1, 50.0);
        assert!(rolling_fps(&[], 500.0).is_empty());
    }

    #[test]
    fn deviations_ignore_runs_without_a_result() {
        let results = [Some(100.0), Some(101.0), None, Some(80.0), Some(f64::NAN)];
        let expected = [Some(0.0), Some(1.0), None, Some(-20.0), None];
        assert_eq!(deviations_pct(&results), expected);
        assert_eq!(deviations_pct(&[None, Some(0.0)]), [None, None]);
    }
}
