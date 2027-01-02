//! Recordings, exports and settings on disk.
//!
//! A file is written completely under a temporary name in its folder and then renamed, so nobody
//! reads half of one. The rename never replaces a file, even if two programs choose the same name
//! at the same moment. Only [`replace_settings`] replaces one, and never a recording. A recording
//! only gets its name if [`open`] can read it again.

use crate::{csv_import, model::Session, session_json};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Datelike, Local, NaiveDateTime, SecondsFormat};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};
use tempfile::{NamedTempFile, PersistError};

/// Larger recordings are refused instead of exhausting the memory.
pub const MAX_RECORDING_BYTES: u64 = 512 * 1024 * 1024;
/// The most recordings [`list`] returns. A list of this length may lack older ones.
pub const MAX_LISTED: usize = 10_000;
#[cfg(feature = "desktop")]
pub(crate) const MAX_BROWSE_DEPTH: usize = 32;
/// The largest folder [`list`] reads, so that a wrong one cannot keep it busy for minutes.
const MAX_FOLDER_ENTRIES: usize = 250_000;
/// How many recordings of one name [`save_unique`] tells apart by a number.
const MAX_SAME_NAME: u32 = 10_000;
/// The longest title in a file name. File systems allow 255 bytes or more for the whole name.
const MAX_TITLE_BYTES: usize = 120;
const BUFFER_BYTES: usize = 64 * 1024;

/// Reads a session or a `.csv` recording of at most [`MAX_RECORDING_BYTES`].
pub fn open(path: &Path) -> Result<Session> {
    read_recording(path, MAX_RECORDING_BYTES)
        .with_context(|| format!("Could not open {}", path.display()))
}

/// Saves a session as a new JSON file in an existing folder. Fails if the name is taken. Any
/// extension will do: a finished capture must not be lost to its name, and [`open`] reads it.
pub fn save_new(path: &Path, session: &Session) -> Result<()> {
    write_file(path, Existing::Keep, |output| {
        write_record(output, session, false, MAX_RECORDING_BYTES)
    })
}

/// Save the complete Rust record, including missing values and independent sensor clocks.
/// This archive stores RustCapX's complete session model.
pub fn save_archive(path: &Path, session: &Session) -> Result<()> {
    write_file(path, Existing::Keep, |output| {
        write_record(output, session, true, MAX_RECORDING_BYTES)
    })
}

fn write_record(
    output: &mut Output<'_>,
    session: &Session,
    archive: bool,
    limit: u64,
) -> Result<()> {
    if archive {
        ensure!(
            session.runs.iter().any(|r| !r.frames.is_empty()),
            "Cannot archive an empty session"
        );
        ensure_timed(session)?;
        serde_json::to_writer(&mut *output, session)?;
    } else {
        session_json::write(&mut *output, session)?;
    }
    let size = output.stream_position()?;
    ensure!(
        size <= limit,
        "The saved recording would be too large to reopen. Save individual runs or a shorter selection."
    );
    let file = output.get_mut();
    file.rewind()?;
    let mut text = Vec::with_capacity(size as usize);
    file.read_to_end(&mut text)?;
    file.seek(SeekFrom::End(0))?;
    session_json::check(&text, session, !archive)
}

/// Refuses a time that is no number. An archive would hold nothing in its place, and every other
/// missing number is one that the reader expects.
fn ensure_timed(session: &Session) -> Result<()> {
    for (number, run) in (1..).zip(&session.runs) {
        let frame = run.frames.iter().position(|f| !f.time_s.is_finite());
        if let Some(index) = frame {
            bail!(
                "Run {number} cannot be written: Frame {} has no time",
                index + 1
            );
        }
        let mut tracks = run.sensors.iter();
        let untimed = tracks.find(|t| t.samples.iter().any(|s| !s.time_s.is_finite()));
        if let Some(track) = untimed {
            bail!(
                "Run {number} cannot be written: A reading of {} has no time",
                track.name
            );
        }
    }
    Ok(())
}

/// Writes a new file, such as an export, in an existing folder. Fails if the name is taken.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    write_file(path, Existing::Keep, |output| Ok(output.write_all(bytes)?))
}

/// Saves a session under a free name in `directory`, which is created if it is missing, and
/// returns the new path.
pub fn save_unique(directory: &Path, session: &Session) -> Result<PathBuf> {
    save_numbered(directory, session)
        .with_context(|| format!("Could not save a recording in {}", directory.display()))
}

/// Probe the destination with the same private, create-new staging file as the recorder.
/// Run this off the UI thread. This check cannot guarantee capacity at the end of the run.
#[cfg(feature = "desktop")]
pub(crate) fn check_recording_folder(directory: &Path) -> Result<()> {
    let probe = || -> Result<()> {
        ensure!(
            !directory.as_os_str().is_empty(),
            "Choose a recordings folder"
        );
        fs::create_dir_all(directory)?;
        let file = stage(&long_form(directory), |_| Ok(()))?;
        file.close()?;
        Ok(())
    };
    probe().with_context(|| {
        format!(
            "Cannot write to the recording folder {}",
            directory.display()
        )
    })
}

/// Hold through the entire read, merge and atomic replacement. The lock must
/// survive a rename of preferences.json, so it lives in a stable sibling file.
/// Keep the empty file on disk. Closing its handle releases the OS lock.
#[cfg(feature = "desktop")]
pub(crate) fn lock_preferences(path: &Path) -> Result<File> {
    let guard = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("json.lock"))
        .context("Cannot open the preferences lock")?;
    guard
        .try_lock()
        .context("Another writer is saving preferences. Try again.")?;
    Ok(guard)
}

