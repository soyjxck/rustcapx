//! Append-only discovery inside an explicitly selected directory. Never use a path
//! from a tool argument. A session number continues to identify the same sample.
use super::MAX_SESSIONS;
use crate::{model::Session, storage};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) const NAME: &str = "rustcapx_refresh_library";

/// A number of files and of their bytes in all.
struct Room {
    files: usize,
    bytes: u64,
}

/// What a library loads of the files that are there at the start.
const AT_START: Room = Room {
    files: MAX_SESSIONS,
    bytes: storage::MAX_RECORDING_BYTES,
};

/// What it holds together with those that arrive later. A folder that was full at the start must
/// not keep the next recording out.
const IN_ALL: Room = Room {
    files: AT_START.files + 32,
    bytes: AT_START.bytes + 256 * 1024 * 1024,
};

/// What one scan may read of files that turn out to be no recording. A folder full of them must not
/// hold up a call for minutes, and the next scan goes on behind them.
const UNUSABLE: Room = Room {
    files: 64,
    bytes: storage::MAX_RECORDING_BYTES,
};

pub(super) fn descriptor() -> Value {
    let description = format!(
        "Append the CSV and JSON captures that arrived in the folder selected at startup. Existing \
         numbers stay stable. added counts the new sessions. skipped counts files that hold no \
         capture or cannot be opened, for example because a program is still writing them. limited \
         is true if a limit kept files out: the server loads the newest {} files it finds at its \
         start, at most {} MiB, and has room for {} later ones. new_left_out counts the new files \
         among those kept out. If there are any, call this again. If that adds nothing, the server \
         has to be restarted to load them, and also to see edited files. Use \
         rustcapx_list_sessions to inspect results.",
        AT_START.files,
        AT_START.bytes >> 20,
        IN_ALL.files - AT_START.files,
    );
    json!({
        "name":NAME, "title":"Discover new recordings", "description":description,
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false}
    })
}

pub(super) struct Library {
    root: PathBuf,
    seen: HashSet<PathBuf>,
    /// The bytes of those files.
    used: u64,
    /// Files that were read and hold no recording, as they were then. One that could not be opened
    /// gets another try instead: a program may still be writing it.
    unusable: HashMap<PathBuf, Version>,
    /// Files that were there at the start and had no turn yet, None before the first scan.
    older: Option<HashSet<PathBuf>>,
}

/// Changes whenever a file is written.
type Version = (u64, Option<SystemTime>);

fn version(meta: &fs::Metadata) -> Version {
    (meta.len(), meta.modified().ok())
}

fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::*;
        if meta.file_attributes()
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0
        {
            return false;
        }
    }
    !meta.is_symlink()
}

fn check_directory(path: &Path) -> Result<()> {
    for part in path.ancestors() {
        let meta = fs::symlink_metadata(part)?;
        ensure!(
            plain(&meta) && meta.is_dir(),
            "Choose a local folder without links"
        );
    }
    Ok(())
}

/// What a file takes of the room, without opening it. Nothing if it is too large for every library:
/// that is no matter of room, and [`open`] refuses it.
fn size(path: &Path) -> u64 {
    let bytes = fs::symlink_metadata(path).map_or(0, |meta| meta.len());
    if bytes > storage::MAX_RECORDING_BYTES {
        0
    } else {
        bytes
    }
}

/// Opens what can be a recording, without following a link or downloading it from a cloud.
fn open(path: &Path) -> Result<(File, Version)> {
    let m = fs::symlink_metadata(path)?;
    ensure!(plain(&m) && m.is_file(), "Expected a regular input");
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    ensure!(
        plain(&meta) && meta.is_file() && meta.len() <= storage::MAX_RECORDING_BYTES,
        "Expected a regular input of a recording's size"
    );
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file stays open for the call and info is a writable output.
        ensure!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
                && info.nNumberOfLinks == 1,
            "Linked recording"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(meta.nlink() == 1, "Linked recording");
    }
    let version = version(&meta);
    Ok((file, version))
}

fn read(path: &Path, file: File, bytes: u64) -> Result<Session> {
    let session = storage::read_open_file(path, file, bytes)?;
    ensure!(!session.runs.is_empty(), "Empty recording");
    Ok(session)
}

