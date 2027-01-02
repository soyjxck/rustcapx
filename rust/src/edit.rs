//! Edits of recorded runs: cut a range out, leave one out, collect runs in one session, compare
//! them and sum them up.
//!
//! Every function borrows its input and returns new data. None reads a file or the clock.
//!
//! # Boundaries
//!
//! Both ends belong to a [`Window`], as in the analysis, and an infinite end is open. [`cut`] keeps
//! a frame that lies exactly on an end and [`exclude`] removes it, so together they split a run
//! without losing or repeating a frame.
//!
//! `time_s` alone decides where a frame belongs. Its intervals come along as they were measured,
//! also those of the first kept frame, which reach back to a frame that is gone. A cut therefore has
//! the present and display times that the same range of its source has. Application times are
//! differences between two frames, so a part misses the one of its first application frame, as
//! every recording does.
//!
//! # Time
//!
//! The earliest kept frame becomes 0 and everything else moves by the same amount. The recorded
//! spacing stays, pauses included, and is never rebuilt from the intervals. A sensor track is
//! selected by its own timestamps, whatever its rate, and moves with the frames, so a reading stays
//! beside the frames it was taken with. A reading from between the start of the range and the first
//! kept frame gets a negative time. `qpc_ms` belongs to an absolute clock and stays as it is.
//!
//! # Missing values
//!
//! Nothing is filled in. A sample without a value stays one, a track without a reading in the range
//! stays as an empty track, and a run without sensors costs no other run its own. A frame or sample
//! without a finite time lies in no range and is left out of every edit.
//!
//! # Generated frames
//!
//! They are kept and removed like all others and keep their type. The frames of a pair that share
//! one start time always stay together. Where an importer spread them by a fraction of a
//! millisecond, a boundary can fall between the two.
//!
//! # Opaque fields
//!
//! [`Run::extras`] holds what an importer has no field for: checksums, series without times, totals
//! of the whole recording. None of it can be trusted to describe a part of the run, so an edit
//! leaves it out and names it in the [`history`] of the new run. Two entries are understood and
//! move with the run: `capture_offset_s` and `time_origin_s` say when its time 0 was, since the
//! start of the capture and on the clock of the recorder.
//!
//! # What is said about a run
//!
//! A session has one title, one comment, one list of warnings and one set of metadata for all of
//! its runs. When some of them become a session of their own ([`extract`]) or join others
//! ([`combine_selected`]), all that is said about them goes along, and nothing that is only said
//! about the runs that stay behind. Three things tell which is which:
//!
//! - A line that starts with "Run 2: " or "Runs 1-3: " is about these runs, in the warnings as well
//!   as in the comment. Its numbers are counted anew. A line without a number is about all runs.
//!   A warning can name times and counts of the whole run, so that of a part says that it is from
//!   before the cut ([`extract_parts`]).
//! - A group remembers the record of every run in its [`SOURCES`], also through groups of groups.
//!   Its own comment, date, devices and metadata follow from those of its sources, so they are
//!   derived anew from the ones that are left.
//! - What does not follow from the sources was entered by somebody for the whole group. It stays,
//!   except for the title, which can name the runs that are gone. Those that are left get back the
//!   title they were recorded under, if they share one.

use crate::model::{Metadata, Run, Sample, SensorTrack, Session, Window};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDateTime};
use provenance::{Record, gather, names};
use remarks::{before_cut, different, relabel, repeated, warnings_about};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

mod origin;
mod provenance;
mod remarks;
mod summary;
#[cfg(test)]
mod tests;

pub(crate) use origin::{Origin, origins};
pub use provenance::extract;
pub(crate) use provenance::{project, shorten_sources, source_title};
#[cfg(feature = "desktop")]
pub(crate) use provenance::{set_comment, source_text};
#[cfg(all(windows, feature = "desktop"))]
pub(crate) use remarks::BEFORE_CUT;
pub(crate) use remarks::warnings_in_place;
pub use summary::{
    Aggregation, CompareOptions, ComparedRun, Comparison, Delta, Metric, OutlierRule, aggregate,
    compare, deltas,
};

