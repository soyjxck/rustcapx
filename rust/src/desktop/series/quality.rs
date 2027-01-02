//! Whether a recording is a full repetition of its benchmark.
//!
//! Only evidence disqualifies one: frames that cover clearly less than the requested time, a gap
//! between them that no frame time covers, events that Windows, PresentMon or the native source
//! found missing, and rows that nobody could read.
//! Both live sources report them in the `capture` entry of [`Session::metadata`]. An example replay
//! has no such entry, so its frames decide alone.
//!
//! - The length comes from the frames of the chosen stream. `covered_s` is no substitute: the
//!   native source counts its whole window there, also when the game stopped presenting or
//!   replaced its swap chain halfway.
//! - The loss counters are null when PresentMon ended its trace session itself, for example with
//!   the game. It then says what was lost in its messages, which the capture quotes among the
//!   warnings. Presents that overflowed its buffer are never counted anywhere else.
//! - Everything else a record says about itself, such as a second swap chain or a sensor without
//!   readings, stays a note beside the run.

use crate::{
    analysis, edit,
    model::{Metrics, Session, Timing},
};
use serde_json::Value;
use std::time::Duration;

/// The part of the requested time that may be missing, for a late first frame or a stop a moment
/// early. Smaller gaps at either edge are highlighted separately.
const SPARE_PART: f64 = 0.1;
/// So many seconds may always be missing, because a tenth of a short run is no more than a hitch.
const SPARE_S: f64 = 0.5;

/// What the figures of a run rest on.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Quality {
    /// Time from the first to the last frame of the stream.
    pub length_s: f64,
    /// The source reported an early end or the frame span was noticeably short.
    pub ended_early: bool,
    /// Bursts or generated frames, whose present times are not those of the display.
    pub bursts: bool,
    /// Length, intervals and losses in a few lines.
    pub basis: String,
    /// What the record says about itself.
    pub notes: Vec<String>,
}

/// Measures the present intervals of one stream, or says why the recording does not count.
pub(super) fn inspect(
    session: &Session,
    index: usize,
    requested: Duration,
) -> Result<(Metrics, Quality), String> {
    let run = &session.runs[index];
    let report = session.metadata.get("capture").unwrap_or(&Value::Null);
    let early_end = report["end"].as_str().filter(|end| *end != "complete");

    let (mut first_s, mut last_s) = (f64::INFINITY, f64::NEG_INFINITY);
    for time_s in run
        .frames
        .iter()
        .map(|frame| frame.time_s)
        .filter(|time_s| time_s.is_finite())
    {
        first_s = first_s.min(time_s);
        last_s = last_s.max(time_s);
    }
    // A stream without a frame has no length either.
    let length_s = (last_s - first_s).max(0.0);
    let requested_s = requested.as_secs_f64();
    let cause = match (early_end, session.runs.len()) {
        (Some(end), _) => format!(" ({end})"),
        (None, streams @ 2..) => format!(" (one of {streams} streams)"),
        _ => String::new(),
    };
    let coverage = format!("Frames cover {length_s:.1} of {requested_s} s{cause}");

    let metrics = analysis::analyze(run, Timing::Present, None);
    // The window begins and ends up to one frame away from the stream, which is a lot of time for
    // a slow one.
    let frame_s = metrics
        .as_ref()
        .map_or(0.0, |metrics| metrics.mean_ms / 1000.0);
    let short_s = SPARE_S.max(2.0 * frame_s);
    let spare_s = (SPARE_PART * requested_s).max(short_s);

    let mut reasons = Vec::new();
    if requested_s - length_s > spare_s {
        reasons.push(coverage.clone());
    }
    let (gaps, gaps_s) = crate::recording::uncovered(&run.frames);
    if gaps > 0 {
        reasons.push(format!("{gaps_s:.1} s are missing between the frames"));
    }
    reasons.extend(losses(session, report));
    reasons.extend(unreadable_rows(session, report));
    let frames = run.frames.len() as u64;
    let count = |key: &str| run.extras.get(key).and_then(Value::as_u64).unwrap_or(0);
    let invisible = count("not_visible_presents");
    if invisible > frames / 100 {
        reasons.push(format!(
            "{} marked {invisible} of {frames} frames invisible",
            if run.runtime.eq_ignore_ascii_case("D3D9") {
                "D3D9"
            } else {
                "DXGI"
            }
        ));
    }
    let replay_risk = count("do_not_wait_presents") > 0;
    // A D3D9 return can make a mixed session look complete even if DXGI
    // supplied only starts. Older captures only carry the aggregate status.
    let starts_only = report["return_tracking"]
        .get(&run.runtime)
        .and_then(Value::as_bool)
        == Some(false);
    let unknown =
        if starts_only || matches!(report["results"].as_str(), Some("unavailable" | "missing")) {
            frames
        } else {
            count("presents_without_result")
        };
    if replay_risk && unknown > frames / 100 {
        reasons.push(format!(
            "{unknown} of {frames} frames lack a result and may include refused nonblocking calls"
        ));
    }
    if reasons.is_empty() && metrics.is_none() {
        reasons.push("No valid present intervals".to_owned());
    }
    let Some(metrics) = metrics.filter(|_| reasons.is_empty()) else {
        return Err(format!("{}.", reasons.join(". ")));
    };

    let mut basis = format!(
        "{coverage}\n{} present intervals, {} unavailable",
        metrics.valid, metrics.missing
    );
    if !report.is_null() {
        basis.push_str(if report["events_lost"].is_null() {
            "\nLosses of trace events were not counted"
        } else {
            "\nNo trace events lost"
        });
    }
    let quality = Quality {
        length_s,
        ended_early: early_end.is_some() || requested_s - length_s > short_s,
        bursts: analysis::presentation_pattern(run, None).caution(),
        basis,
        notes: edit::warnings_for_run(session, index),
    };
    Ok((metrics, quality))
}

