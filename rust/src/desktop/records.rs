use super::language::Language;
use crate::model::{Frame, Run, Sample, SensorTrack, Session, StreamId, Timing, Window};
use crate::{analysis, diagnostics, edit, export, power_log, storage};
use anyhow::{Context, Result, ensure};
use chrono::{NaiveDateTime, Timelike};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

pub(super) type Id = u64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Selection {
    pub record: Id,
    pub run: usize,
}

pub(super) struct Record {
    pub id: Id,
    pub data: Arc<Session>,
    pub path: Option<PathBuf>,
    pub example: bool,
    pub unsaved: bool,
    pub prior_version: bool,
}

pub(super) fn display_name(session: &Session) -> &str {
    if !session.title.trim().is_empty() {
        return &session.title;
    }
    session
        .runs
        .first()
        .map(|run| run.id.application.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Untitled capture")
}

/// What a person knows a recording by: its title and when it was made.
type Recording<'a> = (&'a str, &'a str);

fn recording(session: &Session) -> Recording<'_> {
    (display_name(session), &session.created)
}

/// The recordings that the runs of a combined record come from, in the order of the runs. `None`
/// for a record that was not combined.
fn sources(session: &Session) -> Option<Vec<Recording<'_>>> {
    let sources = session
        .metadata
        .get(edit::SOURCES)
        .filter(|list| list.is_array())?;
    let runs = session.runs.iter().enumerate().map(|(index, run)| {
        let text = |name| edit::source_text(Some(sources), index as u64, name);
        let application = Some(run.id.application.as_str()).filter(|name| !name.is_empty());
        let title = text("title").or(application);
        (
            title.unwrap_or_else(|| display_name(session)),
            text("created").unwrap_or(&session.created),
        )
    });
    Some(runs.collect())
}

/// The sources of a combined record whose own name does not stand for all its runs: they have
/// different titles, or nobody gave the record a name.
fn unnamed_sources(session: &Session) -> Option<Vec<Recording<'_>>> {
    let sources = sources(session)?;
    let title = session.title.trim();
    let automatic = title.is_empty()
        || title == combined_title(&sources)
        // Earlier versions called every combination a comparison.
        || title == format!("Comparison · {} runs", sources.len());
    (automatic || !same_title(&sources)).then_some(sources)
}

fn same_title(recordings: &[Recording<'_>]) -> bool {
    recordings.windows(2).all(|pair| pair[0].0 == pair[1].0)
}

/// What a combined record is called until somebody gives it a name.
fn combined_title(sources: &[Recording<'_>]) -> String {
    let title = match sources.first() {
        Some((title, _)) if same_title(sources) => title,
        _ => "Comparison",
    };
    format!("{title} · {} runs", sources.len())
}

/// When each recording was made, for those that share their title with one of another time. The
/// others need no time, or nobody knows it.
fn times(recordings: &[Recording<'_>]) -> Vec<Option<String>> {
    // The CSV file that CapFrameX writes beside a JSON file knows no fraction of a second.
    let made: Vec<_> = recordings
        .iter()
        .map(|(_, created)| storage::recorded_at(created)?.with_nanosecond(0))
        .collect();
    let mut known: HashMap<&str, BTreeSet<Option<NaiveDateTime>>> = HashMap::new();
    for ((title, _), time) in recordings.iter().zip(&made) {
        known.entry(title).or_default().insert(*time);
    }
    recordings
        .iter()
        .zip(made)
        .map(|((title, _), time)| {
            let alike = &known[title];
            let time = time.filter(|_| alike.len() > 1)?;
            // Short runs of a series can start within one minute.
            let minute = time.with_second(0);
            let others = alike.iter().flatten();
            let close = others.filter(|other| other.with_second(0) == minute);
            Some(clock(time, close.count() > 1))
        })
        .collect()
}

fn clock(time: NaiveDateTime, seconds: bool) -> String {
    let format = if seconds {
        "%Y-%m-%d %H:%M:%S"
    } else {
        "%Y-%m-%d %H:%M"
    };
    time.format(format).to_string()
}

fn joined(name: &str, detail: Option<impl AsRef<str>>) -> String {
    match detail {
        Some(detail) => format!("{name}  ·  {}", detail.as_ref()),
        None => name.to_owned(),
    }
}

/// A name for every open record that no other one has. It is the title alone, unless records share
/// one. Then the time of the recording follows, or the file name of one that was never dated, and
/// copies of a recording are numbered.
pub(super) fn record_names(records: &[Record], lang: Language) -> Vec<String> {
    let recordings: Vec<_> = records.iter().map(|r| recording(&r.data)).collect();
    let mut taken = HashSet::new();
    let mut names = Vec::with_capacity(records.len());
    for ((record, own), time) in records.iter().zip(&recordings).zip(times(&recordings)) {
        let shared = || recordings.iter().filter(|other| other.0 == own.0).count() > 1;
        let detail = time.or_else(|| {
            let path = record.path.as_deref()?;
            (storage::recorded_at(own.1).is_none() && shared()).then(|| format_path(path))
        });
        let earlier = record.prior_version.then(|| lang.text("Earlier snapshot"));
        let base = joined(&joined(own.0, detail), earlier);
        let mut name = base.clone();
        let mut number = 1;
        while !taken.insert(name.clone()) {
            number += 1;
            name = format!("{base} ({number})");
        }
        names.push(name);
    }
    names
}

fn synthetic_name(run: &Run) -> String {
    format!("{}  ·  synthetic", run.id.application)
}

/// The complete name of a run: the title and the time of its recording, and its number there.
pub(super) fn comparison_label(record: &Record, index: usize) -> String {
    let session = &record.data;
    let run = &session.runs[index];
    if run.is_synthetic() {
        return synthetic_name(run);
    }
    let (title, created) =
        unnamed_sources(session).map_or_else(|| recording(session), |sources| sources[index]);
    let time = storage::recorded_at(created).map(|time| clock(time, false));
    format!("{}  /  {}", joined(title, time), index + 1)
}

/// The names of runs that stand side by side. They are as short as the open records allow, and no
/// two runs read the same.
pub(super) fn comparison_labels(
    records: &[Record],
    rows: &[Selection],
    lang: Language,
) -> Vec<String> {
    let names = record_names(records, lang);
    let place = |row: &Selection| {
        let place = records.iter().position(|r| r.id == row.record);
        place.expect("a compared record is open")
    };
    let places: Vec<_> = rows.iter().map(place).collect();
    let run = |row: usize| &records[places[row]].data.runs[rows[row].run];

    // A run that is not called like its record.
    let own = |row: usize| {
        if run(row).is_synthetic() {
            return Some((synthetic_name(run(row)), ""));
        }
        let (title, created) = unnamed_sources(&records[places[row]].data)?[rows[row].run];
        Some((title.to_owned(), created))
    };
    let own: Vec<_> = (0..rows.len()).map(own).collect();
    let recordings: Vec<_> = own
        .iter()
        .zip(&places)
        .map(|(own, &place)| match own {
            Some((title, created)) => (title.as_str(), *created),
            None => recording(&records[place].data),
        })
        // One that is only open can be mistaken for them, too.
        .chain(records.iter().map(|r| recording(&r.data)))
        .collect();
    let times = times(&recordings);
    let titles: Vec<_> = (0..rows.len())
        .map(|row| {
            let (title, _) = recordings[row];
            let name = &names[places[row]];
            if own[row].is_none() && name != title {
                name.clone()
            } else {
                joined(title, times[row].as_ref())
            }
        })
        .collect();

    (0..rows.len())
        .map(|row| {
            let twins = (0..rows.len()).filter(|&i| i != row && titles[i] == titles[row]);
            let (here, elsewhere): (Vec<_>, Vec<_>) =
                twins.partition(|&i| places[i] == places[row]);
            let record = own[row].is_some() && !elsewhere.is_empty();
            let title = joined(&titles[row], record.then(|| &names[places[row]]));
            if run(row).is_synthetic() && here.is_empty() {
                title
            } else {
                format!("{title}  /  {}", rows[row].run + 1)
            }
        })
        .collect()
}

/// What a picker shows for each run. In a combined record it also says which recording a run is
/// from, as far as they differ.
pub(super) fn run_labels(session: &Session) -> Vec<String> {
    let mut origins = vec![None; session.runs.len()];
    if let Some(sources) = sources(session) {
        let one_title = same_title(&sources);
        let times = times(&sources);
        let origin = |(source, time): (&Recording<'_>, Option<String>)| {
            if one_title {
                time
            } else {
                Some(joined(source.0, time))
            }
        };
        origins = sources.iter().zip(times).map(origin).collect();
    }
    let runs = session.runs.iter().zip(origins).enumerate();
    runs.map(|(index, (run, origin))| run_label(run, index, origin))
        .collect()
}

fn run_label(run: &Run, index: usize, origin: Option<String>) -> String {
    let mut label = joined(&format!("Run {}", index + 1), origin);
    if run.is_synthetic() {
        label.push_str("  ·  Synthetic");
    }
    if !run.id.application.is_empty() {
        label.push_str("  ·  ");
        label.push_str(&run.id.application);
    }
    if run.id.pid > 0 {
        label.push_str(&format!("  ·  PID {}", run.id.pid));
    }
    if !run.id.swap_chain.is_empty() {
        label.push_str(&format!("  ·  {}", run.id.swap_chain));
    }
    label
}

pub(super) fn timing_label(mode: Timing) -> &'static str {
    match mode {
        Timing::Present => "Present",
        Timing::Display => "Display",
        Timing::Application => "Application",
    }
}

pub(super) fn primary(session: &Session) -> usize {
    session
        .runs
        .iter()
        .enumerate()
        .max_by_key(|(i, r)| (r.frames.len(), std::cmp::Reverse(*i)))
        .map_or(0, |(i, _)| i)
}

#[derive(Clone, Copy, PartialEq, Debug, Eq)]
pub(super) enum Output {
    Html,
    Summary,
    Json,
    Frames,
    Sensors,
    Archive,
}

impl Output {
    pub fn label(self) -> &'static str {
        match self {
            Self::Html => "HTML report",
            Self::Summary => "Run summary CSV",
            Self::Json => "Run summary JSON",
            Self::Frames => "Raw frames CSV",
            Self::Sensors => "Sensor data CSV",
            Self::Archive => "RustCapX archive",
        }
    }
    fn suffix(self) -> &'static str {
        match self {
            Self::Html => "report.html",
            Self::Summary => "summary.csv",
            Self::Json => "summary.json",
            Self::Frames => "frames.csv",
            Self::Sensors => "sensors.csv",
            Self::Archive => "archive.rustcapx.json",
        }
    }
}