/// Creates or replaces a settings file that belongs to RustCapX, in an existing folder. Calls of
/// this process take turns. Files of the user are off limits: a recording is refused.
pub fn replace_settings(path: &Path, bytes: &[u8]) -> Result<()> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    ensure!(
        !holds_recording(path),
        "Could not save the settings: {} is a recording",
        path.display()
    );
    write_file(path, Existing::Replace, |output| {
        Ok(output.write_all(bytes)?)
    })
}

/// Lists the `.json` and `.csv` files directly in a folder, the latest change first and at most
/// [`MAX_LISTED`]. Links are left out. The files are not opened.
pub fn list(directory: &Path) -> Result<Vec<PathBuf>> {
    Ok(scan(directory, MAX_LISTED, 0, MAX_FOLDER_ENTRIES)?.files)
}

#[derive(Debug, Default)]
pub(crate) struct Listing {
    pub files: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
    pub omitted_files: usize,
    pub omitted_folders: usize,
}

/// Only inspect the selected level. Recheck descendants on refresh in case a
/// directory shown in an earlier listing has since been replaced by a link.
#[cfg(feature = "desktop")]
pub(crate) fn browse(root: &Path, directory: &Path) -> Result<Listing> {
    let relative = directory
        .strip_prefix(root)
        .context("Outside the selected folder")?;
    let mut path = root.to_owned();
    for (level, part) in relative.components().enumerate() {
        ensure!(level < MAX_BROWSE_DEPTH, "Choose a closer starting folder");
        let std::path::Component::Normal(name) = part else {
            bail!("Outside the selected folder");
        };
        path.push(name);
        // Links and junctions are no folders here. OneDrive keeps its folders as reparse points too,
        // but these lead nowhere else.
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("Could not read {}", path.display()))?;
        ensure!(metadata.is_dir(), "Choose a folder without links");
    }
    scan(directory, MAX_LISTED, 512, MAX_FOLDER_ENTRIES)
}

enum Format {
    Json,
    Csv,
}

impl Format {
    fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?;
        if extension.eq_ignore_ascii_case("json") {
            Some(Self::Json)
        } else if extension.eq_ignore_ascii_case("csv") {
            Some(Self::Csv)
        } else {
            None
        }
    }
}

fn read_recording(path: &Path, max_bytes: u64) -> Result<Session> {
    let metadata = fs::metadata(path)?;
    ensure!(metadata.is_file(), "it is not a file");
    ensure!(
        metadata.len() <= max_bytes,
        "it is larger than {} MiB",
        max_bytes >> 20
    );
    read_open_file(path, File::open(path)?, max_bytes)
}

/// Parse the same handle checked by a caller with narrower file access.
pub(crate) fn read_open_file(path: &Path, file: File, max_bytes: u64) -> Result<Session> {
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= max_bytes,
        "Unexpected input size"
    );
    let input = Bounded::new(file, max_bytes);
    let mut input = BufReader::with_capacity(BUFFER_BYTES, input);
    match sniff(&mut input, path)? {
        Format::Json => session_json::read(input),
        Format::Csv => {
            let mut session = csv_import::read(input)?;
            // As in the original CapFrameX, a recording without a date gets that of its file. The
            // `Z` for UTC is how `session_json` writes it, so the text survives a save.
            if session.created.is_empty()
                && let Ok(changed) = metadata.modified()
            {
                let changed = DateTime::<Local>::from(changed);
                session.created = changed.to_rfc3339_opts(SecondsFormat::Secs, true);
            }
            Ok(session)
        }
    }
}

/// Tells the format and takes nothing from the input, which the readers decode themselves. No CSV
/// recording starts with `{`, so a session is recognized under any name.
fn sniff(input: &mut impl BufRead, path: &Path) -> Result<Format> {
    // A byte order mark, the zeros of UTF-16 and blank lines may come before the first character.
    let is_text = |byte: &&u8| {
        !matches!(**byte, 0 | 0xEF | 0xBB | 0xBF | 0xFE | 0xFF) && !byte.is_ascii_whitespace()
    };
    match input.fill_buf()?.iter().find(is_text) {
        Some(b'{') => Ok(Format::Json),
        Some(_) => Format::of(path).context("only .json and .csv recordings can be opened"),
        None => bail!("it is empty"),
    }
}

/// Fails once more than the allowed input was read. The [`io::Take`] inside allows one byte more
/// than that: ending there without an error would pass off a cut recording as a complete one.
struct Bounded<R>(io::Take<R>);

impl<R: Read> Bounded<R> {
    fn new(input: R, max_bytes: u64) -> Self {
        Self(input.take(max_bytes.saturating_add(1)))
    }
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.0.read(buffer)?;
        if self.0.limit() == 0 {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "it is larger than a recording may be",
            ));
        }
        Ok(count)
    }
}

/// What a file is written through.
type Output<'a> = BufWriter<&'a mut File>;

/// What happens to a file that already has the name.
pub(crate) enum Existing {
    Keep,
    Replace,
}

