//! Which runs of a session the C# app gets.
//!
//! The app takes every run of a record for a repetition of one benchmark and pools their frames.
//! But the runs of a [`Session`] can also be streams that one capture or CSV file recorded side by
//! side, such as those of a game and of the compositor. These share the same seconds, so pooled
//! they give figures that nobody measured. A record therefore offers one stream of every recording,
//! with all parts that a cut left of it.
//!
//! Every run has a timeline of its own. Only the metadata tell which ones ran side by side:
//!
//! - A capture and a CSV import describe one recording (`capture`, `csv`). An edit that drops the
//!   description has to leave [`PARALLEL_STREAMS`].
//! - A merge lists its sources, each with its runs and the metadata it had ([`SOURCES`]). An edit
//!   that drops these metadata has to leave [`PARALLEL_GROUP`].
//!
//! A file can claim anything there. What makes no sense says nothing, and a run about which nothing
//! is said counts as a repetition. Otherwise the C# app would miss it for no reason.

use crate::edit::SOURCES;
use crate::model::{Session, StreamId};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;

/// The entry of [`Session::metadata`] that is `true` if all runs come from one recording: streams
/// that ran side by side, or parts of them.
pub const PARALLEL_STREAMS: &str = "parallel_streams";

/// The entry of a row in [`SOURCES`] with the number of a recording. The runs of all rows with one
/// number come from the same recording. An edit that rewrites the rows without the metadata of the
/// sources keeps the numbers of [`parallel_groups`] here. Without them the C# app gets all runs.
pub const PARALLEL_GROUP: &str = "parallel_group";

/// What a row says about a source, apart from the place of its runs.
const DESCRIPTION: [&str; 6] = ["title", "comment", "created", "cpu", "gpu", "metadata"];

/// The runs that go into the `Runs` of a record, by ascending index.
///
/// A run that nothing was recorded beside is always one of them. Of several streams in a recording,
/// only the runs of the one with the most frames in total are, or of the first of equal ones. The
/// C# app never sees the others, so whoever saves a session should say when some are missing here.
pub fn legacy_runs(session: &Session) -> Vec<usize> {
    let groups = parallel_groups(session);
    let mut frames: HashMap<(usize, &StreamId), usize> = HashMap::new();
    for (run, group) in session.runs.iter().zip(&groups) {
        if let Some(group) = group {
            *frames.entry((*group, &run.id)).or_default() += run.frames.len();
        }
    }
    let mut primary: HashMap<usize, &StreamId> = HashMap::new();
    for (run, group) in session.runs.iter().zip(&groups) {
        if let Some(group) = group {
            let chosen = primary.entry(*group).or_insert(&run.id);
            if frames[&(*group, &run.id)] > frames[&(*group, *chosen)] {
                *chosen = &run.id;
            }
        }
    }
    let is_kept = |index: &usize| match groups[*index] {
        Some(group) => *primary[&group] == session.runs[*index].id,
        None => true,
    };
    (0..session.runs.len()).filter(is_kept).collect()
}

/// The longest run the C# app gets of a session that is one recording with several streams. `None`
/// for all others, also for a merge, where every source has a stream of its own ([`legacy_runs`]).
///
/// Whether there is one depends on the identities of the runs and not on their frames.
pub fn parallel_primary(session: &Session) -> Option<usize> {
    let origin = Origin::of(|name| session.metadata.get(name));
    if !matches!(origin, Some(Origin::Recording)) {
        return None;
    }
    let kept = legacy_runs(session);
    if kept.len() == session.runs.len() {
        return None;
    }
    kept.into_iter()
        .max_by_key(|index| (session.runs[*index].frames.len(), Reverse(*index)))
}

/// The number of the recording each run comes from, counted from 0. `None` for a run that no other
/// stream ran beside, as far as the metadata tell.
pub fn parallel_groups(session: &Session) -> Vec<Option<usize>> {
    let recordings = recordings(session);
    let mut streams: HashMap<Recording, (&StreamId, bool)> = HashMap::new();
    for (run, recording) in session.runs.iter().zip(&recordings) {
        if let Some(recording) = recording {
            let (first, has_others) = streams.entry(*recording).or_insert((&run.id, false));
            *has_others |= **first != run.id;
        }
    }
    let mut numbers = HashMap::new();
    let number = |recording: Option<Recording>| {
        let recording = recording.filter(|recording| streams[recording].1)?;
        let next = numbers.len();
        Some(*numbers.entry(recording).or_insert(next))
    };
    recordings.into_iter().map(number).collect()
}

/// What tells a recording from others: the number of the session that describes it, its
/// [`PARALLEL_GROUP`] there, and how many copies of it came before.
type Recording = (usize, Option<u64>, usize);