/// Opening a recording normally must not change the user's comparison pins. The explicit
/// launch request travels with each read so later drops never inherit that behavior.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum OpenMode {
    #[default]
    Analyze,
    Compare,
}

pub(super) enum Job {
    Exchange(super::exchange::Request),
    Budgets(super::budgets::Request),
    Measure(super::series::Measure),
    Open(PathBuf, Option<Arc<Session>>, OpenMode),
    Template(PathBuf),
    Layout(PathBuf, crate::overlay::Layout),
    Browse(super::index::Request),
    Save(Id, PathBuf, Arc<Session>),
    SaveWithCue(Id, PathBuf, Arc<Session>),
    Export(Output, PathBuf, Arc<Session>, usize, Timing, bool),
    Image(PathBuf, Arc<image::RgbaImage>),
    Machine,
    Cut(Arc<Session>, usize, Window, bool),
    Attach(Arc<Session>, usize, PathBuf, f64),
    Merge(Vec<(Arc<Session>, usize)>),
}

/// A file that could not be opened, apart from other failures so a batch can name all of its own.
#[derive(Debug)]
pub(super) struct Unopened {
    pub path: PathBuf,
    error: anyhow::Error,
}

impl Unopened {
    /// The cause without the path, which the first words of the error repeat.
    pub fn reason(&self) -> String {
        let all: Vec<String> = self.error.chain().map(ToString::to_string).collect();
        all[usize::from(all.len() > 1)..].join(": ")
    }
}

impl std::fmt::Display for Unopened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#}", self.error)
    }
}

impl std::error::Error for Unopened {}

pub(super) enum Completed {
    Exchange(Box<super::exchange::Response>),
    Budgets(super::budgets::Batch),
    Measured(super::series::Measured),
    Opened(PathBuf, Arc<Session>, OpenMode),
    Template(crate::overlay::profile::Design),
    Listed(super::index::Response),
    Edited(Session),
    Saved(Id, PathBuf),
    Exported(PathBuf),
    Machine(crate::system_info::Snapshot),
}

impl Job {
    fn recording_id(&self) -> Option<Id> {
        match self {
            Self::Save(id, ..) | Self::SaveWithCue(id, ..) => Some(*id),
            Self::Measure(request) => Some(request.selection.record),
            _ => None,
        }
    }

    fn opens(&self) -> Option<(&Path, OpenMode)> {
        match self {
            Self::Open(path, _, mode) => Some((path, *mode)),
            _ => None,
        }
    }

    fn creates_unsaved_copy(&self) -> bool {
        matches!(
            self,
            Self::Cut(..)
                | Self::Attach(..)
                | Self::Merge(..)
                | Self::Exchange(super::exchange::Request::Open(..))
        )
    }

