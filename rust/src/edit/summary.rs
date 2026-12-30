//! Figures over several runs: one result for all of them, the change of each run against a baseline
//! and the runs that fall out of line.
//!
//! The analysis measures every run on its own, so no interval and no stutter spans two runs. A run
//! without a valid interval of the requested timing has no metrics: it takes no part in a median and
//! is no outlier, but its frames count as missing in the result for all runs.

use crate::analysis;
use crate::model::{Metrics, Run, Timing, Window};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// Fewer runs than this have no outlier: two are always equally far from their median.
const MIN_RUNS_FOR_OUTLIERS: usize = 3;

/// A figure of [`Metrics`] that describes a run whatever its length, named like the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    MeanMs,
    AvgFps,
    P1Fps,
    P01Fps,
    Low1Fps,
    Low01Fps,
    P99Ms,
    P999Ms,
    MinMs,
    MaxMs,
    StddevMs,
    StutterPct,
}

impl Metric {
    pub const ALL: [Self; 12] = [
        Self::MeanMs,
        Self::AvgFps,
        Self::P1Fps,
        Self::P01Fps,
        Self::Low1Fps,
        Self::Low01Fps,
        Self::P99Ms,
        Self::P999Ms,
        Self::MinMs,
        Self::MaxMs,
        Self::StddevMs,
        Self::StutterPct,
    ];

    pub fn of(self, metrics: &Metrics) -> f64 {
        match self {
            Self::MeanMs => metrics.mean_ms,
            Self::AvgFps => metrics.avg_fps,
            Self::P1Fps => metrics.p1_fps,
            Self::P01Fps => metrics.p01_fps,
            Self::Low1Fps => metrics.low1_fps,
            Self::Low01Fps => metrics.low01_fps,
            Self::P99Ms => metrics.p99_ms,
            Self::P999Ms => metrics.p999_ms,
            Self::MinMs => metrics.min_ms,
            Self::MaxMs => metrics.max_ms,
            Self::StddevMs => metrics.stddev_ms,
            Self::StutterPct => metrics.stutter_pct,
        }
    }

    /// True for frame rates. Times, their spread and stutter are better when they are lower.
    pub fn higher_is_better(self) -> bool {
        matches!(
            self,
            Self::AvgFps | Self::P1Fps | Self::P01Fps | Self::Low1Fps | Self::Low01Fps
        )
    }
}

/// How the results of several runs become one.
///
/// The counts and the stutter time add up over all runs in every case.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Aggregation {
    /// All intervals in one pool, as if the runs were one recording. A run with more frames weighs
    /// more. Only stutter is judged run by run, because the pace of one run says nothing about a
    /// stutter in another.
    #[default]
    Pooled,
    /// The arithmetic mean of each figure. Every run weighs the same. The figures are averaged one
    /// by one, so the average frame rate is not the reciprocal of the average frame time.
    Average,
    /// A percentile of each figure from the worst run (0) over the median (50) to the best (100),
    /// interpolated between neighbouring runs. Worst means low for frame rates and high for times.
    Percentile(f64),
}

/// Calls a run an outlier when its figure is further from the median of all runs than the limit.
///
/// The rule knows how far a run is from the middle, not which run is right. It needs three runs
/// whose figure is above 0. When the runs scatter it can flag most of them or, with an even number,
/// all.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OutlierRule {
    pub metric: Metric,
    /// The largest accepted distance in percent of the median.
    pub limit_pct: f64,
}

