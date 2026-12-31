//! Bounded, descriptive checks for one recording. The desktop and MCP use the
//! same report. Never serialize the input, its labels, or metadata here.
use crate::{
    analysis::{self, Pace, StutterRule, is_interval},
    model::{Frame, FrameKind, Run, Timing},
};
use serde::Serialize;

mod association;
#[cfg(test)]
mod tests;

const MAX_ROWS: usize = 60_000;
const MAX_SECONDS: usize = 3600;
const MIN_INTERVALS: usize = 100;
const MIN_WINDOWS: usize = 5;

#[derive(Serialize)]
pub(crate) struct Report {
    pub rows: usize,
    pub total_rows: usize,
    pub span_s: Option<f64>,
    pub synthetic: bool,
    pub present_caution: bool,
    pub sync_requested: bool,
    pub limit: Limit,
    pub pacing: Pacing,
    pub correlations: Vec<association::Correlation>,
    pub total_tracks: usize,
    pub recommendations: Vec<&'static str>,
    pub caveats: Vec<&'static str>,
    pub methods: &'static [&'static str],
}

#[derive(Default, Serialize)]
pub(crate) struct Limit {
    pub indication: &'static str,
    pub present_intervals: usize,
    pub paired_frames: usize,
    pub windows: usize,
    pub covered_windows: usize,
    pub cpu_windows: usize,
    pub gpu_windows: usize,
    pub cpu_busy_pct: Option<f64>,
    pub gpu_busy_pct: Option<f64>,
}

#[derive(Default, Serialize)]
pub(crate) struct Pacing {
    pub timing: Timing,
    pub sufficient: bool,
    pub valid: usize,
    pub median_ms: Option<f64>,
    pub stutter_factor: f64,
    pub stutters: Option<usize>,
    pub stutter_time_pct: Option<f64>,
    pub worst: Option<Spike>,
    pub adjacent_pairs: usize,
    pub large_steps: usize,
    pub step_threshold_ms: Option<f64>,
}

#[derive(Serialize)]
pub(crate) struct Spike {
    pub time_s: f64,
    pub interval_ms: f64,
}

/// Structured evidence only. Track indices are zero-based and scoped to this
/// run. All text is static, including reasons for withholding an indication.
pub fn analyze(run: &Run) -> serde_json::Value {
    serde_json::to_value(report(run)).expect("report contains only numeric data and fixed labels")
}

// Count seconds, not individual frames, as votes. A high-FPS stretch should
// not outweigh a longer period with poor performance. Never compare unmatched
// CPU and GPU averages or infer CPU pressure from idle GPU time alone.
#[derive(Clone, Default)]
struct Second {
    rows: usize,
    present: usize,
    present_ms: f64,
    paired: usize,
    paired_ms: f64,
    cpu_ms: f64,
    gpu_ms: f64,
    cpu_dominant: usize,
    gpu_dominant: usize,
}

impl Second {
    fn add(&mut self, frame: &Frame) {
        self.rows += 1;
        let Some(ms) = frame.present_ms.filter(|v| is_interval(*v)) else {
            return;
        };
        self.present += 1;
        self.present_ms += ms;
        let (Some(cpu), Some(gpu)) = (frame.cpu_busy_ms, frame.gpu_busy_ms) else {
            return;
        };
        // Zero is also used as a placeholder in archived records.
        if is_interval(cpu) && is_interval(gpu) {
            self.paired += 1;
            self.paired_ms += ms;
            self.cpu_ms += cpu;
            self.gpu_ms += gpu;
            // A single unusually expensive frame must not decide a second.
            self.cpu_dominant += usize::from(cpu > gpu && cpu >= 0.8 * ms);
            self.gpu_dominant += usize::from(gpu > cpu && gpu >= 0.8 * ms);
        }
    }

    fn covered(&self) -> bool {
        self.present >= 10
            && 5 * self.present >= 4 * self.rows
            && (750.0..=1250.0).contains(&self.present_ms)
    }

    fn paired(&self) -> bool {
        self.covered()
            && self.paired >= 10
            && 5 * self.paired >= 4 * self.rows
            && self.paired_ms >= 0.8 * self.present_ms
    }
}