fn write_file(
    path: &Path,
    existing: Existing,
    content: impl FnOnce(&mut Output<'_>) -> Result<()>,
) -> Result<()> {
    let write = || -> Result<()> {
        // `long_form` keeps Windows from interpreting the path, so that happens here: a dot at the
        // end is dropped, and a device like `NUL` is no file.
        let path = std::path::absolute(path)?;
        let parts = path.parent().zip(path.file_name());
        let (folder, name) = parts.context("it is no path of a file")?;
        // On Windows a colon names a stream inside a file, which a rename cannot create.
        if cfg!(windows) && name.to_string_lossy().contains(':') {
            bail!("a file name cannot contain a colon");
        }
        let folder = long_form(folder);
        let file = stage(&folder, content)?;
        publish(file, &folder.join(name), existing).map_err(io::Error::from)?;
        Ok(())
    };
    write().with_context(|| format!("Could not save {}", path.display()))
}

fn save_numbered(directory: &Path, session: &Session) -> Result<PathBuf> {
    fs::create_dir_all(directory)?;
    let folder = long_form(directory);
    let mut file = stage(&folder, |output| {
        write_record(output, session, false, MAX_RECORDING_BYTES)
    })?;
    let stem = file_stem(session, Local::now().naive_local());
    for number in 1..=MAX_SAME_NAME {
        let name = match number {
            1 => format!("{stem}.json"),
            _ => format!("{stem}_{number}.json"),
        };
        match publish(file, &folder.join(&name), Existing::Keep) {
            Ok(()) => return Ok(directory.join(name)),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => file = error.file,
            Err(error) => return Err(error.error.into()),
        }
    }
    bail!("{MAX_SAME_NAME} recordings are already called {stem}")
}

/// A folder in the `\\?\` form of Windows, without which the renames of `tempfile` fail beyond 260
/// characters. Other systems get its absolute path. An empty path is the current folder.
fn long_form(folder: &Path) -> PathBuf {
    // The drivers of some RAM disks cannot canonicalize.
    fs::canonicalize(Path::new(".").join(folder)).unwrap_or_else(|_| folder.to_owned())
}

/// Writes a complete file under a temporary name. It ends in `.tmp`, so that neither [`list`] nor
/// an original CapFrameX that watches the folder takes it for a recording. It is deleted if it
/// never gets its final name.
fn stage(
    folder: &Path,
    content: impl FnOnce(&mut Output<'_>) -> Result<()>,
) -> Result<NamedTempFile> {
    // `tempfile_in` would mark the file as temporary on Windows and as private on Unix.
    let mut file = tempfile::Builder::new()
        .prefix(".rustcapx-")
        .suffix(".tmp")
        .make_in(folder, |path| {
            let mut options = File::options();
            options.read(true).write(true).create_new(true).open(path)
        })?;
    let mut output = BufWriter::with_capacity(BUFFER_BYTES, file.as_file_mut());
    content(&mut output)?;
    output.flush()?;
    drop(output);
    // Otherwise a power failure can leave the final name on a file without its content.
    file.as_file().sync_all()?;
    Ok(file)
}

/// Gives a complete file its final name in one step. An error returns the file.
pub(crate) fn publish(
    mut file: NamedTempFile,
    target: &Path,
    existing: Existing,
) -> Result<(), PersistError> {
    let mut pause = Duration::from_millis(10);
    loop {
        let renamed = match existing {
            Existing::Keep => file.persist_noclobber(target),
            Existing::Replace => file.persist(target),
        };
        match renamed {
            Ok(_) => return Ok(()),
            Err(error) if is_in_use(&error.error) && pause < Duration::from_millis(500) => {
                file = error.file;
            }
            Err(error) => return Err(error),
        }
        thread::sleep(pause);
        pause *= 2;
    }
}

/// Whether Windows refused a rename because a file may be open in another program. Virus scanners,
/// search indexers and cloud clients hold new files for a moment. Windows reports missing rights
/// with the same code, so [`publish`] gives up after about 0.6 seconds.
fn is_in_use(error: &io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    cfg!(windows)
        && matches!(
            error.raw_os_error(),
            Some(ACCESS_DENIED | SHARING_VIOLATION | LOCK_VIOLATION)
        )
}

fn holds_recording(path: &Path) -> bool {
    open(path).is_ok_and(|session| {
        session
            .runs
            .iter()
            .any(|run| !run.frames.is_empty() || !run.sensors.is_empty())
    })
}

fn scan(
    directory: &Path,
    max_listed: usize,
    max_folders: usize,
    max_entries: usize,
) -> Result<Listing> {
    let entries = fs::read_dir(directory)
        .with_context(|| format!("Could not list the recordings in {}", directory.display()))?;
    // The oldest recording is on top, ready to make room for a newer one.
    let mut newest = BinaryHeap::new();
    let mut folders = BinaryHeap::new();
    let mut listing = Listing::default();
    for (index, entry) in entries.enumerate() {
        ensure!(
            index < max_entries,
            "the folder has more than {max_entries} entries"
        );
        let entry = entry?;
        let name = entry.file_name();
        let candidate = Format::of(Path::new(&name)).is_some();
        if !candidate && max_folders == 0 {
            continue;
        }
        // This is the type of the entry itself. A link is no file and no folder here, whatever it
        // leads to.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if max_folders > 0 && kind.is_dir() {
            folders.push((name.to_string_lossy().to_lowercase(), entry.path()));
            if folders.len() > max_folders {
                folders.pop();
                listing.omitted_folders += 1;
            }
        }
        if !kind.is_file() || !candidate || is_statistics(&name.to_string_lossy()) {
            continue;
        }
        let changed = entry.metadata().and_then(|metadata| metadata.modified());
        newest.push(Reverse((changed.unwrap_or(UNIX_EPOCH), entry.path())));
        if newest.len() > max_listed {
            newest.pop();
            listing.omitted_files += 1;
        }
    }
    let newest = newest.into_sorted_vec().into_iter();
    listing.files = newest.map(|Reverse((_, path))| path).collect();
    listing.folders = folders
        .into_sorted_vec()
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    Ok(listing)
}

/// Summaries that FrameView and PresentMon write beside their recordings. They hold no frames, and
/// the original CapFrameX hides them too.
fn is_statistics(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "frameview_summary.csv" || name.ends_with("-stats.csv")
}

/// The name of a new recording without its extension. The original CapFrameX forms it the same way
/// from the application, here a title comes first. The prefix also keeps `con` or `nul.exe` from
/// naming a device of Windows.
fn file_stem(session: &Session, now: NaiveDateTime) -> String {
    let time = recorded_at(&session.created).unwrap_or(now);
    let time = time.format("%Y-%m-%dT%H%M%S");
    let applications = session.runs.iter().map(|run| run.id.application.as_str());
    let title = std::iter::once(session.title.as_str())
        .chain(applications)
        .map(safe_title)
        .find(|title| !title.is_empty());
    match title {
        Some(title) => format!("RustCapX-{title}-{time}"),
        None => format!("RustCapX-{time}"),
    }
}

/// The local time a session was recorded at, unless it is missing or a placeholder like year 1. A
/// time without a zone comes from a CSV file and is local already.
pub(crate) fn recorded_at(created: &str) -> Option<NaiveDateTime> {
    let created = created.trim();
    let time = match DateTime::parse_from_rfc3339(created) {
        Ok(time) => time.with_timezone(&Local).naive_local(),
        Err(_) => ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
            .iter()
            .find_map(|format| NaiveDateTime::parse_from_str(created, format).ok())?,
    };
    (1970..=9999).contains(&time.year()).then_some(time)
}

/// A title as part of a file name on any system.
fn safe_title(title: &str) -> String {
    let mut safe = String::new();
    for character in title.trim().chars() {
        let forbidden = character.is_control() || r#"<>:"/\|?*"#.contains(character);
        let character = if forbidden { '_' } else { character };
        if safe.len() + character.len_utf8() > MAX_TITLE_BYTES {
            break;
        }
        safe.push(character);
    }
    safe.truncate(safe.trim_end().len());
    safe
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversize_records_are_never_made_visible() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("large.json");
        let session = Session {
            runs: vec![crate::model::Run {
                frames: vec![crate::model::Frame {
                    present_ms: Some(10.),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        for archive in [false, true] {
            let result = write_file(&path, Existing::Keep, |out| {
                write_record(out, &session, archive, 10)
            });
            assert!(format!("{:#}", result.unwrap_err()).contains("too large to reopen"));
            assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
        }
        save_archive(&path, &session).unwrap();
        assert_eq!(open(&path).unwrap(), session);
        assert!(save_archive(&path, &session).is_err());
    }
    use crate::model::{Frame, Run, StreamId};
    use std::sync::Barrier;
    use tempfile::TempDir;

    const THREADS: usize = 12;

    const CSV: &str = "Application,ProcessID,SwapChainAddress,Runtime,SyncInterval,PresentFlags,\
        AllowsTearing,PresentMode,Dropped,TimeInSeconds,MsBetweenPresents,MsBetweenDisplayChange,\
        MsInPresentAPI,MsUntilRenderComplete,MsUntilDisplayed\n\
        game.exe,42,0x1,DXGI,0,0,0,Hardware: Independent Flip,0,0.01,10.0,10.0,0.1,5.0,9.0\n\
        game.exe,42,0x1,DXGI,0,0,0,Hardware: Independent Flip,0,0.02,10.0,10.0,0.1,5.0,9.0\n\
        game.exe,42,0x1,DXGI,0,0,0,Hardware: Independent Flip,0,0.03,10.0,10.0,0.1,5.0,9.0\n";

    fn recording(application: &str) -> Session {
        let frames = (1..=3)
            .map(|index| Frame {
                time_s: f64::from(index) * 0.01,
                present_ms: Some(10.0),
                ..Frame::default()
            })
            .collect();
        Session {
            created: "2026-12-30T01:33:00".into(),
            runs: vec![Run {
                id: StreamId {
                    application: application.into(),
                    pid: 42,
                    swap_chain: "0x1".into(),
                },
                frames,
                ..Run::default()
            }],
            ..Session::default()
        }
    }

    /// Saves a session in both forms and says what the errors were. Nothing is left of a file that
    /// was refused, and the others open again.
    fn saved(session: &Session) -> [Result<(), String>; 2] {
        let folder = TempDir::new().unwrap();
        let (record, archive) = (folder.path().join("a.json"), folder.path().join("b.json"));
        let results = [save_new(&record, session), save_archive(&archive, session)];
        for (path, result) in [&record, &archive].into_iter().zip(&results) {
            assert_eq!(path.exists(), result.is_ok());
            assert!(result.is_err() || open(path).is_ok());
        }
        let kept = results.iter().filter(|result| result.is_ok()).count();
        assert_eq!(names(folder.path()).len(), kept);
        results.map(|result| result.map_err(|error| format!("{error:#}")))
    }

    #[test]
    fn a_group_that_grew_by_many_merges_opens_again() {
        let folder = TempDir::new().unwrap();
        let one = recording("game.exe");
        let mut group = one.clone();
        for _ in 0..50 {
            group = crate::edit::combine(&[&group, &one], "Group").unwrap();
        }
        let path = folder.path().join("group.json");
        save_new(&path, &group).unwrap();
        let opened = open(&path).unwrap();
        assert_eq!(opened.runs.len(), 51);
        assert!(saved(&opened).iter().all(Result::is_ok));
    }

    #[test]
    fn details_that_are_too_deep_are_refused_before_the_file_has_a_name() {
        let deep = |levels: usize| {
            let mut session = recording("game.exe");
            let details =
                (0..levels).fold(serde_json::json!(1), |inner, _| serde_json::json!([inner]));
            session.metadata.insert("Future".into(), details);
            saved(&session)
        };
        assert_eq!(deep(50), [Ok(()), Ok(())]);
        let [record, archive] = deep(70);
        assert!(
            record
                .unwrap_err()
                .ends_with("Save a RustCapX archive instead.")
        );
        assert_eq!(archive, Ok(()));
        for result in deep(130) {
            assert!(result.unwrap_err().contains("nested too deeply"));
        }
    }

    #[test]
    fn an_archive_with_an_untimed_reading_opens_again() {
        let folder = TempDir::new().unwrap();
        let record = folder.path().join("record.json");
        fs::write(
            &record,
            br#"{"Runs":[{"CaptureData":{"TimeInSeconds":[0,0.01],"MsBetweenPresents":[10,10]},
                "SensorData2":{"MeasureTime":{"Values":[0,"NaN"]},"a":{"Values":[1,2]}}}]}"#,
        )
        .unwrap();
        let session = open(&record).unwrap();
        assert_eq!(saved(&session), [Ok(()), Ok(())]);

        // What no reader makes is refused.
        let mut frame = session.clone();
        frame.runs[0].frames[1].time_s = f64::NAN;
        let mut reading = session;
        reading.runs[0].sensors[0].name = "GPU Power".into();
        reading.runs[0].sensors[0].samples[0].time_s = f64::INFINITY;
        for (session, reason) in [
            (frame, "Run 1 cannot be written: Frame 2 has no time"),
            (
                reading,
                "Run 1 cannot be written: A reading of GPU Power has no time",
            ),
        ] {
            let [_, archive] = saved(&session);
            assert!(archive.unwrap_err().ends_with(reason));
        }
    }

    #[test]
    fn previous_recordings_keep_their_native_provenance() {
        let temp = TempDir::new().unwrap();
        let mut session = recording("game.exe");
        session.metadata.insert(
            "capture".into(),
            serde_json::json!({"source": "RustCap (DXGI events)"}),
        );
        session.metadata.insert(
            "rustcap_desktop".into(),
            serde_json::json!({"hud_requested": "on", "obs_requested": false}),
        );
        let old = temp.path().join("game.rustcap.json");
        save_archive(&old, &session).unwrap();
        assert_eq!(list(temp.path()).unwrap(), [old.as_path()]);
        let reopened = open(&old).unwrap();
        assert_eq!(reopened, session);
        let new = temp.path().join("game.rustcapx.json");
        save_archive(&new, &reopened).unwrap();
        assert_eq!(fs::read(&old).unwrap(), fs::read(&new).unwrap());
    }

    /// Different for every writer and long enough to be written in several steps.
    fn content(writer: usize) -> Vec<u8> {
        format!("writer {writer}\n").repeat(20_000).into_bytes()
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn kind(error: &anyhow::Error) -> Option<io::ErrorKind> {
        error.downcast_ref::<io::Error>().map(io::Error::kind)
    }

    /// Calls `write` on all threads at the same moment.
    fn at_once<T: Send>(write: impl Fn(usize) -> T + Sync) -> Vec<T> {
        let start = Barrier::new(THREADS);
        thread::scope(|scope| {
            let writers: Vec<_> = (0..THREADS)
                .map(|writer| {
                    let (start, write) = (&start, &write);
                    scope.spawn(move || {
                        start.wait();
                        write(writer)
                    })
                })
                .collect();
            writers
                .into_iter()
                .map(|writer| writer.join().unwrap())
                .collect()
        })
    }

    #[test]
    fn a_new_file_never_replaces_another() {
        let folder = TempDir::new().unwrap();
        let export = folder.path().join("export.csv");
        write_new(&export, b"first").unwrap();
        let error = write_new(&export, b"second").unwrap_err();
        assert_eq!(kind(&error), Some(io::ErrorKind::AlreadyExists));
        assert!(error.to_string().contains("export.csv"), "{error}");
        assert_eq!(fs::read(&export).unwrap(), b"first");

        let saved = folder.path().join("saved.json");
        save_new(&saved, &recording("first.exe")).unwrap();
        let original = fs::read(&saved).unwrap();
        let error = save_new(&saved, &recording("second.exe")).unwrap_err();
        assert_eq!(kind(&error), Some(io::ErrorKind::AlreadyExists));
        assert_eq!(fs::read(&saved).unwrap(), original);

        assert_eq!(names(folder.path()), ["export.csv", "saved.json"]);
    }

    #[test]
    fn simultaneous_writes_have_one_winner() {
        let folder = TempDir::new().unwrap();
        for round in 0..5 {
            let path = folder.path().join(format!("{round}.csv"));
            let results =
                at_once(|writer| write_new(&path, &content(writer)).map_err(|error| kind(&error)));
            let winner = results.iter().position(|result| result.is_ok()).unwrap();
            assert_eq!(fs::read(&path).unwrap(), content(winner));
            let refused = Err(Some(io::ErrorKind::AlreadyExists));
            let refused = results.iter().filter(|result| **result == refused).count();
            assert_eq!(refused, THREADS - 1, "{results:?}");
        }
        assert_eq!(names(folder.path()).len(), 5);
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("export.csv");
        let error = write_file(&path, Existing::Keep, |output| {
            output.write_all(b"half")?;
            bail!("the source broke off")
        })
        .unwrap_err();
        assert!(format!("{error:#}").ends_with("export.csv: the source broke off"));
        assert!(names(folder.path()).is_empty());

        let missing = folder.path().join("missing").join("export.csv");
        let error = write_new(&missing, b"content").unwrap_err();
        assert_eq!(kind(&error), Some(io::ErrorKind::NotFound));
        assert!(names(folder.path()).is_empty());
    }

    #[test]
    fn recordings_saved_at_once_keep_files_of_their_own() {
        let folder = TempDir::new().unwrap();
        let library = folder.path().join("Recordings");
        let mut saved = at_once(|_| save_unique(&library, &recording("game.exe")).unwrap());
        saved.sort();

        let stem = "RustCapX-game.exe-2026-12-30T013300";
        let mut expected: Vec<_> = (2..=THREADS)
            .map(|number| library.join(format!("{stem}_{number}.json")))
            .collect();
        expected.push(library.join(format!("{stem}.json")));
        expected.sort();
        assert_eq!(saved, expected);
        assert_eq!(names(&library).len(), THREADS);
        for path in saved {
            assert_eq!(open(&path).unwrap().runs[0].frames.len(), 3);
        }
    }

    #[test]
    fn recordings_are_named_by_title_or_application_and_time() {
        let now = NaiveDateTime::default();
        let stem = |title: &str, application: &str, created: &str| {
            let mut session = recording(application);
            session.title = title.into();
            session.created = created.into();
            file_stem(&session, now)
        };
        assert_eq!(
            stem("My: Game", "game.exe", "2026-12-30T01:33:00.1234567"),
            "RustCapX-My_ Game-2026-12-30T013300"
        );
        assert_eq!(
            stem(" ", "game.exe", "2026-12-30 01:33:00"),
            "RustCapX-game.exe-2026-12-30T013300"
        );
        assert_eq!(
            stem("", "x", "2026-06-30T12:00:00Z"),
            stem("", "x", "2026-06-30T14:00:00+02:00")
        );
        for unusable in ["", "yesterday", "0001-01-01T00:00:00"] {
            assert_eq!(stem("", "", unusable), "RustCapX-1970-01-01T000000");
        }
    }

    #[test]
    fn any_title_becomes_a_usable_name() {
        let folder = TempDir::new().unwrap();
        let long = "長い名前".repeat(500);
        let titles = [
            "con",
            "NUL.exe",
            "COM1",
            "..",
            "..\\up",
            "a/b\\c:d*e?f\"g<h>i|j",
            "line\nbreak\u{7}",
            long.as_str(),
        ];
        for title in titles {
            let mut session = recording("game.exe");
            session.title = title.into();
            let path = save_unique(folder.path(), &session).unwrap();
            assert_eq!(path.parent(), Some(folder.path()));
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with("RustCapX-") && name.len() < 200, "{name}");
            assert_eq!(open(&path).unwrap().runs[0].frames.len(), 3);
        }
        assert_eq!(names(folder.path()).len(), titles.len());
    }

    #[cfg(windows)]
    #[test]
    fn a_path_leads_where_windows_would_go() {
        let folder = TempDir::new().unwrap();
        for name in ["what?.json", "at 12:30.json"] {
            let result = write_new(&folder.path().join(name), b"content");
            assert!(result.is_err(), "{name}");
        }
        assert!(names(folder.path()).is_empty());
        write_new(&folder.path().join("dot.json."), b"content").unwrap();
        assert_eq!(names(folder.path()), ["dot.json"]);
    }

    #[test]
    fn settings_are_replaced_as_a_whole() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("settings.json");
        replace_settings(&path, br#"{"target": 120, "runs": 3}"#).unwrap();
        replace_settings(&path, b"{}").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"{}");

        at_once(|writer| replace_settings(&path, &content(writer)).unwrap());
        let last = fs::read(&path).unwrap();
        assert!((0..THREADS).any(|writer| content(writer) == last));
        assert_eq!(names(folder.path()), ["settings.json"]);
    }

    #[test]
    fn settings_never_replace_a_recording() {
        let folder = TempDir::new().unwrap();
        let path = save_unique(folder.path(), &recording("game.exe")).unwrap();
        let original = fs::read(&path).unwrap();
        let error = replace_settings(&path, b"{}").unwrap_err();
        assert!(error.to_string().ends_with("is a recording"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[cfg(windows)]
    #[test]
    fn a_program_that_has_the_settings_open_delays_them() {
        use std::os::windows::fs::OpenOptionsExt;

        let folder = TempDir::new().unwrap();
        let path = folder.path().join("settings.json");
        replace_settings(&path, b"old").unwrap();
        let reader = File::options()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let reader = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(reader);
        });
        replace_settings(&path, b"new").unwrap();
        reader.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn folders_beyond_260_characters_work() {
        let folder = TempDir::new().unwrap();
        let mut deep = folder.path().to_owned();
        deep.extend(["a", "b", "c"].map(|name| name.repeat(100)));
        let path = save_unique(&deep, &recording("game.exe")).unwrap();
        assert_eq!(list(&deep).unwrap(), [path.as_path()]);
        assert_eq!(open(&path).unwrap().runs[0].frames.len(), 3);
        let settings = deep.join("settings.json");
        replace_settings(&settings, b"old").unwrap();
        replace_settings(&settings, b"new").unwrap();
        assert_eq!(fs::read(&settings).unwrap(), b"new");
    }

    #[test]
    fn an_empty_path_is_the_current_folder() {
        let current = fs::canonicalize(".").unwrap();
        assert_eq!(long_form(Path::new("")), current);
        assert_eq!(long_form(&current), current);
    }

    #[test]
    fn the_newest_recordings_come_first() {
        let folder = TempDir::new().unwrap();
        let create = |name: &str, day: u64| {
            let path = folder.path().join(name);
            let time = UNIX_EPOCH + Duration::from_secs(day * 86_400);
            File::create(&path).unwrap().set_modified(time).unwrap();
            path
        };
        let oldest = create("oldest.json", 20_001);
        let same = create("same-1.csv", 20_002);
        let same_later = create("same-2.csv", 20_002);
        let newest = create("newest.JSON", 20_003);
        for other in [
            "notes.txt",
            "unfinished.json.tmp",
            "FrameView_Summary.csv",
            "game-stats.csv",
        ] {
            create(other, 20_004);
        }
        let inner = folder.path().join("folder.json");
        fs::create_dir(&inner).unwrap();
        fs::write(inner.join("inner.json"), "{}").unwrap();

        let expected = [newest, same_later, same, oldest];
        assert_eq!(list(folder.path()).unwrap(), expected);
        let two = scan(folder.path(), 2, 0, 100).unwrap();
        assert_eq!(two.files, expected[..2]);
        assert_eq!(two.omitted_files, 2);
        assert!(two.folders.is_empty());
        assert!(scan(folder.path(), 2, 0, 5).is_err());

        let error = list(&folder.path().join("missing")).unwrap_err();
        assert_eq!(kind(&error), Some(io::ErrorKind::NotFound));
    }

    #[test]
    fn folders_and_files_have_independent_limits_and_only_one_level_is_listed() {
        let temp = TempDir::new().unwrap();
        let root = temp.path();
        for name in ["zebra", "Alpha", "beta.json"] {
            let folder = root.join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("nested.csv"), b"data").unwrap();
        }
        fs::write(root.join("record.CSV"), b"data").unwrap();
        fs::write(root.join("record-stats.csv"), b"summary").unwrap();
        let listed = scan(root, 1, 2, 5).unwrap();
        assert_eq!(listed.files, [root.join("record.CSV")]);
        assert_eq!(listed.folders, [root.join("Alpha"), root.join("beta.json")]);
        assert_eq!(listed.omitted_folders, 1);
        assert_eq!(listed.omitted_files, 0);
        assert!(scan(root, 1, 2, 4).is_err());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn browsing_rechecks_each_level_and_stays_inside_the_selected_root() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as symlink_dir;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir;

        let temp = TempDir::new().unwrap();
        let root = temp.path().join("root");
        let outside = temp.path().join("outside");
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(outside.join("deeper")).unwrap();
        assert!(browse(&root, &outside).is_err());
        assert!(browse(&root, &root.join("../outside")).is_err());
        let deep = (0..=MAX_BROWSE_DEPTH).fold(root.clone(), |path, _| path.join("a"));
        fs::create_dir_all(&deep).unwrap();
        assert!(browse(&root, deep.parent().unwrap()).is_ok());
        assert!(browse(&root, &deep).is_err());

        let link = root.join("link");
        if let Err(error) = symlink_dir(&outside, &link) {
            eprintln!("skipped link checks, this account cannot create links: {error}");
            return;
        }
        assert_eq!(browse(&root, &root).unwrap().folders, [root.join("a")]);
        assert!(browse(&root, &link.join("deeper")).is_err());
    }

    /// OneDrive keeps its folders as reparse points that lead nowhere else. A folder with a private
    /// tag is one too.
    #[cfg(all(windows, feature = "desktop"))]
    #[test]
    fn folders_of_a_sync_program_are_listed() {
        use std::ffi::c_void;
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn DeviceIoControl(
                device: *mut c_void,
                code: u32,
                input: *const u8,
                input_len: u32,
                output: *mut u8,
                output_len: u32,
                returned: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
        }
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const BACKUP_SEMANTICS_AND_OPEN_REPARSE_POINT: u32 = 0x0220_0000;
        const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;

        let temp = TempDir::new().unwrap();
        let captures = temp.path().join("Captures");
        fs::create_dir(&captures).unwrap();
        // A tag without the bit of a link, the length of the data, a GUID and the data.
        let mut point = 0x1A_u32.to_le_bytes().to_vec();
        point.extend(4_u16.to_le_bytes());
        point.extend([0; 2]);
        point.extend([7; 16]);
        point.extend(b"test");
        let folder = File::options()
            .access_mode(GENERIC_WRITE)
            .custom_flags(BACKUP_SEMANTICS_AND_OPEN_REPARSE_POINT)
            .open(&captures)
            .unwrap();
        let mut returned = 0;
        // SAFETY: the handle is open and the buffers outlive the call.
        let set = unsafe {
            DeviceIoControl(
                folder.as_raw_handle(),
                FSCTL_SET_REPARSE_POINT,
                point.as_ptr(),
                point.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(set, 0, "{}", io::Error::last_os_error());
        drop(folder);
        let listed = browse(temp.path(), temp.path()).map(|listing| listing.folders);
        let metadata = fs::symlink_metadata(&captures).unwrap();
        fs::remove_dir(&captures).unwrap();
        assert_eq!(listed.unwrap(), [captures]);
        // This is what every level on the way to a folder has to be.
        assert!(metadata.is_dir());
    }

    #[test]
    fn links_are_not_listed() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as symlink_file;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_file;

        let folder = TempDir::new().unwrap();
        let original = folder.path().join("original.json");
        write_new(&original, b"{}").unwrap();
        if let Err(error) = symlink_file(&original, folder.path().join("link.json")) {
            eprintln!("skipped, this account cannot create links: {error}");
            return;
        }
        assert_eq!(list(folder.path()).unwrap(), [original]);
    }

    #[test]
    fn a_saved_session_opens_under_any_name() {
        let folder = TempDir::new().unwrap();
        for name in ["run.json", "run.csv", "run", "run.2"] {
            let path = folder.path().join(name);
            save_new(&path, &recording("game.exe")).unwrap();
            assert_eq!(open(&path).unwrap().runs[0].frames.len(), 3, "{name}");
        }
    }

    #[test]
    fn recordings_open_in_the_encodings_of_the_original() {
        let folder = TempDir::new().unwrap();
        let saved = save_unique(folder.path(), &recording("game.exe")).unwrap();
        let json = fs::read_to_string(saved).unwrap();
        let json = json.trim_start_matches('\u{FEFF}');
        for (name, text) in [("a.json", json), ("b.csv", CSV), ("c", json)] {
            let marked = format!("\u{FEFF}{text}");
            let encoded: [Vec<u8>; 4] = [
                text.into(),
                marked.as_str().into(),
                marked.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                marked.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            ];
            for (index, bytes) in encoded.iter().enumerate() {
                let path = folder.path().join(format!("{index}{name}"));
                fs::write(&path, bytes).unwrap();
                let session = open(&path).unwrap();
                assert_eq!(session.runs.len(), 1, "{index}{name}");
                assert_eq!(session.runs[0].frames.len(), 3, "{index}{name}");
            }
        }
    }

    #[test]
    fn a_csv_recording_without_a_date_has_that_of_its_file() {
        let folder = TempDir::new().unwrap();
        // One day in autumn and one in winter: a zone can be equal to UTC on one of them only.
        for day in [20_000, 20_100] {
            let seconds = day * 86_400;
            let path = folder.path().join(format!("{day}.csv"));
            fs::write(&path, CSV).unwrap();
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
            drop(file);

            let imported = open(&path).unwrap();
            let created = DateTime::parse_from_rfc3339(&imported.created).unwrap();
            assert_eq!(created.timestamp(), seconds as i64);
            let saved = save_unique(folder.path(), &imported).unwrap();
            assert_eq!(open(&saved).unwrap().created, imported.created);
        }

        let mut undated = recording("game.exe");
        undated.created.clear();
        let saved = save_unique(folder.path(), &undated).unwrap();
        assert_eq!(open(&saved).unwrap().created, "");
    }

    #[test]
    fn open_says_what_is_wrong() {
        let folder = TempDir::new().unwrap();
        fs::create_dir(folder.path().join("folder.json")).unwrap();
        let files: [(&str, &[u8]); 4] = [
            ("archive.zip", b"PK"),
            ("without_extension", b"text"),
            ("empty.json", b""),
            ("only_a_mark.csv", b"\xEF\xBB\xBF"),
        ];
        for (name, content) in files {
            fs::write(folder.path().join(name), content).unwrap();
        }
        for (name, reason) in [
            ("folder.json", "not a file"),
            ("archive.zip", "only .json and .csv"),
            ("without_extension", "only .json and .csv"),
            ("empty.json", "empty"),
            ("only_a_mark.csv", "empty"),
        ] {
            let error = open(&folder.path().join(name)).unwrap_err();
            let error = format!("{error:#}");
            assert!(error.contains(name) && error.contains(reason), "{error}");
        }
        let error = open(&folder.path().join("missing.json")).unwrap_err();
        assert_eq!(kind(&error), Some(io::ErrorKind::NotFound));
    }

    #[test]
    fn too_much_input_is_an_error_not_an_early_end() {
        let read = |max_bytes| {
            let mut bytes = Vec::new();
            let mut input = Bounded::new(&b"123456"[..], max_bytes);
            input.read_to_end(&mut bytes).map(|_| bytes)
        };
        assert_eq!(read(6).unwrap(), b"123456");
        for max_bytes in [0, 1, 5] {
            let error = read(max_bytes).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        }

        let folder = TempDir::new().unwrap();
        let path = folder.path().join("large.json");
        fs::write(&path, b"{\"large\": 1}").unwrap();
        let error = read_recording(&path, 5).unwrap_err();
        assert!(error.to_string().contains("larger"), "{error}");
    }
}