impl Default for OutlierRule {
    /// The defaults of CapFrameX: 3 % in P1.
    fn default() -> Self {
        Self {
            metric: Metric::P1Fps,
            limit_pct: 3.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CompareOptions {
    /// The part of every run to measure, on its own timeline. `None` takes whole runs.
    pub range: Option<Window>,
    /// Position of the run the others are measured against.
    pub baseline: usize,
    pub aggregation: Aggregation,
    /// Runs this rule flags are left out of the aggregate. `None` flags no run.
    pub outliers: Option<OutlierRule>,
}

/// The change of one figure against the baseline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Delta {
    pub metric: Metric,
    /// Value minus baseline, in the unit of the figure.
    pub change: f64,
    /// The change in percent of the baseline. `None` when the baseline is 0.
    pub change_pct: Option<f64>,
}

/// One run of a [`Comparison`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ComparedRun {
    /// `None` when the run has no valid interval of the timing in the range.
    pub metrics: Option<Metrics>,
    /// One entry for each of [`Metric::ALL`], all 0 for the baseline itself. Empty when this run or
    /// the baseline has no metrics.
    pub deltas: Vec<Delta>,
    /// Distance from the median in the figure of the outlier rule, in percent of the median and
    /// negative below it. `None` without a rule or a figure above 0.
    pub deviation_pct: Option<f64>,
    pub outlier: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comparison {
    pub timing: Timing,
    pub baseline: usize,
    /// In the order of the input.
    pub runs: Vec<ComparedRun>,
    /// All runs but the outliers as one result. `None` when none of them has metrics.
    pub aggregate: Option<Metrics>,
}

/// The metrics of all runs together, their intervals in one pool ([`Aggregation::Pooled`]).
///
/// `None` when no run has a valid interval of this timing. The caller decides which runs belong
/// together: streams of two swap chains recorded at the same time are not repeated runs.
pub fn aggregate(runs: &[Run], timing: Timing) -> Option<Metrics> {
    analysis::analyze_runs(runs, timing, None)
}

/// Measures every run, compares it with the baseline and with the median of all runs, and sums the
/// runs up.
///
/// Fails when the baseline is not one of the runs, a percentile is not between 0 and 100, or the
/// limit for outliers is negative or not a number.
pub fn compare(runs: &[&Run], timing: Timing, options: &CompareOptions) -> Result<Comparison> {
    ensure!(
        options.baseline < runs.len(),
        "Run {} cannot be the baseline of {} runs",
        options.baseline + 1,
        runs.len()
    );
    if let Aggregation::Percentile(percentile) = options.aggregation {
        ensure!(
            (0.0..=100.0).contains(&percentile),
            "A percentile lies between 0 and 100, not at {percentile}"
        );
    }
    if let Some(rule) = options.outliers {
        ensure!(
            rule.limit_pct >= 0.0,
            "{} % is not a limit for outliers",
            rule.limit_pct
        );
    }

    let results: Vec<Option<Metrics>> = runs
        .iter()
        .map(|run| analysis::analyze(run, timing, options.range))
        .collect();
    let (deviations, limit_pct) = match options.outliers {
        Some(rule) => {
            let figure = |metrics: &Metrics| rule.metric.of(metrics);
            let figures: Vec<Option<f64>> = results
                .iter()
                .map(|metrics| metrics.as_ref().map(figure))
                .collect();
            (analysis::deviations_pct(&figures), rule.limit_pct)
        }
        None => (vec![None; runs.len()], f64::INFINITY),
    };
    let enough = deviations.iter().flatten().count() >= MIN_RUNS_FOR_OUTLIERS;
    let is_outlier = |deviation: Option<f64>| {
        enough && deviation.is_some_and(|percent| percent.abs() > limit_pct)
    };

    let baseline = &results[options.baseline];
    let compared: Vec<ComparedRun> = results
        .iter()
        .zip(deviations)
        .map(|(metrics, deviation_pct)| ComparedRun {
            metrics: metrics.clone(),
            deltas: match (baseline, metrics) {
                (Some(baseline), Some(metrics)) => deltas(baseline, metrics),
                _ => Vec::new(),
            },
            deviation_pct,
            outlier: is_outlier(deviation_pct),
        })
        .collect();

    Ok(Comparison {
        timing,
        baseline: options.baseline,
        aggregate: sum_up(runs, &compared, timing, options),
        runs: compared,
    })
}

/// The change of every [`Metric`] against a baseline, in the order of [`Metric::ALL`].
pub fn deltas(baseline: &Metrics, metrics: &Metrics) -> Vec<Delta> {
    Metric::ALL
        .into_iter()
        .map(|metric| {
            let base = metric.of(baseline);
            let change = metric.of(metrics) - base;
            Delta {
                metric,
                change,
                change_pct: (base != 0.0).then_some(100.0 * change / base),
            }
        })
        .collect()
}

/// The runs that are no outliers as one result.
fn sum_up(
    runs: &[&Run],
    compared: &[ComparedRun],
    timing: Timing,
    options: &CompareOptions,
) -> Option<Metrics> {
    let kept = || runs.iter().zip(compared).filter(|(_, run)| !run.outlier);
    // Also the source of everything that adds up in the other aggregations.
    let pooled = analysis::analyze_runs(kept().map(|(run, _)| *run), timing, options.range)?;
    let rank = match options.aggregation {
        Aggregation::Pooled => return Some(pooled),
        Aggregation::Average => None,
        Aggregation::Percentile(percentile) => Some(percentile / 100.0),
    };

    let results: Vec<&Metrics> = kept().filter_map(|(_, run)| run.metrics.as_ref()).collect();
    let figure = |metric: Metric| {
        let figures = results.iter().map(|metrics| metric.of(metrics));
        match rank {
            None => figures.sum::<f64>() / results.len() as f64,
            Some(rank) if metric.higher_is_better() => quantile(figures, rank),
            Some(rank) => quantile(figures, 1.0 - rank),
        }
    };
    Some(Metrics {
        mean_ms: figure(Metric::MeanMs),
        avg_fps: figure(Metric::AvgFps),
        p1_fps: figure(Metric::P1Fps),
        p01_fps: figure(Metric::P01Fps),
        low1_fps: figure(Metric::Low1Fps),
        low01_fps: figure(Metric::Low01Fps),
        p99_ms: figure(Metric::P99Ms),
        p999_ms: figure(Metric::P999Ms),
        min_ms: figure(Metric::MinMs),
        max_ms: figure(Metric::MaxMs),
        stddev_ms: figure(Metric::StddevMs),
        stutter_pct: figure(Metric::StutterPct),
        ..pooled
    })
}

/// The quantile of some values, of which there is at least one, with the interpolation of the
/// frame time percentiles (R-8).
fn quantile(values: impl Iterator<Item = f64>, rank: f64) -> f64 {
    let mut sorted: Vec<f64> = values.collect();
    sorted.sort_by(f64::total_cmp);
    let last = sorted.len() - 1;
    let position = (sorted.len() as f64 + 1.0 / 3.0) * rank - 2.0 / 3.0;
    let position = position.clamp(0.0, last as f64);
    let below = sorted[position as usize];
    let above = sorted[last.min(position as usize + 1)];
    below + (above - below) * position.fract()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Frame;

    /// 300 frames that all take the same time.
    fn steady(ms: f64) -> Run {
        let frames = (0..300)
            .map(|index| Frame {
                time_s: f64::from(index) * ms / 1000.0,
                present_ms: Some(ms),
                ..Frame::default()
            })
            .collect();
        Run {
            frames,
            ..Run::default()
        }
    }

    fn measure(run: &Run) -> Metrics {
        analysis::analyze(run, Timing::Present, None).unwrap()
    }

    fn assert_close(found: f64, expected: f64) {
        assert!((found - expected).abs() < 1e-9, "{found} is not {expected}");
    }

    fn compared(runs: &[Run], options: &CompareOptions) -> Comparison {
        let runs: Vec<&Run> = runs.iter().collect();
        compare(&runs, Timing::Present, options).unwrap()
    }

    #[test]
    fn a_metric_is_named_like_the_field_it_reads() {
        let metrics = Metrics {
            mean_ms: 1.0,
            avg_fps: 2.0,
            p1_fps: 3.0,
            p01_fps: 4.0,
            low1_fps: 5.0,
            low01_fps: 6.0,
            p99_ms: 7.0,
            p999_ms: 8.0,
            min_ms: 9.0,
            max_ms: 10.0,
            stddev_ms: 11.0,
            stutter_pct: 12.0,
            ..Metrics::default()
        };
        let fields = serde_json::to_value(&metrics).unwrap();
        for metric in Metric::ALL {
            let name = serde_json::to_value(metric).unwrap();
            assert_eq!(
                fields[name.as_str().unwrap()],
                metric.of(&metrics),
                "{name}"
            );
        }
    }

    #[test]
    fn a_pool_weighs_every_frame_the_same() {
        let runs = [steady(10.0), steady(20.0)];

        let pooled = aggregate(&runs, Timing::Present).unwrap();

        // 600 frames in 9 seconds.
        assert_close(pooled.mean_ms, 15.0);
        assert_close(pooled.avg_fps, 1000.0 / 15.0);
        assert_eq!((pooled.min_ms, pooled.max_ms), (10.0, 20.0));
        assert_eq!((pooled.valid, pooled.missing), (600, 0));
    }

    #[test]
    fn one_run_sums_up_to_its_own_metrics() {
        let mut run = steady(10.0);
        run.frames[150].present_ms = Some(100.0);
        run.frames[200].present_ms = None;
        let expected = measure(&run);

        assert_eq!(
            aggregate(std::slice::from_ref(&run), Timing::Present),
            Some(expected.clone())
        );
        for aggregation in [Aggregation::Average, Aggregation::Percentile(50.0)] {
            let options = CompareOptions {
                aggregation,
                ..CompareOptions::default()
            };
            let found = compared(std::slice::from_ref(&run), &options)
                .aggregate
                .unwrap();
            assert_close(found.avg_fps, expected.avg_fps);
            assert_eq!(
                (found.valid, found.missing),
                (expected.valid, expected.missing)
            );
        }
        assert_eq!(aggregate(&[], Timing::Present), None);
        assert_eq!(aggregate(&[Run::default()], Timing::Present), None);
    }

    #[test]
    fn stutter_is_judged_by_the_pace_of_its_own_run() {
        // Every frame of the slow run lasts eight times as long as one of the fast run.
        let mut slow = steady(40.0);
        assert_eq!(
            aggregate(&[steady(5.0), slow.clone()], Timing::Present)
                .unwrap()
                .stutter_count,
            0
        );

        slow.frames[150].present_ms = Some(400.0);
        let own = measure(&slow);
        let pooled = aggregate(&[steady(5.0), slow], Timing::Present).unwrap();

        assert_eq!((own.stutter_count, pooled.stutter_count), (1, 1));
        assert_close(pooled.stutter_ms, own.stutter_ms);
        let elapsed_ms = pooled.mean_ms * pooled.valid as f64;
        assert_close(pooled.stutter_pct, 100.0 * own.stutter_ms / elapsed_ms);
    }

    #[test]
    fn runs_of_the_same_weight_average_or_rank_figure_by_figure() {
        let runs = [steady(10.0), steady(40.0), steady(20.0)];
        let sum_up = |aggregation| {
            let options = CompareOptions {
                aggregation,
                ..CompareOptions::default()
            };
            compared(&runs, &options).aggregate.unwrap()
        };

        let average = sum_up(Aggregation::Average);
        assert_close(average.avg_fps, 175.0 / 3.0);
        assert_close(average.mean_ms, 70.0 / 3.0);
        // From the worst run to the best, for rates as well as for times.
        for (percentile, fps, ms) in [(0.0, 25.0, 40.0), (50.0, 50.0, 20.0), (100.0, 100.0, 10.0)] {
            let ranked = sum_up(Aggregation::Percentile(percentile));
            assert_close(ranked.avg_fps, fps);
            assert_close(ranked.p1_fps, fps);
            assert_close(ranked.p99_ms, ms);
        }
        let pooled = sum_up(Aggregation::Pooled);
        assert_eq!(average.valid, pooled.valid);
    }

    #[test]
    fn deltas_compare_with_the_baseline() {
        let options = CompareOptions {
            baseline: 1,
            ..CompareOptions::default()
        };
        let comparison = compared(&[steady(8.0), steady(10.0)], &options);

        let delta = |run: usize, metric| {
            let deltas = &comparison.runs[run].deltas;
            *deltas.iter().find(|delta| delta.metric == metric).unwrap()
        };
        let faster = delta(0, Metric::AvgFps);
        assert_close(faster.change, 25.0);
        assert_close(faster.change_pct.unwrap(), 25.0);
        let shorter = delta(0, Metric::MeanMs);
        assert_close(shorter.change, -2.0);
        assert_close(shorter.change_pct.unwrap(), -20.0);
        // Neither run stutters, and nothing is a percentage of 0.
        assert_eq!(delta(0, Metric::StutterPct).change_pct, None);
        assert!(
            comparison.runs[1]
                .deltas
                .iter()
                .all(|delta| delta.change == 0.0)
        );
    }

    #[test]
    fn a_run_far_from_the_median_is_left_out() {
        let runs = [100.0, 101.0, 99.0, 80.0].map(|fps| steady(1000.0 / fps));
        let options = CompareOptions {
            outliers: Some(OutlierRule::default()),
            ..CompareOptions::default()
        };

        let comparison = compared(&runs, &options);

        let outliers: Vec<bool> = comparison.runs.iter().map(|run| run.outlier).collect();
        assert_eq!(outliers, [false, false, false, true]);
        assert_close(
            comparison.runs[3].deviation_pct.unwrap(),
            100.0 * (80.0 - 99.5) / 99.5,
        );
        assert_eq!(comparison.aggregate, aggregate(&runs[..3], Timing::Present));

        // The median of two runs lies between them and accuses neither.
        let two = compared(&runs[2..], &options);
        assert!(
            two.runs
                .iter()
                .all(|run| !run.outlier && run.deviation_pct.is_some())
        );
        // Without a rule nothing is judged.
        let all = compared(&runs, &CompareOptions::default());
        assert!(
            all.runs
                .iter()
                .all(|run| !run.outlier && run.deviation_pct.is_none())
        );
        assert_eq!(all.aggregate, aggregate(&runs, Timing::Present));
    }

    #[test]
    fn a_run_without_the_timing_has_no_figures_and_is_no_outlier() {
        let mut displayed = steady(10.0);
        for frame in &mut displayed.frames {
            frame.display_ms = Some(10.0);
        }
        let options = CompareOptions {
            outliers: Some(OutlierRule::default()),
            ..CompareOptions::default()
        };
        let runs = [&displayed, &steady(10.0), &displayed, &displayed];

        let comparison = compare(&runs, Timing::Display, &options).unwrap();

        let missing = &comparison.runs[1];
        assert_eq!((&missing.metrics, missing.deviation_pct), (&None, None));
        assert!(missing.deltas.is_empty() && !missing.outlier);
        // Its frames are missing in the result, although it has none of its own.
        let aggregate = comparison.aggregate.unwrap();
        assert_eq!((aggregate.valid, aggregate.missing), (900, 300));
        assert_close(aggregate.avg_fps, 100.0);
        let presented = compare(&runs[1..2], Timing::Display, &options).unwrap();
        assert_eq!(presented.aggregate, None);
    }

    #[test]
    fn a_range_applies_to_every_run() {
        let mut run = steady(10.0);
        for frame in &mut run.frames[..100] {
            frame.present_ms = Some(30.0);
        }
        let options = CompareOptions {
            range: Some(Window {
                start_s: 1.5,
                end_s: 2.5,
            }),
            ..CompareOptions::default()
        };

        let comparison = compared(&[run.clone(), run], &options);

        for run in &comparison.runs {
            assert_close(run.metrics.as_ref().unwrap().max_ms, 10.0);
        }
    }

    #[test]
    fn options_that_make_no_sense_are_refused() {
        let run = steady(10.0);
        let default = CompareOptions::default();
        let rule = |limit_pct| {
            Some(OutlierRule {
                limit_pct,
                ..OutlierRule::default()
            })
        };
        for options in [
            CompareOptions {
                baseline: 1,
                ..default
            },
            CompareOptions {
                aggregation: Aggregation::Percentile(101.0),
                ..default
            },
            CompareOptions {
                aggregation: Aggregation::Percentile(f64::NAN),
                ..default
            },
            CompareOptions {
                outliers: rule(-1.0),
                ..default
            },
            CompareOptions {
                outliers: rule(f64::NAN),
                ..default
            },
        ] {
            assert!(
                compare(&[&run], Timing::Present, &options).is_err(),
                "{options:?}"
            );
        }
        assert!(compare(&[], Timing::Present, &default).is_err());
    }
}