impl Library {
    pub(super) fn new(root: PathBuf) -> Result<Self> {
        let root = std::path::absolute(root)?;
        #[cfg(windows)]
        ensure!(
            matches!(root.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_))),
            "Choose a local library"
        );
        check_directory(&root)?;
        Ok(Self {
            root,
            seen: HashSet::new(),
            used: 0,
            unusable: HashMap::new(),
            older: None,
        })
    }

    /// Loads the newest files of the folder at the first call and the ones that arrived since then
    /// at every other. Files that the first scan could not get to come last, and only into what is
    /// left of the room for the start.
    pub(super) fn refresh(&mut self, sessions: &mut Vec<Session>) -> Result<Value> {
        check_directory(&self.root)?;
        let before = sessions.len();
        let mut files = storage::list(&self.root)?;
        files.retain(|path| !self.seen.contains(path) && !self.is_unusable(path));
        let older = self
            .older
            .get_or_insert_with(|| files.iter().cloned().collect());
        // The sort is stable, so the new files and the older ones each stay the newest first.
        files.sort_by_key(|path| older.contains(path));

        let mut skipped = 0;
        let mut unusable = Room { files: 0, bytes: 0 };
        let mut limited = false;
        let mut new_left_out = 0;
        for path in files {
            let is_new = !older.contains(&path);
            let room = if is_new { IN_ALL } else { AT_START };
            let has_turn = self.seen.len() < room.files
                && unusable.files < UNUSABLE.files
                && unusable.bytes <= UNUSABLE.bytes;
            if !has_turn || self.used + size(&path) > room.bytes {
                limited = true;
                new_left_out += usize::from(is_new);
                continue;
            }
            // If a program is still writing this file, it arrives once it is complete.
            older.remove(&path);
            let Ok((file, version)) = open(&path) else {
                skipped += 1;
                continue;
            };
            let bytes = version.0;
            if let Ok(session) = read(&path, file, bytes) {
                self.used += bytes;
                self.seen.insert(path);
                sessions.push(session);
            } else {
                skipped += 1;
                unusable.files += 1;
                unusable.bytes += bytes;
                self.unusable.insert(path, version);
            }
        }
        Ok(json!({
            "added": sessions.len() - before,
            "sessions": sessions.len(),
            "skipped": skipped,
            "limited": limited,
            "new_left_out": new_left_out,
        }))
    }

    /// Whether a file was read in vain and has not changed since.
    fn is_unusable(&self, path: &Path) -> bool {
        let known = self.unusable.get(path);
        known.is_some_and(|known| {
            fs::symlink_metadata(path).is_ok_and(|meta| version(&meta) == *known)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const RECORDING: &[u8] =
        include_bytes!("../../../fixtures/synthetic/recordings/SyntheticShort.csv");

    /// Writes a file that is `at_s` seconds newer than one written with 0.
    fn put(folder: &Path, name: &str, bytes: &[u8], at_s: usize) {
        let path = folder.join(name);
        fs::write(&path, bytes).unwrap();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000 + at_s as u64);
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    fn holds(library: &Library, name: &str) -> bool {
        library.seen.iter().any(|path| path.ends_with(name))
    }

    #[test]
    fn a_new_recording_is_not_displaced_by_older_files() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..MAX_SESSIONS + 6 {
            put(dir.path(), &format!("old{i}.csv"), RECORDING, i);
        }
        // With this one, the first scan used to end early and the next one to go on with older files.
        put(dir.path(), "settings.json", b"{}", 1000);
        let mut library = Library::new(dir.path().to_owned()).unwrap();
        let mut list = vec![];
        library.refresh(&mut list).unwrap();
        assert_eq!(list.len(), MAX_SESSIONS);
        assert!(holds(&library, "old6.csv") && !holds(&library, "old5.csv"));

        let later = IN_ALL.files - AT_START.files;
        for i in 0..later {
            let name = format!("new{i}.csv");
            put(dir.path(), &name, RECORDING, 2000 + i);
            // The limit keeps six older files out, but no new one.
            assert_eq!(
                library.refresh(&mut list).unwrap(),
                json!({
                    "added": 1, "sessions": MAX_SESSIONS + i + 1, "skipped": 0,
                    "limited": true, "new_left_out": 0,
                })
            );
            assert!(holds(&library, &name), "{name}");
        }
        put(dir.path(), "last.csv", RECORDING, 3000);
        for _ in 0..2 {
            assert_eq!(
                library.refresh(&mut list).unwrap(),
                json!({
                    "added": 0, "sessions": IN_ALL.files, "skipped": 0,
                    "limited": true, "new_left_out": 1,
                })
            );
        }
    }

    #[test]
    fn a_recording_that_does_not_fit_is_not_skipped_as_unusable() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::new(dir.path().to_owned()).unwrap();
        let mut list = vec![];
        library.refresh(&mut list).unwrap();
        put(dir.path(), "new.csv", RECORDING, 0);
        library.used = IN_ALL.bytes;
        assert_eq!(
            library.refresh(&mut list).unwrap(),
            json!({"added": 0, "sessions": 0, "skipped": 0, "limited": true, "new_left_out": 1})
        );
        // Recordings that fill the room of the start leave that of the later ones alone.
        library.used = AT_START.bytes;
        assert_eq!(
            library.refresh(&mut list).unwrap(),
            json!({"added": 1, "sessions": 1, "skipped": 0, "limited": false, "new_left_out": 0})
        );
    }

    #[test]
    fn a_file_that_is_no_recording_takes_no_room_and_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "good.csv", RECORDING, 0);
        put(dir.path(), "log.csv", &[b'x'; 5000], 1);
        let mut library = Library::new(dir.path().to_owned()).unwrap();
        let mut list = vec![];
        // Enough for the newer one or for the other.
        library.used = AT_START.bytes - 5000;
        assert_eq!(
            library.refresh(&mut list).unwrap(),
            json!({"added": 1, "sessions": 1, "skipped": 1, "limited": false, "new_left_out": 0})
        );
        assert_eq!(library.used, AT_START.bytes - 5000 + RECORDING.len() as u64);
        assert_eq!(library.refresh(&mut list).unwrap()["skipped"], 0);
        // Another version of it gets another try.
        put(dir.path(), "log.csv", RECORDING, 2);
        assert_eq!(library.refresh(&mut list).unwrap()["added"], 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_recording_that_was_being_written_at_the_start_arrives_once_it_is_complete() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        for i in 0..MAX_SESSIONS {
            put(dir.path(), &format!("old{i}.csv"), RECORDING, i);
        }
        let (begin, end) = RECORDING.split_at(RECORDING.len() / 2);
        let mut live = File::create(dir.path().join("live.csv")).unwrap();
        live.write_all(begin).unwrap();
        let mut library = Library::new(dir.path().to_owned()).unwrap();
        let mut list = vec![];
        for _ in 0..2 {
            assert_eq!(library.refresh(&mut list).unwrap()["skipped"], 1);
            assert_eq!(list.len(), MAX_SESSIONS);
        }
        live.write_all(end).unwrap();
        drop(live);
        assert_eq!(library.refresh(&mut list).unwrap()["added"], 1);
        assert!(holds(&library, "live.csv"));
    }

    #[test]
    fn bad_files_do_not_starve_later_recordings_or_count_live_runs_as_files() {
        let dir = tempfile::tempdir().unwrap();
        let bytes =
            include_bytes!("../../../fixtures/synthetic/recordings/SyntheticPresentMon.csv");
        let valid = dir.path().join("valid.csv");
        fs::write(&valid, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&valid)
            .unwrap()
            .set_modified(
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000),
            )
            .unwrap();
        for i in 0..MAX_SESSIONS {
            fs::write(dir.path().join(format!("bad{i}.json")), b"{}").unwrap();
        }
        let mut library = Library::new(dir.path().to_owned()).unwrap();
        let mut list = vec![storage::open(&valid).unwrap(); MAX_SESSIONS];
        let first = library.refresh(&mut list).unwrap();
        assert_eq!(first["limited"], true);
        assert_eq!(first["skipped"], MAX_SESSIONS);
        assert_eq!(library.refresh(&mut list).unwrap()["added"], 1);
    }
    #[test]
    fn refresh_preserves_ids_and_skips_unrelated_files_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first.csv");
        let bytes =
            include_bytes!("../../../fixtures/synthetic/recordings/SyntheticPresentMon.csv");
        fs::write(&path, bytes).unwrap();
        fs::write(dir.path().join("notes.json"), b"{}").unwrap();
        fs::create_dir(dir.path().join("private")).unwrap();
        fs::write(dir.path().join("private/second.csv"), bytes).unwrap();
        let mut seen = Library::new(dir.path().to_owned()).unwrap();
        let mut list = vec![];
        assert_eq!(seen.refresh(&mut list).unwrap()["added"], 1);
        let original = list[0].clone();
        fs::write(path, b"edited").unwrap();
        let new_path = dir.path().join("next.csv");
        fs::write(&new_path, bytes).unwrap();
        fs::hard_link(&new_path, dir.path().join("other.csv")).unwrap();
        assert_eq!(seen.refresh(&mut list).unwrap()["added"], 0);
        fs::write(dir.path().join("third.csv"), bytes).unwrap();
        assert_eq!(seen.refresh(&mut list).unwrap()["added"], 1);
        assert_eq!(list[0], original);
        assert_eq!(list.len(), 2);
    }
}
