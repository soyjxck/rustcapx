//! `rustcapx-cli`, the RustCapX command line.
//!
//! Results go to standard output. Notes, warnings and progress go to standard error, so a table or
//! a JSON document can be redirected on its own. The captures a command reads stay unchanged, and a
//! command that writes refuses a file that exists. Only `capture` starts another program.

mod args;
mod capture;
mod pace;
mod report;
mod share;
mod table;

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::iter;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use serde::Serialize;

use self::args::{
    AttachArgs, Cli, Command, ExportArgs, Format, ImportArgs, ListArgs, MergeArgs, Part, TrimArgs,
};
use self::table::{Align, Table, printable};
use crate::model::{Run, SensorTrack, Session, Window};
use crate::{edit, export, storage};

/// Reads the command line and runs the command it names. `--help`, `--version` and a command line
/// that is not valid end the process here, with their text and exit code.
pub fn run() -> Result<()> {
    match Cli::parse().command {
        Command::Analyze(args) => report::analyze(&args),
        Command::Compare(args) => report::compare(&args),
        Command::Pace(args) => pace::execute(&args),
        Command::Share(args) => share::execute(&args.command),
        Command::Trim(args) => trim(&args),
        Command::Merge(args) => merge(&args),
        Command::Import(args) => import(&args),
        Command::Attach(args) => attach(&args),
        Command::Export(args) => write_export(&args),
        Command::List(args) => list(&args),
        Command::Capture(args) => capture::record(&args),
    }
}

/// What a program returns to the shell, after it said why it failed. The reason can quote a file of
/// somebody else, so it is filtered like every other message.
pub fn finish(result: Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            say("error", format_args!("{error:#}"));
            ExitCode::FAILURE
        }
    }
}

/// A capture file, reduced to the runs a command works on.
struct Source {
    path: PathBuf,
    session: Session,
    /// The number each run of `session` has in the file, counted from 1.
    numbers: Vec<usize>,
    /// The warnings about these runs, which call them by the same numbers. Those of `session` count
    /// its runs anew, as a file with only these runs needs them.
    notes: Vec<String>,
}

impl Source {
    /// Reads a capture and keeps the `wanted` runs, or every run when none is named.
    fn open(path: &Path, wanted: &[usize]) -> Result<Self> {
        let mut session = storage::open(path)?;
        let notes = edit::warnings_in_place(&session, &chosen(session.runs.len(), wanted));
        let numbers = keep_runs(&mut session, wanted)
            .with_context(|| format!("Could not use {}", path.display()))?;
        for text in &notes {
            warn(format_args!("{}: {text}", path.display()));
        }
        Ok(Self {
            path: path.to_owned(),
            session,
            numbers,
            notes,
        })
    }

    fn runs(&self) -> impl Iterator<Item = (usize, &Run)> {
        self.numbers.iter().copied().zip(&self.session.runs)
    }
}

/// The indices of the `wanted` ones of so many runs, in the order of the file.
fn chosen(count: usize, wanted: &[usize]) -> Vec<usize> {
    let is_wanted = |index: &usize| wanted.is_empty() || wanted.contains(&(index + 1));
    (0..count).filter(is_wanted).collect()
}

/// Drops the runs that are not `wanted` and returns the numbers of the others.
fn keep_runs(session: &mut Session, wanted: &[usize]) -> Result<Vec<usize>> {
    let count = session.runs.len();
    ensure!(count > 0, "it holds no run");
    if let Some(number) = wanted.iter().find(|&&number| number > count) {
        bail!("it has no run {number}, only {}", amount(count, "run"));
    }
    let original = chosen(count, wanted);
    if original.len() != count {
        edit::project(session, &original);
        let mut index = 0;
        session.runs.retain(|_| {
            index += 1;
            original.binary_search(&(index - 1)).is_ok()
        });
    }
    Ok(original.iter().map(|index| index + 1).collect())
}

/// The frames in a part of a run and the times of the first and the last one, which are NaN when
/// there is no frame.
#[derive(Debug, Serialize)]
struct Extent {
    frames: usize,
    start_s: f64,
    end_s: f64,
}