    pub fn description(&self) -> &'static str {
        match self {
            Self::Exchange(request) => request.label(),
            Self::Budgets(_) => "Comparing frame pacing",
            Self::Open(..) => "Opening record",
            Self::Template(_) => "Reading overlay design",
            Self::Layout(..) => "Exporting overlay layout",
            Self::Browse(_) => "Reading library",
            Self::Save(..) | Self::SaveWithCue(..) => "Saving record",
            Self::Export(..) => "Writing export",
            Self::Image(..) => "Saving window image",
            Self::Machine => "Reading local system information",
            Self::Measure(_) => "Measuring benchmark run",
            Self::Cut(..) => "Trimming run",
            Self::Attach(..) => "Aligning sensor data",
            Self::Merge(_) => "Combining runs",
        }
    }
    pub(super) fn execute(self) -> Result<Completed> {
        Ok(match self {
            Self::Exchange(request) => Completed::Exchange(Box::new(request.run()?)),
            Self::Budgets(request) => Completed::Budgets(request.measure()),
            Self::Machine => Completed::Machine(crate::system_info::inspect()?),
            Self::Measure(request) => Completed::Measured(request.run()),
            Self::Template(path) => {
                ensure!(
                    path.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                        && path.is_file(),
                    "Choose a RustCapX or CapFrameX overlay design JSON file"
                );
                let reader = std::io::BufReader::new(std::fs::File::open(&path)?);
                Completed::Template(
                    crate::overlay::profile::decode(reader)
                        .with_context(|| format!("Could not load {}", format_path(&path)))?,
                )
            }
            Self::Layout(folder, layout) => {
                std::fs::create_dir_all(&folder)?;
                let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
                let path = folder.join(format!("RustCapX-{stamp}-layout.json"));
                storage::write_new(&path, &crate::overlay::profile::encode(&layout)?)?;
                Completed::Exported(path)
            }
            Self::Image(path, image) => {
                let bytes = super::screenshots::encode(&image)?;
                std::fs::create_dir_all(path.parent().context("Missing image directory")?)?;
                storage::write_new(&path, &bytes)?;
                Completed::Exported(path)
            }
            Self::Open(path, previous, mode) => {
                let session = match storage::open(&path) {
                    Ok(session) if session.runs.iter().any(|r| !r.frames.is_empty()) => session,
                    other => {
                        let error = other.err().unwrap_or_else(|| {
                            anyhow::anyhow!("it has no frame data")
                                .context(format!("Could not open {}", path.display()))
                        });
                        return Err(Unopened { path, error }.into());
                    }
                };
                // Equality can walk millions of samples. Do it on this I/O worker.
                let data = previous
                    .filter(|p| p.as_ref() == &session)
                    .unwrap_or_else(|| Arc::new(session));
                Completed::Opened(path, data, mode)
            }
            Self::Browse(request) => Completed::Listed(request.run()),
            Self::SaveWithCue(id, folder, session) => {
                // A successful capture can still fail to reach disk. Only
                // acknowledge it once its unique archive has been committed.
                use super::cues::{Cue, play};
                let result = Self::Save(id, folder, session).execute();
                play(if result.is_ok() {
                    Cue::Saved
                } else {
                    Cue::Failed
                });
                return result;
            }
            Self::Save(id, folder, session) => {
                std::fs::create_dir_all(&folder)?;
                Completed::Saved(id, storage::save_unique(&folder, &session)?)
            }
            Self::Cut(session, run_index, range, inverse) => {
                let run = session
                    .runs
                    .get(run_index)
                    .context("The selected run is unavailable")?;
                let segments = if inverse {
                    edit::exclude(run, range)?
                } else {
                    vec![edit::cut(run, range)?]
                };
                ensure!(!segments.is_empty(), "The selection removes the whole run");
                let mut edited = edit::extract_parts(
                    &session,
                    segments.into_iter().map(|part| (run_index, part)).collect(),
                );
                // Two parts of one recording have its title and time. The range tells them apart.
                let what = if inverse { "without " } else { "" };
                edited.title = format!(
                    "{} · {what}{:.1}–{:.1} s",
                    display_name(&edited),
                    range.start_s,
                    range.end_s
                );
                Completed::Edited(edited)
            }
            Self::Attach(session, index, path, offset) => {
                let mut run = session.runs.get(index).context("Missing run")?.clone();
                let warnings = power_log::attach_file(&mut run, &path, offset)?;
                let mut edited = edit::extract(&session, vec![(index, run)]);
                edited.title = format!("{} · power log", display_name(&edited));
                edited.warnings.extend(warnings);
                Completed::Edited(edited)
            }
            Self::Merge(selection) => {
                ensure!(selection.len() >= 2, "Select at least two runs");
                let refs: Vec<_> = selection
                    .iter()
                    .map(|(record, i)| (record.as_ref(), *i))
                    .collect();
                let mut merged = edit::combine_selected(&refs, "")?;
                merged.title = combined_title(&sources(&merged).unwrap_or_default());
                Completed::Edited(merged)
            }
            Self::Export(kind, folder, session, index, timing, include_labels) => {
                std::fs::create_dir_all(&folder)?;
                let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
                let path = folder.join(format!("RustCapX-{stamp}-{}", kind.suffix()));
                let bytes = match kind {
                    Output::Html => export::report(
                        &session,
                        timing,
                        export::ReportFormat::Html,
                        include_labels,
                    )?,
                    Output::Summary => {
                        export::report(&session, timing, export::ReportFormat::Csv, include_labels)?
                    }
                    Output::Json => export::report(
                        &session,
                        timing,
                        export::ReportFormat::Json,
                        include_labels,
                    )?,
                    Output::Frames => {
                        export::frames_csv(session.runs.get(index).context("Missing run")?)?
                    }
                    Output::Sensors => {
                        let tracks = &session.runs.get(index).context("Missing run")?.sensors;
                        ensure!(!tracks.is_empty(), "No sensors were recorded in this run");
                        let mut data = Vec::new();
                        crate::sensor_export::samples(&mut data, tracks, None, b',')?;
                        data
                    }
                    Output::Archive => {
                        storage::save_archive(&path, &session)?;
                        return Ok(Completed::Exported(path));
                    }
                };
                storage::write_new(&path, &bytes)?;
                Completed::Exported(path)
            }
        })
    }
}

/// Starts file writes immediately, independently of directory scans or record
/// imports. Each queue is serial. A save is tied to its immutable snapshot and ID.
#[derive(Default)]
pub(super) struct Jobs {
    work: Queue,
    writes: Queue,
}

