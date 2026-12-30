//! Offline experiments using the same scheduler as the host SDK.
//!
//! A recorded work sample is **one** duration treated as serial work between calls.
//! GPU busy, CPU busy and present intervals are different clocks. None predicts a
//! game's queueing, display timing, VSync, power draw or response to a new limit.

use crate::model::{Frame, Run, Session, StreamId};
use crate::pacer::{PaceSample, Pacer, Policy, SimulatedFrame, simulate_with_policy};
use anyhow::{Result, bail, ensure};
use serde::Serialize;

/// Enough for ten minutes of samples at 100 FPS. The desktop uses a small sliding window.
pub const MAX_FRAMES: usize = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Work {
    /// Use only GPU busy time, ignoring overlap.
    Gpu,
    /// Use only CPU busy time, ignoring overlap.
    Cpu,
    /// Treat each present interval as work. This includes any existing waits.
    Present,
}

impl Work {
    pub fn label(self) -> &'static str {
        match self {
            Self::Gpu => "GPU busy",
            Self::Cpu => "CPU busy",
            Self::Present => "Present interval",
        }
    }

    /// Consecutive rows starting at a zero-based index. Never silently
    /// replace missing values. The work model does not use source timestamps.
    pub fn trace(self, run: &Run, start: usize, count: usize) -> Result<Vec<f64>> {
        ensure!(
            (1..=MAX_FRAMES).contains(&count),
            "Choose 1 to {MAX_FRAMES} frames"
        );
        let Some(frames) = run.frames.get(start..start.saturating_add(count)) else {
            bail!(
                "The selected run contains {} rows. Choose a shorter window or an earlier start.",
                run.frames.len()
            );
        };
        frames.iter().enumerate().map(|(i,f)| {
            let sample = match self {
                Self::Gpu => f.gpu_busy_ms,
                Self::Cpu => f.cpu_busy_ms,
                Self::Present => f.present_ms,
            };
            sample.filter(|n| n.is_finite() && *n > 0.0)
                .ok_or_else(|| anyhow::anyhow!("{} is missing or nonpositive at row {}. Choose another window or workload.", self.label(), start+i+1))
        }).collect()
    }
}

/// Accept either decimal FPS or a fraction such as 60000/1001.
pub fn parse_rate(text: &str) -> Result<f64, String> {
    let read = |s: &str| {
        s.trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.)
    };
    let fps = match text.split_once('/') {
        Some((a, b)) => read(a).zip(read(b)).map(|(a, b)| a / b),
        None => read(text),
    };
    fps.filter(|v| (1.0..=1000.0).contains(v))
        .ok_or_else(|| "Choose 1 to 1000 FPS, for example 120 or 60000/1001".to_owned())
}

/// A simulation and a timer measurement use the same units. The caller must label their source.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub policy: Policy,
    pub requested_samples: usize,
    pub samples: usize,
    pub complete: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub target_fps: f64,
    pub budget_ms: f64,
    pub effective_fps: f64,
    pub mean_wait_ms: f64,
    /// Actual minimum release spacing, before applying any comparison tolerance.
    pub min_interval_ms: f64,
    /// Count of intervals shorter than the target by more than the tolerance.
    /// A cadence-preserving policy can deliberately shorten an interval after a late release.
    pub short_intervals: usize,
    pub spacing_tolerance_ms: f64,
    pub p99_interval_ms: f64,
    pub p99_late_ms: f64,
    pub peak_late_ms: f64,
    pub skipped_slots: u64,
}