/// The entry of [`Run::extras`] that holds the [`history`] of an edited run.
pub const HISTORY: &str = "edits";

/// The entry of [`Session::metadata`] in which a combined session describes its sources.
///
/// It is an array in the order of the runs, with one object for the runs that came from one record
/// and followed each other there. Its members are
///
/// - `first_run` and `run_count`: the runs in this session, counted from 0,
/// - `source_first_run`: the place of the first one in the record,
/// - `title`, `comment`, `created`, `cpu`, `gpu` and `metadata`: what the record says about them.
///   If it is a combined session itself, its metadata have a list of their own, counted from 0.
///   At most eight lists lie inside each other. A group below them is replaced by its sources,
/// - [`parallel_group`](crate::session_json::PARALLEL_GROUP), only if a record was split and other
///   streams ran beside these runs in one recording. Its number is the same for all of them.
///
/// Of a record that was split, the metadata only have the entries that are true for each of its
/// runs. All others have them complete.
pub const SOURCES: &str = "sources";

/// The entries of [`Run::extras`] that say when the time 0 of a run was. Captures and CSV imports
/// write one of them to line up streams that were recorded side by side.
const RUN_STARTS: [&str; 2] = ["capture_offset_s", "time_origin_s"];

/// What CapFrameX records about the PC, the driver and the settings of a game. If all sources agree
/// on one of these entries, it also holds for their combination. Nobody can say that of a checksum
/// or an entry of unknown meaning.
const SETUP: [&str; 18] = [
    "ApiInfo",
    "AppVersion",
    "BaseDriverVersion",
    "DeviceName",
    "DisplayLayer",
    "DriverPackage",
    "GPUCount",
    "GPUDriverVersion",
    "GpuCoreClock",
    "GpuMemoryClock",
    "HAGS",
    "Motherboard",
    "OS",
    "PresentationMode",
    "ResizableBar",
    "ResolutionInfo",
    "SystemRam",
    "WinGameMode",
];

/// A copy with different frames or sensors is a new recording. Its hardware
/// labels still apply, but a checksum, remote ID or unknown field may be stale.
pub fn setup_metadata(session: &Session) -> Metadata {
    setup(&session.metadata)
}

fn setup(metadata: &Metadata) -> Metadata {
    let entry = |name: &str| Some((name.to_owned(), metadata.get(name)?.clone()));
    SETUP.into_iter().filter_map(entry).collect()
}

/// One step on the way from a recording to an edited run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub kind: EditKind,
    /// The range that was kept or excluded, on the timeline the run had before this step.
    /// `None` is an open end.
    pub start_s: Option<f64>,
    pub end_s: Option<f64>,
    /// The time on that former timeline which is 0 now. The sum over all steps leads from a time of
    /// the edited run back to the recording.
    pub origin_s: f64,
    /// How many frames the run had before this step.
    pub frames_before: usize,
    /// Names of the opaque fields this step left out.
    pub omitted: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditKind {
    Cut,
    Exclude,
}

/// The edits that made this run, oldest first. Empty for a run as it was recorded.
pub fn history(run: &Run) -> Vec<Edit> {
    run.extras
        .get(HISTORY)
        .and_then(|steps| Vec::deserialize(steps).ok())
        .unwrap_or_default()
}

/// The part of a run inside the range, as a run of its own that starts at 0.
///
/// Fails when no frame lies in the range, and when the range ends before it starts or a bound is
/// not a number.
pub fn cut(run: &Run, range: Window) -> Result<Run> {
    check(range)?;
    keep(run, Part::Inside(range), EditKind::Cut, range)?.with_context(|| {
        format!(
            "No frame lies between {:.3} s and {:.3} s",
            range.start_s, range.end_s
        )
    })
}

