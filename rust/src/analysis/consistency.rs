//! A target here is a reference for analysis of one recorded timeline.
//! The results are per run so neither a late sequence nor a step can span runs.
use super::{
    BUDGET_TOLERANCE_MS, Breakdown, STEP_EDGES_MS, Share, StutterRule, adaptive_stddev_fps,
    breakdown, exceeds_period, is_interval,
    stats::{is_slower, nanoseconds, quantile, valid_intervals},
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Consistency {
    pub target_fps: f64,
    pub period_ms: f64,
    /// Capture quantization margin used for both deadline comparisons.
    pub tolerance_ms: f64,
    pub valid: usize,
    /// Counts full durations of intervals above the target period.
    pub over: Share,
    pub over_by_ten_pct: Share,
    /// Only the amount beyond the period, as distinct from over.ms.
    pub excess_ms: f64,
    pub mean_absolute_error_ms: f64,
    pub longest_over_frames: usize,
    pub longest_over_ms: f64,
    pub mean_step_ms: Option<f64>,
    pub p99_step_ms: Option<f64>,
    pub max_step_ms: Option<f64>,
    /// Absolute differences between adjacent valid durations. Edges in ms are
    /// 2, 4, 8 and 12. Each boundary belongs to the higher bucket.
    pub step_counts: [usize; 5],
    pub adaptive_stddev_fps: Option<f64>,
    pub classes: Breakdown,
}

/// Use the same nanosecond resolution for comparisons, charts and buckets.
pub fn absolute_step(first_ms: f64, second_ms: f64) -> f64 {
    nanoseconds(first_ms).abs_diff(nanoseconds(second_ms)) as f64 / 1e6
}

/// Both desktop views and the CLI receive the same already validated
/// intervals. Compare the two deadlines at the resolution of the clock.
pub(crate) fn budget_shares(ms: &[f64], target_fps: f64) -> (Share, Share) {
    let period_ms = 1000. / target_fps;
    let share = |threshold: f64| {
        Share::of(
            ms,
            ms.iter().copied().filter(|&v| exceeds_period(v, threshold)),
        )
    };
    (share(period_ms), share(1.1 * period_ms))
}

/// Calculate spacing and budget statistics for a chosen timing and range.
/// Invalid intervals separate stretches of valid data. A single valid frame has no adjacent step.
pub fn consistency(values: &[f64], target_fps: f64) -> Option<Consistency> {
    if !(1.0..=1000.).contains(&target_fps) {
        return None;
    }
    let ms = valid_intervals(values);
    if ms.is_empty() {
        return None;
    }
    let period_ms = 1000. / target_fps;
    let (over, over_by_ten_pct) = budget_shares(&ms, target_fps);
    let mut steps = Vec::with_capacity(ms.len().saturating_sub(1));
    let (mut current, mut streak) = (0usize, 0f64);
    let (mut longest_over_frames, mut longest_over_ms) = (0usize, 0f64);
    let (mut errors, mut excess_ms, mut total_change) = (0., 0., 0.);
    let mut previous = None;
    let mut step_counts = [0usize; 5];
    for &duration in values {
        if !is_interval(duration) {
            previous = None;
            current = 0;
            streak = 0.;
            continue;
        }
        let error = duration - period_ms;
        errors += error.abs();
        if is_slower(duration, target_fps) {
            current += 1;
            streak += duration;
            excess_ms += error;
            longest_over_frames = longest_over_frames.max(current);
            longest_over_ms = longest_over_ms.max(streak);
        } else {
            current = 0;
            streak = 0.;
        }
        if let Some(before) = previous {
            let step = absolute_step(before, duration);
            step_counts[STEP_EDGES_MS.partition_point(|edge| *edge <= step)] += 1;
            steps.push(step);
            total_change += step;
        }
        previous = Some(duration);
    }
    steps.sort_unstable_by(f64::total_cmp);
    let (mean_step_ms, p99_step_ms) = if steps.is_empty() {
        (None, None)
    } else {
        (
            Some(total_change / steps.len() as f64),
            Some(quantile(steps.len(), 0.99, |i| steps[i])),
        )
    };
    let max_step_ms = steps.last().copied();
    drop(steps);
    Some(Consistency {
        target_fps,
        period_ms,
        tolerance_ms: BUDGET_TOLERANCE_MS,
        valid: ms.len(),
        over,
        over_by_ten_pct,
        excess_ms,
        mean_absolute_error_ms: errors / ms.len() as f64,
        longest_over_frames,
        longest_over_ms,
        mean_step_ms,
        p99_step_ms,
        max_step_ms,
        step_counts,
        adaptive_stddev_fps: adaptive_stddev_fps(&ms, 500.),
        classes: breakdown(&ms, StutterRule::default())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounded_frames_at_the_target_do_not_create_a_false_late_streak() {
        for (fps, ms) in [
            (60., 16.667),
            (60., 16.6667),
            (120., 8.333),
            (165., 6.061),
            (240., 4.167),
            (360., 2.778),
        ] {
            let values = [ms; 100];
            let c = consistency(&values, fps).unwrap();
            assert_eq!(c.over.frames, 0, "{fps} FPS, {ms} ms");
            assert_eq!(c.longest_over_frames, 0);
            assert_eq!(c.excess_ms, 0.);
            assert_eq!(super::super::below_fps(&values, fps).unwrap().frames, 0);
            let run = crate::model::Run {
                frames: values
                    .iter()
                    .enumerate()
                    .map(|(i, &ms)| crate::model::Frame {
                        time_s: i as f64 / fps,
                        present_ms: Some(ms),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let d = crate::diagnostics::inspect(&run, None, fps);
            assert_eq!(d.over_budget, 0);
            assert!(d.slowest.iter().all(|f| f.over_ms.is_none()));
        }
        assert_eq!(consistency(&[16.767], 60.).unwrap().over.frames, 1);
        let exact = consistency(&[10.001, 10.001001, 11.001, 11.001001], 100.).unwrap();
        assert_eq!(exact.over.frames, 3);
        assert_eq!(exact.over_by_ten_pct.frames, 1);
        assert!(exact.mean_absolute_error_ms > 0.5);
    }

    #[test]
    fn missing_presents_break_streaks_and_steps_but_a_display_interval_spans_drops() {
        use crate::{
            analysis::run_consistency,
            model::{Frame, Run, Timing},
        };
        let run = Run {
            frames: [Some(10.), None, Some(20.), Some(20.)]
                .into_iter()
                .enumerate()
                .map(|(i, ms)| Frame {
                    time_s: i as f64 * 0.01,
                    present_ms: ms,
                    display_ms: ms,
                    dropped: Some(ms.is_none()),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        for mode in [Timing::Present, Timing::Application] {
            let s = run_consistency(&run, mode, None, 120.).unwrap();
            assert_eq!(s.mean_step_ms, Some(0.));
            assert_eq!(s.step_counts, [1, 0, 0, 0, 0]);
            assert_eq!(s.longest_over_frames, 2);
            assert_eq!(s.longest_over_ms, 40.);
            assert_eq!(s.over.frames, 3);
        }
        let s = run_consistency(&run, Timing::Display, None, 120.).unwrap();
        assert_eq!(s.mean_step_ms, Some(5.));
        assert_eq!(s.longest_over_frames, 3);
    }
    #[test]
    fn equal_fps_can_hide_uneven_delivery() {
        let steady = consistency(&[10.; 100], 100.).unwrap();
        let uneven = consistency(&[6., 14.].repeat(50), 100.).unwrap();
        assert_eq!(steady.over.frames, 0);
        assert_eq!(steady.step_counts, [99, 0, 0, 0, 0]);
        assert_eq!(steady.p99_step_ms, Some(0.));
        assert_eq!(steady.adaptive_stddev_fps, Some(0.));
        assert_eq!(uneven.over.frames, 50);
        assert_eq!(uneven.over.time_pct, 70.);
        assert_eq!(uneven.step_counts, [0, 0, 0, 99, 0]);
        assert_eq!(uneven.p99_step_ms, Some(8.));
        assert_eq!(uneven.mean_step_ms, Some(8.));
        assert_eq!(uneven.longest_over_frames, 1);
        assert_eq!(uneven.excess_ms, 200.);
        assert_eq!(uneven.classes.stutter.frames, 0);
    }
    #[test]
    fn budget_boundaries_and_no_step_are_explicit() {
        let exact = consistency(&[1000. / 60.; 3], 60.).unwrap();
        assert_eq!(exact.over.frames, 0);
        let sample = consistency(&[0., 10., f64::NAN], 100.).unwrap();
        assert_eq!(sample.step_counts, [0; 5]);
        assert_eq!(sample.mean_step_ms, None);
        assert_eq!(sample.max_step_ms, None);
        assert_eq!(sample.p99_step_ms, None);
        assert_eq!(sample.adaptive_stddev_fps, None);
        for target in [0., -1., f64::NAN, 1001., f64::INFINITY] {
            assert!(consistency(&[10.], target).is_none());
        }
        assert!(consistency(&[], 100.).is_none());
        assert!(consistency(&[f64::NAN, -1., 0.], 100.).is_none());
    }
    #[test]
    fn duration_of_slowest_streak_can_differ_from_the_most_consecutive_frames() {
        let s = consistency(&[11., 11., 11., 10., 50., 10.], 100.).unwrap();
        assert_eq!(s.over_by_ten_pct.frames, 1);
        assert_eq!(s.longest_over_frames, 3);
        assert_eq!(s.longest_over_ms, 50.);
        assert_eq!(s.over.ms, 83.);
        assert_eq!(s.excess_ms, 43.);
    }
}