fn pressure(seconds: &[Second], allowed: bool) -> Limit {
    let mut limit = Limit {
        windows: seconds.len(),
        ..Default::default()
    };
    let (mut total, mut cpu, mut gpu) = (0., 0., 0.);
    for s in seconds {
        limit.present_intervals += s.present;
        limit.paired_frames += s.paired;
        total += s.paired_ms;
        cpu += s.cpu_ms;
        gpu += s.gpu_ms;
        if !s.paired() {
            continue;
        }
        limit.covered_windows += 1;
        let (c, g) = (s.cpu_ms / s.paired_ms, s.gpu_ms / s.paired_ms);
        limit.cpu_windows += usize::from(
            (0.90..=1.10).contains(&c) && g <= 0.75 && 3 * s.cpu_dominant >= 2 * s.paired,
        );
        limit.gpu_windows += usize::from(
            (0.90..=1.10).contains(&g) && c <= 0.75 && 3 * s.gpu_dominant >= 2 * s.paired,
        );
    }
    if total > 0. {
        limit.cpu_busy_pct = Some(100. * cpu / total);
        limit.gpu_busy_pct = Some(100. * gpu / total);
    }
    let sustained = |n| n >= MIN_WINDOWS && 5 * n >= 4 * seconds.len();
    limit.indication = if !allowed {
        "withheld"
    } else if limit.paired_frames < MIN_INTERVALS
        || !sustained(limit.covered_windows)
        || 5 * limit.paired_frames < 4 * limit.present_intervals
    {
        "insufficient"
    } else if sustained(limit.gpu_windows) {
        "possible_gpu_limit"
    } else if sustained(limit.cpu_windows) {
        "possible_cpu_limit"
    } else {
        "inconclusive"
    };
    limit
}