/// What is left of a run without the range: the part before it and the part after it, each as a run
/// of its own that starts at 0.
///
/// The parts are not joined, since that would make neighbours of two frames that never followed each
/// other. A part without a frame is dropped: the result holds two runs, one when the range covers an
/// end of the run, and none when it covers every frame. A range inside a pause covers no frame and
/// still separates the parts around it.
pub fn exclude(run: &Run, range: Window) -> Result<Vec<Run>> {
    check(range)?;
    let mut parts = Vec::new();
    for part in [Part::Before(range.start_s), Part::After(range.end_s)] {
        parts.extend(keep(run, part, EditKind::Exclude, range)?);
    }
    Ok(parts)
}

/// [`extract`] for the parts that [`cut`] and [`exclude`] left of some runs, each with the index of
/// the run it is from. The warnings say that they are older than the cut.
pub fn extract_parts(session: &Session, parts: Vec<(usize, Run)>) -> Session {
    let mut part = extract(session, parts);
    let count = part.runs.len();
    for warning in &mut part.warnings {
        *warning = before_cut(warning, count);
    }
    part
}

/// A new session with the runs of all sessions, in their order.
///
/// The runs are copied as they are. Each keeps its own timeline and sensors, and nothing is computed
/// across them. What the sources say about themselves goes where it stays true:
///
/// - `cpu` and `gpu` name each distinct device once. Runs of different devices or applications can
///   be compared, but one figure over all of them means little, so a warning points them out. So
///   does a run that is in the session twice.
/// - `comment` lists the title and comment of each source with its runs, unless all agree. It also
///   takes over the lines of a source about single runs, with their new numbers.
/// - `warnings` of a source name the runs they apply to.
/// - `metadata` keeps what all sources agree on about the PC and its settings. Other entries may
///   describe one session alone. [`SOURCES`] lists every source with its runs and everything it
///   said.
/// - `created` is that of the newest source. A caller that wants the time of the merge sets it.
///
/// A session without runs contributes nothing. Fails when no session has any.
pub fn combine(sessions: &[&Session], title: &str) -> Result<Session> {
    let mut selected = Vec::new();
    for &session in sessions {
        selected.extend((0..session.runs.len()).map(|run| (session, run)));
    }
    combine_selected(&selected, title)
}

/// Merge selected runs without first cloning each frame and sensor into a
/// temporary session. Keep the same provenance as a full-session merge.
///
/// A run is given by its session and its index there. Of a session with other runs, only what is
/// said about the selected ones comes along. If a group does not come as a whole, the sources are
/// the records it took these runs from, and not the group.
pub fn combine_selected(selected: &[(&Session, usize)], title: &str) -> Result<Session> {
    ensure!(!selected.is_empty(), "There are no runs to combine");
    let mut runs = Vec::with_capacity(selected.len());
    for &(session, index) in selected {
        let run = session.runs.get(index).context("Missing comparison run")?;
        runs.push(run.clone());
    }
    let record = Record::group(title, gather(selected));

    let mut warnings = Vec::new();
    for source in &record.sources {
        let part = &selected[source.runs()];
        let picks: Vec<usize> = part.iter().map(|(_, index)| *index).collect();
        let own = warnings_about(part[0].0, &picks);
        warnings.extend(own.iter().map(|text| relabel(text, &source.runs())));
    }
    let applications = distinct(runs.iter().map(|run| run.id.application.as_str()));
    for (what, names) in [
        ("applications", applications),
        ("CPUs", names(&record.sources, 0)),
        ("GPUs", names(&record.sources, 1)),
    ] {
        warnings.extend(different(what, &names));
    }
    warnings.extend(repetitions(&runs));
    Ok(record.into_session(runs, warnings))
}

/// The stretch of a timeline that goes into a new run.
#[derive(Debug, Clone, Copy)]
enum Part {
    Inside(Window),
    Before(f64),
    After(f64),
}

impl Part {
    fn contains(self, time_s: f64) -> bool {
        time_s.is_finite()
            && match self {
                Self::Inside(range) => range.contains(time_s),
                Self::Before(start_s) => time_s < start_s,
                Self::After(end_s) => time_s > end_s,
            }
    }
}