/// What got lost between Windows and the recording, as far as anyone noticed.
pub(in crate::desktop) fn losses(session: &Session, report: &Value) -> Vec<String> {
    let count = |name: &str| report[name].as_u64().unwrap_or(0);
    let counted: Vec<String> = [
        (count("events_lost"), "trace event"),
        (count("buffers_lost"), "trace buffer"),
    ]
    .into_iter()
    .filter(|(lost, _)| *lost > 0)
    .map(|(lost, what)| format!("{lost} {what}{}", if lost == 1 { "" } else { "s" }))
    .collect();

    let mut found = Vec::new();
    // Only the native source reports the other two, also when the counters stayed at zero. A loss
    // that Windows admits explains the calls whose start is missing.
    let strays = count("returns_without_start");
    let frames: usize = session.runs.iter().map(|run| run.frames.len()).sum();
    if !counted.is_empty() {
        found.push(format!("Windows lost {}", counted.join(" and ")));
    } else if count("loss_notices") > 0 {
        found.push("Windows reported a gap in the trace events".to_owned());
    } else if too_many(strays, frames as u64) {
        found.push(format!(
            "Present calls ended that nobody saw begin ({strays})"
        ));
    }
    found.extend(
        session
            .warnings
            .iter()
            .filter_map(|warning| console_loss(warning)),
    );
    found
}

// One orphaned return can straddle the start of a trace. Larger counts
// matter once they could affect a one-percent statistic. A confirmed loss
// from Windows always disqualifies the recording, even if it happened once.
fn too_many(uncertain: u64, total: u64) -> bool {
    uncertain > (total / 100).max(1)
}

/// The first sentence of a quoted message like "PresentMon: warning: 12 ETW events were lost."
/// PresentMon begins each of its messages about losses with their number.
fn console_loss(warning: &str) -> Option<String> {
    let warning = warning.strip_prefix(edit::BEFORE_CUT).unwrap_or(warning);
    let message = warning.strip_prefix("PresentMon: warning: ")?;
    let (count, what) = message.split('.').next()?.split_once(' ')?;
    let is_loss = what.contains("lost") || what.contains("overflowed");
    let count = count
        .parse::<u64>()
        .ok()
        .filter(|count| is_loss && *count > 0)?;
    Some(format!("PresentMon: {count} {what}"))
}

/// Frames that PresentMon wrote and nobody could read. P1 and P99 rest on one frame in a hundred,
/// so more than that can hide what they measure. A single one is the row it broke off at the end.
fn unreadable_rows(session: &Session, report: &Value) -> Option<String> {
    let unreadable = report["rows_unreadable"].as_u64()?;
    let frames: usize = session.runs.iter().map(|run| run.frames.len()).sum();
    let rows = (frames as u64).saturating_add(unreadable);
    too_many(unreadable, rows).then(|| format!("{unreadable} of {rows} rows could not be read"))
}