impl Extent {
    fn length_s(&self) -> f64 {
        self.end_s - self.start_s
    }
}

fn extent(run: &Run, part: Option<Window>) -> Extent {
    let mut extent = Extent {
        frames: 0,
        start_s: f64::NAN,
        end_s: f64::NAN,
    };
    for frame in &run.frames {
        if part.is_none_or(|part| part.contains(frame.time_s)) {
            extent.frames += 1;
            extent.start_s = extent.start_s.min(frame.time_s);
            extent.end_s = extent.end_s.max(frame.time_s);
        }
    }
    extent
}

/// Refuses a part of a run without a frame. The message says how far the run reaches, because the
/// part was most likely meant for a longer one.
fn ensure_frames(run: &Run, part: Window) -> Result<()> {
    if extent(run, Some(part)).frames > 0 {
        return Ok(());
    }
    let whole = extent(run, None);
    ensure!(whole.frames > 0, "the run holds no frame");
    bail!(
        "no frame lies in this part, the run reaches from {:.3} to {:.3} s",
        whole.start_s,
        whole.end_s
    )
}

fn trim(args: &TrimArgs) -> Result<()> {
    ensure_new_capture(&args.output)?;
    let source = Source::open(&args.file, &args.runs.numbers)?;
    let mut parts = Vec::new();
    for (index, (number, run)) in source.runs().enumerate() {
        let rest = cut(run, &args.part).with_context(|| format!("Could not trim run {number}"))?;
        note(format_args!(
            "{} of {} in run {number} kept",
            rest.iter().map(|run| run.frames.len()).sum::<usize>(),
            amount(run.frames.len(), "frame")
        ));
        parts.extend(rest.into_iter().map(|run| (index, run)));
    }
    let trimmed = edit::extract_parts(&source.session, parts);
    // Saving takes memory of its own, and the whole runs are not needed any more.
    drop(source);
    save(&args.output, &trimmed)
}

/// What is left of a run. Every chosen run has to keep some frames: one that vanished from the new
/// file without a word would be easy to miss.
fn cut(run: &Run, part: &Part) -> Result<Vec<Run>> {
    let (span, keep) = match (part.keep, part.remove) {
        (Some(span), _) => (span, true),
        (None, Some(span)) => (span, false),
        (None, None) => bail!("name the part with --keep or --remove"),
    };
    let window = Window::from(span);
    ensure_frames(run, window)?;
    if keep {
        return Ok(vec![edit::cut(run, window)?]);
    }
    let rest = edit::exclude(run, window)?;
    ensure!(!rest.is_empty(), "no frame of it would be left");
    Ok(rest)
}

fn import(args: &ImportArgs) -> Result<()> {
    ensure_new_capture(&args.output)?;
    let source = Source::open(&args.file, args.run.as_slice())?;
    save_as(&args.output, &source.session, args.archive)
}

fn attach(args: &AttachArgs) -> Result<()> {
    ensure_new_capture(&args.output)?;
    let mut session = Source::open(&args.file, &[])?.session;
    ensure!(
        args.run.is_some() || session.runs.len() == 1,
        "Choose a run with --run. This file contains {} runs",
        session.runs.len()
    );
    let number = args.run.unwrap_or(1);
    let run = session
        .runs
        .get_mut(number - 1)
        .with_context(|| format!("No run {number}"))?;
    let comments = crate::power_log::attach_file(run, &args.log, args.offset)?;
    for mut comment in comments {
        if session.runs.len() > 1 {
            comment = format!("Run {number}: {comment}");
        }
        warn(&comment);
        session.warnings.push(comment);
    }
    save_as(&args.output, &session, args.archive)
}