/// Refuses a range that ends before it starts. A bound that is not a number compares as false.
fn check(range: Window) -> Result<()> {
    ensure!(
        range.start_s <= range.end_s,
        "{} s to {} s is not a valid range",
        range.start_s,
        range.end_s
    );
    Ok(())
}

/// One part of a run, moved so that its earliest frame is at 0. `None` when it has no frame.
///
/// The earliest frame is not always the first one: PresentMon can report frames out of order.
fn keep(run: &Run, part: Part, kind: EditKind, range: Window) -> Result<Option<Run>> {
    let times = run.frames.iter().map(|frame| frame.time_s);
    let Some(origin_s) = times.filter(|time| part.contains(*time)).reduce(f64::min) else {
        return Ok(None);
    };

    let frames = run
        .frames
        .iter()
        .filter(|frame| part.contains(frame.time_s))
        .cloned()
        .map(|mut frame| {
            frame.time_s -= origin_s;
            frame
        })
        .collect();
    let sensors = run
        .sensors
        .iter()
        .map(|track| SensorTrack {
            key: track.key.clone(),
            name: track.name.clone(),
            kind: track.kind.clone(),
            unit: track.unit.clone(),
            samples: track
                .samples
                .iter()
                .filter(|sample| part.contains(sample.time_s))
                .map(|sample| Sample {
                    time_s: sample.time_s - origin_s,
                    value: sample.value,
                })
                .collect(),
        })
        .collect();

    let mut extras = Metadata::new();
    for name in RUN_STARTS {
        if let Some(start_s) = run.extras.get(name).and_then(Value::as_f64) {
            extras.insert(name.to_owned(), (start_s + origin_s).into());
        }
    }
    let mut steps = history(run);
    steps.push(Edit {
        kind,
        start_s: Some(range.start_s).filter(|bound| bound.is_finite()),
        end_s: Some(range.end_s).filter(|bound| bound.is_finite()),
        origin_s,
        frames_before: run.frames.len(),
        omitted: run
            .extras
            .keys()
            .filter(|name| *name != HISTORY && !extras.contains_key(*name))
            .cloned()
            .collect(),
    });
    extras.insert(HISTORY.to_owned(), serde_json::to_value(steps)?);

    Ok(Some(Run {
        id: run.id.clone(),
        runtime: run.runtime.clone(),
        frames,
        sensors,
        extras,
    }))
}

/// Carry record-wide notes and notes for the selected run, without applying
/// warnings from an unrelated swap chain to the new copy.
pub fn warnings_for_run(source: &Session, index: usize) -> Vec<String> {
    warnings_about(source, &[index])
}

/// Every name once, in the order in which they first appear. Blank ones say nothing, and case does
/// not matter, as in the file names of Windows.
fn distinct<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut known = HashSet::new();
    let names = names.into_iter().map(str::trim);
    names
        .filter(|name| !name.is_empty() && known.insert(name.to_lowercase()))
        .collect()
}

/// A warning for every run that repeats an earlier one, as when a record is combined with a session
/// that already contains it. Two recordings never agree in every frame.
fn repetitions(runs: &[Run]) -> Vec<String> {
    let mut found = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        let same = |other: &Run| other.id == run.id && other.frames == run.frames;
        if !run.frames.is_empty()
            && let Some(first) = runs[..index].iter().position(same)
        {
            found.push(repeated(index + 1, first + 1));
        }
    }
    found
}

/// The latest of some creation times. One without a time zone, as CSV files have, counts as UTC.
/// Text that is no time counts as older than any.
fn newest<'a>(dates: impl Iterator<Item = &'a str>) -> &'a str {
    let moment = |date: &&str| {
        let date = date.trim();
        let zoned = DateTime::parse_from_rfc3339(date).map(|time| time.to_utc());
        let local = || date.parse::<NaiveDateTime>().map(|time| time.and_utc());
        zoned.or_else(|_| local()).ok()
    };
    let known = dates.filter(|date| !date.trim().is_empty());
    known.max_by_key(moment).unwrap_or_default()
}