/// What the metadata of a session say about its runs.
enum Origin<'a> {
    /// They come from one recording.
    Recording,
    /// They come from the sessions in these rows.
    Merge(&'a [Value]),
}

impl<'a> Origin<'a> {
    /// `None` if the metadata do not say it.
    fn of(entry: impl Fn(&str) -> Option<&'a Value>) -> Option<Self> {
        if let Some(Value::Array(rows)) = entry(SOURCES) {
            return Some(Self::Merge(rows));
        }
        let has_text =
            |name: &str, member: &str| entry(name).is_some_and(|value| value[member].is_string());
        let is_recording = has_text("capture", "source")
            || has_text("csv", "layout")
            || entry(PARALLEL_STREAMS).and_then(Value::as_bool) == Some(true);
        is_recording.then_some(Self::Recording)
    }
}

/// Consecutive runs, and where they were in the session they come from.
struct Stretch {
    runs: Range<usize>,
    /// The number of that session. Sessions with the same description share one.
    source: usize,
    /// Their indices in that session, as many as there are runs.
    places: Range<u64>,
}

impl Stretch {
    /// The runs that had one of these places.
    fn part(&self, places: &Range<u64>) -> Option<Self> {
        let start = places.start.max(self.places.start);
        let end = places.end.min(self.places.end);
        if start >= end {
            return None;
        }
        let first = self.runs.start + (start - self.places.start) as usize;
        Some(Self {
            runs: first..first + (end - start) as usize,
            source: self.source,
            places: start..end,
        })
    }
}

/// The rows of a merge with the places of their runs. A merge writes them one after the other, so a
/// row that claims a run of an earlier one is left out, like one without usable numbers.
fn sources(rows: &[Value]) -> impl Iterator<Item = (&Value, Range<u64>)> {
    let mut end = 0;
    rows.iter().filter_map(move |row| {
        let start = row["first_run"].as_u64().filter(|start| *start >= end)?;
        end = start.checked_add(row["run_count"].as_u64()?)?;
        Some((row, start..end))
    })
}

/// The recording of every run, as far as the metadata tell.
///
/// Every row is read once, however many runs and rows a file has.
fn recordings(session: &Session) -> Vec<Option<Recording>> {
    let count = session.runs.len();
    let whole = Stretch {
        runs: 0..count,
        source: 0,
        places: 0..count as u64,
    };
    let origin = Origin::of(|name| session.metadata.get(name));
    let mut open: VecDeque<_> = origin.map(|origin| (origin, whole)).into_iter().collect();
    let mut known: HashMap<[&Value; 6], usize> = HashMap::new();
    let mut recorded = Vec::new();
    // No recursion, since a merge can hold merges to any depth.
    while let Some((origin, stretch)) = open.pop_front() {
        let Origin::Merge(rows) = origin else {
            recorded.push((stretch, None));
            continue;
        };
        for (row, places) in sources(rows) {
            let Some(part) = stretch.part(&places) else {
                continue;
            };
            if let Some(group) = row[PARALLEL_GROUP].as_u64() {
                recorded.push((part, Some(group)));
                continue;
            }
            let metadata = &row["metadata"];
            let Some(origin) = Origin::of(|name| metadata.get(name)) else {
                continue;
            };
            // Merges once had no such entry. They always took all runs of a source.
            let first = row["source_first_run"].as_u64().unwrap_or(0);
            let start = first.checked_add(part.places.start - places.start);
            let end = first.checked_add(part.places.end - places.start);
            let Some((start, end)) = start.zip(end) else {
                continue;
            };
            // Runs that were chosen one by one have a row each, with the same description.
            let description = DESCRIPTION.map(|name| &row[name]);
            let next = known.len() + 1;
            let number = *known.entry(description).or_insert(next);
            let source = Stretch {
                runs: part.runs,
                source: number,
                places: start..end,
            };
            open.push_back((origin, source));
        }
    }

    let mut found = vec![None; count];
    let mut copies: HashMap<(usize, Option<u64>, u64), usize> = HashMap::new();
    for (stretch, group) in recorded {
        // A session has a run only once. The same one again belongs to a second copy of it, or to
        // another session of the same description, such as a CSV file from the same second.
        let key = |place: u64| (stretch.source, group, place);
        let places = stretch.places.clone();
        let seen = places.filter_map(|place| copies.get(&key(place)));
        let copy = seen.max().copied().unwrap_or(0);
        for (run, place) in stretch.runs.clone().zip(stretch.places.clone()) {
            copies.insert(key(place), copy + 1);
            found[run] = Some((stretch.source, group, copy));
        }
    }
    found
}
