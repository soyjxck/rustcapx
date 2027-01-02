//! Where the runs of a group came from, across selections, cuts and merges of merges.
//!
//! A [`Record`] is what a session says about itself. That of a group lists its sources, as
//! [`SOURCES`] describes them. Whoever takes runs out of a session gets a [part](Record::part) of
//! its record: what is said about these runs, and nothing that is only said about the others.
//!
//! Most of what a group says about itself follows from its sources, so a part derives it anew from
//! those that are left. What does not follow from them was entered by somebody, who meant all runs
//! of the group with it. It stays, and counts more than what a source says. Only the title goes
//! when runs are left behind, since it can name them.

use super::remarks::{comment, verdicts, warnings_about};
use super::{SETUP, SOURCES, distinct, newest, setup};
use crate::model::{Metadata, Run, Session};
use crate::session_json::{PARALLEL_GROUP, PARALLEL_STREAMS, parallel_groups, parallel_primary};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

/// The devices of a record, by their names in the list of sources.
const DEVICES: [&str; 2] = ["cpu", "gpu"];

/// Larger numbers in a list of sources make no sense, and sums of them could overflow.
const MAX_NUMBER: usize = u32::MAX as usize;

/// How many lists of sources may lie inside each other. Each takes three levels of JSON, of which
/// CapFrameX reads 64. Somebody who adds a recording to the same group every day would be there after
/// three weeks.
const MAX_NESTED: usize = 8;

/// What a session says about itself, without its runs and the warnings.
#[derive(Clone)]
pub(super) struct Record {
    pub title: String,
    pub comment: String,
    pub created: String,
    /// The processor and the graphics card, in the order of [`DEVICES`].
    pub devices: [String; 2],
    /// All entries but the list of sources.
    pub metadata: Metadata,
    /// Empty for a record that was captured or imported.
    pub sources: Vec<Source>,
    /// Only for projecting a selection. Never serialized with the source list.
    streams: BTreeMap<usize, (String, Option<String>)>,
}

/// Runs that follow each other in a group, and did so in the record they came from.
#[derive(Clone)]
pub(super) struct Source {
    first_run: usize,
    source_first_run: usize,
    run_count: usize,
    /// Their [`PARALLEL_GROUP`].
    recording: Option<usize>,
    pub record: Record,
}

impl Record {
    /// Reads the record of a session. If its comment was edited after a merge, the sources take
    /// over what it says about them now. With `forget`, they lose all other comments.
    fn of(session: &Session, forget: bool) -> Self {
        let runs = session.runs.len();
        let devices = [session.cpu.clone(), session.gpu.clone()];
        let mut metadata = session.metadata.clone();
        let sources = metadata.remove(SOURCES).unwrap_or_default();
        let mut record = Self {
            title: session.title.clone(),
            comment: session.comment.clone(),
            created: session.created.clone(),
            sources: read_sources(&sources, runs, &devices),
            devices,
            metadata,
            streams: BTreeMap::new(),
        };
        record.adopt_edits(runs, forget);
        // CSV imports use the first stream as the default title and resolution.
        // Index each run in its original leaf, also after a nested merge. Only
        // actual runs are indexed, never a count from untrusted metadata.
        for (number, run) in session.runs.iter().enumerate() {
            let mut leaf = &mut record;
            let mut index = number;
            while let Some(source) = leaf.sources.iter_mut().find(|s| s.runs().contains(&index)) {
                index = source.source_first_run + (index - source.first_run);
                leaf = &mut source.record;
            }
            let resolution = run.extras.get("resolution").and_then(Value::as_str);
            leaf.streams.insert(
                index,
                (run.id.application.clone(), resolution.map(str::to_owned)),
            );
        }
        record
    }

    /// The record of a group that says nothing but what follows from its sources.
    pub(super) fn group(title: &str, sources: Vec<Source>) -> Self {
        let shared = |name: &str| Some((name.to_owned(), shared(&sources, name)?.clone()));
        Self {
            title: title.to_owned(),
            comment: comment(&sources),
            created: newest(dates(&sources)).to_owned(),
            devices: [0, 1].map(|device| names(&sources, device).join(" / ")),
            metadata: SETUP.into_iter().filter_map(shared).collect(),
            sources,
            streams: BTreeMap::new(),
        }
    }

    pub(super) fn into_session(self, runs: Vec<Run>, warnings: Vec<String>) -> Session {
        let [cpu, gpu] = self.devices;
        let mut metadata = self.metadata;
        if !self.sources.is_empty() {
            metadata.insert(SOURCES.to_owned(), source_list(self.sources));
        }
        Session {
            title: self.title,
            comment: self.comment,
            created: self.created,
            cpu,
            gpu,
            runs,
            metadata,
            warnings,
        }
    }

    /// What the record says about the picked ones of its `runs`, in the order of the choice. Parts
    /// of one run are picks of the same index.
    fn part(&self, runs: usize, picks: &[usize]) -> Self {
        let (from, sources): (Vec<usize>, Vec<Source>) =
            pick(&self.sources, picks).into_iter().unzip();
        let comment = self.comment_about(runs, picks, &from, &sources);
        if self.sources.is_empty() {
            let mut metadata = known_entries(&self.metadata);
            let mut title = self.title.clone();
            let first = picks.first().and_then(|i| self.streams.get(i));
            if !title.is_empty() && self.streams.values().any(|(name, _)| *name == title) {
                title = first.map(|(name, _)| name.clone()).unwrap_or_default();
            }
            if let Some(old) = metadata.get("ResolutionInfo").and_then(Value::as_str)
                && self
                    .streams
                    .values()
                    .any(|(_, value)| value.as_deref() == Some(old))
            {
                metadata.remove("ResolutionInfo");
                if let Some((_, Some(value))) = first {
                    metadata.insert("ResolutionInfo".to_owned(), value.clone().into());
                }
            }
            return Self {
                title,
                comment,
                created: self.created.clone(),
                devices: self.devices.clone(),
                metadata,
                sources,
                streams: BTreeMap::new(),
            };
        }

        let mut part = Self {
            comment,
            ..Self::group(&self.title, sources)
        };
        let is_partial = (0..runs).any(|run| !picks.contains(&run));
        if is_partial && let Some(title) = part.common_title().map(str::to_owned) {
            part.title = title;
        }
        // Now what somebody entered. A date only fills a gap: it says when the group was made, and
        // its runs are older.
        if part.created.is_empty() && self.created != newest(dates(&self.sources)) {
            part.created.clone_from(&self.created);
        }
        for (device, name) in self.devices.iter().enumerate() {
            if *name != names(&self.sources, device).join(" / ") {
                part.rename_device(device, name);
            }
        }
        for name in SETUP {
            let entry = self.metadata.get(name);
            if entry == shared(&self.sources, name) {
                continue;
            }
            match entry {
                Some(value) => part.metadata.insert(name.to_owned(), value.clone()),
                None => part.metadata.remove(name),
            };
        }
        part
    }

    /// The title that all sources have, also if it is blank.
    fn common_title(&self) -> Option<&str> {
        let sources = self.sources.iter();
        let mut titles = sources.map(|source| source.record.title.as_str());
        let first = titles.next()?;
        titles.all(|title| title == first).then_some(first)
    }

