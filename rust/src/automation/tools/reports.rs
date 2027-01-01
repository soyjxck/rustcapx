//! Recorded measurements only. In particular, never serialize a complete Diagnostics
//! value or its prose here. Both can include frame type strings from the recording.

use super::*;
use crate::diagnostics::inspect;

pub(super) fn run_consistency(
    sessions: &[Session],
    arguments: &Arguments,
) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let timing = selection.timing(arguments)?;
    let target = TARGET.of(arguments, "target_fps")?;
    let report = analysis::run_consistency(selection.run, timing, selection.window, target)
        .ok_or_else(|| selection.unmeasured(timing))?;
    let mut answer = selection.describe_timing(timing);
    answer["consistency"] = json!(report);
    answer["step_edges_ms"] = json!(analysis::STEP_EDGES_MS);
    answer["stutter_rule"] = json!(analysis::StutterRule::default());
    Ok(answer)
}

pub(super) fn sensor_timeline(
    sessions: &[Session],
    arguments: &Arguments,
) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let sensor = required::<usize>(arguments, "sensor")?;
    let track = numbered(&selection.run.sensors, sensor)
        .ok_or_else(|| format!("This run has no sensor {sensor}. Use rustcapx_sensor_summary."))?;
    let span = selection.window.or_else(|| frame_span(selection.run));
    let mut samples: Vec<_> = track
        .samples
        .iter()
        .filter(|sample| {
            sample.time_s.is_finite() && span.is_none_or(|w| w.contains(sample.time_s))
        })
        .collect();
    samples.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    let (page, next_offset) = page(arguments, samples.len())?;
    let rows = samples[page]
        .iter()
        .map(|sample| json!([instant(sample.time_s), sample.value.map(reading)]))
        .collect();
    let mut answer = selection.describe();
    answer["sensor"] = json!(sensor);
    answer["name"] = json!(labels::sensor_name(&track.name));
    answer["kind"] = json!(listed(&track.kind, KINDS));
    answer["unit"] = json!(listed(&track.unit, UNITS));
    answer["samples"] = json!(samples.len());
    answer["columns"] = json!(["time_s", "value"]);
    answer["rows"] = Value::Array(rows);
    answer["next_offset"] = json!(next_offset);
    Ok(answer)
}

pub(super) fn frame_delivery(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let report = inspect(selection.run, selection.window, 0.);
    let mut answer = selection.describe();
    answer["rows"] = json!(report.rows);
    answer["coverage"] = json!(report.coverage);
    answer["origins"] = json!({
        "application": report.application,
        "generated": report.generated,
        "repeated": report.repeated,
        "unknown": report.unknown,
    });
    answer["drops"] = json!({
        "dropped": report.dropped,
        "not_dropped": report.coverage.dropped - report.dropped,
        "unknown": report.rows - report.coverage.dropped,
    });
    for (name, cadence) in [("present", report.present), ("display", report.display)] {
        answer[name] = json!({
            "mean_ms": cadence.mean_ms.map(reading),
            "avg_fps": cadence.mean_ms.map(|ms| reading(1000. / ms)),
            "step_ms": cadence.step_ms.map(reading),
        });
    }
    answer["presentation_pattern"] = json!(analysis::presentation_pattern(
        selection.run,
        selection.window
    ));
    Ok(answer)
}

pub(super) fn latency_coverage(
    sessions: &[Session],
    arguments: &Arguments,
) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let mut rows = 0usize;
    let mut measured = 0usize;
    let mut sum_ms = 0.;
    let mut displayed = 0usize;
    let mut rendered = 0usize;
    let positive = |ms: &f64| ms.is_finite() && *ms > 0.;
    for frame in &selection.run.frames {
        if selection.window.is_some_and(|w| !w.contains(frame.time_s)) {
            continue;
        }
        rows += 1;
        if let Some(ms) = frame.latency_ms.filter(positive) {
            measured += 1;
            sum_ms += ms;
        }
        displayed += usize::from(frame.until_displayed_ms.filter(positive).is_some());
        rendered += usize::from(frame.render_complete_ms.filter(positive).is_some());
    }
    // The desktop Frame delivery panel applies the same 40% rule to the selected rows.
    let sufficient = measured > 0 && measured * 5 >= rows * 2;
    let mut answer = selection.describe();
    answer["rows"] = json!(rows);
    answer["valid"] = json!(measured);
    answer["missing"] = json!(rows - measured);
    answer["coverage_pct"] = reading(100. * measured as f64 / rows as f64);
    answer["sufficient"] = json!(sufficient);
    answer["mean_ms"] = if sufficient {
        reading(sum_ms / measured as f64)
    } else {
        Value::Null
    };
    answer["until_displayed_samples"] = json!(displayed);
    answer["render_complete_samples"] = json!(rendered);
    Ok(answer)
}

pub(super) fn diagnostics(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let target = TARGET.of(arguments, "target_fps")?;
    let report = inspect(selection.run, selection.window, target);
    let mut answer = selection.describe();
    answer["import_warnings"] = json!(selection.session.warnings.len());
    answer["diagnostics"] = json!({
        "rows": report.rows,
        "coverage": report.coverage,
        "repeated_timestamps": report.repeated_timestamps,
        "reversed_timestamps": report.reversed_timestamps,
        "invalid_timestamps": report.invalid_timestamps,
        "duplicate_rows": report.duplicate_rows,
        "span_s": report.span_s,
        "timeline_gap_ms": report.timeline_gap_ms,
        "target_fps": report.target_fps,
        "period_ms": report.period_ms,
        "over_budget": report.over_budget,
        "over_budget_pct": report.over_budget_pct,
        "present": report.present,
        "display": report.display,
        "gpu_busy_ms": report.gpu_busy_ms,
        "cpu_busy_ms": report.cpu_busy_ms,
        "gpu": report.gpu,
        "cpu": report.cpu,
        "slowest": report.slowest,
    });
    Ok(answer)
}

pub(super) fn insights(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let mut answer = selection.describe();
    answer["insights"] = crate::insights::analyze(selection.run);
    Ok(answer)
}