impl Summary {
    pub(crate) fn compute(
        fps: f64,
        policy: Policy,
        rows: impl Iterator<Item = (f64, f64, f64, u64)>,
    ) -> Result<Self> {
        let mut intervals = Vec::new();
        let mut late = Vec::new();
        let mut wait = 0.;
        let mut skipped = 0u64;
        for (interval_ms, wait_ms, late_ms, skipped_slots) in rows {
            ensure!(
                interval_ms.is_finite()
                    && interval_ms > 0.
                    && wait_ms.is_finite()
                    && wait_ms >= 0.
                    && late_ms.is_finite()
                    && late_ms >= 0.,
                "Invalid timer sample"
            );
            intervals.push(interval_ms);
            wait += wait_ms;
            late.push(late_ms);
            skipped = skipped.saturating_add(skipped_slots);
        }
        let n = intervals.len();
        ensure!(n > 0, "No timer samples");
        let total = intervals.iter().sum::<f64>();
        let budget_ms = 1000. / fps;
        // Mirror the allowance for over-budget frames in Analysis. Reversing the
        // comparison measures a short interval. Fractional grid rounding is harmless.
        let short_intervals = intervals
            .iter()
            .filter(|&&ms| crate::analysis::exceeds_period(budget_ms, ms))
            .count();
        let min_interval_ms = intervals.iter().copied().fold(f64::INFINITY, f64::min);
        // Nearest-rank percentiles. Late time is relative to a scheduled deadline,
        // which can differ from the previous release plus one period.
        let rank = (n * 99).div_ceil(100) - 1;
        let peak = late.iter().copied().fold(0., f64::max);
        Ok(Self {
            requested_samples: n,
            samples: n,
            complete: true,
            warnings: Vec::new(),
            policy,
            target_fps: fps,
            budget_ms,
            effective_fps: 1000. * n as f64 / total,
            mean_wait_ms: wait / n as f64,
            min_interval_ms,
            short_intervals,
            spacing_tolerance_ms: crate::analysis::BUDGET_TOLERANCE_MS,
            p99_interval_ms: *intervals.select_nth_unstable_by(rank, f64::total_cmp).1,
            p99_late_ms: *late.select_nth_unstable_by(rank, f64::total_cmp).1,
            peak_late_ms: peak,
            skipped_slots: skipped,
        })
    }
}

/// Wait on this thread for a short timer test. The first call only initializes
/// the clock. Don't allow it to bias the measured release intervals.
pub fn probe(fps: f64, count: usize) -> Result<(Summary, Vec<PaceSample>)> {
    probe_with_policy(fps, count, Policy::Cadence)
}

/// Collect a bounded sequence of release intervals with the selected policy.
pub fn probe_with_policy(
    fps: f64,
    count: usize,
    policy: Policy,
) -> Result<(Summary, Vec<PaceSample>)> {
    let mut pacer = Pacer::with_policy(fps, policy)?;
    ensure!(
        (1..=10000).contains(&count) && (count as f64) <= 10. * fps,
        "Choose at most ten seconds of timer samples"
    );
    let start = std::time::Instant::now();
    // The first release establishes the origin. It is not a sample.
    pacer.wait();
    collect_probe(fps, count, policy, || pacer.wait(), || start.elapsed())
}

fn collect_probe(
    fps: f64,
    count: usize,
    policy: Policy,
    mut wait: impl FnMut() -> PaceSample,
    mut elapsed: impl FnMut() -> std::time::Duration,
) -> Result<(Summary, Vec<PaceSample>)> {
    let mut samples = Vec::with_capacity(count);
    let timeout = std::time::Duration::from_secs_f64(count as f64 / fps + 1.);
    for _ in 0..count {
        samples.push(wait());
        if elapsed() >= timeout {
            break;
        }
    }
    let mut summary = Summary::compute(
        fps,
        policy,
        samples
            .iter()
            .map(|s| (s.interval_ms, s.wait_ms, s.late_ms, s.skipped_slots)),
    )?;
    summary.requested_samples = count;
    summary.complete = summary.samples == count;
    if !summary.complete {
        summary.warnings.push(format!(
            "Timer test stopped at its time limit after {} of {count} requested intervals.",
            summary.samples
        ));
    }
    Ok((summary, samples))
}

pub struct Trial {
    pub summary: Summary,
    pub frames: Vec<SimulatedFrame>,
    source: Option<Work>,
}

impl Trial {
    pub fn new(fps: f64, work_ms: &[f64]) -> Result<Self> {
        Self::with_policy(fps, work_ms, Policy::Cadence)
    }

    pub fn with_policy(fps: f64, work_ms: &[f64], policy: Policy) -> Result<Self> {
        ensure!(
            (1..=MAX_FRAMES).contains(&work_ms.len()),
            "Choose 1 to {MAX_FRAMES} frames"
        );
        ensure!((1.0..=1000.0).contains(&fps), "Choose 1 to 1000 FPS");
        ensure!(
            work_ms
                .iter()
                .all(|v| v.is_finite() && *v >= 0.000_001 && *v <= 60_000.),
            "Each work duration must be between 0.000001 and 60000 milliseconds"
        );
        let frames = simulate_with_policy(fps, work_ms, policy)?;
        let summary = Summary::compute(
            fps,
            policy,
            frames
                .iter()
                .map(|f| (f.interval_ms, f.wait_ms, f.late_ms, f.skipped_slots)),
        )?;
        Ok(Self {
            summary,
            frames,
            source: None,
        })
    }

