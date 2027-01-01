//! Append-only discovery inside an explicitly selected directory. Never use a path
//! from a tool argument. A session number continues to identify the same sample.
use super::MAX_SESSIONS;
use crate::{model::Session, storage};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub(super) const NAME: &str = "rustcapx_refresh_library";

pub(super) fn descriptor() -> Value {
    json!({
        "name":NAME, "title":"Discover new recordings",
        "description":"Append new CSV and JSON captures from the folder selected at startup. \
            Existing numbers stay stable. Restart the server to see edited files. \
            Use rustcapx_list_sessions to inspect results.",
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false}
    })
}

pub(super) struct Library {
    root: PathBuf,
    seen: HashSet<PathBuf>,
    remaining: u64,
    // Resume an incomplete scan, including when the first page contains only invalid files.
    next: Option<PathBuf>,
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

fn recording(path: &Path, budget: &mut u64) -> Result<Session> {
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
        plain(&meta) && meta.is_file() && meta.len() <= *budget,
        "File outside library budget"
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
    *budget -= meta.len();
    let session = storage::read_open_file(path, file, meta.len())?;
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
            next: None,
            seen: HashSet::new(),
            remaining: storage::MAX_RECORDING_BYTES,
        })
    }

    pub(super) fn refresh(&mut self, sessions: &mut Vec<Session>) -> Result<Value> {
        check_directory(&self.root)?;
        let before = sessions.len();
        let mut skipped = 0;
        let mut attempted = 0;
        let mut limited = false;
        let mut budget = self.remaining;
        let files = storage::list(&self.root)?;
        let offset = self
            .next
            .take()
            .and_then(|cursor| files.iter().position(|f| *f == cursor))
            .unwrap_or_default();
        for path in files.into_iter().skip(offset) {
            if self.seen.contains(&path) {
                continue;
            }
            if self.seen.len() >= MAX_SESSIONS || attempted >= MAX_SESSIONS || budget == 0 {
                self.next = Some(path);
                limited = true;
                break;
            }
            attempted += 1;
            let start = budget;
            if let Ok(session) = recording(&path, &mut budget) {
                self.remaining -= start - budget;
                self.seen.insert(path);
                sessions.push(session);
            } else {
                skipped += 1;
            }
        }
        Ok(
            json!({"added":sessions.len()-before,"sessions":sessions.len(),"skipped":skipped,"limited":limited}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