    /// The processors or the graphics cards. A group has those of its sources, unless it says
    /// something else.
    fn names(&self, device: usize) -> Vec<&str> {
        let own = self.devices[device].as_str();
        let names = names(&self.sources, device);
        if names.is_empty() || names.join(" / ") != own {
            vec![own]
        } else {
            names
        }
    }

    fn rename_device(&mut self, device: usize, name: &str) {
        name.clone_into(&mut self.devices[device]);
        for source in &mut self.sources {
            source.record.rename_device(device, name);
        }
    }
}

impl Source {
    /// All runs of a session in a group that has so many runs before them.
    fn whole(session: &Session, first_run: usize) -> Self {
        Self {
            first_run,
            source_first_run: 0,
            run_count: session.runs.len(),
            recording: None,
            record: Record::of(session, false),
        }
    }

    pub(super) fn runs(&self) -> Range<usize> {
        self.first_run..self.first_run + self.run_count
    }

    /// How many runs the record has, as far as anything tells.
    pub(super) fn total(&self) -> usize {
        let listed = self.record.sources.iter().map(|source| source.runs().end);
        let listed = listed.max().unwrap_or(0);
        listed.max(self.source_first_run + self.run_count)
    }

    /// The place in the group of some runs of the record, or `None` if they are not in it.
    pub(super) fn place(&self, runs: &Range<usize>) -> Option<Range<usize>> {
        let own = self.source_first_run..self.source_first_run + self.run_count;
        shift(runs, &own, self.first_run)
    }

    /// The place in the record of some runs of the group, or `None` if they are from another one.
    pub(super) fn position(&self, runs: &Range<usize>) -> Option<Range<usize>> {
        shift(runs, &self.runs(), self.source_first_run)
    }

    /// Whether all runs of the record are here. Merges once kept the list of a whole group with
    /// every single run they took from it.
    fn is_complete(&self) -> bool {
        self.record.sources.is_empty() || self.run_count == self.total()
    }

    /// Some of the runs, in this order. The source stays whole wherever all of its runs follow
    /// each other. Otherwise the sources of a group take its place, or every run counts for itself.
    fn parts(&self, mut runs: &[usize]) -> Vec<Self> {
        let all = 0..self.run_count;
        let mut parts = Vec::new();
        let mut is_first = true;
        while let Some(run) = runs.first() {
            let next = runs.iter().copied().take(all.len());
            if self.is_complete() && next.eq(all.clone()) {
                parts.push(self.clone());
                runs = &runs[all.len()..];
                continue;
            }
            // Asked again for the rest, a group of many groups would take forever.
            if std::mem::take(&mut is_first)
                && let Some(sources) = self.passed_on(runs)
            {
                parts.extend(sources);
                break;
            }
            parts.push(self.single(*run));
            runs = &runs[1..];
        }
        parts
    }

    /// The sources of these runs, if the record is a group that says nothing else about them.
    fn passed_on(&self, runs: &[usize]) -> Option<Vec<Self>> {
        if runs.len() < 2 || self.record.sources.is_empty() {
            return None;
        }
        let runs: Vec<usize> = runs.iter().map(|run| self.source_first_run + run).collect();
        let part = self.record.part(self.total(), &runs);
        let mut sources = part.sources;
        let known: usize = sources.iter().map(|source| source.run_count).sum();
        if known < runs.len() || part.comment != comment(&sources) {
            return None;
        }
        for source in &mut sources {
            source.record.metadata.extend(part.metadata.clone());
        }
        Some(sources)
    }

    /// One of the runs with what the record says about it.
    fn single(&self, run: usize) -> Self {
        let run = self.source_first_run + run;
        let mut record = self.record.part(self.total(), &[run]);
        let alone = |source_first_run, record| Self {
            first_run: 0,
            source_first_run,
            run_count: 1,
            recording: None,
            record,
        };
        let Some(source) = record.sources.pop() else {
            return alone(run, record);
        };

        // The run came from a group. Its own record says more about it than the group.
        let place = source.source_first_run;
        let mut own = source.record;
        if record.comment.contains(own.comment.trim()) {
            own.comment = record.comment;
            own.metadata.extend(record.metadata);
            return alone(place, own);
        }
        // The group has a comment of its own. The one of the run stays behind it, where it was.
        record.sources.push(alone(place, own));
        alone(0, record)
    }

    /// Adds the records that the runs come from, through all groups on the way. They take over the
    /// devices and the setup that somebody entered for such a group. `recording` is what the lists
    /// so far say about the runs, and `opened` how many lists there were.
    fn unfold(self, recording: Numbered, opened: &mut usize, records: &mut Vec<(Self, Numbered)>) {
        let Record {
            devices,
            metadata,
            sources,
            ..
        } = &self.record;
        if sources.is_empty() {
            records.push((self, recording));
            return;
        }
        let is_entered = |device: &usize| devices[*device] != names(sources, *device).join(" / ");
        let entered: Vec<usize> = (0..DEVICES.len()).filter(is_entered).collect();
        let setup = SETUP.into_iter().filter_map(|name| {
            let value = metadata.get(name)?;
            (shared(sources, name) != Some(value)).then(|| (name.to_owned(), value.clone()))
        });
        let setup: Metadata = setup.collect();

        *opened += 1;
        let list = *opened;
        let own = self.source_first_run..self.source_first_run + self.run_count;
        let mut end = own.start;
        for mut source in self.record.sources {
            // A file can claim anything. A run has one source, which is the first that claims it.
            let runs = source.runs();
            let taken = runs.start.max(end)..runs.end.min(own.end);
            if taken.is_empty() {
                continue;
            }
            end = taken.end;
            source.first_run = self.first_run + (taken.start - own.start);
            source.source_first_run += taken.start - runs.start;
            source.run_count = taken.len();
            for &device in &entered {
                source
                    .record
                    .rename_device(device, &self.record.devices[device]);
            }
            source.record.metadata.extend(setup.clone());
            let number = source.recording.map(|number| (list, number));
            source.unfold(recording.or(number), opened, records);
        }
    }
}

/// A recording by the list that numbers it and its [`PARALLEL_GROUP`] there.
type Numbered = Option<(usize, usize)>;

/// Keeps so many lists of sources inside each other. In the last one, every group gives its place to
/// the records it took its runs from.
///
/// The comment of the group around it still has all that was said about it, so only its title and
/// date are gone.
fn shorten(mut sources: Vec<Source>, lists: usize) -> Vec<Source> {
    if lists > 1 {
        for source in &mut sources {
            let inner = std::mem::take(&mut source.record.sources);
            source.record.sources = shorten(inner, lists - 1);
        }
        return sources;
    }
    if sources
        .iter()
        .all(|source| source.record.sources.is_empty())
    {
        return sources;
    }

    let mut records: Vec<(Source, Numbered)> = Vec::new();
    let mut opened = 0;
    for source in sources {
        let recording = source.recording.map(|number| (0, number));
        source.unfold(recording, &mut opened, &mut records);
    }
    // Every list numbered its recordings from 0.
    let mut numbers: HashMap<(usize, usize), usize> = HashMap::new();
    let renumbered = records.into_iter().map(|(mut source, recording)| {
        let next = numbers.len();
        source.recording = recording.map(|recording| *numbers.entry(recording).or_insert(next));
        source
    });
    renumbered.collect()
}

