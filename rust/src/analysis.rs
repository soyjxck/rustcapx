//! Timing analysis of recorded or live frames. Everything here is pure, leaves its input as it is
//! and returns unrounded numbers.
//!
//! [`series`] picks the intervals of one [`Timing`], and [`analyze`] summarizes exactly those, so a
//! chart and the numbers beside it cannot disagree. What the numbers mean:
//!
//! - A valid interval lasts one nanosecond to one day. Zero, negative, NaN, infinite and absent
//!   values are `missing` and never count as frames: 10, 0 and 10 ms are 100 FPS with one value
//!   missing, not 150 FPS.
//! - `avg_fps` is the number of frames divided by the time they took.
//! - `p1_fps` and `p01_fps` are the 1 % and 0.1 % percentiles of the frame *rates*, `p99_ms` and
//!   `p999_ms` those of the *durations* at 99 % and 99.9 %. All of them interpolate as R-8, like
//!   CapFrameX. One is not the reciprocal of the other.
//! - `low1_fps` and `low01_fps` are the "1% low average" and its 0.1 % sibling, which average
//!   durations: 1000 divided by the mean interval of the slowest 1 % or 0.1 % of the frames, which
//!   their rank selects. CapFrameX takes every frame at or above the 99 % or 99.9 % duration
//!   percentile. That differs only where several frames have the duration of the percentile, as
//!   most have at a frame limit. The "low integral" weighs by time instead, see
//!   [`low_integral_fps`].
//! - `stddev_ms` is the sample standard deviation, zero for a single frame.
//! - `stutter_count`, `stutter_ms` and `stutter_pct` come from the same frames, those that
//!   [`StutterRule`] calls a stutter by default. `stutter_pct` is their percentage of the *time*.

mod consistency;
mod labels;
mod pacing;
mod pattern;
mod placement;
mod stats;

#[cfg(feature = "desktop")]
pub(crate) use consistency::budget_shares;
pub use consistency::{Consistency, absolute_step, consistency};
pub use labels::separates_application;
pub use pacing::{
    Breakdown, Pace, STEP_EDGES_MS, StutterRule, breakdown, classify, presents_per_burst,
    step_counts, stutter_limits,
};
pub(crate) use pattern::row_pattern;
pub use pattern::{PresentationPattern, burst_hint, effective_timing, presentation_pattern};
pub(crate) use placement::place;
pub(crate) use stats::exceeds_period;
pub use stats::{
    BUDGET_TOLERANCE_MS, MAX_BINS, Share, adaptive_stddev_fps, below_fps, deviations_pct,
    histogram, is_interval, low_average_fps, low_integral_fps, percentiles_fps, percentiles_ms,
    rolling_fps,
};

use crate::model::{Frame, Metrics, Run, Timing, Window};
use labels::application_frames;
use stats::{ascending, quantile, rate, rate_at, slowest_mean_ms, valid_intervals};

/// The valid intervals of a timing as `(time_s, interval_ms)`, in recorded order.
///
/// - `Present` takes `present_ms` of every row, generated frames included.
/// - `Display` takes `display_ms` of every row. A frame that never reached the screen has none. The
///   interval of the next displayed frame already spans it, so no time is lost.
/// - `Application` is the cadence of the frames the game rendered. The `present_ms` of such a frame
///   only reaches back to a generated neighbour. In a run that labels generated or repeated frames
///   the intervals are therefore the differences between the timestamps of successive application
///   frames, across whatever was presented in between. The first of them has no predecessor and
///   is missing. Without such labels nothing can be told apart and the result is `Present`:
///   [`separates_application`] tells which it was.
///
/// An interval belongs to the frame that ends it. A range only selects frames by their time. It
/// does not change their intervals, not even that of the first one inside.
pub fn series(run: &Run, timing: Timing, range: Option<Window>) -> Vec<(f64, f64)> {
    select(run, timing, range).points
}

