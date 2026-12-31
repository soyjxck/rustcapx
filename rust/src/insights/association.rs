//! One vote per occupied second. Never copy a slow sensor reading to all
//! frames, interpolate outages, or select just the strongest correlations.
use super::Second;
use crate::{
    analysis::is_interval,
    model::{Frame, Run, SensorTrack},
    sensors,
};
use serde::Serialize;

const MAX_TRACKS: usize = 12;
const MAX_SAMPLES: usize = 20_000;
const MIN_PAIRS: usize = 20;

pub(super) fn generation_possible(run: &Run) -> bool {
    // This stream can be far beyond the tracks selected for correlation.
    let mut remaining = MAX_SAMPLES;
    run.sensors.len() > 1024
        || run.sensors.iter().any(|t| {
            if !t.key.eq_ignore_ascii_case("framegenmultiplier")
                || !t.unit.eq_ignore_ascii_case("x")
            {
                return false;
            }
            if t.samples.len() > remaining {
                return true;
            }
            remaining -= t.samples.len();
            t.samples
                .iter()
                .any(|s| s.value.is_some_and(|x| x.is_finite() && x > 1.))
        })
}

#[derive(Serialize)]
pub(crate) struct Correlation {
    pub channel: &'static str,
    pub track_index: Option<usize>,
    pub paired_seconds: usize,
    pub spearman_rho: Option<f64>,
    pub status: &'static str,
}

// Average tied ranks. A single excursion against a constant background
// could otherwise produce a perfect coefficient in a long, flat trace.
fn ranks(values: &[f64]) -> Option<Vec<f64>> {
    let mut order: Vec<_> = (0..values.len()).collect();
    order.sort_unstable_by(|&i, &j| values[i].total_cmp(&values[j]));
    let mut ranks = vec![0.; values.len()];
    let mut i = 0;
    while i < order.len() {
        let mut end = i + 1;
        while end < order.len() && values[order[i]] == values[order[end]] {
            end += 1;
        }
        if (end - i) * 10 > 9 * order.len() {
            return None;
        }
        // Mean rank of the tie group minus the overall mean rank.
        let centered = (i + end) as f64 / 2. - order.len() as f64 / 2.;
        for &index in &order[i..end] {
            ranks[index] = centered;
        }
        i = end;
    }
    Some(ranks)
}

fn spearman(x: &[f64], y: &[f64]) -> Option<f64> {
    let x = ranks(x)?;
    let y = ranks(y)?;
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(u, v)| u * v).sum::<f64>();
    let denominator = (dot(&x, &x) * dot(&y, &y)).sqrt();
    (denominator > 0.).then(|| (dot(&x, &y) / denominator).clamp(-1., 1.))
}

fn correlate(
    channel: &'static str,
    track_index: Option<usize>,
    windows: usize,
    pairs: impl Iterator<Item = (f64, f64)>,
) -> Correlation {
    let (x, y): (Vec<_>, Vec<_>) = pairs
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .unzip();
    let n = x.len();
    let enough = n >= MIN_PAIRS && 2 * n >= windows;
    let rho = if enough { spearman(&x, &y) } else { None };
    let status = if !enough {
        "insufficient_overlap"
    } else if rho.is_none() {
        "little_variation"
    } else {
        "descriptive"
    };
    Correlation {
        channel,
        track_index,
        paired_seconds: n,
        spearman_rho: rho,
        status,
    }
}

fn sensor_label(t: &SensorTrack) -> &'static str {
    if t.name.len() > 256 || t.key.len() > 256 || t.unit.len() > 64 {
        return "Sensor";
    }
    if sensors::is_gpu_load(t) {
        "GPU load"
    } else if t.unit.trim() == "%" && t.name.eq_ignore_ascii_case("CPU Total") {
        "CPU load"
    } else {
        match t.unit.trim() {
            "W" | "mW" => "Power",
            "°C" => "Temperature",
            "MHz" | "GHz" => "Clock",
            _ => "Sensor",
        }
    }
}

// Keep tiny floating-point differences from ranking identical timings.
fn mean_ms(sum: f64, n: usize) -> f64 {
    (sum / n as f64 * 1000.).round() / 1000.
}

pub(super) fn measure(
    run: &Run,
    seconds: &[Second],
    rows: &[Frame],
    caveats: &mut Vec<&'static str>,
) -> Vec<Correlation> {
    let start = rows[0].time_s;
    let end = rows[rows.len() - 1].time_s;
    let n = seconds.len();
    let mut result = Vec::new();
    type Reading = fn(&Frame) -> Option<f64>;
    let channels: [(&'static str, Reading); 3] = [
        ("CPU busy", |f| f.cpu_busy_ms),
        ("GPU busy", |f| f.gpu_busy_ms),
        ("Latency", |f| f.latency_ms),
    ];
    for (channel, read) in channels {
        let mut bins = vec![(0usize, 0., 0.); n];
        for f in rows {
            if let (Some(ms), Some(value)) = (
                f.present_ms.filter(|v| is_interval(*v)),
                read(f).filter(|v| is_interval(*v)),
            ) {
                let bin = &mut bins[(f.time_s - start) as usize];
                bin.0 += 1;
                bin.1 += ms;
                bin.2 += value;
            }
        }
        let pairs = seconds
            .iter()
            .zip(bins)
            .filter(|(s, (count, _, _))| s.covered() && *count >= 10 && 5 * *count >= 4 * s.present)
            .map(|(_, (count, ms, value))| (mean_ms(ms, count), mean_ms(value, count)));
        result.push(correlate(channel, None, n, pairs));
    }

    let mut limited = run.sensors.len() > MAX_TRACKS;
    for (index, track) in run.sensors.iter().take(MAX_TRACKS).enumerate() {
        limited |= track.samples.len() > MAX_SAMPLES;
        let mut bins = vec![(0usize, 0.); n];
        for sample in track.samples.iter().take(MAX_SAMPLES) {
            if !(start..=end).contains(&sample.time_s) {
                continue;
            }
            if let Some(value) = sample.value.filter(|v| v.is_finite()) {
                let (count, mean) = &mut bins[(sample.time_s - start) as usize];
                *count += 1;
                *mean += (value - *mean) / *count as f64;
            }
        }
        let pairs = seconds
            .iter()
            .zip(bins)
            .filter(|(s, (count, _))| s.covered() && *count > 0)
            .map(|(s, (_, mean))| (mean_ms(s.present_ms, s.present), mean));
        result.push(correlate(sensor_label(track), Some(index), n, pairs));
    }
    if limited {
        caveats
            .push("Sensor comparisons use up to the first 12 tracks and 20,000 samples per track.");
    }
    caveats.push("Correlations are descriptive. Sensor delays and shared trends can produce associations without causation.");
    result
}