fn merge(args: &MergeArgs) -> Result<()> {
    ensure_new_capture(&args.output)?;
    let mut sources = Vec::new();
    for file in iter::once(&args.first).chain(&args.others) {
        let session = storage::open(file)?;
        ensure!(!session.runs.is_empty(), "{} holds no run", file.display());
        sources.push(session);
    }
    let title = match &args.title {
        Some(title) => title.clone(),
        None => {
            let name = args.output.file_stem().unwrap_or_default();
            name.to_string_lossy().into_owned()
        }
    };
    let merged = edit::combine(&sources.iter().collect::<Vec<_>>(), &title)?;
    // These are the warnings of the sources and those about runs that do not belong together.
    for text in &merged.warnings {
        warn(text);
    }
    save(&args.output, &merged)
}

fn write_export(args: &ExportArgs) -> Result<()> {
    ensure!(
        !args.include_labels || !matches!(args.format, Format::Frames | Format::Sensors),
        "Raw exports already contain labels. Use --include-labels with a summary format"
    );
    ensure!(
        !matches!(args.format, Format::Frames | Format::Sensors) || args.timing.is_none(),
        "--timing does not apply to raw frame or sensor data"
    );
    ensure_new(&args.output)?;
    let source = Source::open(&args.file, &args.runs.numbers)?;
    let session = &source.session;
    let timing = args.timing.unwrap_or_default();
    let bytes = match args.format {
        Format::Html => export::selected_report(
            session,
            timing,
            export::ReportFormat::Html,
            args.include_labels,
            Some(&source.numbers),
        )?,
        Format::Csv => export::selected_report(
            session,
            timing,
            export::ReportFormat::Csv,
            args.include_labels,
            Some(&source.numbers),
        )?,
        Format::Json => export::selected_report(
            session,
            timing,
            export::ReportFormat::Json,
            args.include_labels,
            Some(&source.numbers),
        )?,
        Format::Sensors => {
            let [run] = session.runs.as_slice() else {
                bail!("--format sensors writes one run. Choose it with --run");
            };
            ensure!(
                !run.sensors.is_empty(),
                "No sensor readings in the selected run"
            );
            let mut bytes = Vec::new();
            crate::sensor_export::samples(&mut bytes, &run.sensors, None, b',')?;
            bytes
        }
        Format::Frames => match session.runs.as_slice() {
            [run] => export::frames_csv(run)?,
            runs => bail!(
                "--format frames writes one run, but {} holds {}. Choose it with --run",
                source.path.display(),
                runs.len()
            ),
        },
    };
    storage::write_new(&args.output, &bytes)?;
    note(format_args!("wrote {}", args.output.display()));
    if matches!(args.format, Format::Frames)
        && let Some(tracks) = session.runs.first().and_then(without_column)
    {
        note(format_args!(
            "the table of frames leaves out {tracks}. --format sensors writes them"
        ));
    }
    Ok(())
}

/// What the table of frames has no column for, or `None` if nothing is missing. The measurements
/// that came with every frame are named first: nobody expects those to be missing.
fn without_column(run: &Run) -> Option<String> {
    const SHOWN: usize = 3;
    let has_readings = |track: &&SensorTrack| track.samples.iter().any(|it| it.value.is_some());
    let is_of_frames = |track: &&SensorTrack| {
        track.unit == "ms" && matches!(track.kind.as_str(), "Latency" | "Timing")
    };
    let tracks = run.sensors.iter().filter(has_readings);
    let (first, last): (Vec<_>, Vec<_>) = tracks.partition(is_of_frames);
    let names = first
        .into_iter()
        .chain(last)
        .map(|track| match &*track.name {
            "" => "a sensor without a name",
            name => name,
        });
    let mut names: Vec<&str> = names.collect();
    let more = match names.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    names.truncate(SHOWN);
    (!names.is_empty()).then(|| names.join(", ") + &more)
}