/// Frame spacing within one run. Never create an artificial step by joining
/// the end of one recording to the start of another.
pub fn run_consistency(
    run: &Run,
    timing: Timing,
    range: Option<Window>,
    reference_fps: f64,
) -> Option<Consistency> {
    let intervals = select(run, timing, range).spacing(None);
    consistency(&intervals, reference_fps)
}

/// The metrics of [`series`]. None without a valid interval.
///
/// `missing` counts the selected frames without one, so `valid + missing` is the number of rows, or
/// for an `Application` timing of its own the number of application frames.
pub fn analyze(run: &Run, timing: Timing, range: Option<Window>) -> Option<Metrics> {
    analyze_runs([run], timing, range)
}

/// The metrics of repeated runs as one sample in which every frame weighs the same, as in an
/// aggregated record. The range applies to each run's own time.
///
/// The last frame of a run and the first of the next are no neighbours: stutters are judged run by
/// run. Do not pass the swap chains of one recording. They present at the same time, and their
/// frames do not add up to a frame rate.
pub fn analyze_runs<'a>(
    runs: impl IntoIterator<Item = &'a Run>,
    timing: Timing,
    range: Option<Window>,
) -> Option<Metrics> {
    let mut intervals: Vec<Vec<f64>> = Vec::new();
    let mut missing = 0;
    for run in runs {
        let selection = select(run, timing, range);
        missing += selection.missing;
        intervals.push(selection.points.into_iter().map(|(_, ms)| ms).collect());
    }
    measure(&intervals, missing)
}

/// The metrics of plain intervals in milliseconds, in their order. None without a valid one.
pub fn summarize(values: &[f64]) -> Option<Metrics> {
    let intervals = valid_intervals(values);
    let missing = values.len() - intervals.len();
    measure(&[intervals], missing)
}

fn measure(runs: &[Vec<f64>], missing: usize) -> Option<Metrics> {
    measure_with(runs, missing, |metrics, _| metrics)
}

/// The overlay also shows the 0.2% tail. Use the same sorted sample for
/// all three percentiles and lows, without changing the archive schema.
#[cfg(feature = "hud")]
pub(crate) struct HudMetrics {
    pub metrics: Metrics,
    pub p02_fps: Option<f64>,
    pub low02_fps: Option<f64>,
}

#[cfg(feature = "hud")]
pub(crate) fn hud_metrics(valid: &[f64]) -> Option<HudMetrics> {
    debug_assert!(valid.iter().copied().all(is_interval));
    measure_with(&[valid], 0, |metrics, sorted| {
        let enough = sorted.len() >= 500;
        HudMetrics {
            metrics,
            p02_fps: enough.then(|| quantile(sorted.len(), 0.002, |index| rate_at(sorted, index))),
            low02_fps: enough.then(|| 1000. / slowest_mean_ms(sorted, 0.002)),
        }
    })
}