    /// Keep the column and its caveats, without copying a path, label or identifier.
    pub fn from_recording(
        fps: f64,
        policy: Policy,
        run: &Run,
        source: Work,
        start: usize,
        count: usize,
    ) -> Result<Self> {
        let work = source.trace(run, start, count)?;
        let mut trial = Self::with_policy(fps, &work, policy)?;
        trial.source = Some(source);
        let rows = &run.frames[start..start + count];
        let pattern = crate::analysis::row_pattern(run, rows);
        if pattern.caution() {
            trial.summary.warnings.push(format!(
                "{} Serial work per row may misrepresent the actual rendered frame rate.",
                pattern.reason()
            ));
        }
        if source == Work::Present {
            trial.summary.warnings.push(
                "Present intervals already include waits. This models an additional pacing step."
                    .into(),
            );
        }
        if rows.windows(2).any(|w| {
            let delta = w[1].time_s - w[0].time_s;
            !delta.is_finite() || delta <= 0. || delta > 1.
        }) {
            trial.summary.warnings.push("Check the timestamps. The model uses consecutive row values and ignores clock gaps or resets.".into());
        }
        Ok(trial)
    }

    /// Synthetic comparison intentionally discards all source identifiers and metadata.
    pub fn comparison(&self) -> Session {
        let rate = self.summary.target_fps;
        let run = |paced: bool| {
            let mut t = 0.;
            let frames = self
                .frames
                .iter()
                .map(|f| {
                    let interval = if paced { f.interval_ms } else { f.work_ms };
                    let row = Frame {
                        time_s: t,
                        present_ms: Some(interval),
                        ..Frame::default()
                    };
                    t += interval / 1000.;
                    row
                })
                .collect();
            Run {
                id: StreamId {
                    application: if paced {
                        format!(
                            "Simulated {} cap at {rate:.3} FPS",
                            self.summary.policy.label()
                        )
                    } else {
                        "Simulated work only".into()
                    },
                    ..StreamId::default()
                },
                runtime: "Synthetic".into(),
                frames,
                ..Run::default()
            }
        };
        Session {
            title: format!("Frame pacing simulation · {}", self.summary.policy.label()),
            comment: "Serial work and ideal sleeps. Display and input latency were not measured."
                .into(),
            runs: vec![run(false), run(true)],
            warnings: self.summary.warnings.clone(),
            metadata: [
                ("simulated_limit_fps".into(), rate.into()),
                ("pacing_policy".into(), self.summary.policy.label().into()),
                (
                    "simulated_workload".into(),
                    self.source.map_or("Work pattern", Work::label).into(),
                ),
                // The old reader pools all Runs as benchmark repetitions.
                // Keep the two alternative outcomes on independent clocks.
                ("parallel_streams".into(), true.into()),
            ]
            .into(),
            ..Session::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_accepts_ntsc_and_rejects_unusable_fractions() {
        assert_eq!(parse_rate("60000 / 1001"), Ok(60000. / 1001.));
        for bad in ["", "60/0", "-60/-1", "1/2/3", "1001", "inf", "NaN"] {
            assert!(parse_rate(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn no_dropping_missing_samples_or_out_of_range_windows() {
        let mut run = Run::default();
        for busy in [Some(2.5), None, Some(4.5)] {
            run.frames.push(Frame {
                gpu_busy_ms: busy,
                cpu_busy_ms: Some(1.),
                ..Frame::default()
            });
        }
        assert!(
            Work::Gpu
                .trace(&run, 0, 3)
                .unwrap_err()
                .to_string()
                .contains("row 2")
        );
        assert_eq!(Work::Gpu.trace(&run, 2, 1).unwrap(), [4.5]);
        assert_eq!(Work::Cpu.trace(&run, 0, 3).unwrap(), [1.; 3]);
        assert!(Work::Present.trace(&run, 0, 1).is_err());
        assert!(Work::Cpu.trace(&run, usize::MAX, 3).is_err());
        assert!(Work::Cpu.trace(&run, 0, MAX_FRAMES + 1).is_err());
    }

    #[test]
    fn synthetic_comparison_is_identified_and_clocks_are_separate() {
        let trial = Trial::new(100., &[2., 8., 3., 7.]).unwrap();
        assert!((trial.summary.effective_fps - 100.).abs() < 1e-6);
        assert!((trial.summary.mean_wait_ms - 5.).abs() < 1e-6);
        let data = trial.comparison();
        assert_eq!(data.runs[0].frames[1].time_s, 0.002);
        assert_eq!(data.runs[1].frames[1].time_s, 0.01);
        assert_eq!(data.runs[1].frames[2].present_ms, Some(10.));
        assert!(data.runs.iter().all(|r| {
            r.runtime == "Synthetic"
                && r.frames
                    .iter()
                    .all(|f| f.display_ms.is_none() && f.dropped.is_none())
        }));
        assert!(Trial::new(60., &[]).is_err());
        assert!(Trial::new(60., &[0.]).is_err());
        assert!(Trial::new(60., &[f64::INFINITY]).is_err());
    }

    #[test]
    fn a_timer_cutoff_is_machine_readable_and_uses_completed_waits_only() {
        let mut now = 0;
        let (summary, samples) = collect_probe(
            100.,
            100,
            Policy::Strict,
            || PaceSample {
                interval_ms: 10.,
                ..Default::default()
            },
            || {
                now += 1;
                std::time::Duration::from_secs(now)
            },
        )
        .unwrap();
        assert_eq!(
            (summary.requested_samples, summary.samples, samples.len()),
            (100, 2, 2)
        );
        assert!(!summary.complete);
        assert_eq!(summary.effective_fps, 100.);
        assert!(summary.warnings[0].contains("2 of 100"));
    }

    #[test]
    fn trial_preserves_its_workload_without_copying_identity_and_warns_on_bursts() {
        let run = Run {
            frames: (0..40)
                .map(|i| Frame {
                    present_ms: Some(if i % 2 == 0 { 19.9 } else { 0.1 }),
                    time_s: if i == 39 { 9. } else { i as f64 / 100. },
                    ..Default::default()
                })
                .collect(),
            ..Run::default()
        };
        let trial = Trial::from_recording(60., Policy::Strict, &run, Work::Present, 0, 40).unwrap();
        assert_eq!(trial.summary.warnings.len(), 3);
        let archive = trial.comparison();
        assert!(archive.runs[1].id.application.contains("Strict"));
        assert_eq!(archive.metadata["simulated_workload"], "Present interval");
        assert_eq!(archive.warnings, trial.summary.warnings);
        assert_eq!(archive.metadata["parallel_streams"], true);
    }

    #[test]
    fn probe_rejects_unbounded_waits_before_starting_the_clock() {
        assert!(probe(0.0, 1).is_err());
        assert!(probe(100., 0).is_err());
        assert!(probe(120., 1201).is_err());
        assert!(probe(100., usize::MAX).is_err());
    }

    #[test]
    fn minimum_spacing_distinguishes_catch_up_from_grid_rounding() {
        for (policy, minimum, short) in [
            (Policy::Strict, 10., 0),
            (Policy::Balanced, 10., 0),
            (Policy::Cadence, 5., 1),
        ] {
            let frames = simulate_with_policy(100., &[4., 25., 4., 4.], policy).unwrap();
            let s = Summary::compute(
                100.,
                policy,
                frames
                    .iter()
                    .map(|f| (f.interval_ms, f.wait_ms, f.late_ms, f.skipped_slots)),
            )
            .unwrap();
            assert_eq!(s.min_interval_ms, minimum);
            assert_eq!(s.short_intervals, short);
        }
        let readings = [10., 9.999, 9.998999, 10.5];
        let s = Summary::compute(
            100.,
            Policy::Cadence,
            readings.into_iter().map(|ms| (ms, 0., 0., 0)),
        )
        .unwrap();
        assert_eq!(s.min_interval_ms, 9.998999);
        assert_eq!(s.spacing_tolerance_ms, 0.001);
        assert_eq!(s.short_intervals, 1);
    }

    #[test]
    fn nearest_rank_separates_p99_and_worst_value() {
        let s = Summary::compute(
            100.,
            Policy::Cadence,
            (1..=100).map(|x| (x as f64, 1., x as f64 / 2., if x == 100 { 4 } else { 0 })),
        )
        .unwrap();
        assert_eq!(s.p99_interval_ms, 99.);
        assert_eq!(s.p99_late_ms, 49.5);
        assert_eq!(s.peak_late_ms, 50.);
        assert_eq!(s.skipped_slots, 4);
    }
}