/// A file in the output of `list`. What it holds is only known with `--details`.
#[derive(Debug, Serialize)]
struct Listed {
    file: String,
    #[serde(flatten)]
    details: Option<Details>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct Details {
    title: String,
    created: String,
    applications: Vec<String>,
    runs: usize,
    frames: usize,
}

impl From<Session> for Details {
    fn from(session: Session) -> Self {
        Self {
            applications: applications(&session.runs),
            runs: session.runs.len(),
            frames: session.runs.iter().map(|run| run.frames.len()).sum(),
            title: session.title,
            created: session.created,
        }
    }
}

fn list(args: &ListArgs) -> Result<()> {
    let files = storage::list(&args.folder)?;
    let listed: Vec<Listed> = files
        .iter()
        .map(|file| {
            let (details, error) = match args.details.then(|| storage::open(file)) {
                Some(Ok(session)) => (Some(Details::from(session)), None),
                Some(Err(error)) => (None, Some(format!("{error:#}"))),
                None => (None, None),
            };
            Listed {
                // The current folder needs no "./" in front of its files.
                file: show(file.strip_prefix(".").unwrap_or(file)),
                details,
                error,
            }
        })
        .collect();

    if args.json {
        print_json(&listed)?;
    } else if args.details && !listed.is_empty() {
        print(&details_table(&listed).to_string())?;
    } else {
        let mut text = String::new();
        for file in &listed {
            text.push_str(&printable(&file.file));
            text.push('\n');
        }
        print(&text)?;
    }

    if listed.is_empty() {
        note(format_args!("no captures in {}", args.folder.display()));
    } else if listed.len() == storage::MAX_LISTED {
        note(format_args!(
            "only the newest {} files are listed",
            listed.len()
        ));
    }
    let errors: Vec<&String> = listed
        .iter()
        .filter_map(|file| file.error.as_ref())
        .collect();
    for error in &errors {
        warn(error);
    }
    ensure!(
        errors.is_empty(),
        "Could not read {} of {}",
        errors.len(),
        amount(listed.len(), "file")
    );
    Ok(())
}

fn details_table(listed: &[Listed]) -> Table {
    let mut table = Table::new(vec![
        ("Recorded", Align::Left),
        ("Application", Align::Left),
        ("Runs", Align::Right),
        ("Frames", Align::Right),
        ("File", Align::Left),
    ]);
    for Listed { file, details, .. } in listed {
        let mut cells = match details {
            Some(details) => vec![
                details.created.clone(),
                details.applications.join(", "),
                details.runs.to_string(),
                details.frames.to_string(),
            ],
            None => vec!["-".into(), "-".into(), "-".into(), "-".into()],
        };
        cells.push(file.clone());
        table.row(cells);
    }
    table
}

/// The applications of some runs, each one once. Windows ignores the case of file names.
fn applications(runs: &[Run]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for run in runs {
        let name = &run.id.application;
        if !names.iter().any(|known| same_name(known, name)) {
            names.push(name.clone());
        }
    }
    names
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Refuses an output that exists before any work is done for it. Storage would refuse it as well,
/// but only at the end.
fn ensure_new(output: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(output).is_err(),
        "{} exists already. rustcapx-cli never replaces a file, so choose another name",
        output.display()
    );
    Ok(())
}

/// The same for a new capture. Under another name than .json it would be lost to `rustcapx-cli list` and to
/// the original CapFrameX, which only look for these.
fn ensure_new_capture(output: &Path) -> Result<()> {
    ensure!(
        output
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json")),
        "Captures are .json files, so the name {} has to end in .json",
        output.display()
    );
    ensure_new(output)
}

fn save_as(output: &Path, session: &Session, archive: bool) -> Result<()> {
    if !archive {
        return save(output, session);
    }
    storage::save_archive(output, session)?;
    announce_saved(output, session);
    Ok(())
}

fn save(output: &Path, session: &Session) -> Result<()> {
    storage::save_new(output, session)?;
    saved(output, session);
    Ok(())
}

fn saved(output: &Path, session: &Session) {
    if let Some(message) = crate::session_json::compatibility_note(session) {
        warn(format_args!(
            "{message} Use import --run N to save a separate stream."
        ));
    }
    announce_saved(output, session);
}

fn announce_saved(output: &Path, session: &Session) {
    let frames = session.runs.iter().map(|run| run.frames.len()).sum();
    note(format_args!(
        "saved {} with {} and {}",
        output.display(),
        amount(session.runs.len(), "run"),
        amount(frames, "frame")
    ));
}

/// Writes to standard output. A reader that has seen enough and closed the pipe is no error.
fn print(text: &str) -> Result<()> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => {
            Err(error).context("Could not write the results")
        }
        _ => Ok(()),
    }
}