/// The part of some runs that lies in a range, counted as if the range began at `start`.
fn shift(runs: &Range<usize>, range: &Range<usize>, start: usize) -> Option<Range<usize>> {
    let first = runs.start.max(range.start);
    let end = runs.end.min(range.end);
    (first < end).then(|| start + (first - range.start)..start + (end - range.start))
}

/// What is left of the sources of a group if it only has the picked runs, each with the former
/// position of the source it comes from. Nothing is known about a run that no source had.
fn pick(sources: &[Source], picks: &[usize]) -> Vec<(usize, Source)> {
    let mut picked = Vec::new();
    let mut place = 0;
    while let Some(run) = picks.get(place) {
        let found = sources
            .iter()
            .position(|source| source.runs().contains(run));
        let Some(position) = found else {
            place += 1;
            continue;
        };
        let runs = sources[position].runs();
        let own = picks[place..].iter().take_while(|run| runs.contains(*run));
        let own: Vec<usize> = own.map(|run| run - runs.start).collect();
        for mut source in sources[position].parts(&own) {
            source.first_run = place;
            place += source.run_count;
            picked.push((position, source));
        }
    }
    picked
}

/// The sources of a group with the selected runs. Together the sessions make a larger group, from
/// which the runs are picked.
pub(super) fn gather(selected: &[(&Session, usize)]) -> Vec<Source> {
    let mut sessions: Vec<&Session> = Vec::new();
    let mut sources: Vec<Source> = Vec::new();
    let mut picks = Vec::with_capacity(selected.len());
    for &(session, run) in selected {
        let known = sessions
            .iter()
            .position(|known| std::ptr::eq(*known, session));
        let position = known.unwrap_or_else(|| {
            let first_run = sources.last().map_or(0, |source| source.runs().end);
            sources.push(Source::whole(session, first_run));
            sessions.push(session);
            sessions.len() - 1
        });
        picks.push(sources[position].first_run + run);
    }
    let (from, mut picked): (Vec<usize>, Vec<Source>) = pick(&sources, &picks).into_iter().unzip();

    // The metadata of a record tell which of its runs ran side by side as long as it is complete.
    let mut recordings: Vec<Option<(usize, usize)>> = Vec::new();
    for (position, session) in sessions.iter().enumerate() {
        let all = session.runs.len();
        let mut rows = from.iter().zip(&picked);
        if rows.any(|(from, source)| *from == position && source.run_count < all) {
            let groups = parallel_groups(session).into_iter();
            recordings.extend(groups.map(|group| Some((position, group?))));
        } else {
            recordings.extend(std::iter::repeat_n(None, all));
        }
    }
    number_recordings(&mut picked, |place| recordings[picks[place]]);
    picked
}

/// Gives the sources of one recording the same number, since the metadata that told which runs ran
/// side by side can be gone. `find` knows the recording of the run at a place.
fn number_recordings<T, F>(sources: &mut [Source], find: F)
where
    T: PartialEq,
    F: Fn(usize) -> Option<T>,
{
    let mut known: Vec<T> = Vec::new();
    for source in sources {
        // The runs of a nested group can come from several recordings. Its own list tells them.
        let is_one = source.run_count == 1 || source.record.sources.is_empty();
        let recording = find(source.first_run).filter(|_| is_one);
        source.recording = recording.map(|recording| {
            let number = known.iter().position(|known| *known == recording);
            number.unwrap_or_else(|| {
                known.push(recording);
                known.len() - 1
            })
        });
    }
}

fn dates(sources: &[Source]) -> impl Iterator<Item = &str> {
    sources.iter().map(|source| source.record.created.as_str())
}

/// The processors or the graphics cards of all sources, each one once.
pub(super) fn names(sources: &[Source], device: usize) -> Vec<&str> {
    let names = sources.iter();
    distinct(names.flat_map(|source| source.record.names(device)))
}

/// The value of an entry on which all sources agree.
fn shared<'a>(sources: &'a [Source], name: &str) -> Option<&'a Value> {
    let mut values = sources
        .iter()
        .map(|source| source.record.metadata.get(name));
    let first = values.next()??;
    values.all(|value| value == Some(first)).then_some(first)
}

/// The entries that are also true for some runs of a record: its setup, what identifies its file
/// and how it was made. Any other entry can be about a run that is not picked.
fn known_entries(metadata: &Metadata) -> Metadata {
    let mut known = setup(metadata);
    for name in ["Hash", "Id", PARALLEL_STREAMS] {
        if let Some(value) = metadata.get(name) {
            known.insert(name.to_owned(), value.clone());
        }
    }
    for (name, member) in [("capture", "source"), ("csv", "layout")] {
        if let Some(value) = metadata.get(name).and_then(|entry| entry.get(member)) {
            known.insert(name.to_owned(), json!({ member: value }));
        }
    }
    known
}

/// Reads the list of sources of a group with so many runs and these devices. An entry without
/// usable numbers says nothing. In a list of an earlier version the devices can be missing, and the
/// place of the runs in the record, which always was its beginning then.
fn read_sources(rows: &Value, runs: usize, devices: &[String; 2]) -> Vec<Source> {
    let mut sources = Vec::new();
    for row in rows.as_array().into_iter().flatten() {
        let number = |name: &str| {
            let number = row[name].as_u64();
            let number = number.and_then(|number| usize::try_from(number).ok());
            number.filter(|number| *number <= MAX_NUMBER)
        };
        let source_first_run = match row["source_first_run"] {
            Value::Null => Some(0),
            _ => number("source_first_run"),
        };
        let (Some(first_run), Some(run_count), Some(source_first_run)) =
            (number("first_run"), number("run_count"), source_first_run)
        else {
            continue;
        };
        let run_count = run_count.min(runs.saturating_sub(first_run));
        if run_count == 0 {
            continue;
        }

        let text = |name: &str| row[name].as_str().map(str::to_owned);
        let own = |device: usize| text(DEVICES[device]).unwrap_or_else(|| devices[device].clone());
        let devices = [own(0), own(1)];
        let metadata = row["metadata"].as_object().cloned().unwrap_or_default();
        let mut metadata: Metadata = metadata.into_iter().collect();
        let nested = metadata.remove(SOURCES).unwrap_or_default();
        sources.push(Source {
            first_run,
            source_first_run,
            run_count,
            recording: number(PARALLEL_GROUP),
            record: Record {
                title: text("title").unwrap_or_default(),
                comment: text("comment").unwrap_or_default(),
                created: text("created").unwrap_or_default(),
                sources: read_sources(&nested, MAX_NUMBER, &devices),
                streams: BTreeMap::new(),
                devices,
                metadata,
            },
        });
    }
    sources
}

/// Shortens the list of a session that was saved without a limit for it. CapFrameX may not open such
/// a file, but it opens the next one that is made from it.
pub(crate) fn shorten_sources(session: &mut Session) {
    let Some(rows) = session.metadata.get(SOURCES) else {
        return;
    };
    if nested_lists(rows) > MAX_NESTED {
        let devices = [session.cpu.clone(), session.gpu.clone()];
        let sources = read_sources(rows, session.runs.len(), &devices);
        let list = source_list(sources);
        session.metadata.insert(SOURCES.to_owned(), list);
    }
}

/// How many lists of sources lie inside each other, with this one.
fn nested_lists(rows: &Value) -> usize {
    let rows = rows.as_array().into_iter().flatten();
    let inner = rows.map(|row| row["metadata"].get(SOURCES).map_or(0, nested_lists));
    1 + inner.max().unwrap_or(0)
}

