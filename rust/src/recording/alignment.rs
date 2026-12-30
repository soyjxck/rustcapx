//! Assign each device observation once. Concurrent swap chains do not earn
//! multiple copies. A later chain can keep its own part of the history when
//! the performance counter puts the two sequences on a common clock.
use super::SensorClock;
use crate::model::{Run, SensorTrack, Session};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

// Allow one microsecond of subtraction noise at the two endpoints.
const EDGE: f64 = 1e-6;
// A render stream may remain open during a menu, a resize or a device
// change. Let an actively presenting sibling claim the gap in that case.
const QUIET_S: f64 = 3.;

#[derive(Clone, Copy)]
struct Span {
    run: usize,
    first: f64,
    last: f64,
    offset: Option<f64>,
}

impl Span {
    fn new(run: &Run, index: usize, offset: Option<f64>) -> Option<Self> {
        let (first, last) = run
            .frames
            .iter()
            .map(|f| f.time_s)
            .filter(|t| t.is_finite())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                (lo.min(t), hi.max(t))
            });
        (first <= last).then_some(Self {
            run: index,
            first,
            last,
            offset,
        })
    }

    fn local(self, observed: f64) -> Option<f64> {
        let t = observed + self.offset.unwrap_or_default();
        (t.is_finite() && t >= self.first - EDGE && t <= self.last + EDGE)
            .then(|| t.clamp(self.first, self.last))
    }
}

/// A change list in sensor time. The first eligible run in priority order
/// owns each sample. A stream in a long pause is a fallback only. Keeping
/// the fallback preserves a game's own stall history when no sibling runs.
fn ownership(windows: &[Span], runs: &[Run]) -> Vec<(f64, Option<usize>)> {
    let mut events = Vec::new();
    for (rank, span) in windows.iter().enumerate() {
        let offset = span.offset.unwrap_or_default();
        let mut add = |first: f64, last: f64, priority| {
            events.push((first - offset - EDGE, true, priority));
            events.push(((last - offset + EDGE).next_up(), false, priority));
        };
        let mut first = span.first;
        let mut previous = first;
        for t in runs[span.run].frames.iter().map(|f| f.time_s) {
            if !t.is_finite() || t <= previous {
                continue;
            }
            if t - previous > QUIET_S {
                add(first, previous, rank);
                first = t;
            }
            previous = t;
        }
        add(first, span.last, rank);
        if first != span.first {
            add(span.first, span.last, rank + windows.len());
        }
    }
    events.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut active = BTreeSet::new();
    let mut changes = Vec::new();
    for (time, enter, rank) in events {
        if enter {
            active.insert(rank);
        } else {
            active.remove(&rank);
        }
        let next = active.first().map(|p| p % windows.len());
        if changes.last().is_none_or(|&(_, last)| last != next) {
            changes.push((time, next));
        }
    }
    changes
}

impl SensorClock {
    /// Prefer the largest stream, with file order as the tie-breaker.
    /// Only streams of the same process on a common clock may share a track.
    fn windows(self, runs: &[Run], elapsed: Duration) -> Vec<Span> {
        let mut indices: Vec<_> = (0..runs.len())
            .filter(|&i| !runs[i].frames.is_empty())
            .collect();
        indices.sort_unstable_by_key(|&i| (Reverse(runs[i].frames.len()), i));
        let mut windows: Vec<Span> = Vec::new();
        let mut primary: Option<&Run> = None;
        for i in indices {
            let run = &runs[i];
            if let Some(main) = primary
                && (main.id.pid == 0
                    || main.id.pid != run.id.pid
                    || !main
                        .id
                        .application
                        .eq_ignore_ascii_case(&run.id.application))
            {
                continue;
            }
            let Some(span) = Span::new(run, i, self.offset(run, elapsed)) else {
                continue;
            };
            if primary.is_none() {
                windows.push(span);
                primary = Some(run);
                if span.offset.is_none() {
                    break;
                }
                continue;
            }
            if span.offset.is_none() || span.first == span.last {
                continue;
            }
            windows.push(span);
        }
        windows
    }

    /// Align readings on a performance-counter timeline before splitting them
    /// between consecutive swap chains. Without a common clock there is one
    /// approximate assignment to the primary stream, accompanied by a warning.
    pub fn attach(self, session: &mut Session, tracks: Vec<SensorTrack>, elapsed: Duration) {
        if tracks.is_empty() {
            return;
        }
        let windows = self.windows(&session.runs, elapsed);
        if windows.is_empty() {
            return;
        }
        if windows[0].offset.is_none() {
            session.warnings.push("No common performance clock for sensor data. Alignment uses the worker start and is approximate.".into());
        }
        let mut before = 0;
        let mut retained = 0;
        let mut assigned = vec![false; windows.len()];
        let changes = if windows.len() > 1 {
            ownership(&windows, &session.runs)
        } else {
            Vec::new()
        };
        for mut track in tracks {
            before += track.samples.len();
            if let [span] = windows.as_slice() {
                track.samples.retain_mut(|sample| {
                    let Some(local) = span.local(sample.time_s) else {
                        return false;
                    };
                    sample.time_s = local;
                    true
                });
                if !track.samples.is_empty() {
                    retained += track.samples.len();
                    assigned[0] = true;
                    session.runs[span.run].sensors.push(track);
                }
                continue;
            }
            let mut groups: BTreeMap<usize, Vec<_>> = BTreeMap::new();
            for mut sample in track.samples {
                let end = changes.partition_point(|&(time, _)| time <= sample.time_s);
                let Some(index) = end.checked_sub(1).and_then(|i| changes[i].1) else {
                    continue;
                };
                let Some(local) = windows[index].local(sample.time_s) else {
                    continue;
                };
                sample.time_s = local;
                groups.entry(index).or_default().push(sample);
            }
            for (i, samples) in groups {
                assigned[i] = true;
                retained += samples.len();
                session.runs[windows[i].run].sensors.push(SensorTrack {
                    key: track.key.clone(),
                    name: track.name.clone(),
                    unit: track.unit.clone(),
                    kind: track.kind.clone(),
                    samples,
                });
            }
        }
        let mut count = 0;
        for (span, used) in windows.iter().zip(assigned) {
            if !used {
                continue;
            }
            count += 1;
            if let Some(offset) = span.offset {
                session.runs[span.run]
                    .extras
                    .insert("sensor_offset_s".into(), offset.into());
            }
        }
        let streams = session.runs.iter().filter(|r| !r.frames.is_empty()).count();
        if retained == 0 {
            session
                .warnings
                .push("No sensor readings overlapped an eligible frame stream.".into());
        } else if streams > 1 && retained < before {
            session.warnings.push(format!("Kept {retained} of {before} sensor samples across {count} of {streams} frame streams. Samples outside the selected time ranges were excluded. Concurrent streams share no duplicate readings."));
        }
    }
}