fn print_json(value: &impl Serialize) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    print(&text)
}

fn note(text: impl fmt::Display) {
    say("note", text);
}

fn warn(text: impl fmt::Display) {
    say("warning", text);
}

/// Writes a line to standard error. A command does not fail because nobody reads it.
fn say(kind: &str, text: impl fmt::Display) {
    let _ = writeln!(io::stderr(), "{kind}: {}", printable(&text.to_string()));
}

/// A path as text. What is no Unicode in it is replaced.
fn show(path: &Path) -> String {
    path.display().to_string()
}

fn amount(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, StreamId};

    /// A run with one frame per second.
    fn run(frames: u32) -> Run {
        let frame = |second: u32| Frame {
            time_s: f64::from(second),
            present_ms: Some(1000.0),
            ..Frame::default()
        };
        Run {
            frames: (0..frames).map(frame).collect(),
            ..Run::default()
        }
    }

    fn lengths(runs: &[Run]) -> Vec<usize> {
        runs.iter().map(|run| run.frames.len()).collect()
    }

    #[test]
    fn a_command_gets_the_named_runs_in_the_order_of_the_file() {
        // Every run has as many frames as its number says.
        let file = || Session {
            runs: vec![run(1), run(2), run(3)],
            ..Session::default()
        };
        let cases: [(&[usize], &[usize]); 3] =
            [(&[], &[1, 2, 3]), (&[2], &[2]), (&[3, 1, 3], &[1, 3])];
        for (wanted, expected) in cases {
            let mut session = file();
            assert_eq!(keep_runs(&mut session, wanted).unwrap(), expected);
            assert_eq!(lengths(&session.runs), expected);
        }
        let error = keep_runs(&mut file(), &[1, 4]).unwrap_err().to_string();
        assert!(error.contains("no run 4, only 3 runs"), "{error}");
        assert!(keep_runs(&mut Session::default(), &[]).is_err());
    }

    #[test]
    fn a_part_is_kept_or_removed() {
        let run = run(10);
        let keep = |text: &str| Part {
            keep: Some(text.parse().unwrap()),
            remove: None,
        };
        let remove = |text: &str| Part {
            keep: None,
            remove: Some(text.parse().unwrap()),
        };
        assert_eq!(lengths(&cut(&run, &keep("2..4")).unwrap()), [3]);
        assert_eq!(lengths(&cut(&run, &remove("2..4")).unwrap()), [2, 5]);
        assert_eq!(lengths(&cut(&run, &remove("..4")).unwrap()), [5]);

        assert!(cut(&run, &remove("0..")).is_err(), "nothing is left");
        assert!(
            cut(&run, &remove("4.1..4.9")).is_err(),
            "nothing is removed"
        );
        let error = cut(&run, &keep("20..30")).unwrap_err().to_string();
        assert!(error.contains("from 0.000 to 9.000 s"), "{error}");
    }

    #[test]
    fn an_application_counts_once() {
        let runs = ["Game.exe", "game.exe", "other.exe"].map(|name| Run {
            id: StreamId {
                application: name.into(),
                ..StreamId::default()
            },
            ..Run::default()
        });
        assert_eq!(applications(&runs), ["Game.exe", "other.exe"]);
    }

    #[test]
    fn an_output_that_exists_is_refused() {
        let taken = std::env::current_exe().unwrap();
        assert!(ensure_new(&taken).is_err());
        assert!(ensure_new(taken.parent().unwrap()).is_err());
        let free = taken.with_extension("does not exist");
        assert!(ensure_new(&free).is_ok());

        assert!(ensure_new_capture(&free).is_err());
        assert!(ensure_new_capture(&free.with_extension("JSON")).is_ok());
        assert!(ensure_new_capture(Path::new("run")).is_err());
    }
}