/// The list as [`SOURCES`] describes it, with at most [`MAX_NESTED`] of them inside each other.
fn source_list(sources: Vec<Source>) -> Value {
    write_sources(shorten(sources, MAX_NESTED))
}

fn write_sources(sources: Vec<Source>) -> Value {
    let rows = sources.into_iter().map(|source| {
        let mut record = source.record;
        if !record.sources.is_empty() {
            let nested = write_sources(record.sources);
            record.metadata.insert(SOURCES.to_owned(), nested);
        }
        let [cpu, gpu] = record.devices;
        let mut row = json!({
            "first_run": source.first_run,
            "source_first_run": source.source_first_run,
            "run_count": source.run_count,
            "title": record.title,
            "comment": record.comment,
            "created": record.created,
            "cpu": cpu,
            "gpu": gpu,
            "metadata": record.metadata,
        });
        if let Some(recording) = source.recording {
            row[PARALLEL_GROUP] = recording.into();
        }
        row
    });
    rows.collect()
}

/// A session of its own for runs that were taken out of another one or made from its runs, such as
/// the parts that a cut leaves. Each comes with the index of its original.
///
/// It keeps all that is said about these runs: the date, the devices, the comment, the warnings and
/// the setup of the PC. Of the others, nothing comes along. The title is that of the session. Only
/// if a group leaves runs behind, it is the one that the sources of the others share, which can be
/// blank. Metadata of unknown meaning and checksums are left out, as in
/// [`setup_metadata`](super::setup_metadata), except for those that a source has in the list of a
/// group.
pub fn extract(session: &Session, runs: Vec<(usize, Run)>) -> Session {
    let (original, runs): (Vec<usize>, Vec<Run>) = runs.into_iter().unzip();
    Session {
        runs,
        ..selected(session, &original)
    }
}

/// What [`extract`] says about the runs, before the caller replaces them. Only their identities
/// have to be there.
pub(crate) fn project(session: &mut Session, original: &[usize]) {
    let selected = selected(session, original);
    let runs = std::mem::take(&mut session.runs);
    *session = Session { runs, ..selected };
}

/// The session of [`extract`] without the runs.
fn selected(session: &Session, original: &[usize]) -> Session {
    let count = session.runs.len();
    let mut record = Record::of(session, false);
    let mut warnings = session.warnings.clone();
    if !original.iter().copied().eq(0..count) {
        record = record.part(count, original);
        let recordings = parallel_groups(session);
        number_recordings(&mut record.sources, |place| {
            recordings.get(original[place]).copied().flatten()
        });
        warnings = warnings_about(session, original);
        warnings.extend(verdicts(session, original, &record.sources));
    }

    record.metadata = setup(&record.metadata);
    // The list of a group says it for every source.
    if record.sources.is_empty() && parallel_primary(session).is_some() {
        let name = PARALLEL_STREAMS.to_owned();
        record.metadata.insert(name, Value::Bool(true));
    }
    record.into_session(Vec::new(), warnings)
}

/// The title of the record that a run was recorded in, looked up in the [`SOURCES`] of a session
/// through all nested groups. A record without a title leaves it to the group around it.
pub(crate) fn source_title(sources: Option<&Value>, index: u64) -> Option<&str> {
    source_text(sources, index, "title")
}

/// Any text about that record, such as its `created`, looked up in the same way.
pub(crate) fn source_text<'a>(
    mut sources: Option<&'a Value>,
    mut index: u64,
    name: &str,
) -> Option<&'a str> {
    let mut text = None;
    while let Some(rows) = sources.and_then(Value::as_array) {
        let found = rows.iter().find_map(|row| {
            let within = index.checked_sub(row["first_run"].as_u64()?)?;
            (within < row["run_count"].as_u64()?).then_some((row, within))
        });
        let Some((row, within)) = found else {
            break;
        };
        let own = row[name].as_str();
        text = own.filter(|own| !own.trim().is_empty()).or(text);
        let first = row["source_first_run"].as_u64().unwrap_or(0);
        index = first.saturating_add(within);
        sources = row["metadata"].get(SOURCES);
    }
    text
}