fn pacing(rows: &[Frame], span: Option<f64>, present_caution: bool) -> Pacing {
    let measured = |display: bool| {
        rows.iter()
            .map(|f| {
                let value = if display { f.display_ms } else { f.present_ms };
                value
                    .filter(|v| f.time_s.is_finite() && is_interval(*v))
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
    };
    let mut values = measured(true);
    let covers_span = |values: &[f64]| {
        span.is_some_and(|s| {
            s > 0. && (0.8..=1.2).contains(&(values.iter().sum::<f64>() / (1000. * s)))
        })
    };
    let display =
        values.iter().filter(|v| **v > 0.).count() >= MIN_INTERVALS && covers_span(&values);
    if !display {
        values = measured(false);
    }
    let valid = values.iter().filter(|v| **v > 0.).count();
    let rule = StutterRule::default();
    let mut result = Pacing {
        stutter_factor: rule.factor,
        timing: if display {
            Timing::Display
        } else {
            Timing::Present
        },
        valid,
        sufficient: valid >= MIN_INTERVALS
            && covers_span(&values)
            && (display || (!present_caution && 5 * valid >= 4 * rows.len())),
        median_ms: analysis::percentiles_ms(&values, &[0.5]).map(|v| v[0]),
        ..Default::default()
    };
    if !result.sufficient {
        return result;
    }
    let threshold = (0.25 * result.median_ms.unwrap_or_default()).max(2.);
    result.step_threshold_ms = Some(threshold);
    let classes = analysis::classify(&values, rule);
    let mut previous = None;
    let (mut count, mut time) = (0, 0.);
    for ((row, &ms), class) in rows.iter().zip(&values).zip(classes) {
        if ms == 0. {
            // A display interval already spans the intervening undisplayed rows.
            if !display {
                previous = None;
            }
            continue;
        }
        if let Some(last) = previous {
            result.adjacent_pairs += 1;
            result.large_steps += usize::from(analysis::absolute_step(last, ms) >= threshold);
        }
        previous = Some(ms);
        if class == Pace::Stutter {
            count += 1;
            time += ms;
            if result.worst.as_ref().is_none_or(|s| ms > s.interval_ms) {
                result.worst = Some(Spike {
                    time_s: row.time_s,
                    interval_ms: ms,
                });
            }
        }
    }
    result.stutters = Some(count);
    result.stutter_time_pct = Some(100. * time / values.iter().sum::<f64>());
    result
}

pub(crate) fn report(run: &Run) -> Report {
    let start = run.frames.first().map_or(0., |f| f.time_s);
    let len = run
        .frames
        .iter()
        .take(MAX_ROWS)
        .take_while(|f| !f.time_s.is_finite() || f.time_s - start < MAX_SECONDS as f64)
        .count();
    let rows = &run.frames[..len];
    let span_s = rows.last().map(|f| f.time_s - start).filter(|s| {
        s.is_finite()
            && *s >= 0.
            && rows.iter().all(|f| f.time_s.is_finite())
            && rows.windows(2).all(|p| p[0].time_s <= p[1].time_s)
    });
    let mut seconds = vec![Second::default(); span_s.map_or(0, |s| s as usize + 1)];
    for f in rows {
        if let Some(bin) = seconds.get_mut((f.time_s - start) as usize) {
            bin.add(f);
        }
    }
    let synthetic = run.is_synthetic();
    let sync_requested = rows.iter().any(|f| f.sync_interval.is_some_and(|v| v > 0));
    let present_caution = rows
        .iter()
        .any(|f| matches!(FrameKind::of(f), FrameKind::Generated | FrameKind::Repeated))
        || association::generation_possible(run)
        || analysis::burst_hint(&rows.iter().filter_map(|f| f.present_ms).collect::<Vec<_>>())
            .is_some();
    let clock_ok =
        span_s.is_some_and(|s| s > 0.) && rows.windows(2).all(|p| p[0].time_s < p[1].time_s);
    let pacing = pacing(rows, span_s, present_caution || !clock_ok);
    let limit = pressure(
        &seconds,
        clock_ok && !present_caution && !sync_requested && !synthetic,
    );
    let mut recommendations = Vec::new();
    match limit.indication {
        "possible_gpu_limit" => recommendations.push("Repeat the same scene at lower render resolution. Compare frame times and GPU busy time with the original."),
        "possible_cpu_limit" => recommendations.push("Repeat the same scene with fewer simulated objects or a shorter draw distance. Compare frame times and CPU busy time."),
        _ => {}
    }
    if !synthetic && pacing.stutters.is_some_and(|n| n >= 3) {
        recommendations.push("Inspect the longest stutter in Sync & latency. Repeat the same scene to check whether the spike recurs.");
    }
    if !synthetic && pacing.adjacent_pairs >= 90 && 10 * pacing.large_steps >= pacing.adjacent_pairs
    {
        recommendations.push("Frequent large changes between frames warrant a pacing test. Compare the same sequence with one sustainable FPS cap and with the cap off.");
    }
    let mut caveats = vec![
        "Busy times can overlap. CPU time can include waits. Caps, synchronization and background work can mimic a hardware limit.",
    ];
    if limit.indication == "insufficient" {
        caveats.push("The comparison needs at least 100 matched intervals and five well-sampled seconds covering 80% of the timeline.");
    }
    if rows.len() < run.frames.len() {
        caveats.push("Only the opening segment was analyzed, up to 60,000 rows or one hour.");
    }
    if synthetic {
        caveats.push("Synthetic data cannot establish a hardware limit.");
    }
    if !clock_ok {
        caveats.push("Missing, reversed or repeated timestamps prevent a reliable comparison of work per second.");
    }
    if sync_requested {
        caveats.push(
            "A positive sync interval was requested. Waiting for refresh may constrain delivery.",
        );
    }
    if present_caution {
        caveats.push("Generated or repeated frames, bursts or incomplete generation telemetry make present cadence ambiguous.");
    }
    if !pacing.sufficient {
        caveats.push("Pacing needs 100 intervals spanning about 80–120% of elapsed time and reliable delivery timing.");
    } else if pacing.timing == Timing::Present {
        caveats
            .push("Pacing uses present calls. Visible stutter can differ from submission timing.");
    }
    let correlations = if clock_ok && !present_caution {
        association::measure(run, &seconds, rows, &mut caveats)
    } else {
        Vec::new()
    };
    Report {
        rows: rows.len(),
        total_rows: run.frames.len(),
        span_s,
        synthetic,
        present_caution,
        sync_requested,
        limit,
        pacing,
        correlations,
        total_tracks: run.sensors.len(),
        recommendations,
        caveats,
        methods: &[
            "The limit check requires positive CPU and GPU busy times on at least 100 intervals and 80% of presents. At least five one-second windows and 80% of all windows must agree.",
            "A window needs 750–1250 ms of present time and at least 10 matched intervals covering 80% of rows and present time.",
            "The leading device must account for 90–110% of matched present time and the other at most 75%. On two thirds of matches the leading device must be busier and reach 80% of the interval.",
            "Pacing prefers measured display intervals. Stutters exceed 2.5 times the moving baseline. Three or more trigger a replay check.",
            "Large steps reach both 2 ms and 25% of the median interval. The cap test requires at least 90 adjacent pairs and large steps in at least 10% of them.",
            "Spearman rho compares mean present time with mean readings in the same second. Frame channels use matched rows. Missing seconds stay empty.",
            "A coefficient needs 20 paired seconds covering at least half the timeline. A value repeated in over 90% of pairs is too uniform.",
        ],
    }
}