impl Jobs {
    pub fn push(&mut self, job: Job) {
        match job {
            Job::Budgets(..) => {
                // An intervening choice of reference or pins supersedes the
                // queued comparison. A result in flight is checked on return.
                self.work.pending.retain(|j| !matches!(j, Job::Budgets(..)));
                self.work.pending.push_back(job);
            }
            Job::Save(..)
            | Job::SaveWithCue(..)
            | Job::Export(..)
            | Job::Image(..)
            | Job::Layout(..)
            | Job::Exchange(
                super::exchange::Request::Send(..) | super::exchange::Request::Import(..),
            ) => {
                if matches!(job, Job::Save(..) | Job::SaveWithCue(..)) {
                    // A completed capture is more important than queued reports.
                    self.writes.pending.push_front(job);
                } else {
                    self.writes.pending.push_back(job);
                }
                self.writes.start_next();
            }
            _ => self.work.pending.push_back(job),
        }
    }

    pub fn busy(&self) -> bool {
        self.work.busy() || self.writing()
    }
    pub fn writing(&self) -> bool {
        self.writes.busy()
    }
    pub fn saving(&self, id: Id) -> bool {
        self.writes.has_recording(id)
    }
    pub fn measuring(&self, id: Id) -> bool {
        self.work.has_recording(id)
    }
    /// Whether the same file is waiting to be read or being read for the same purpose.
    pub fn opening(&self, path: &Path, mode: OpenMode) -> bool {
        let running = self.work.running_open.as_ref();
        running.is_some_and(|(open, how)| open == path && *how == mode)
            || self
                .work
                .pending
                .iter()
                .any(|job| job.opens() == Some((path, mode)))
    }
    pub fn editing(&self) -> bool {
        (self.work.running.is_some() && self.work.running_edit)
            || self.work.pending.iter().any(Job::creates_unsaved_copy)
    }
    pub fn status(&self) -> Option<&'static str> {
        self.writes.status().or_else(|| self.work.status())
    }
    pub fn poll(&mut self) -> Option<Result<Completed>> {
        self.poll_write().or_else(|| self.work.poll())
    }
    pub fn poll_write(&mut self) -> Option<Result<Completed>> {
        self.writes.poll()
    }
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Job>,
    running_edit: bool,
    running_recording: Option<Id>,
    running_open: Option<(PathBuf, OpenMode)>,
    running: Option<(&'static str, mpsc::Receiver<Result<Completed>>)>,
    failed: Option<anyhow::Error>,
}

impl Queue {
    fn has_recording(&self, id: Id) -> bool {
        self.running_recording == Some(id)
            || self
                .pending
                .iter()
                .any(|job| job.recording_id() == Some(id))
    }
    fn busy(&self) -> bool {
        self.running.is_some() || !self.pending.is_empty() || self.failed.is_some()
    }
    fn status(&self) -> Option<&'static str> {
        self.running.as_ref().map(|(label, _)| *label)
    }
    fn poll(&mut self) -> Option<Result<Completed>> {
        self.start_next();
        if let Some(error) = self.failed.take() {
            self.running_recording = None;
            self.running_open = None;
            return Some(Err(error));
        }
        if let Some((_, rx)) = &self.running {
            let result = match rx.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(anyhow::anyhow!("The file worker stopped unexpectedly"))
                }
            };
            self.running = None;
            self.running_recording = None;
            self.running_open = None;
            self.start_next();
            return Some(result);
        }
        None
    }
    fn start_next(&mut self) {
        if self.running.is_some() || self.failed.is_some() {
            return;
        }
        if let Some(job) = self.pending.pop_front() {
            let description = job.description();
            self.running_edit = job.creates_unsaved_copy();
            self.running_recording = job.recording_id();
            self.running_open = job.opens().map(|(path, mode)| (path.to_owned(), mode));
            let (tx, rx) = mpsc::sync_channel(1);
            match std::thread::Builder::new()
                .name("record I/O".into())
                .spawn(move || {
                    let result = job.execute();
                    let _ = tx.send(result);
                }) {
                Ok(_) => self.running = Some((description, rx)),
                Err(err) => self.failed = Some(err.into()),
            }
        }
    }
}