/// The comment field in the desktop editor applies to this copy. When the
/// user replaces it, old component comments should not survive out of sight.
#[cfg(feature = "desktop")]
pub(crate) fn set_comment(session: &mut Session, comment: String) {
    if session.comment != comment {
        session.comment = comment;
        let sources = Record::of(session, true).sources;
        if !sources.is_empty() {
            session
                .metadata
                .insert(SOURCES.into(), source_list(sources));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{combine, combine_selected};
    use crate::model::{Frame, StreamId};
    use crate::session_json::{self, legacy_runs};

    fn record(title: &str, day: &str) -> Session {
        Session {
            title: title.into(),
            created: day.into(),
            comment: format!("Old {title}"),
            runs: vec![Run::default()],
            ..Default::default()
        }
    }

    /// A record in which every text names it, so that a stray one is easy to find.
    fn marked(name: &str, day: u32, runs: u32) -> Session {
        let text = |part: &str| format!("{name}-{part}");
        let run = |number: u32| Run {
            id: StreamId {
                application: format!("{name}-{number}.exe"),
                ..StreamId::default()
            },
            frames: vec![Frame {
                present_ms: Some(f64::from(day) + f64::from(number) / 8.0),
                ..Frame::default()
            }],
            ..Run::default()
        };
        let numbered = (1..=runs).map(|number| format!("Run {number}: {name}-warning-{number}"));
        Session {
            title: text("title"),
            comment: format!("{name}-comment\n\n{name}-paragraph"),
            created: format!("2026-12-{day:02}T10:00:00Z"),
            cpu: text("cpu"),
            gpu: text("gpu"),
            runs: (1..=runs).map(run).collect(),
            metadata: Metadata::from([
                ("GPUDriverVersion".to_owned(), json!(text("driver"))),
                ("Hash".to_owned(), json!(text("hash"))),
                ("Id".to_owned(), json!(text("id"))),
                ("OS".to_owned(), json!("Windows 11")),
                ("Unknown".to_owned(), json!({ "of": text("unknown") })),
            ]),
            warnings: numbered.chain([text("general")]).collect(),
        }
    }

    /// Some runs of a session as a session of their own.
    fn take(session: &Session, picks: &[usize]) -> Session {
        let runs = picks.iter().map(|&pick| (pick, session.runs[pick].clone()));
        extract(session, runs.collect())
    }

    /// The text of the two files that a session can be saved in. Both have to read back the same.
    fn saved(session: &Session) -> [String; 2] {
        let archive = serde_json::to_string(session).unwrap();
        let mut record = Vec::new();
        session_json::write(&mut record, session).unwrap();
        let texts = [archive, String::from_utf8(record).unwrap()];
        for text in &texts {
            let opened = session_json::read(text.as_bytes()).unwrap();
            assert!(opened == *session, "{text}");
        }
        texts
    }

    #[test]
    fn a_stream_header_follows_the_selected_application_through_nested_groups() {
        let mut csv = marked("Session", 10, 2);
        csv.title = "OMITTED.exe".into();
        csv.metadata
            .insert("ResolutionInfo".into(), "OMITTED screen".into());
        csv.runs[0].id.application = csv.title.clone();
        csv.runs[0]
            .extras
            .insert("resolution".into(), "OMITTED screen".into());
        csv.runs[1].id.application = "Included.exe".into();
        csv.runs[1]
            .extras
            .insert("resolution".into(), "1920x1080".into());
        let other = marked("Another", 11, 1);
        let joined = combine(&[&other, &csv], "Two").unwrap();
        let nested = combine(&[&joined, &other], "Nested").unwrap();
        for part in [
            take(&csv, &[1]),
            take(&joined, &[2]),
            take(&nested, &[2]),
            combine_selected(&[(&nested, 2)], "Edited").unwrap(),
        ] {
            assert_eq!(part.metadata["ResolutionInfo"], "1920x1080");
            for text in saved(&part) {
                assert!(!text.contains("OMITTED"), "{text}");
                assert!(text.contains("Included.exe"));
            }
        }
        csv.runs[1].extras.clear();
        assert!(!take(&csv, &[1]).metadata.contains_key("ResolutionInfo"));
        csv.title = "Manual title".into();
        csv.metadata
            .insert("ResolutionInfo".into(), "Manual resolution".into());
        let part = take(&csv, &[1]);
        assert_eq!(part.title, "Manual title");
        assert_eq!(part.metadata["ResolutionInfo"], "Manual resolution");
    }

    #[test]
    fn selecting_the_second_nested_source_keeps_its_date_title_and_warnings() {
        let first = record("Stock", "2026-11-12");
        let second = record("Tuned", "2026-11-02");
        let mut joined = combine(&[&first, &second], "Both").unwrap();
        let nested = combine_selected(&[(&joined, 1), (&first, 0)], "Nested").unwrap();
        assert_eq!(source_title(nested.metadata.get(SOURCES), 0), Some("Tuned"));
        assert_eq!(take(&nested, &[0]).created, second.created);
        joined.warnings = vec![
            "Run 1: unrelated".into(),
            "Run 2: gap".into(),
            "shared".into(),
        ];
        project(&mut joined, &[1, 1]);
        assert_eq!(joined.created, second.created);
        assert_eq!(joined.warnings, ["Run 1: gap", "Run 2: gap", "shared"]);
        for n in 0..2 {
            assert_eq!(source_title(joined.metadata.get(SOURCES), n), Some("Tuned"));
        }
        assert!(!joined.metadata[SOURCES].to_string().contains("Stock"));
    }

    #[test]
    fn a_run_of_a_group_is_selected_as_if_the_group_had_never_been() {
        let stock = marked("Stock", 30, 1);
        let tuned = marked("Tuned", 2, 1);
        let third = marked("Third", 5, 1);
        let pair = combine(&[&stock, &tuned], "Pair").unwrap();

        let mixed = combine_selected(&[(&pair, 1), (&third, 0)], "Mixed").unwrap();

        for text in saved(&mixed) {
            assert!(!text.contains("Stock"), "{text}");
            assert!(!text.contains("2026-12-30"), "{text}");
        }
        let comment = "Run 1: Tuned-title - Tuned-comment\n\nTuned-paragraph\n\
                       Run 2: Third-title - Third-comment\n\nThird-paragraph";
        assert_eq!(mixed.comment, comment);
        assert_eq!(mixed.created, third.created);
        assert_eq!(mixed.cpu, "Tuned-cpu / Third-cpu");
        let own = &mixed.metadata[SOURCES][0];
        assert_eq!(own["title"], "Tuned-title");
        assert_eq!(own["created"], json!(tuned.created));
        assert_eq!(own["metadata"], json!(tuned.metadata));
        let direct = combine_selected(&[(&tuned, 0), (&third, 0)], "Mixed").unwrap();
        assert_eq!(mixed, direct);

        // On its own the run gets back all that its record said.
        let alone = take(&pair, &[1]);
        assert_eq!(alone.title, tuned.title);
        assert_eq!(alone.comment, tuned.comment);
        assert_eq!(alone.created, tuned.created);
        assert_eq!((&alone.cpu, &alone.gpu), (&tuned.cpu, &tuned.gpu));
        assert_eq!(alone.metadata["GPUDriverVersion"], "Tuned-driver");
        assert_eq!(alone.warnings, ["Tuned-warning-1", "Tuned-general"]);
        for text in saved(&alone) {
            assert!(!text.contains("Stock"), "{text}");
        }
    }

    /// Every run of [`nested`]: its record and its number there.
    const RUNS: [(&str, u32); 7] = [
        ("Cedar", 1),
        ("Ash", 1),
        ("Birch", 1),
        ("Birch", 2),
        ("Birch", 3),
        ("Dogwood", 1),
        ("Dogwood", 2),
    ];
    /// The records of [`nested`] with their day and the number of their runs.
    const RECORDS: [(&str, u32, u32); 4] = [
        ("Cedar", 28, 1),
        ("Ash", 20, 1),
        ("Birch", 3, 3),
        ("Dogwood", 9, 2),
    ];

    /// A group of four records, two of which come from another group.
    fn nested() -> Session {
        let [cedar, ash, birch, dogwood] = RECORDS.map(|(name, day, runs)| marked(name, day, runs));
        let pair = combine(&[&ash, &birch], "Pair").unwrap();
        combine(&[&cedar, &pair, &dogwood], "All").unwrap()
    }

    /// The session says everything about the chosen ones of [`RUNS`] and nothing about the others.
    fn assert_is_about(session: &Session, chosen: &[usize]) {
        let texts = saved(session);
        let assert_has = |part: &str, expected: bool| {
            for text in &texts {
                assert_eq!(text.contains(part), expected, "{part}, {chosen:?}: {text}");
            }
        };
        for (name, day, _) in RECORDS {
            let numbers = chosen.iter().map(|&run| RUNS[run]);
            let numbers = numbers.filter(|(record, _)| *record == name);
            let numbers: Vec<u32> = numbers.map(|(_, number)| number).collect();
            let is_chosen = !numbers.is_empty();
            assert_has(name, is_chosen);
            assert_has(&format!("2026-12-{day:02}"), is_chosen);
            for part in ["title", "comment", "paragraph", "cpu", "gpu"] {
                assert_has(&format!("{name}-{part}"), is_chosen);
            }
            for part in ["driver", "hash", "id", "general"] {
                assert_has(&format!("{name}-{part}"), is_chosen);
            }
            for number in 1..=3 {
                let is_chosen = numbers.contains(&number);
                assert_has(&format!("{name}-warning-{number}"), is_chosen);
                assert_has(&format!("{name}-{number}.exe"), is_chosen);
            }
        }
    }

    #[test]
    fn every_choice_of_runs_takes_what_is_said_about_them_and_nothing_else() {
        let all = nested();
        let records = RECORDS.map(|(name, day, runs)| marked(name, day, runs));
        assert_is_about(&all, &[0, 1, 2, 3, 4, 5, 6]);
        for choice in 1..1_u32 << RUNS.len() {
            let is_chosen = |run: &usize| (choice >> run) & 1 == 1;
            let chosen: Vec<usize> = (0..RUNS.len()).filter(is_chosen).collect();
            let part = take(&all, &chosen);
            assert_is_about(&part, &chosen);

            // A caller can replace the runs afterwards. Until then only their identities count.
            let mut projected = all.clone();
            for run in &mut projected.runs {
                run.frames.clear();
            }
            project(&mut projected, &chosen);
            projected.runs.clone_from(&part.runs);
            assert!(projected == part, "{chosen:?}");

            // Nor does it matter whether the others leave together or one after the other. Only the
            // title of the inner group is gone if they do it at once.
            let untitled = |session: Session| Session {
                title: String::new(),
                ..session
            };
            for left_out in 0..chosen.len() {
                let places = (0..chosen.len()).filter(|place| *place != left_out);
                let places: Vec<usize> = places.collect();
                let rest: Vec<usize> = places.iter().map(|&place| chosen[place]).collect();
                if !rest.is_empty() {
                    let at_once = untitled(take(&all, &rest));
                    let later = untitled(take(&part, &places));
                    assert!(later == at_once, "{rest:?} of {chosen:?}");
                }
            }

            let selected: Vec<_> = chosen.iter().map(|&run| (&all, run)).collect();
            let selected = combine_selected(&selected, "Selected").unwrap();
            assert_is_about(&selected, &chosen);
            // It is as if the groups had never been, unless all runs of the inner one are chosen.
            if (1..=4).any(|run| !chosen.contains(&run)) {
                let direct = chosen.iter().map(|&run| {
                    let (name, number) = RUNS[run];
                    let mut records = records.iter();
                    let record = records.find(|record| record.title.starts_with(name));
                    (record.unwrap(), number as usize - 1)
                });
                let direct: Vec<_> = direct.collect();
                let direct = combine_selected(&direct, "Selected").unwrap();
                assert!(selected == direct, "{chosen:?}");
            }
        }
    }

    #[test]
    fn a_part_of_a_record_leaves_out_what_may_not_be_about_it() {
        let quality = marked("Quality", 1, 3);
        let other = marked("Other", 2, 1);
        let group = combine_selected(&[(&quality, 1), (&other, 0)], "Group").unwrap();

        let [part, whole] = [0_usize, 1].map(|row| &group.metadata[SOURCES][row]["metadata"]);
        // The file is still the same one, and so is the PC.
        for name in ["GPUDriverVersion", "Hash", "Id", "OS"] {
            assert_eq!(part[name], quality.metadata[name], "{name}");
        }
        assert!(part.get("Unknown").is_none());
        assert_eq!(whole["Unknown"], other.metadata["Unknown"]);
        assert_eq!(group.metadata[SOURCES][0]["source_first_run"], 1);

        // A session of its own is a new recording.
        let alone = take(&quality, &[1]);
        let names: Vec<_> = alone.metadata.keys().collect();
        assert_eq!(names, ["GPUDriverVersion", "OS"]);
        assert_eq!(alone.warnings, ["Quality-warning-2", "Quality-general"]);
    }

    #[test]
    fn numbers_in_a_comment_are_those_of_the_session_it_belongs_to() {
        let third = record("Third", "2026-11-20");
        let pair = combine(
            &[
                &record("Stock", "2026-11-12"),
                &record("Tuned", "2026-11-02"),
            ],
            "Pair",
        );
        let mut quality = record("Quality", "2026-11-05");
        quality.runs.push(Run::default());
        quality.comment = "DLSS\nRun 2: after a restart\nwith the same save".into();

        let all = combine(&[&third, &pair.unwrap(), &quality], "All").unwrap();
        let comment = "Run 1: Third - Old Third\n\
                       Runs 2-3: Pair\n\
                       Run 2: Stock - Old Stock\n\
                       Run 3: Tuned - Old Tuned\n\
                       Runs 4-5: Quality - DLSS\n\
                       Run 5: after a restart\nwith the same save";
        assert_eq!(all.comment, comment);

        assert_eq!(take(&all, &[0]).comment, "Old Third");
        assert_eq!(take(&all, &[3]).comment, "DLSS");
        let second = "DLSS\nafter a restart\nwith the same save";
        assert_eq!(take(&all, &[4]).comment, second);
        assert_eq!(take(&quality, &[1]).comment, second);
        // A cut leaves two parts of each run.
        let parts = "Runs 1-2: Tuned - Old Tuned\n\
                     Runs 3-4: Quality - DLSS";
        assert_eq!(take(&all, &[2, 2, 3, 3]).comment, parts);

        // A copy with a new title is known by both.
        let mut copy = take(&all, &[2]);
        copy.title = "Final".into();
        let again = combine(&[&copy, &third], "Again").unwrap();
        let comment = "Run 1: Tuned - Final - Old Tuned\nRun 2: Third - Old Third";
        assert_eq!(again.comment, comment);
        assert_eq!(source_title(again.metadata.get(SOURCES), 0), Some("Tuned"));
    }

    #[test]
    fn what_somebody_entered_for_a_group_stays() {
        let stock = marked("Stock", 30, 1);
        let tuned = marked("Tuned", 2, 1);
        let third = marked("Third", 5, 1);
        let mut pair = combine(&[&stock, &tuned], "Winter").unwrap();
        pair.comment = "Both at 1440p".into();
        pair.cpu = "Ryzen 7 9800X3D".into();
        let system = json!("Windows 11 26H2");
        pair.metadata.insert("OS".into(), system.clone());

        let part = take(&pair, &[1]);
        assert_eq!(part.comment, "Both at 1440p");
        assert_eq!(part.cpu, "Ryzen 7 9800X3D");
        assert_eq!(part.gpu, "Tuned-gpu");
        assert_eq!(part.metadata["OS"], system);
        assert_eq!(part.metadata["GPUDriverVersion"], "Tuned-driver");
        assert_eq!(part.metadata[SOURCES][0]["cpu"], "Ryzen 7 9800X3D");

        let mixed = combine_selected(&[(&pair, 1), (&third, 0)], "Mixed").unwrap();
        let comment = "Run 1: Tuned-title - Both at 1440p\n\
                       Run 2: Third-title - Third-comment\n\nThird-paragraph";
        assert_eq!(mixed.comment, comment);
        assert_eq!(mixed.cpu, "Ryzen 7 9800X3D / Third-cpu");
        let own = &mixed.metadata[SOURCES][0];
        assert_eq!(own["title"], "Tuned-title");
        assert_eq!(own["metadata"]["OS"], system);
        // The new comment covers that of the run, as it did in the group.
        let covered = &own["metadata"][SOURCES][0]["comment"];
        assert_eq!(*covered, json!(tuned.comment));
        for session in [&part, &mixed] {
            for text in saved(session) {
                assert!(!text.contains("Stock"), "{text}");
            }
        }
    }

    #[test]
    fn a_title_goes_when_runs_do_that_it_can_name() {
        let [stock, tuned] = [marked("Stock", 30, 1), marked("Tuned", 2, 1)];
        let mut untitled = marked("Third", 5, 1);
        untitled.title.clear();
        let group = combine(&[&stock, &tuned, &tuned, &untitled], "Stock or tuned").unwrap();

        assert_eq!(take(&group, &[1]).title, "Tuned-title");
        assert_eq!(take(&group, &[1, 2]).title, "Tuned-title");
        // No title is better than one about another run.
        assert_eq!(take(&group, &[3]).title, "");
        let other = combine_selected(&[(&group, 3), (&tuned, 0)], "Other").unwrap();
        assert_eq!(other.metadata[SOURCES][0]["title"], "");
        // These have none in common, and here nobody left.
        assert_eq!(take(&group, &[0, 1]).title, "Stock or tuned");
        assert_eq!(take(&group, &[0, 0, 1, 2, 3]).title, "Stock or tuned");
        let mut copy = take(&group, &[1]);
        copy.title = "Final".into();
        assert_eq!(take(&copy, &[0, 0]).title, "Final");
        // The record of a single recording has a title for all of its runs.
        assert_eq!(take(&marked("Quality", 1, 3), &[2]).title, "Quality-title");
    }

    #[test]
    fn a_run_without_a_date_does_not_get_that_of_another_one() {
        let stock = marked("Stock", 30, 1);
        let mut tuned = marked("Tuned", 2, 1);
        tuned.created.clear();
        let mut pair = combine(&[&stock, &tuned], "Pair").unwrap();
        assert_eq!(pair.created, stock.created);
        assert_eq!(take(&pair, &[0]).created, stock.created);
        assert_eq!(take(&pair, &[1]).created, "");
        // The time of the merge belongs to nobody else.
        pair.created = "2026-12-31T00:00:00Z".into();
        assert_eq!(take(&pair, &[0]).created, stock.created);
        assert_eq!(take(&pair, &[1]).created, pair.created);
    }

    #[test]
    fn streams_of_a_recording_that_was_split_stay_together() {
        let capture = |name: &str, day: u32| {
            let mut session = marked(name, day, 3);
            let entry = json!({ "source": "PresentMon", "pid": 7 });
            session.metadata.insert("capture".into(), entry);
            session
        };
        let [first, second] = [capture("Ash", 1), capture("Birch", 2)];
        let groups = |session: &Session| {
            let rows = session.metadata[SOURCES].as_array().unwrap().iter();
            rows.map(|row| row[PARALLEL_GROUP].as_u64())
                .collect::<Vec<_>>()
        };

        let chosen = [(&first, 0), (&second, 1), (&first, 2)];
        let chosen = combine_selected(&chosen, "Chosen").unwrap();
        assert_eq!(groups(&chosen), [Some(0), Some(1), Some(0)]);
        assert_eq!(parallel_groups(&chosen), [Some(0), None, Some(0)]);
        let own = &chosen.metadata[SOURCES][0]["metadata"]["capture"];
        assert_eq!(*own, json!({ "source": "PresentMon" }));

        // A complete record says it itself.
        let both = combine(&[&first, &second], "Both").unwrap();
        assert_eq!(groups(&both), [None::<u64>; 2]);
        // The cut left two parts of the first and of the third stream.
        let parts = take(&both, &[0, 0, 1, 2, 2, 3, 4, 5]);
        let expected = [0, 0, 0, 0, 0, 1, 1, 1].map(Some);
        assert_eq!(parallel_groups(&parts), expected);
        assert_eq!(legacy_runs(&parts), [0, 1, 5]);
        saved(&parts);

        let part = take(&first, &[0, 2]);
        assert_eq!(part.metadata[PARALLEL_STREAMS], true);
        assert!(!part.metadata.contains_key("capture"));
    }

    #[test]
    fn groups_of_earlier_versions_lose_what_is_not_about_their_runs() {
        let stock = marked("Stock", 30, 1);
        let tuned = marked("Tuned", 2, 1);
        let third = marked("Third", 5, 1);
        let pair = combine(&[&stock, &tuned], "Pair").unwrap();
        // They described the whole group for each run they took from it.
        let row = |first_run: usize, source_first_run: usize, session: &Session| {
            json!({
                "first_run": first_run,
                "source_first_run": source_first_run,
                "run_count": 1,
                "title": session.title,
                "comment": session.comment,
                "created": session.created,
                "cpu": session.cpu,
                "gpu": session.gpu,
                "metadata": session.metadata,
            })
        };
        let line = |number: usize, session: &Session| {
            format!("Run {number}: {} - {}", session.title, session.comment)
        };
        let old = Session {
            title: "Old".into(),
            comment: [line(1, &pair), line(2, &third)].join("\n"),
            created: stock.created.clone(),
            cpu: "Stock-cpu / Tuned-cpu / Third-cpu".into(),
            gpu: "Stock-gpu / Tuned-gpu / Third-gpu".into(),
            runs: vec![tuned.runs[0].clone(), third.runs[0].clone()],
            metadata: Metadata::from([(
                SOURCES.to_owned(),
                json!([row(0, 1, &pair), row(1, 0, &third)]),
            )]),
            warnings: Vec::new(),
        };

        let part = take(&old, &[0]);
        assert_eq!(part.comment, tuned.comment);
        assert_eq!(part.created, tuned.created);
        assert_eq!((&part.cpu, &part.gpu), (&tuned.cpu, &tuned.gpu));
        for text in saved(&part) {
            assert!(!text.contains("Stock"), "{text}");
        }
        let again = combine_selected(&[(&old, 0), (&third, 0)], "Again").unwrap();
        for text in saved(&again) {
            assert!(!text.contains("Stock"), "{text}");
        }

        // A selection once kept no more than this.
        let mut short = pair.clone();
        let rows = [("Stock-title", 0), ("Tuned-title", 1)]
            .map(|(title, run)| json!({ "first_run": run, "run_count": 1, "title": title }));
        short.metadata.insert(SOURCES.into(), json!(rows));
        let part = take(&short, &[1]);
        assert_eq!(part.comment, tuned.comment);
        assert_eq!(
            source_title(part.metadata.get(SOURCES), 0),
            Some("Tuned-title")
        );
    }

    #[test]
    fn a_list_of_sources_that_makes_no_sense_does_no_harm() {
        let mut odd = marked("Ash", 1, 2);
        let most = u64::MAX;
        let inner = json!({ SOURCES: [
            { "first_run": 0, "run_count": most },
            { "first_run": 1, "run_count": u32::MAX, "source_first_run": u32::MAX, "title": "in" },
        ] });
        for sources in [
            json!("text"),
            json!([null, 7, "text", [], {}]),
            json!([{ "first_run": most, "run_count": 2 }]),
            json!([{ "first_run": 0, "run_count": -2 }]),
            json!([{ "first_run": 0, "run_count": 2, "source_first_run": most }]),
            json!([{ "first_run": 0, "run_count": u32::MAX, "title": 5, "metadata": inner }]),
            json!([{
                "first_run": 1, "run_count": 1, "source_first_run": u32::MAX, "metadata": inner
            }]),
            json!([{ "first_run": 0, "run_count": 2 }, { "first_run": 1, "run_count": 1 }]),
        ] {
            odd.metadata.insert(SOURCES.into(), sources);
            for picks in [&[1][..], &[0, 0, 1], &[1, 0]] {
                let part = take(&odd, picks);
                assert_eq!(part.runs.len(), picks.len());
                saved(&part);
                let selected: Vec<_> = picks.iter().map(|&pick| (&odd, pick)).collect();
                saved(&combine_selected(&selected, "Odd").unwrap());
            }
            assert_ne!(source_title(odd.metadata.get(SOURCES), 1), Some(""));
        }
    }

    #[test]
    fn a_group_that_grows_by_one_record_at_a_time_forgets_none() {
        // Each merge makes a group of the last one. Somebody names the cards of an early one.
        let day = |number: u32| marked(&format!("Day{number}"), 1 + number % 28, 1);
        let mut group = combine(&[&day(0), &day(1)], "Group 1").unwrap();
        for number in 2..40 {
            let title = format!("Group {number}");
            group = combine(&[&group, &day(number)], &title).unwrap();
            if number == 4 {
                group.gpu = "Test bench".into();
                group.metadata.insert("OS".into(), json!("Windows 12"));
            }
            assert!(nested_lists(&group.metadata[SOURCES]) <= MAX_NESTED);
            if number % 13 == 0 {
                saved(&group);
            }
        }
        assert_eq!(nested_lists(&group.metadata[SOURCES]), MAX_NESTED);
        for number in 0..40 {
            let (own, run) = (day(number), number as usize);
            assert_eq!(
                source_title(group.metadata.get(SOURCES), u64::from(number)),
                Some(own.title.as_str())
            );
            let part = take(&group, &[run]);
            assert_eq!(part.title, own.title);
            assert_eq!((&part.created, &part.cpu), (&own.created, &own.cpu));
            assert!(part.comment.contains(&own.comment), "{}", part.comment);
            assert_eq!(
                part.metadata["GPUDriverVersion"],
                own.metadata["GPUDriverVersion"]
            );
            // What was entered for a group counts for its runs, also when that group is gone.
            let (gpu, system) = match number {
                0..=4 => ("Test bench", "Windows 12"),
                _ => (own.gpu.as_str(), "Windows 11"),
            };
            assert_eq!(
                (part.gpu.as_str(), &part.metadata["OS"]),
                (gpu, &json!(system))
            );
        }
        // The titles of the groups that made room are still in the comment.
        assert!(
            group.comment.contains("Runs 1-2: Group 1"),
            "{}",
            group.comment
        );
    }

    #[test]
    fn streams_stay_together_when_their_groups_make_room() {
        let capture = |name: &str, day: u32, runs: u32| {
            let mut session = marked(name, day, runs);
            let entry = json!({ "source": "PresentMon", "pid": 7 });
            session.metadata.insert("capture".into(), entry);
            session
        };
        // Every second capture is split, so that only a number says what ran side by side.
        let mut group = capture("First", 1, 2);
        let mut expected = vec![Some(0), Some(0)];
        for number in 1..30_usize {
            let next = capture(&format!("Next{number}"), 2, 3);
            let picks: &[usize] = if number % 2 == 0 { &[0, 1, 2] } else { &[2, 0] };
            let old = (0..group.runs.len()).map(|run| (&group, run));
            let new = picks.iter().map(|&run| (&next, run));
            let selected: Vec<_> = old.chain(new).collect();
            group = combine_selected(&selected, &format!("Group {number}")).unwrap();
            expected.extend(picks.iter().map(|_| Some(number)));
        }
        assert_eq!(nested_lists(&group.metadata[SOURCES]), MAX_NESTED);
        assert_eq!(parallel_groups(&group), expected);
    }

    #[test]
    fn a_list_from_before_the_limit_is_shortened() {
        // As an earlier version wrote it, with a run that no source of the inner lists has and one
        // that two of them claim.
        let leaf = |name: &str, first_run: usize, run_count: usize| {
            json!({
                "first_run": first_run, "source_first_run": 0, "run_count": run_count,
                "title": name, "comment": "", "created": "", "cpu": name, "gpu": "",
                "metadata": { "Hash": name },
            })
        };
        let mut list = json!([
            leaf("A", 0, 2),
            leaf("B", 1, 2),
            leaf("C", 4, u32::MAX as usize)
        ]);
        for _ in 0..40 {
            list = json!([{
                "first_run": 0, "source_first_run": 0, "run_count": 6,
                "title": "Group", "comment": "", "created": "", "cpu": "A / B / C", "gpu": "",
                "metadata": { SOURCES: list },
            }]);
        }
        let mut session = Session {
            runs: vec![Run::default(); 6],
            ..Session::default()
        };
        session.metadata.insert(SOURCES.into(), list);
        shorten_sources(&mut session);
        assert_eq!(nested_lists(&session.metadata[SOURCES]), MAX_NESTED);
        let mut rows = &session.metadata[SOURCES];
        for _ in 1..MAX_NESTED {
            rows = &rows[0]["metadata"][SOURCES];
        }
        let rows = rows.as_array().unwrap().iter();
        let places = rows.map(|row| {
            let number = |name: &str| row[name].as_u64().unwrap();
            (
                row["title"].as_str().unwrap(),
                number("first_run"),
                number("run_count"),
            )
        });
        assert_eq!(
            places.collect::<Vec<_>>(),
            [("A", 0, 2), ("B", 2, 1), ("C", 4, 2)]
        );

        // A shorter one stays as it is, whatever it has.
        let odd = json!([{ "first_run": 0, "run_count": 1, "future": 7 }, null]);
        session.metadata.insert(SOURCES.into(), odd.clone());
        shorten_sources(&mut session);
        assert_eq!(session.metadata[SOURCES], odd);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn clearing_a_comment_removes_hidden_source_comments_on_the_new_copy() {
        let first = record("Stock", "2026-11-12");
        let second = record("Tuned", "2026-11-02");
        let mut joined = combine(&[&first, &second], "Both").unwrap();
        set_comment(&mut joined, String::new());
        assert!(!joined.metadata[SOURCES].to_string().contains("Old "));
        assert_eq!(source_title(joined.metadata.get(SOURCES), 1), Some("Tuned"));
        assert_eq!(first.comment, "Old Stock");
        assert_eq!(take(&joined, &[1]).comment, "");

        // Nothing but the comments is gone, also in a group of groups.
        let mut all = nested();
        set_comment(&mut all, "All at 1440p".into());
        let text = serde_json::to_string(&all).unwrap();
        assert!(!text.contains("-comment") && !text.contains("-paragraph"));
        assert!(text.contains("Ash-hash") && text.contains("Birch-cpu"));
        assert_eq!(take(&all, &[1, 2]).comment, "All at 1440p");
        let stock = marked("Stock", 30, 1);
        let mixed = combine_selected(&[(&all, 1), (&stock, 0)], "Mixed").unwrap();
        assert!(
            mixed
                .comment
                .starts_with("Run 1: Ash-title - All at 1440p\n")
        );
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn an_edited_part_of_a_merged_comment_still_belongs_to_its_runs() {
        type Change = fn(&mut Session, String);
        let changes: [Change; 2] = [set_comment, |session, comment| session.comment = comment];
        for change in changes {
            for (name, _, _) in RECORDS {
                let mut all = nested();
                let old = format!("{name}-comment");
                let comment = all.comment.replace(&old, "undervolted") + "\n\nAll at 1440p";
                change(&mut all, comment.clone());
                assert_eq!(all.comment, comment);

                for (run, (record, _)) in RUNS.into_iter().enumerate() {
                    let own = if record == name {
                        "undervolted".to_owned()
                    } else {
                        format!("{record}-comment")
                    };
                    let comment = format!("{own}\n\n{record}-paragraph\n\nAll at 1440p");
                    let part = take(&all, &[run]);
                    assert_eq!(part.comment, comment);
                    let selected = combine_selected(&[(&all, run)], "Selected").unwrap();
                    assert_eq!(selected.comment, comment);
                    for text in saved(&part).into_iter().chain(saved(&selected)) {
                        assert!(!text.contains(&old), "{text}");
                        for (other, _, _) in RECORDS {
                            assert_eq!(text.contains(other), other == record, "{text}");
                        }
                    }
                }
            }
        }
    }
}