fn measure_with<T, S: std::borrow::Borrow<[f64]>>(
    runs: &[S],
    missing: usize,
    finish: impl FnOnce(Metrics, &[f64]) -> T,
) -> Option<T> {
    // The HUD and single-run analysis already have contiguous intervals.
    // Only a pooled result needs another full-length buffer.
    let joined;
    let intervals = match runs {
        [run] => run.borrow(),
        _ => {
            joined = runs.concat();
            joined.as_slice()
        }
    };
    let sorted = ascending(intervals)?;
    let valid = sorted.len();
    let total_ms: f64 = intervals.iter().sum();
    let mean_ms = total_ms / valid as f64;
    // Summing a repeated decimal interval may round its mean. The true
    // spread of a constant sequence is exactly zero, even on a long run.
    let squares: f64 = if sorted[0] == sorted[valid - 1] {
        0.
    } else {
        intervals.iter().map(|ms| (ms - mean_ms).powi(2)).sum()
    };
    let fps_at = |index: usize| rate_at(&sorted, index);
    let ms_at = |index: usize| sorted[index];
    let stutters = Share::of(
        intervals,
        runs.iter().flat_map(|run| stutters(run.borrow())),
    );
    let metrics = Metrics {
        valid,
        missing,
        mean_ms,
        avg_fps: rate(valid, total_ms),
        p1_fps: quantile(valid, 0.01, fps_at),
        p01_fps: quantile(valid, 0.001, fps_at),
        low1_fps: 1000.0 / slowest_mean_ms(&sorted, 0.01),
        low01_fps: 1000.0 / slowest_mean_ms(&sorted, 0.001),
        p99_ms: quantile(valid, 0.99, ms_at),
        p999_ms: quantile(valid, 0.999, ms_at),
        min_ms: sorted[0],
        max_ms: sorted[valid - 1],
        stddev_ms: (squares / (valid - 1).max(1) as f64).sqrt(),
        stutter_ms: stutters.ms,
        stutter_count: stutters.frames,
        stutter_pct: stutters.time_pct,
    };
    Some(finish(metrics, &sorted))
}

fn stutters(intervals: &[f64]) -> impl Iterator<Item = f64> + '_ {
    let classes = classify(intervals, StutterRule::default());
    let classified = intervals.iter().zip(classes);
    classified.filter_map(|(&ms, class)| (class == Pace::Stutter).then_some(ms))
}

fn selected(range: Option<Window>, frame: &Frame) -> bool {
    range.is_none_or(|window| window.contains(frame.time_s))
}

#[derive(Default)]
pub(crate) struct Selection {
    points: Vec<(f64, f64)>,
    missing: usize,
    // Index of each valid interval immediately following a discontinuity: a missing interval,
    // a frame outside the range or a hole in the recording.
    breaks: Vec<usize>,
}

impl std::ops::Deref for Selection {
    type Target = [(f64, f64)];
    fn deref(&self) -> &Self::Target {
        &self.points
    }
}

impl Selection {
    pub(crate) fn gap_before(&self, index: usize) -> bool {
        self.breaks.binary_search(&index).is_ok()
    }

    /// Spacing statistics preserve boundaries. A zero separates stretches
    /// and never counts as a measured frame or contributes elapsed time.
    pub(crate) fn spacing(&self, range: Option<Window>) -> Vec<f64> {
        let mut values = Vec::with_capacity(self.points.len() + self.breaks.len());
        let mut previous = None;
        for (index, &(t, ms)) in self.points.iter().enumerate() {
            if range.is_some_and(|w| !w.contains(t)) {
                continue;
            }
            if previous.is_some_and(|i| i + 1 != index || self.gap_before(index)) {
                values.push(0.);
            }
            values.push(ms);
            previous = Some(index);
        }
        values
    }
}

pub(crate) fn select(run: &Run, timing: Timing, range: Option<Window>) -> Selection {
    let mut selection = Selection::default();
    let mut gap = false;
    let mut add = |frame: &Frame, interval_ms: Option<f64>| {
        if !selected(range, frame) {
            gap = true;
            return;
        }
        match interval_ms {
            Some(ms) if is_interval(ms) && frame.time_s.is_finite() => {
                if gap && !selection.points.is_empty() {
                    selection.breaks.push(selection.points.len());
                }
                gap = false;
                selection.points.push((frame.time_s, ms));
            }
            _ => {
                selection.missing += 1;
                // The next displayed interval already spans undisplayed frames.
                // A missing present interval carries no such information.
                gap |= timing != Timing::Display;
            }
        }
    };
    match timing {
        Timing::Display => {
            for frame in &run.frames {
                add(frame, frame.display_ms);
            }
        }
        Timing::Application if separates_application(run) => {
            // Also follows the frames before the range, for the interval of the first one in it.
            let mut previous_s: Option<f64> = None;
            for frame in application_frames(run) {
                add(
                    frame,
                    previous_s.map(|start_s| elapsed_ms(start_s, frame.time_s)),
                );
                previous_s = Some(frame.time_s);
            }
        }
        Timing::Present | Timing::Application => {
            for frame in &run.frames {
                add(frame, frame.present_ms);
            }
        }
    }
    let Selection { points, breaks, .. } = &mut selection;
    let placed = place(points).enumerate();
    breaks.extend(placed.filter_map(|(index, placed)| placed.after_hole.then_some(index)));
    breaks.sort_unstable();
    breaks.dedup();
    selection
}

