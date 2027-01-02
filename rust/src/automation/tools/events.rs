//! Locate outliers in the same interval stream used by the frame statistics.

use super::*;

pub(super) const FACTOR: Number = Number {
    min: 1.,
    max: 100.,
    default: 2.5,
};
pub(super) const FREEZE: Number = Number {
    min: 1.,
    max: 86_400_000.,
    default: 100.,
};
pub(super) const DURATION: Number = Number {
    min: 0.,
    max: 86_400_000.,
    default: 0.,
};

/// Count and time all matches, materializing only the requested page.
struct Events {
    offset: usize,
    limit: usize,
    rows: Vec<Value>,
    count: usize,
    duration_ms: f64,
    longest_ms: f64,
}

impl Events {
    fn new(arguments: &Arguments) -> Result<Self, String> {
        Ok(Self {
            offset: argument(arguments, "offset")?.unwrap_or(0),
            limit: PAGE_ROWS.of(arguments)?,
            rows: Vec::new(),
            count: 0,
            duration_ms: 0.,
            longest_ms: 0.,
        })
    }

    fn record(&mut self, ms: f64, row: impl FnOnce() -> Value) {
        if self.count >= self.offset && self.rows.len() < self.limit {
            self.rows.push(row());
        }
        self.count += 1;
        self.duration_ms += ms;
        self.longest_ms = self.longest_ms.max(ms);
    }

    fn finish(self, mut answer: Value, points: &[(f64, f64)]) -> Value {
        let next = self.offset + self.rows.len();
        let total_ms: f64 = points.iter().map(|point| point.1).sum();
        answer["valid"] = json!(points.len());
        answer["matches"] = json!(self.count);
        answer["duration_ms"] = reading(self.duration_ms);
        answer["time_pct"] = reading(100. * self.duration_ms / total_ms);
        answer["longest_ms"] = reading(self.longest_ms);
        answer["next_offset"] = json!((next < self.count).then_some(next));
        answer["rows"] = Value::Array(self.rows);
        answer
    }
}

pub(super) fn stutters(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let factor = FACTOR.of(arguments, "factor")?;
    let selection = Selection::of(sessions, arguments)?;
    let timing = selection.timing(arguments)?;
    let mut events = Events::new(arguments)?;
    let points = analysis::series(selection.run, timing, selection.window);
    if points.is_empty() {
        return Err(selection.unmeasured(timing));
    }
    let intervals: Vec<_> = points.iter().map(|point| point.1).collect();
    let limits = analysis::stutter_limits(&intervals, factor);
    for (&(time_s, ms), limit) in points.iter().zip(limits) {
        if ms > limit {
            events.record(ms, || json!([instant(time_s), reading(ms), reading(limit)]));
        }
    }
    let mut answer = selection.describe_timing(timing);
    answer["factor"] = json!(factor);
    answer["columns"] = json!(["time_s", "ms", "limit_ms"]);
    Ok(events.finish(answer, &points))
}

pub(super) fn freezes(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let threshold = FREEZE.of(arguments, "threshold_ms")?;
    let selection = Selection::of(sessions, arguments)?;
    let timing = selection.timing(arguments)?;
    let mut events = Events::new(arguments)?;
    let points = analysis::series(selection.run, timing, selection.window);
    if points.is_empty() {
        return Err(selection.unmeasured(timing));
    }
    for &(time_s, ms) in &points {
        if reaches(ms, threshold) {
            events.record(ms, || json!([instant(time_s), reading(ms)]));
        }
    }
    let mut answer = selection.describe_timing(timing);
    answer["threshold_ms"] = json!(threshold);
    answer["columns"] = json!(["time_s", "ms"]);
    Ok(events.finish(answer, &points))
}

pub(super) fn low_fps_windows(
    sessions: &[Session],
    arguments: &Arguments,
) -> Result<Value, String> {
    let target = TARGET.of(arguments, "target_fps")?;
    let minimum = DURATION.of(arguments, "min_duration_ms")?;
    let selection = Selection::of(sessions, arguments)?;
    let timing = selection.timing(arguments)?;
    let mut events = Events::new(arguments)?;
    let points = analysis::select(selection.run, timing, selection.window);
    if points.is_empty() {
        return Err(selection.unmeasured(timing));
    }
    let below = |ms| analysis::exceeds_period(ms, 1000. / target);
    let mut i = 0;
    while i < points.len() {
        let (first_s, mut duration) = points[i];
        let start = i;
        i += 1;
        if !below(duration) {
            continue;
        }
        let mut longest = duration;
        while i < points.len()
            && !points.gap_before(i)
            && points[i].0 >= points[i - 1].0
            && below(points[i].1)
        {
            duration += points[i].1;
            longest = longest.max(points[i].1);
            i += 1;
        }
        if reaches(duration, minimum) {
            let frames = i - start;
            events.record(duration, || {
                json!([
                    instant(first_s),
                    instant(points[i - 1].0),
                    frames,
                    reading(duration),
                    reading(1000. * frames as f64 / duration),
                    reading(longest)
                ])
            });
        }
    }
    let mut answer = selection.describe_timing(timing);
    answer["target_fps"] = json!(target);
    answer["min_duration_ms"] = json!(minimum);
    answer["tolerance_ms"] = json!(analysis::BUDGET_TOLERANCE_MS);
    answer["columns"] = json!([
        "first_s",
        "last_s",
        "frames",
        "duration_ms",
        "avg_fps",
        "max_ms"
    ]);
    Ok(events.finish(answer, &points))
}