pub(super) fn format_path(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_owned()
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct AnalysisKey {
    pub selection: Selection,
    pub timing: Timing,
    pub range: Option<Window>,
    pub target: f64,
}

pub(super) struct Analysis {
    pub key: AnalysisKey,
    pub metrics: Option<crate::model::Metrics>,
    pub samples: Arc<analysis::Selection>,
    pub bins: Vec<(f64, f64, usize)>,
    /// Intervals beyond the last bin.
    pub slower: usize,
    pub diagnostics: diagnostics::Diagnostics,
    pub efficiency: Option<f64>,
    /// The sensor whose power that is.
    pub power_sensor: Option<String>,
    pub separated: bool,
    pub pattern: analysis::PresentationPattern,
    pub target: Option<Budget>,
}

/// Describes the selected timing source. Device diagnostics always use present calls.
pub(super) struct Budget {
    pub over_pct: f64,
    pub over_time_pct: f64,
    pub major_pct: f64,
    pub error_ms: f64,
    pub step_ms: Option<f64>,
}

impl Budget {
    fn measure(values: &[f64], target: f64) -> Option<Self> {
        if values.is_empty() || !target.is_finite() || target <= 0.0 {
            return None;
        }
        let mut steps = 0usize;
        let mut change = 0.;
        for pair in values.windows(2) {
            if pair[0] > 0. && pair[1] > 0. {
                change += analysis::absolute_step(pair[0], pair[1]);
                steps += 1;
            }
        }
        let filtered;
        let ms = if values.contains(&0.) {
            filtered = values
                .iter()
                .copied()
                .filter(|&d| d > 0.)
                .collect::<Vec<_>>();
            filtered.as_slice()
        } else {
            values
        };
        let period = 1000. / target;
        let count = ms.len() as f64;
        let (over, major) = analysis::budget_shares(ms, target);
        Some(Self {
            over_pct: over.frames_pct,
            over_time_pct: over.time_pct,
            major_pct: major.frames_pct,
            error_ms: ms.iter().map(|x| (x - period).abs()).sum::<f64>() / count,
            step_ms: (steps > 0).then(|| change / steps as f64),
        })
    }
}

impl Analysis {
    pub fn for_run(key: AnalysisKey, run: &Run, previous: Option<&Self>) -> Self {
        let samples = previous
            .filter(|a| a.key.selection == key.selection && a.key.timing == key.timing)
            .map(|a| Arc::clone(&a.samples))
            .unwrap_or_else(|| Arc::new(analysis::select(run, key.timing, None)));
        let durations = samples.spacing(key.range);
        // Dragging the reference rate affects the budget and device diagnosis.
        // Percentiles, histogram and sensor coverage belong to the same selection.
        if let Some(old) = previous.filter(|old| {
            old.key.selection == key.selection
                && old.key.timing == key.timing
                && old.key.range == key.range
        }) {
            return Self {
                key,
                metrics: old.metrics.clone(),
                samples,
                bins: old.bins.clone(),
                slower: old.slower,
                diagnostics: diagnostics::inspect(run, key.range, key.target),
                efficiency: old.efficiency,
                power_sensor: old.power_sensor.clone(),
                separated: old.separated,
                pattern: old.pattern,
                target: Budget::measure(&durations, key.target),
            };
        }
        let metrics = analysis::analyze(run, key.timing, key.range);
        let (bins, slower) = spread(&durations, metrics.as_ref());
        let efficiency = metrics.as_ref().and_then(|m| {
            crate::sensors::fps_per_10w(
                run,
                crate::sensor_export::coverage_window(run, key.range),
                m.avg_fps,
            )
        });
        Self {
            key,
            metrics,
            efficiency,
            power_sensor: efficiency
                .and_then(|_| crate::sensors::gpu_power(run))
                .map(|track| track.name.clone()),
            target: Budget::measure(&durations, key.target),
            separated: key.timing == Timing::Application && analysis::separates_application(run),
            pattern: previous
                .filter(|old| old.key.selection == key.selection && old.key.range == key.range)
                .map(|old| old.pattern)
                .unwrap_or_else(|| analysis::presentation_pattern(run, key.range)),
            samples,
            bins,
            slower,
            diagnostics: diagnostics::inspect(run, key.range, key.target),
        }
    }
}

/// The intervals in steps of one round length, and how many are longer than the last step. A single
/// hitch would press all others into one bar.
fn spread(
    durations: &[f64],
    metrics: Option<&crate::model::Metrics>,
) -> (Vec<(f64, f64, usize)>, usize) {
    let points: Vec<_> = durations
        .iter()
        .filter(|ms| **ms > 0.)
        .map(|&ms| (0., ms))
        .collect();
    let Some(steps) = metrics.and_then(|metrics| export::Histogram::of(&points, metrics)) else {
        return Default::default();
    };
    let bins = steps.bins.iter().enumerate();
    let bins = bins.map(|(i, &count)| (steps.edge(i), steps.edge(i + 1), count));
    (bins.collect(), steps.slower)
}

/// An explicitly labelled deterministic example. It never reads hardware and it
/// never participates in a user's comparisons unless selected.
pub(super) fn example() -> Session {
    let mut runs = Vec::new();
    for (n, (label, base, spread)) in [
        ("Baseline", 7.6, 1.05),
        ("Balanced", 6.6, 0.63),
        ("Low latency", 5.8, 0.46),
    ]
    .into_iter()
    .enumerate()
    {
        let mut frames = Vec::new();
        let mut seconds: f64 = 0.0;
        let mut noise: u32 = 271828;
        for i in 0..16000 {
            noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
            let change = if (17.0..27.0).contains(&seconds) || seconds > 44.0 {
                0.95
            } else {
                0.0
            };
            let spike = if i % 1421 == 380 {
                26.0 / (1.0 + n as f64)
            } else if i % 536 == 65 {
                4.1
            } else {
                0.0
            };
            let t = seconds;
            let ms = base
                + change
                + spread
                    * ((noise as f64 / u32::MAX as f64 - 0.5) * 1.65
                        + (t * 1.5).sin() * 0.55
                        + (t * 0.41).sin() * 0.53)
                + spike;
            // Each interval describes the frame that just arrived. Keep the
            // first frame at zero and place every later hitch at its own end.
            if !frames.is_empty() {
                seconds += ms / 1000.;
                if seconds >= 60. {
                    break;
                }
            }
            frames.push(Frame {
                time_s: seconds,
                present_ms: Some(ms),
                display_ms: Some((ms * 4.0).round() / 4.0),
                gpu_busy_ms: Some((ms - spike) * 0.81),
                cpu_busy_ms: Some(2.4 + (t * 0.33).sin() * 0.55),
                latency_ms: Some(ms + 5.7),
                dropped: Some(false),
                frame_type: Some("Application".into()),
                ..Default::default()
            });
        }
        let mut sensors = Vec::new();
        for (key, name, unit, kind, level, amplitude) in [
            ("gpu-power", "GPU Power", "W", "Power", 270.0, 32.0),
            ("gpu-load", "GPU Core", "%", "Load", 89.0, 6.0),
            ("cpu-load", "CPU Total", "%", "Load", 43.0, 12.0),
            ("gpu-clock", "GPU Core", "MHz", "Clock", 2580.0, 65.0),
            ("gpu-vram-clock", "GPU Memory", "MHz", "Clock", 10500.0, 0.),
            ("gpu-vram", "GPU Memory Used", "GB", "Data", 11.8, 0.87),
            ("gpu-vram-total", "GPU Memory Total", "GB", "Data", 24., 0.),
            ("gpu-hotspot", "GPU Hot Spot", "°C", "Temperature", 74., 5.),
            (
                "gpu-vram-temp",
                "GPU Memory Junction",
                "°C",
                "Temperature",
                70.,
                3.,
            ),
            ("gpu-fan", "GPU Fan 1", "RPM", "Fan", 1460., 185.),
            ("gpu-fan-target", "GPU Fan Target", "%", "Control", 48., 6.),
            ("ram-used", "RAM Used", "GB", "Data", 19.2, 0.75),
            ("ram-total", "RAM Total", "GB", "Data", 32., 0.),
            ("ram-load", "RAM Usage", "%", "Load", 60., 2.34375),
            ("cpu-clock", "CPU Clock", "MHz", "Clock", 5100., 200.),
            ("cpu-power", "CPU Package", "W", "Power", 97., 16.),
            (
                "cpu-temperature",
                "CPU Package",
                "°C",
                "Temperature",
                58.,
                4.,
            ),
            (
                "gpu-temperature",
                "GPU Core",
                "°C",
                "Temperature",
                62.0,
                4.0,
            ),
        ] {
            let samples = (0..240)
                .map(|i| {
                    let t = i as f64 / 4.0;
                    let reading = level
                        + amplitude * ((t * 0.42).sin() * 0.62 + (t * 2.3).cos() * 0.28)
                        + match key {
                            "ram-load" => (n as f64 * 0.2) * 100. / 32.,
                            _ if amplitude == 0. => 0.,
                            _ => n as f64 * 0.2,
                        };
                    Sample {
                        time_s: t,
                        value: Some(reading),
                    }
                })
                .collect();
            sensors.push(SensorTrack {
                key: key.into(),
                name: name.into(),
                unit: unit.into(),
                kind: kind.into(),
                samples,
            });
        }
        // Sixteen phases sum to zero. The aggregate in the HUD therefore
        // agrees with the heat map, including when the replay is paused.
        let total = sensors
            .iter()
            .find(|s| s.key == "cpu-load")
            .unwrap()
            .samples
            .clone();
        for index in 0..16 {
            let angle = f64::from(index) * std::f64::consts::TAU / 16.;
            let samples = total
                .iter()
                .map(|sample| Sample {
                    time_s: sample.time_s,
                    value: sample
                        .value
                        .map(|mean| mean + 30. * (angle + sample.time_s * 0.74).sin()),
                })
                .collect();
            sensors.push(SensorTrack {
                key: format!("/cpu-logical/{index}/load/0"),
                name: format!("CPU Logical Core {index}"),
                unit: "%".into(),
                kind: "Load".into(),
                samples,
            });
        }
        runs.push(Run {
            id: StreamId {
                application: label.into(),
                ..Default::default()
            },
            runtime: "Synthetic".into(),
            frames,
            sensors,
            ..Default::default()
        });
    }
    Session {
        title: "Harbor flythrough".into(),
        runs,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    impl Jobs {
        /// Control completion order without a real write or a timing dependency.
        pub(in crate::desktop) fn hold_save(&mut self, id: Id) -> mpsc::Sender<Result<Completed>> {
            assert!(!self.writing());
            let (tx, rx) = mpsc::channel();
            self.writes.running = Some(("Saving record", rx));
            self.writes.running_recording = Some(id);
            tx
        }
    }

    #[test]
    fn demo_intervals_and_sensor_tiles_describe_the_same_instant() {
        for run in example().runs {
            assert!(run.is_synthetic());
            assert_eq!(run.frames[0].time_s, 0.);
            for pair in run.frames.windows(2) {
                let elapsed = (pair[1].time_s - pair[0].time_s) * 1000.;
                assert!((elapsed - pair[1].present_ms.unwrap()).abs() < 1e-8);
            }
            let end = run.frames.last().unwrap().time_s;
            let out = crate::overlay::Readout::recent(Some(&run), &run.sensors, end, false);
            let total: f64 = (1..=16)
                .map(|number| {
                    let key = crate::core_readings::Key::parse(&format!("role:cpu-loads/{number}"))
                        .unwrap();
                    out.cores.get(key).unwrap()
                })
                .sum();
            assert!((total / 16. - out.cpu_pct.unwrap()).abs() < 1e-9);
            assert!(out.gpu_hotspot_c > out.gpu_c && out.vram_c.is_some());
            assert!(out.gpu_fan_rpm.unwrap() > 100. && out.gpu_fan_pct.unwrap() < 100.);
            assert_eq!(
                (out.vram_total_gb, out.ram_total_gb),
                (Some(24.), Some(32.))
            );
        }
    }

    fn source(date: &str) -> Arc<Session> {
        Arc::new(Session {
            created: date.into(),
            runs: vec![Run {
                frames: (0..=10)
                    .map(|n| Frame {
                        time_s: n as f64 / 10.,
                        present_ms: Some(100.),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        })
    }

    #[test]
    fn retargeting_reuses_samples_and_all_views_agree_at_rounding_boundaries() {
        let mut run = Run::default();
        let ms = [10., 10.0009999, 11.0009999, 11.0010011];
        for (i, duration) in ms.into_iter().enumerate() {
            run.frames.push(Frame {
                time_s: i as f64 / 100.,
                present_ms: Some(duration),
                ..Default::default()
            });
        }
        let mut key = AnalysisKey {
            selection: Selection { record: 2, run: 0 },
            timing: Timing::Present,
            range: None,
            target: 60.,
        };
        let before = Analysis::for_run(key, &run, None);
        key.target = 100.;
        let after = Analysis::for_run(key, &run, Some(&before));
        assert!(Arc::ptr_eq(&before.samples, &after.samples));
        assert_eq!(before.metrics, after.metrics);
        assert_eq!(before.bins, after.bins);
        assert_eq!(after.diagnostics.target_fps, Some(100.));
        assert_eq!(before.target.unwrap().over_pct, 0.);
        let budget = after.target.unwrap();
        let details = analysis::consistency(&ms, 100.).unwrap();
        assert_eq!(budget.over_pct, 50.);
        assert_eq!(budget.major_pct, 25.);
        assert_eq!(budget.major_pct, details.over_by_ten_pct.frames_pct);
        assert_eq!(budget.step_ms, details.mean_step_ms);
    }

    #[test]
    fn the_comparison_keeps_original_names_when_opening_a_merged_record() {
        let mut before = (*source("2026-11-01")).clone();
        before.title = "Stock".into();
        let mut after = before.clone();
        after.title = "Tuned".into();
        let merged = edit::combine(&[&before, &after], "Comparison").unwrap();
        let record = Record {
            id: 2,
            data: Arc::new(merged),
            path: None,
            example: false,
            unsaved: false,
            prior_version: false,
        };
        assert_eq!(comparison_label(&record, 0), "Stock  /  1");
        assert_eq!(comparison_label(&record, 1), "Tuned  /  2");
    }

    fn record(id: Id, title: &str, created: &str) -> Record {
        let mut data = (*source(created)).clone();
        data.title = title.into();
        open(id, data)
    }

    fn open(id: Id, data: Session) -> Record {
        Record {
            id,
            data: Arc::new(data),
            path: None,
            example: false,
            unsaved: true,
            prior_version: false,
        }
    }

    fn edited(job: Job) -> Session {
        let Completed::Edited(session) = job.execute().unwrap() else {
            panic!("expected an edit")
        };
        session
    }

    fn combined(records: &[&Record]) -> Session {
        let runs = records.iter().map(|r| (r.data.clone(), 0)).collect();
        edited(Job::Merge(runs))
    }

    /// The names of the first runs of some records.
    fn compared(records: &[Record], rows: &[(Id, usize)]) -> Vec<String> {
        let rows: Vec<_> = rows
            .iter()
            .map(|&(record, run)| Selection { record, run })
            .collect();
        comparison_labels(records, &rows, Language::English)
    }

    // Local times, so that the tests do not depend on the time zone.
    const MONDAY: &str = "2026-11-02T18:05:12";
    const TUESDAY: &str = "2026-11-03T18:05:12";

    #[test]
    fn two_recordings_of_one_game_have_labels_of_their_own() {
        let record = |id, created: &str| {
            let mut data = (*source(created)).clone();
            data.title = "Game".into();
            Record {
                id,
                data: Arc::new(data),
                path: Some(format!("RustCapX-Game-{id}.json").into()),
                example: false,
                unsaved: false,
                prior_version: false,
            }
        };
        let before = record(2, "2026-11-01T18:00:00Z");
        let after = record(3, "2026-11-02T18:00:00Z");
        assert_ne!(comparison_label(&before, 0), comparison_label(&after, 0));
        let records = [before, after];
        let labels = compared(&records, &[(2, 0), (3, 0)]);
        assert_ne!(labels[0], labels[1]);
        let names = record_names(&records, Language::English);
        assert_ne!(names[0], names[1]);
    }

    #[test]
    fn a_record_name_is_as_short_as_the_open_records_allow() {
        let names = |records: &[Record]| record_names(records, Language::English);
        let mut records = vec![record(1, "Game", MONDAY), record(2, "Stock", MONDAY)];
        assert_eq!(names(&records), ["Game", "Stock"]);

        records.push(record(3, "Game", TUESDAY));
        let monday = "Game  ·  2026-11-02 18:05";
        let tuesday = "Game  ·  2026-11-03 18:05";
        assert_eq!(names(&records), [monday, "Stock", tuesday]);

        // A short run started within the same minute, and a copy of the first one.
        records.push(record(4, "Game", "2026-11-02T18:05:47"));
        records.push(record(5, "Game", MONDAY));
        assert_eq!(
            names(&records),
            [
                "Game  ·  2026-11-02 18:05:12",
                "Stock",
                tuesday,
                "Game  ·  2026-11-02 18:05:47",
                "Game  ·  2026-11-02 18:05:12 (2)",
            ]
        );
    }

    #[test]
    fn copies_earlier_snapshots_and_undated_files_have_names_of_their_own() {
        let names = |records: &[Record]| record_names(records, Language::English);
        // The time of a copy says nothing. Its source can have fractions of a second.
        let copy = record(2, "Game", "2026-11-02T18:05:12.345");
        let mut records = vec![record(1, "Game", MONDAY), copy];
        assert_eq!(names(&records), ["Game", "Game (2)"]);
        records[0].prior_version = true;
        assert_eq!(names(&records), ["Game  ·  Earlier snapshot", "Game"]);
        let german = record_names(&records, Language::German);
        assert_eq!(german, ["Game  ·  Früherer Stand", "Game"]);

        let mut undated = [
            record(1, "Game", ""),
            record(2, "Game", "0001-01-01T00:00:00"),
        ];
        undated[0].path = Some("before.json".into());
        undated[1].path = Some("after.json".into());
        assert_eq!(
            names(&undated),
            ["Game  ·  before.json", "Game  ·  after.json"]
        );
        // A number never makes two names equal.
        let taken = [
            record(1, "Game", ""),
            record(2, "Game", ""),
            record(3, "Game (2)", ""),
        ];
        assert_eq!(names(&taken), ["Game", "Game (2)", "Game (2) (2)"]);
    }

    #[test]
    fn a_combined_record_is_compared_under_the_name_somebody_gave_it() {
        let runs = [
            record(1, "Game", MONDAY),
            record(2, "Game", TUESDAY),
            record(3, "Game", "2026-11-04T09:00:00"),
        ];
        let mut stock = combined(&[&runs[0], &runs[1]]);
        stock.title = "Stock".into();
        let mut tuned = combined(&[&runs[1], &runs[2]]);
        tuned.title = "Tuned".into();
        let part = Window {
            start_s: 0.2,
            end_s: 0.6,
        };
        let cut = edited(Job::Cut(Arc::new(stock.clone()), 0, part, false));
        let records = [open(4, stock), open(5, tuned), open(6, cut)];
        assert_eq!(
            compared(&records, &[(4, 0), (4, 1), (5, 0), (6, 0)]),
            [
                "Stock  /  1",
                "Stock  /  2",
                "Tuned  /  1",
                "Game · 0.2–0.6 s  /  1"
            ]
        );
    }

    #[test]
    fn runs_of_an_unnamed_combination_keep_the_name_and_time_of_their_recording() {
        let before = record(1, "Game", MONDAY);
        let after = record(2, "Game", TUESDAY);
        let mut both = combined(&[&before, &after]);
        assert_eq!(both.title, "Game · 2 runs");
        let labels = [
            "Game  ·  2026-11-02 18:05  /  1",
            "Game  ·  2026-11-03 18:05  /  2",
        ];
        // The second title is the one that earlier versions wrote.
        for title in ["Game · 2 runs", "Comparison · 2 runs", ""] {
            both.title = title.into();
            let records = [open(3, both.clone())];
            assert_eq!(compared(&records, &[(3, 0), (3, 1)]), labels, "{title}");
        }
        let other = record(4, "Another game", MONDAY);
        let mixed = combined(&[&before, &other]);
        assert_eq!(mixed.title, "Comparison · 2 runs");
        assert_eq!(
            compared(&[open(5, mixed)], &[(5, 0), (5, 1)]),
            ["Game  /  1", "Another game  /  2"]
        );
    }

    #[test]
    fn a_recording_and_its_copy_in_a_combination_read_differently() {
        let stock = record(1, "Stock", MONDAY);
        let tuned = record(2, "Tuned", TUESDAY);
        let both = open(3, combined(&[&stock, &tuned]));
        let records = [stock, tuned, both];
        // Beside each other, the record tells them apart. On its own, it needs no more.
        assert_eq!(compared(&records, &[(3, 0)]), ["Stock  /  1"]);
        assert_eq!(
            compared(&records, &[(1, 0), (3, 0), (3, 1)]),
            [
                "Stock  /  1",
                "Stock  ·  Comparison · 2 runs  /  1",
                "Tuned  /  2"
            ]
        );
    }

    #[test]
    fn synthetic_runs_of_two_simulations_can_be_told_apart() {
        let simulation = |id, rate| {
            let trial = crate::pace_lab::Trial::new(rate, &[5., 8., 7.]).unwrap();
            open(id, trial.comparison())
        };
        let records = [simulation(1, 90.), simulation(2, 120.)];
        assert_eq!(
            compared(&records[..1], &[(1, 0)]),
            ["Simulated work only  ·  synthetic"]
        );
        let labels = compared(&records, &[(1, 0), (2, 0), (1, 1), (2, 1)]);
        let different: HashSet<_> = labels.iter().collect();
        assert_eq!(different.len(), 4, "{labels:?}");
    }

    #[test]
    fn a_picker_says_which_recording_a_combined_run_is_from() {
        let first = record(1, "Game", MONDAY);
        let second = record(2, "Game", TUESDAY);
        let third = record(3, "Tuned", TUESDAY);
        assert_eq!(run_labels(&first.data), ["Run 1"]);
        assert_eq!(
            run_labels(&combined(&[&first, &second])),
            ["Run 1  ·  2026-11-02 18:05", "Run 2  ·  2026-11-03 18:05"]
        );
        assert_eq!(
            run_labels(&combined(&[&first, &third])),
            ["Run 1  ·  Game", "Run 2  ·  Tuned"]
        );
    }

    #[test]
    fn the_parts_of_a_run_are_named_after_their_range() {
        let run = record(1, "Game", MONDAY).data;
        let part = |start_s, end_s, inverse| {
            let range = Window { start_s, end_s };
            edited(Job::Cut(run.clone(), 0, range, inverse)).title
        };
        assert_eq!(part(0., 0.5, false), "Game · 0.0–0.5 s");
        assert_eq!(part(0.5, 1., false), "Game · 0.5–1.0 s");
        assert_eq!(part(0.5, 1., true), "Game · without 0.5–1.0 s");
    }

    #[test]
    fn one_long_hitch_leaves_the_distribution_readable() {
        let analysis = |interval: fn(u32) -> f64| {
            let frames = (0..7200).map(|i| Frame {
                time_s: f64::from(i) / 120.,
                present_ms: Some(if i == 3000 { 400. } else { interval(i) }),
                ..Default::default()
            });
            let run = Run {
                frames: frames.collect(),
                ..Default::default()
            };
            let key = AnalysisKey {
                selection: Selection { record: 1, run: 0 },
                timing: Timing::Present,
                range: None,
                target: 120.,
            };
            Analysis::for_run(key, &run, None)
        };
        // From 7.4 to 9.2 ms in even steps.
        let spread = analysis(|i| 7.4 + f64::from(i % 19) / 10.);
        let filled = spread.bins.iter().filter(|bin| bin.2 > 0);
        assert!(filled.clone().count() >= 15, "{:?}", spread.bins);
        assert!(filled.clone().all(|bin| bin.2 < 1000), "{:?}", spread.bins);
        assert_eq!(filled.map(|bin| bin.2).sum::<usize>(), 7199);
        assert_eq!(spread.slower, 1);
        // The P99 of a capped run is its shortest interval as well.
        let capped = analysis(|_| 10.);
        assert_eq!(capped.bins.iter().map(|bin| bin.2).max(), Some(7199));
        assert_eq!(capped.slower, 1);
    }

    #[test]
    fn queued_and_in_progress_edits_require_a_close_decision_but_reads_do_not() {
        let mut jobs = Jobs::default();
        jobs.push(Job::Browse(
            crate::desktop::index::Index::default().start(Path::new("example")),
        ));
        assert!(!jobs.editing());
        jobs.work.pending.clear();
        jobs.push(Job::Merge(vec![
            (source("2026-01-01"), 0),
            (source("2026-01-02"), 0),
        ]));
        assert!(jobs.editing());
        jobs.work.start_next();
        assert!(jobs.editing());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(result) = jobs.poll() {
                assert!(matches!(result.unwrap(), Completed::Edited(_)));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!jobs.editing());
    }

    #[test]
    fn a_blocked_import_cannot_hold_a_capture_in_memory_or_prevent_closing() {
        let folder = tempfile::tempdir().unwrap();
        let mut jobs = Jobs::default();
        let (_wait, rx) = mpsc::channel();
        jobs.work.running = Some(("Blocked import", rx));
        jobs.push(Job::Save(
            41,
            folder.path().into(),
            source("2026-11-01T00:00:00Z"),
        ));
        assert!(jobs.writes.running.is_some());
        let deadline = Instant::now() + Duration::from_secs(10);
        let path = loop {
            if let Some(result) = jobs.poll() {
                let Completed::Saved(41, path) = result.unwrap() else {
                    panic!("wrong record")
                };
                break path;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(storage::open(&path).unwrap().runs[0].frames.len(), 11);
        assert!(jobs.busy() && !jobs.writing());
        assert_eq!(jobs.status(), Some("Blocked import"));
    }

    #[test]
    fn selected_run_edits_exclude_unrelated_nested_sources() {
        let mut other = Arc::unwrap_or_clone(source("2025-01-01T09:00:00Z"));
        other.title = "OMITTED application title".into();
        other.comment = "OMITTED location".into();
        other.gpu = "OMITTED board".into();
        other.cpu = "OMITTED processor".into();
        other.runs[0].id.application = "OMITTED-chat.exe".into();
        other.runs[0].id.pid = 932017;
        other
            .metadata
            .insert("DeviceName".into(), "OMITTED host".into());
        other.warnings.push("OMITTED warning".into());
        let mut keep = Arc::unwrap_or_clone(source("2024-02-03T04:05:06Z"));
        keep.comment = "Stock clock".into();
        keep.gpu = "Test GPU".into();
        keep.cpu = "Test CPU".into();
        keep.runs[0].id.application = "Selected.exe".into();
        let pair = edit::combine_selected(&[(&other, 0), (&keep, 0)], "OMITTED group").unwrap();
        let nested =
            Arc::new(edit::combine_selected(&[(&other, 0), (&pair, 1)], "OMITTED outer").unwrap());
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("power.csv");
        std::fs::write(&path, "time_s,GPU Power [W]\n0,153\n0.5,155\n1,160\n").unwrap();
        let range = Window {
            start_s: 0.2,
            end_s: 0.8,
        };
        for job in [
            Job::Cut(nested.clone(), 1, range, false),
            Job::Cut(nested.clone(), 1, range, true),
            Job::Attach(nested, 1, path, 0.),
        ] {
            let Completed::Edited(copy) = job.execute().unwrap() else {
                panic!("expected an edit")
            };
            let file = serde_json::to_string(&copy).unwrap();
            assert!(
                !file.contains("OMITTED") && !file.contains("932017"),
                "{file}"
            );
            assert_eq!(copy.created, keep.created);
            assert_eq!(copy.gpu, keep.gpu);
            assert_eq!(copy.cpu, keep.cpu);
            assert_eq!(copy.comment, keep.comment);
            assert!(copy.title.starts_with("Selected.exe"));
        }
    }

    #[test]
    fn desktop_cut_attach_and_merge_keep_capture_dates() {
        let folder = tempfile::tempdir().unwrap();
        let first = source("2026-11-01T00:00:00Z");
        let second = source("2026-12-01T00:00:00Z");
        let path = folder.path().join("power.csv");
        std::fs::write(&path, "time_s,GPU Power [W]\n0,153\n0.5,155\n1,160\n").unwrap();
        let selection = Window {
            start_s: 0.2,
            end_s: 0.8,
        };
        for job in [
            Job::Cut(first.clone(), 0, selection, false),
            Job::Cut(first.clone(), 0, selection, true),
            Job::Attach(first.clone(), 0, path, 0.),
        ] {
            let Completed::Edited(copy) = job.execute().unwrap() else {
                panic!("expected an edit")
            };
            assert_eq!(copy.created, first.created);
        }
        let job = Job::Merge(vec![(first, 0), (second.clone(), 0)]);
        let Completed::Edited(copy) = job.execute().unwrap() else {
            panic!("expected a group")
        };
        assert_eq!(copy.created, second.created);
    }
}