/// Rounded to the nanosecond, which is finer than any recorded clock. Subtracting seconds leaves
/// noise in the last digits, and a steady cadence would not be steady any more.
fn elapsed_ms(from_s: f64, to_s: f64) -> f64 {
    ((to_s - from_s) * 1e9).round() / 1e6
}

#[cfg(test)]
mod testing {
    use crate::model::{Frame, Run};

    /// Equal but for the rounding of double operations.
    #[track_caller]
    pub fn assert_close(actual: f64, expected: f64) {
        let slack = 1e-9 * expected.abs().max(1.0);
        assert!(
            (actual - expected).abs() <= slack,
            "{actual} instead of {expected}"
        );
    }

    /// A run of `(time in ms, present_ms, frame_type)` rows.
    pub fn labelled(rows: &[(f64, f64, &str)]) -> Run {
        let frames = rows.iter().map(|&(time_ms, present_ms, label)| Frame {
            time_s: time_ms / 1000.0,
            present_ms: Some(present_ms),
            frame_type: Some(label.to_owned()),
            ..Frame::default()
        });
        Run {
            frames: frames.collect(),
            ..Run::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{assert_close, labelled};
    use super::*;

    fn window(start_s: f64, end_s: f64) -> Option<Window> {
        Some(Window { start_s, end_s })
    }

    /// Unlabelled rows with the given present intervals, one every 10 ms.
    fn presents(intervals: &[f64]) -> Run {
        let rows: Vec<_> = intervals
            .iter()
            .zip(0_u32..)
            .map(|(&ms, index)| (10.0 * f64::from(index), ms, ""))
            .collect();
        labelled(&rows)
    }

    #[test]
    fn an_invalid_row_is_missing_and_no_frame() {
        let run = presents(&[10.0, 0.0, 10.0]);
        let metrics = analyze(&run, Timing::Present, None).unwrap();
        assert_eq!((metrics.valid, metrics.missing), (2, 1));
        assert_close(metrics.avg_fps, 100.0); // 150 FPS if the empty row were a frame
        let points = series(&run, Timing::Present, None);
        assert_eq!(points, [(0.0, 10.0), (0.02, 10.0)]);
    }

    #[test]
    fn a_constant_decimal_interval_has_no_spread_to_compare_against() {
        for period in [16.667, 1000. / 165., 1000. / 144., 8.333] {
            assert_eq!(summarize(&vec![period; 3_049]).unwrap().stddev_ms, 0.);
        }
    }

    #[test]
    fn plain_values_follow_the_same_rule() {
        let mixed = [10.0, 20.0, 0.0, -1.0, f64::NAN, f64::INFINITY, 1e15];
        let metrics = summarize(&mixed).unwrap();
        assert_eq!((metrics.valid, metrics.missing), (2, 5));
        assert_close(metrics.avg_fps, 200.0 / 3.0);
        assert_close(metrics.mean_ms, 15.0);
        assert_eq!(summarize(&[]), None);
        assert_eq!(summarize(&[0.0, f64::NAN]), None);
        let single = summarize(&[20.0]).unwrap();
        assert_eq!((single.stddev_ms, single.p1_fps), (0.0, 50.0));
        assert_eq!((single.low1_fps, single.p999_ms), (50.0, 20.0));
    }

    #[test]
    fn a_hole_in_the_recording_separates_its_sides_but_a_long_frame_does_not() {
        // 10 s of frames, nothing for 10 s and frames again. The first interval after that does
        // not say that it took so long.
        let steady = |from_s: f64| {
            (0_u32..600).map(move |index| Frame {
                time_s: from_s + f64::from(index) / 60.0,
                present_ms: Some(1000.0 / 60.0),
                display_ms: Some(1000.0 / 60.0),
                ..Frame::default()
            })
        };
        let mut run = Run {
            frames: steady(0.0).chain(steady(20.0)).collect(),
            ..Run::default()
        };
        for timing in [Timing::Present, Timing::Display, Timing::Application] {
            let selection = select(&run, timing, None);
            assert!(selection.gap_before(600), "{timing:?}");
            assert_eq!(selection.breaks, [600]);
            // The step across the hole is none, and the numbers stay those of the intervals.
            assert_eq!(selection.spacing(None)[600], 0.0);
            let metrics = analyze(&run, timing, None).unwrap();
            assert_eq!((metrics.valid, metrics.missing), (1200, 0));
            assert_close(metrics.avg_fps, 60.0);
        }
        // A frame of ten seconds is stamped where it ends or where it begins.
        let long_ms = 1000.0 * (20.0 - 599.0 / 60.0);
        run.frames[600].present_ms = Some(long_ms);
        assert!(select(&run, Timing::Present, None).breaks.is_empty());
        run.frames[600].present_ms = Some(1000.0 / 60.0);
        run.frames[599].present_ms = Some(long_ms);
        assert!(select(&run, Timing::Present, None).breaks.is_empty());
        // A missing interval next to the hole is one boundary, not two.
        run.frames[599].present_ms = None;
        assert_eq!(select(&run, Timing::Present, None).breaks, [599]);
    }

    #[test]
    fn display_and_present_timing_stay_apart() {
        // The second frame was presented but never displayed.
        let mut run = presents(&[10.0, 10.0, 10.0]);
        for (frame, display_ms) in run.frames.iter_mut().zip([20.0, 0.0, 20.0]) {
            frame.display_ms = Some(display_ms);
        }
        let present = analyze(&run, Timing::Present, None).unwrap();
        let display = analyze(&run, Timing::Display, None).unwrap();
        assert_eq!((present.valid, present.missing), (3, 0));
        assert_eq!((display.valid, display.missing), (2, 1));
        assert_close(present.avg_fps, 100.0);
        assert_close(display.avg_fps, 50.0);
        // Without display times there is no displayed rate, and no other one in its place.
        assert_eq!(analyze(&presents(&[10.0]), Timing::Display, None), None);
    }

    #[test]
    fn a_window_includes_both_ends() {
        let run = presents(&[1.0, 2.0, 3.0, 4.0]);
        let points = series(&run, Timing::Present, window(0.01, 0.02));
        assert_eq!(points, [(0.01, 2.0), (0.02, 3.0)]);
        for empty in [
            window(0.011, 0.019),
            window(0.02, 0.01),
            window(f64::NAN, 1.0),
        ] {
            assert_eq!(analyze(&run, Timing::Present, empty), None);
        }
        assert_eq!(analyze(&Run::default(), Timing::Present, None), None);
    }

    #[test]
    fn a_frame_without_a_time_is_missing() {
        let mut run = presents(&[10.0, 10.0]);
        run.frames[1].time_s = f64::NAN;
        let metrics = analyze(&run, Timing::Present, None).unwrap();
        assert_eq!((metrics.valid, metrics.missing), (1, 1));
        assert_eq!(series(&run, Timing::Present, None).len(), 1);
    }

    #[test]
    fn an_average_hides_what_p1_shows() {
        let even = summarize(&[10.0; 100]).unwrap();
        let uneven = summarize(&[6.0, 14.0].repeat(50)).unwrap();
        assert_close(even.avg_fps, 100.0);
        assert_close(uneven.avg_fps, 100.0);
        assert_close(even.p1_fps, 100.0);
        assert_close(uneven.p1_fps, 1000.0 / 14.0);
        assert_eq!(even.stddev_ms, 0.0);
        assert_close(uneven.stddev_ms, 4.020151261036848);
        assert_eq!((even.stutter_count, uneven.stutter_count), (0, 0));
    }

    #[test]
    fn one_long_frame_in_a_hundred() {
        let mut values = vec![10.0; 99];
        values.push(20.0);
        let metrics = summarize(&values).unwrap();
        assert_close(metrics.p1_fps, 200.5 / 3.0); // 66.833
        assert_close(metrics.p99_ms, 49.9 / 3.0);
        assert_eq!((metrics.p01_fps, metrics.p999_ms), (50.0, 20.0));
        assert_eq!((metrics.low1_fps, metrics.low01_fps), (50.0, 50.0));
        assert_eq!((metrics.min_ms, metrics.max_ms), (10.0, 20.0));
        assert_close(metrics.mean_ms, 10.1);
    }

    #[test]
    fn stutter_numbers_describe_the_same_frames() {
        let metrics = summarize(&[10.0, 10.0, 40.0]).unwrap();
        assert_eq!((metrics.stutter_count, metrics.stutter_ms), (1, 40.0));
        assert_close(metrics.stutter_pct, 200.0 / 3.0);
    }

    #[test]
    fn application_timing_spans_generated_frames() {
        let run = labelled(&[
            (0.0, 10.0, "Application"),
            (10.0, 10.0, "Generated"),
            (20.0, 10.0, "Application"),
            (30.0, 10.0, "Generated"),
        ]);
        let present = analyze(&run, Timing::Present, None).unwrap();
        assert_eq!((present.valid, present.missing), (4, 0));
        assert_close(present.avg_fps, 100.0);
        // Dropping the generated rows would leave two intervals of 10 ms and still say 100 FPS.
        let application = analyze(&run, Timing::Application, None).unwrap();
        assert_eq!((application.valid, application.missing), (1, 1));
        assert_close(application.avg_fps, 50.0);
        let points = series(&run, Timing::Application, None);
        assert_eq!(points, [(0.02, 20.0)]);
    }

    #[test]
    fn application_timing_of_pairs_and_groups() {
        // Generated and rendered frame share a start time, which captures spread by 0.1 ms.
        let pairs = (0_u32..50).flat_map(|pair| {
            let start = 20.0 * f64::from(pair);
            [
                (start, 19.9, "Intel XeSS-FG"),
                (start + 0.1, 0.1, "Application"),
            ]
        });
        let run = labelled(&pairs.collect::<Vec<_>>());
        assert_close(analyze(&run, Timing::Present, None).unwrap().avg_fps, 100.0);
        let points = series(&run, Timing::Application, None);
        assert_eq!(points.len(), 49);
        assert!(points.iter().all(|&(_, ms)| ms == 20.0), "{points:?}");
        let metrics = analyze(&run, Timing::Application, None).unwrap();
        assert_eq!((metrics.avg_fps, metrics.stddev_ms), (50.0, 0.0));
        assert_eq!(
            histogram(&points.iter().map(|p| p.1).collect::<Vec<_>>(), 9).len(),
            1
        );

        // Three generated frames per rendered one, which comes first here.
        let groups = (0_u32..10).flat_map(|group| {
            let start = 40.0 * f64::from(group);
            [
                (start, 39.7, "Application"),
                (start + 0.1, 0.1, "AMD FSR-FG"),
                (start + 0.1, 0.1, "AMD FSR-FG"),
                (start + 0.1, 0.1, "AMD FSR-FG"),
            ]
        });
        let run = labelled(&groups.collect::<Vec<_>>());
        let metrics = analyze(&run, Timing::Application, None).unwrap();
        assert_eq!((metrics.valid, metrics.avg_fps), (9, 25.0));
    }

    #[test]
    fn a_window_does_not_change_application_intervals() {
        // Frame generation starts after the third frame.
        let run = labelled(&[
            (0.0, 10.0, "Application"),
            (10.0, 10.0, "Application"),
            (20.0, 10.0, "Application"),
            (25.0, 5.0, "AMD AFMF"),
            (30.0, 5.0, "Application"),
            (35.0, 5.0, "AMD AFMF"),
            (40.0, 5.0, "Application"),
        ]);
        let all = series(&run, Timing::Application, None);
        assert_eq!(
            all,
            [(0.01, 10.0), (0.02, 10.0), (0.03, 10.0), (0.04, 10.0)]
        );
        // The window begins between two application frames, and the first in it keeps its 10 ms.
        let part = series(&run, Timing::Application, window(0.021, 0.04));
        assert_eq!(part, all[2..]);
        let metrics = analyze(&run, Timing::Application, window(0.021, 0.04)).unwrap();
        assert_eq!((metrics.valid, metrics.missing), (2, 0));
        // A window without a label uses the same intervals as the whole run.
        let before = series(&run, Timing::Application, window(0.0, 0.02));
        assert_eq!(before, all[..2]);
    }

    #[test]
    fn application_timing_without_labels_is_present_timing() {
        // Frame generation that nothing labels, as DLSS does it.
        let mut run = presents(&[11.0, 0.2, 12.0, 0.3]);
        for label in ["", "Application", "Unknown"] {
            for frame in &mut run.frames {
                frame.frame_type = Some(label.to_owned());
            }
            assert!(!separates_application(&run), "{label}");
            let present = analyze(&run, Timing::Present, None);
            assert_eq!(present.as_ref().map(|metrics| metrics.valid), Some(4));
            assert_eq!(analyze(&run, Timing::Application, None), present);
        }
    }

    #[test]
    fn broken_timestamps_cost_only_the_intervals_they_touch() {
        let run = labelled(&[
            (0.0, 10.0, "Application"),
            (10.0, 10.0, "Intel XeSS-FG"),
            (20.0, 10.0, "Application"),
            (f64::NAN, 20.0, "Application"),
            (60.0, 20.0, "Application"),
            (50.0, 20.0, "Application"),
            (70.0, 20.0, "Application"),
        ]);
        let points = series(&run, Timing::Application, None);
        assert_eq!(points, [(0.02, 20.0), (0.07, 20.0)]);
        let metrics = analyze(&run, Timing::Application, None).unwrap();
        assert_eq!((metrics.valid, metrics.missing), (2, 4));
    }

    #[test]
    fn a_run_of_generated_frames_has_no_application_timing() {
        let run = labelled(&[(0.0, 10.0, "AMD AFMF"), (10.0, 10.0, "AMD AFMF")]);
        assert_eq!(analyze(&run, Timing::Application, None), None);
        assert!(analyze(&run, Timing::Present, None).is_some());
    }

    #[test]
    fn runs_are_pooled_without_a_seam() {
        let runs = [presents(&[10.0; 20]), presents(&[40.0; 20])];
        let pooled = analyze_runs(&runs, Timing::Present, None).unwrap();
        assert_eq!((pooled.valid, pooled.stutter_count), (40, 0));
        assert_close(pooled.avg_fps, 40.0);
        // Put end to end, the first slow frames would read as stutters.
        let joined = summarize(&[[10.0; 20], [40.0; 20]].concat()).unwrap();
        assert!(joined.stutter_count > 0);

        let part = analyze_runs(&runs, Timing::Present, window(0.0, 0.0)).unwrap();
        assert_eq!((part.valid, part.mean_ms), (2, 25.0));
        assert_eq!(analyze_runs([], Timing::Present, None), None);
    }

    /// Intervals of 8 to 12 ms with some spikes and empty rows, the same on every machine.
    fn jittered(count: usize) -> Vec<f64> {
        let mut state = 2026_u64;
        let mut uniform = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as f64 / (1_u64 << 31) as f64
        };
        let interval = |_| {
            let ms = 8.0 + 4.0 * uniform();
            let ms = match uniform() {
                chance if chance < 0.01 => ms * 6.0,
                chance if chance < 0.02 => 0.0,
                _ => ms,
            };
            (ms * 1e4 + 0.5).floor() / 1e4
        };
        (0..count).map(interval).collect()
    }

    /// The expected numbers come from a separate implementation of the formulas in CapFrameX's
    /// `FrametimeStatisticProvider` in another language, with exact decimals for the low integral.
    #[test]
    fn a_long_series_matches_the_reference() {
        let values = jittered(3000);
        assert_eq!(values[..4], [8.197, 11.1856, 10.9396, 8.2983]);
        let metrics = summarize(&values).unwrap();
        assert_eq!((metrics.valid, metrics.missing), (2970, 30));
        assert_close(metrics.mean_ms, 10.459591649831651);
        assert_close(metrics.avg_fps, 95.60602683911615);
        assert_close(metrics.p1_fps, 83.35805367961906);
        assert_close(metrics.p01_fps, 14.533380263038621);
        assert_close(metrics.low1_fps, 17.757063833980926);
        assert_close(metrics.low01_fps, 14.189589949229646);
        assert_close(metrics.p99_ms, 11.996441333333333);
        assert_close(metrics.p999_ms, 68.80738953333346);
        assert_eq!((metrics.min_ms, metrics.max_ms), (8.0013, 71.7168));
        assert_close(metrics.stddev_ms, 5.034097834033897);
        assert_eq!(metrics.stutter_count, 27);
        assert_close(metrics.stutter_ms, 1653.4756);
        assert_close(metrics.stutter_pct, 5.322634093987328);

        let low = |fraction| low_integral_fps(&values, fraction).unwrap();
        assert_close(low(0.01), 14.660628442498815);
        assert_close(low(0.002), 13.943734243580305);
        assert_close(low(0.001), 13.943734243580305);
        assert_close(low_average_fps(&values, 0.002).unwrap(), 14.42059491683643);
        assert_close(
            adaptive_stddev_fps(&values, 500.0).unwrap(),
            14.280951078073922,
        );
        let fps = percentiles_fps(&values, &[0.002, 0.95]).unwrap();
        assert_close(fps[0], 14.746729659901021);
        assert_close(fps[1], 122.06323538061731);
        assert_close(percentiles_ms(&values, &[0.5]).unwrap()[0], 9.99945);
    }

    #[test]
    fn every_view_of_a_series_covers_the_same_frames() {
        // One row every 10 ms, so the window holds 1001 of them.
        let run = presents(&jittered(3000));
        let range = window(5.0, 15.0);
        let metrics = analyze(&run, Timing::Present, range).unwrap();
        assert_eq!(metrics.valid + metrics.missing, 1001);
        assert!(metrics.missing > 0 && metrics.stutter_count > 0);

        let points = series(&run, Timing::Present, range);
        let values: Vec<f64> = points.iter().map(|point| point.1).collect();
        let of_values = summarize(&values).unwrap();
        assert_eq!(
            Metrics {
                missing: metrics.missing,
                ..of_values
            },
            metrics
        );
        let counted: usize = histogram(&values, 16).iter().map(|class| class.2).sum();
        assert_eq!(counted, metrics.valid);
        let parts = breakdown(&values, StutterRule::default()).unwrap();
        assert_eq!(parts.stutter.frames, metrics.stutter_count);
        assert_eq!(parts.stutter.ms, metrics.stutter_ms);
        let frames = parts.smooth.frames + parts.slow.frames + parts.stutter.frames;
        assert_eq!(frames, metrics.valid);
        assert_close(
            parts.smooth.time_pct + parts.slow.time_pct + parts.stutter.time_pct,
            100.0,
        );
    }
}
