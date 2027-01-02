//! The caller verifies the project signature on the complete ZIP and any
//! Authenticode signatures. Keep each move tied to the verified manifest.

use super::feed::triplet;
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::TempDir;

const INFO: &str = "BUILD-INFO.txt";
const SUMS: &str = "SHA256SUMS.txt";
const DESKTOP: &str = "rustcapx.exe";
const MAX_SIZE: u64 = 256 * 1024 * 1024;
// Folders beside the desktop, each followed by six random characters.
const STAGE: &str = ".rustcapx-update-";
const BACKUP: &str = "RustCapX-backup-";
const LOCK: &str = "lock";
const STAGE_MARKER: &[u8] = b"RustCapX temporary update v1";

// Same ordinal order as verify_package.py, with the manifest inserted just
// before the running executable. No name ever comes from the downloaded text.
const FILES: [&str; 15] = [
    INFO,
    "Cargo.lock",
    "DEPENDENCIES.tsv",
    "DEVELOPER_KIT.md",
    "LICENSE",
    "PACKAGING.md",
    "README.md",
    "RUST-STD-COPYRIGHT.html",
    "SOURCE_BUNDLE.md",
    "THIRD-PARTY-LICENSES.txt",
    "WINDOWS_VALIDATION.md",
    "rustcapx-cli.exe",
    "rustcapx-mcp.exe",
    SUMS,
    DESKTOP,
];

type Hashes = BTreeMap<&'static str, String>;

/// The folder for one update. Its lock ends with the process, even a killed one.
pub(super) struct Stage {
    // Dropped first. An open file would keep the folder from being deleted.
    _lock: File,
    folder: TempDir,
}

impl Stage {
    pub(super) fn new(root: &Path) -> Result<Self> {
        Self::create(root).context("RustCapX needs a writable program folder.")
    }

    fn create(root: &Path) -> io::Result<Self> {
        let folder = tempfile::Builder::new().prefix(STAGE).tempdir_in(root)?;
        let mut lock = File::create_new(folder.path().join(LOCK))?;
        lock.lock()?;
        io::Write::write_all(&mut lock, STAGE_MARKER)?;
        Ok(Self {
            _lock: lock,
            folder,
        })
    }

    pub(super) fn path(&self) -> &Path {
        self.folder.path()
    }
}

pub(super) struct Prepared {
    work: Stage,
    root: PathBuf,
    old: Hashes,
    new: Hashes,
}

fn directory(path: &Path) -> Result<()> {
    let parts: Vec<_> = path.ancestors().collect();
    for part in parts.into_iter().rev() {
        let meta = fs::symlink_metadata(part)?;
        ensure!(
            meta.is_dir() && local::plain(&meta),
            "Update folders must be local, without links or junctions."
        );
    }
    Ok(())
}

fn location(current: &Path) -> Result<&Path> {
    ensure!(
        current.is_absolute()
            && current
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case(DESKTOP))
            && !current
                .components()
                .any(|c| c == std::path::Component::ParentDir),
        "Updates need the installed rustcapx.exe from a complete portable package."
    );
    local::drive(current)?;
    current.parent().context("Missing portable folder.")
}

fn open(path: &Path) -> Result<(File, u64)> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && local::plain(&meta),
        "Expected a regular local file."
    );
    let file = local::read(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && local::plain(&meta) && local::unique(&file)?,
        "The updater cannot replace linked files."
    );
    ensure!((1..MAX_SIZE).contains(&meta.len()), "Unexpected file size.");
    Ok((file, meta.len()))
}

fn text(path: &Path) -> Result<String> {
    let (file, len) = open(path)?;
    ensure!(len <= 64 * 1024, "Oversized update metadata.");
    let mut data = String::new();
    file.take(len + 1).read_to_string(&mut data)?;
    ensure!(
        data.len() as u64 == len,
        "Update metadata changed while reading."
    );
    Ok(data)
}

// "unsigned" in BUILD-INFO refers only to Windows Authenticode. Both package
// types require the separate project signature on the release ZIP.
fn metadata(info: &str, version: &str) -> Result<Option<String>> {
    let mut lines = info.lines();
    let header = lines.next().context("Missing RustCapX version.")?;
    ensure!(
        !lines.any(|line| line.starts_with("RustCapX ")),
        "Duplicate portable package header."
    );
    let field = |name: &str| {
        let mut entries = info.lines().filter(|line| {
            line.split_once(':')
                .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        });
        let value = entries.next()?.strip_prefix(name)?.strip_prefix(": ")?;
        entries.next().is_none().then_some(value)
    };
    ensure!(
        matches!(
            field("Target"),
            Some(
                "x86_64-pc-windows-msvc, release profile, static C runtime"
                    | "x86_64-pc-windows-gnullvm, release profile, Windows UCRT"
            )
        ),
        "Expected a Windows x64 portable package."
    );
    match field("Authenticode publisher") {
        Some("none") if header == format!("RustCapX {version}, unsigned preview") => Ok(None),
        Some(id)
            if header == format!("RustCapX {version}, signed preview")
                && id.len() == 40
                && id.bytes().all(|c| c.is_ascii_hexdigit()) =>
        {
            Ok(Some(id.to_ascii_uppercase()))
        }
        _ => bail!(
            "Expected RustCapX {version} with matching portable package and publisher details."
        ),
    }
}

fn hash(file: &File, len: u64) -> Result<String> {
    let mut reader = file.take(len + 1);
    let mut digest = Sha256::new();
    let mut buffer = [0; 32 * 1024];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    ensure!(reader.limit() == 1, "File changed while reading.");
    Ok(format!("{:x}", digest.finalize()))
}

fn inspect(folder: &Path, version: &str, full: bool) -> Result<(Hashes, Option<String>)> {
    directory(folder)?;
    let sums = text(&folder.join(SUMS)).context("Missing or unreadable portable checksums.")?;
    let mut total = sums.len() as u64;
    let mut lines = sums.lines();
    let mut hashes = Hashes::new();
    let mut publisher = None;
    hashes.insert(SUMS, format!("{:x}", Sha256::digest(sums.as_bytes())));
    for name in FILES.into_iter().filter(|&name| name != SUMS) {
        let (expected, entry) = lines
            .next()
            .and_then(|l| l.split_once("  "))
            .context("Incomplete portable checksum list.")?;
        ensure!(
            entry == name
                && expected.len() == 64
                && expected.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid checksum entry for {name}."
        );
        let path = folder.join(name);
        if name == INFO {
            let info = text(&path).context("Missing or unreadable BUILD-INFO.txt.")?;
            publisher = metadata(&info, version)?;
            ensure!(
                format!("{:x}", Sha256::digest(info.as_bytes())) == expected,
                "BUILD-INFO.txt has changed."
            );
            total += info.len() as u64;
        } else {
            let (file, len) =
                open(&path).with_context(|| format!("Check the portable file {name}."))?;
            total += len;
            ensure!(total < MAX_SIZE, "The portable package is too large.");
            if full {
                ensure!(
                    hash(&file, len)? == expected,
                    "The portable file {name} has changed."
                );
            }
        }
        hashes.insert(name, expected.to_owned());
    }
    ensure!(
        lines.next().is_none(),
        "Unexpected entries in SHA256SUMS.txt."
    );
    Ok((hashes, publisher))
}

/// Cheap preflight for the settings page. No program or license bodies are hashed.
pub(super) fn eligible(current: &Path) -> Result<()> {
    inspect(location(current)?, env!("CARGO_PKG_VERSION"), false).map(|_| ())
}

impl Prepared {
    pub(super) fn new(work: Stage, current: &Path, version: &str) -> Result<Self> {
        let root = location(current)?.to_owned();
        ensure!(
            work.path().parent() == Some(&root),
            "Stage the update inside the portable folder."
        );
        let installed = env!("CARGO_PKG_VERSION");
        ensure!(
            triplet(version).context("Invalid update version.")?
                > triplet(installed).context("Invalid installed version.")?,
            "Updates require a newer RustCapX version."
        );
        let (old, old_publisher) = inspect(&root, installed, true)?;
        let next = work.path().join("next");
        let (new, new_publisher) = inspect(&next, version, true)?;
        ensure!(
            old_publisher.is_none() || old_publisher == new_publisher,
            "The update must retain the installed Authenticode publisher."
        );
        only_package_files(&next)?;
        Ok(Self {
            work,
            root,
            old,
            new,
        })
    }

    pub(super) fn verified_manifest(&self) -> String {
        self.new[SUMS].clone()
    }

    pub(super) fn install(self) -> Result<()> {
        self.install_with(local::rename)
    }

    fn install_with(self, mut rename: impl FnMut(&Path, &Path) -> io::Result<()>) -> Result<()> {
        let next = self.work.path().join("next");
        // Check everything before the first rename. The user may have kept the
        // desktop open for hours after approving the staged package.
        let _installed = confirm(&self.root, &self.old)?;
        let _staged = confirm(&next, &self.new)?;
        only_package_files(&next)?;
        let backup = tempfile::Builder::new()
            .prefix(BACKUP)
            .tempdir_in(&self.root)
            .context("Cannot create a backup in the portable folder.")?
            .keep();
        let mut undo = Vec::with_capacity(FILES.len() * 2);
        if let Err(error) = self.swap(&next, &backup, &mut rename, &mut undo) {
            let mut failures = Vec::new();
            for (original, moved, digest) in undo.into_iter().rev() {
                // Never roll back over a new file or move a changed file into
                // the disposable stage. Leave unrestored originals in the backup.
                let mut restore = || -> Result<()> {
                    directory(moved.parent().context("Missing update folder")?)?;
                    directory(original.parent().context("Missing update folder")?)?;
                    let _guard = matches_hash(&moved, digest)?;
                    rename(&moved, &original)?;
                    Ok(())
                };
                if let Err(why) = restore() {
                    failures.push(format!("{} ({why:#})", original.display()));
                }
            }
            if failures.is_empty() {
                let _ = fs::remove_dir(&backup); // empty again
                bail!(
                    "{error:#}. Original files restored. Close other RustCapX programs and try again."
                );
            }
            bail!(
                "{error:#}. Rollback incomplete for {}. Keep the backup at {} for recovery.",
                failures.join(", "),
                backup.display()
            );
        }
        Ok(())
    }

    fn swap<'a>(
        &'a self,
        next: &Path,
        backup: &Path,
        rename: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
        undo: &mut Vec<(PathBuf, PathBuf, &'a str)>,
    ) -> Result<()> {
        for name in FILES {
            for (from, to, expected) in [
                (self.root.as_path(), backup, &self.old[name]),
                (next, self.root.as_path(), &self.new[name]),
            ] {
                let src = from.join(name);
                let dst = to.join(name);
                rename(&src, &dst).with_context(|| format!("Could not replace {name}"))?;
                undo.push((src, dst, expected.as_str()));
            }
        }
        // Windows handles exclude writes but allow renames. Check the final
        // names again before the caller may offer to restart this executable.
        confirm(&self.root, &self.new)?;
        confirm(backup, &self.old)?;
        Ok(())
    }
}

/// Folders named with the prefix and the six random characters of tempfile.
fn update_folders(root: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let id = name.to_str().and_then(|name| name.strip_prefix(prefix));
            id.is_some_and(|id| id.len() == 6 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
                && entry
                    .metadata()
                    .is_ok_and(|meta| meta.is_dir() && local::plain(&meta))
        })
        .map(|entry| entry.path())
        .collect()
}

/// Delete what a killed RustCapX had staged. One that still runs holds the lock.
pub(super) fn remove_abandoned(root: &Path) {
    for folder in update_folders(root, STAGE) {
        // A matching folder name alone proves nothing. Leave old unmarked
        // folders, unreadable files and locks owned by another process alone.
        let Ok(mut lock) = local::read(&folder.join(LOCK)) else {
            continue;
        };
        let mut marker = [0; STAGE_MARKER.len()];
        if lock.try_lock().is_err()
            || !lock.metadata().is_ok_and(|m| {
                m.is_file() && local::plain(&m) && m.len() == STAGE_MARKER.len() as u64
            })
            || !local::unique(&lock).unwrap_or(false)
            || lock.read_exact(&mut marker).is_err()
            || marker != STAGE_MARKER
        {
            continue;
        }
        // Keep exclusive ownership during removal. On Windows local::read
        // allows deletion but prevents another writer from replacing the marker.
        let _ = fs::remove_dir_all(folder);
    }
}

/// A complete package that an update replaced.
pub(super) struct Backup {
    folder: PathBuf,
    built: SystemTime,
    pub(super) bytes: u64,
}

impl Backup {
    /// A folder that lacks a file may belong to a failed rollback or to an update
    /// in progress. One with other files is used by someone.
    fn complete(folder: PathBuf) -> Option<Self> {
        only_package_files(&folder).ok()?;
        let meta = |name: &str| fs::metadata(folder.join(name)).ok();
        let files = FILES.into_iter().map(meta).collect::<Option<Vec<_>>>()?;
        Some(Self {
            // Unlike the time of the folder, this one survives copying the app.
            built: meta(DESKTOP)?.modified().ok()?,
            bytes: files.iter().map(fs::Metadata::len).sum(),
            folder,
        })
    }
}

/// Every backup except the newest.
pub(super) fn older_backups(root: &Path) -> Vec<Backup> {
    let folders = update_folders(root, BACKUP).into_iter();
    let mut backups: Vec<_> = folders.filter_map(Backup::complete).collect();
    backups.sort_by_key(|backup| Reverse(backup.built));
    backups.into_iter().skip(1).collect()
}

/// Delete backups through a staging folder. What is still in use there, such as a
/// program that was running during the update, goes at a later start.
pub(super) fn delete_backups(root: &Path, backups: &[Backup]) -> Result<()> {
    let stage = Stage::new(root)?;
    for (index, Backup { folder, .. }) in backups.iter().enumerate() {
        local::rename(folder, &stage.path().join(index.to_string()))
            .with_context(|| format!("Could not delete {}", folder.display()))?;
    }
    Ok(())
}

fn only_package_files(next: &Path) -> Result<()> {
    for entry in fs::read_dir(next)? {
        let name = entry?.file_name();
        ensure!(
            FILES.iter().any(|&allowed| name == allowed),
            "Unexpected staged file."
        );
    }
    Ok(())
}

fn matches_hash(path: &Path, expected: &str) -> Result<File> {
    let (file, len) = open(path)?;
    ensure!(
        hash(&file, len)? == expected,
        "File changed since update preparation."
    );
    Ok(file)
}

// Keep the checked handles open through commit or rollback to exclude writers.
fn confirm(root: &Path, expected: &Hashes) -> Result<Vec<File>> {
    directory(root)?;
    FILES
        .iter()
        .map(|&name| {
            matches_hash(&root.join(name), &expected[name]).with_context(|| {
                format!("Cannot update {name}. Check the portable folder and try again.")
            })
        })
        .collect()
}

#[cfg(windows)]
mod local {
    use anyhow::{Result, bail, ensure};
    use std::{
        fs::{File, Metadata, OpenOptions},
        io,
        os::windows::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        path::{Component, Path, Prefix},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, GetDriveTypeW,
        GetFileInformationByHandle, MoveFileExW,
    };

    pub(super) fn drive(path: &Path) -> Result<()> {
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            bail!("Updates need a local drive.");
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            bail!("Updates need a local drive.");
        };
        let root = [letter, b':', b'\\', 0].map(u16::from);
        // SAFETY: root is a NUL-terminated drive root, live throughout the call.
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        ensure!(matches!(kind, 2 | 3 | 6), "Updates need a local drive.");
        Ok(())
    }

    pub(super) fn plain(meta: &Metadata) -> bool {
        meta.file_attributes()
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            == 0
    }

    pub(super) fn read(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(path)
    }

    pub(super) fn unique(file: &File) -> io::Result<bool> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file stays open and the typed output lives through the call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.nNumberOfLinks == 1)
    }

    /// Unlike fs::rename, omit MOVEFILE_REPLACE_EXISTING. Nothing may replace a
    /// new destination or copy across volumes, including while rolling back.
    pub(super) fn rename(source: &Path, destination: &Path) -> io::Result<()> {
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>()
        };
        let from = wide(source);
        let to = wide(destination);
        // SAFETY: both slices are NUL-terminated and live through the call.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

// Keep the offline package tests runnable on Unix as well.
#[cfg(unix)]
mod local {
    use std::{
        fs::{self, File, Metadata},
        io,
        os::unix::fs::MetadataExt,
        path::Path,
    };

    pub(super) fn drive(_: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    pub(super) fn plain(meta: &Metadata) -> bool {
        !meta.is_symlink()
    }

    pub(super) fn read(path: &Path) -> io::Result<File> {
        File::open(path)
    }

    pub(super) fn unique(file: &File) -> io::Result<bool> {
        Ok(file.metadata()?.nlink() == 1)
    }

    pub(super) fn rename(source: &Path, destination: &Path) -> io::Result<()> {
        match fs::symlink_metadata(destination) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::rename(source, destination),
            Err(e) => Err(e),
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{
        Desktop, Page,
        settings::Profile,
        updates::{Action, Mode, State, Updates, feed::Release},
    };
    use std::time::{Duration, Instant, UNIX_EPOCH};

    const OLD: &str = env!("CARGO_PKG_VERSION");
    const NEW: &str = "8.9.10";
    const MSVC: &str = "x86_64-pc-windows-msvc, release profile, static C runtime";
    const UCRT: &str = "x86_64-pc-windows-gnullvm, release profile, Windows UCRT";
    const PUBLISHER: &str = "0123456789ABCDEF0123456789ABCDEF01234567";

    // These text fixtures never contain executable code or need an actual signature.
    fn package(folder: &Path, version: &str, target: &str, publisher: Option<&str>) {
        let mut lines = Vec::new();
        for name in FILES.into_iter().filter(|&n| n != SUMS) {
            let bytes = if name == INFO {
                let kind = if publisher.is_some() {
                    "signed"
                } else {
                    "unsigned"
                };
                format!(
                    "RustCapX {version}, {kind} preview\nTarget: {target}\nAuthenticode publisher: {}\n",
                    publisher.unwrap_or("none")
                )
            } else {
                format!("{version} {name}")
            };
            let hash = Sha256::digest(bytes.as_bytes());
            fs::write(folder.join(name), bytes).unwrap();
            lines.push(format!("{hash:x}  {name}\n"));
        }
        lines.sort_by(|a, b| a[66..].cmp(&b[66..]));
        fs::write(folder.join(SUMS), lines.concat()).unwrap();
    }

    fn example() -> (TempDir, Stage, PathBuf) {
        example_with(None, None)
    }

    fn example_with(installed: Option<&str>, update: Option<&str>) -> (TempDir, Stage, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let current = root.path().join(DESKTOP);
        package(root.path(), OLD, MSVC, installed);
        let work = Stage::new(root.path()).unwrap();
        let next = work.path().join("next");
        fs::create_dir(&next).unwrap();
        package(&next, NEW, UCRT, update);
        (root, work, current)
    }

    fn backup(root: &Path) -> PathBuf {
        fs::read_dir(root)
            .unwrap()
            .flatten()
            .find(|d| {
                d.file_name()
                    .to_string_lossy()
                    .starts_with("RustCapX-backup-")
            })
            .unwrap()
            .path()
    }

    /// A desktop that installs a verified update when it closes.
    fn waiting() -> (TempDir, Desktop) {
        let (root, work, current) = example();
        let ready = Prepared::new(work, &current, NEW).unwrap();
        let mut app = Desktop::default();
        app.updates.executable = Some(current);
        app.updates.state = State::Ready(NEW.into(), Box::new(ready));
        app.prefs.updates = Mode::OnExit;
        app.prefs.recordings = root.path().join("Recordings");
        (root, app)
    }

    fn finish(app: &mut Desktop) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !app.tick(false) {
            assert!(Instant::now() < deadline, "RustCapX stays open");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn updates_just_the_package_and_keeps_a_recoverable_old_copy() {
        let (root, work, current) = example();
        let data = root.path().join("RustCapX-Data");
        fs::create_dir(&data).unwrap();
        let prefs = data.join("preferences.json");
        let extra = root.path().join("user.txt");
        for file in [&prefs, &extra] {
            fs::write(file, b"unchanged").unwrap();
        }
        eligible(&current).unwrap();
        let receipt = Sha256::digest(fs::read(work.path().join("next").join(SUMS)).unwrap());
        let ready = Prepared::new(work, &current, NEW).unwrap();
        assert_eq!(ready.verified_manifest(), format!("{receipt:x}"));
        ready.install().unwrap();
        inspect(root.path(), NEW, true).unwrap();
        let previous = backup(root.path());
        inspect(&previous, OLD, true).unwrap();
        assert_eq!(fs::read_dir(previous).unwrap().count(), FILES.len());
        for file in [prefs, extra] {
            assert_eq!(fs::read(file).unwrap(), b"unchanged");
        }
    }

    #[test]
    fn install_on_exit_holds_close_until_the_package_swap_succeeds() {
        for changed in [false, true] {
            let (root, work, current) = example();
            let staged = work.path().join("next").join("README.md");
            let ready = Prepared::new(work, &current, NEW).unwrap();
            if changed {
                fs::write(staged, "changed after verification").unwrap();
            }
            let mut app = Desktop::default();
            app.updates.executable = Some(current);
            app.updates.state = State::Ready(NEW.into(), Box::new(ready));
            app.prefs.updates = Mode::Notify;
            assert!(!app.drive_updates(true));
            app.prefs.updates = Mode::OnExit;
            assert!(!app.drive_updates(false));
            app.records[0].unsaved = true;
            assert!(!app.drive_updates(true));
            assert!(matches!(app.updates.state, State::Ready(..)));

            app.records[0].unsaved = false;
            assert!(app.drive_updates(true));
            assert!(app.updates.installing() && !app.allow_close);
            let deadline = Instant::now() + Duration::from_secs(10);
            while app.updates.installing() {
                assert!(Instant::now() < deadline, "Install worker did not finish");
                std::thread::sleep(Duration::from_millis(5));
                // A second close, even on the failure tick, must not hide an error.
                assert!(app.drive_updates(true));
            }
            if changed {
                assert!(!app.allow_close);
                assert_eq!(app.page, Page::Settings);
                assert!(app.notice.as_ref().is_some_and(|n| n.error));
                inspect(root.path(), OLD, true).unwrap();
            } else {
                assert!(app.allow_close);
                inspect(root.path(), NEW, true).unwrap();
                inspect(&backup(root.path()), OLD, true).unwrap();
            }
        }
    }

    #[test]
    fn a_waiting_update_goes_first_whatever_else_was_open() {
        type Enter = fn(&mut Desktop);
        let states: [(&str, Enter); 4] = [
            ("finished prompt", |app| app.confirm_close = true),
            ("replay", |app| app.replay_open_run(None).unwrap()),
            ("library scan", |app| app.refresh_library()),
            ("export dialog", |app| app.start_export()),
        ];
        for (name, enter) in states {
            let (root, mut app) = waiting();
            enter(&mut app);
            assert!(!app.tick(true) && app.updates.installing(), "{name}");
            finish(&mut app);
            inspect(root.path(), NEW, true).unwrap();

            let mut app = Desktop::default();
            app.prefs.recordings = root.path().join("Recordings");
            enter(&mut app);
            assert!(app.tick(true), "{name} without an update");
        }
        // An open question comes first.
        let (root, mut app) = waiting();
        app.records[0].unsaved = true;
        for _ in 0..2 {
            assert!(!app.tick(true) && app.confirm_close && !app.updates.installing());
        }
        inspect(root.path(), OLD, true).unwrap();
    }

    #[test]
    fn an_update_waits_for_the_last_settings_change_before_closing_or_restarting() {
        for restart in [false, true] {
            let (root, mut app) = waiting();
            app.profile = Profile::portable(&root.path().join(DESKTOP));
            app.prefs = app.profile.load().unwrap();
            app.prefs.updates = Mode::OnExit;
            app.prefs.duration_s = 60;
            let file = app.profile.file.clone();
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "broken").unwrap();
            let install = |app: &mut Desktop| {
                if restart {
                    app.request_update(Action::Install { restart: true });
                } else {
                    assert!(!app.tick(true));
                }
            };
            install(&mut app);
            assert!(matches!(app.updates.state, State::Ready(..)));
            assert!(!app.updates.installing() && !app.allow_close);
            assert_eq!(app.confirm_close, !restart);
            assert!(app.profile.behind());
            assert!(app.notice.as_ref().is_some_and(|n| n.error));
            assert_eq!(fs::read_to_string(&file).unwrap(), "broken");

            fs::remove_file(&file).unwrap();
            app.prefs.duration_s = 61;
            install(&mut app);
            assert!(app.updates.installing());
            assert_eq!(app.profile.load().unwrap().duration_s, 61);
            // Drop joins the installer without polling the request to relaunch.
            drop(app);
            inspect(root.path(), NEW, true).unwrap();
        }
    }

    #[test]
    fn a_desktop_with_administrator_rights_never_downloads_an_update() {
        let (root, _work, current) = example();
        let mut updates = Updates::default();
        for (elevated, action) in [(true, None), (false, Some(Action::Download))] {
            updates.locate(Some(current.clone()), elevated);
            updates.state = State::Idle;
            assert!(updates.can_start(Action::Check));
            updates.state = State::Available(Release {
                version: NEW.into(),
                tag: format!("v{NEW}"),
                size: 10,
                sha256: "aa".repeat(32),
                authenticode: false,
            });
            assert!(updates.automatic(Mode::OnExit, Instant::now(), false) == action);
            assert_eq!(updates.can_start(Action::Download), action.is_some());
            assert_eq!(updates.elevated, elevated);
        }
        // Without the complete package a normal start would not help.
        fs::remove_file(root.path().join("LICENSE")).unwrap();
        updates.locate(Some(current), true);
        assert!(!updates.elevated && updates.executable.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn the_form_of_the_started_path_does_not_matter() {
        for form in ["RustCapX.exe", "RUSTCAPX.EXE"] {
            let (root, work, _) = example();
            let current = root.path().join(form);
            eligible(&current).unwrap();
            let ready = Prepared::new(work, &current, NEW).unwrap();
            ready.install().unwrap();
            inspect(root.path(), NEW, true).unwrap();
        }
        // A launcher may pass the long form, which the scripts refuse.
        let (_root, _work, current) = example();
        let mut updates = Updates::default();
        updates.locate(Some(format!(r"\\?\{}", current.display()).into()), false);
        assert_eq!(updates.executable, Some(current));
    }

    #[test]
    fn only_the_staged_package_of_a_killed_app_is_deleted() {
        let (root, work, current) = example();
        let running = Prepared::new(work, &current, NEW).unwrap();
        let Stage { _lock, folder } = Stage::new(root.path()).unwrap();
        fs::write(folder.path().join("payload.zip"), b"partial").unwrap();
        drop(_lock); // all that Windows does for a killed process
        let killed = folder.keep();
        let earlier = root.path().join(".rustcapx-update-Ab12Cd"); // without a lock
        let other = root.path().join(".rustcapx-update-notes");
        let unrelated = root.path().join(".rustcapx-update-A23456");
        let unreadable = root.path().join(".rustcapx-update-Y23456");
        for folder in [&earlier, &other, &unrelated, &unreadable] {
            fs::create_dir(folder).unwrap();
        }
        fs::write(earlier.join("notes"), b"keep").unwrap();
        fs::write(unrelated.join(LOCK), b"not an update").unwrap();
        fs::create_dir(unreadable.join(LOCK)).unwrap();
        let mut updates = Updates::default();
        updates.locate(Some(current), false);
        assert!(!killed.exists() && other.is_dir());
        assert_eq!(fs::read(earlier.join("notes")).unwrap(), b"keep");
        assert!(unrelated.join(LOCK).is_file() && unreadable.join(LOCK).is_dir());
        running.install().unwrap();
        inspect(root.path(), NEW, true).unwrap();
    }

    fn old_backup(root: &Path, version: &str, day: u64) -> PathBuf {
        let folder = tempfile::Builder::new().prefix(BACKUP).tempdir_in(root);
        let folder = folder.unwrap().keep();
        package(&folder, version, MSVC, None);
        let desktop = File::options().write(true).open(folder.join(DESKTOP));
        let time = UNIX_EPOCH + Duration::from_secs(day * 86_400);
        desktop.unwrap().set_modified(time).unwrap();
        folder
    }

    #[test]
    fn the_newest_complete_backup_and_personal_files_survive() {
        let (root, ..) = example();
        let root = root.path();
        assert!(older_backups(root).is_empty());
        let [first, newest, second] =
            [1, 3, 2].map(|day| old_backup(root, &format!("0.{day}.0"), day));
        // What a failed rollback or a running update leaves, and a folder that someone uses.
        let partial = old_backup(root, "0.4.0", 4);
        fs::remove_file(partial.join("LICENSE")).unwrap();
        let personal = old_backup(root, "0.1.0", 0);
        fs::write(personal.join("notes.txt"), b"mine").unwrap();

        let older = older_backups(root);
        let sizes = [&first, &second].map(|folder| {
            let files = fs::read_dir(folder).unwrap();
            files
                .map(|f| f.unwrap().metadata().unwrap().len())
                .sum::<u64>()
        });
        assert_eq!(older.len(), 2);
        assert_eq!(
            older.iter().map(|b| b.bytes).sum::<u64>(),
            sizes.iter().sum::<u64>()
        );
        delete_backups(root, &older).unwrap();
        assert!(!first.exists() && !second.exists());
        inspect(&newest, "0.3.0", true).unwrap();
        assert_eq!(fs::read_dir(partial).unwrap().count(), FILES.len() - 1);
        assert_eq!(fs::read_dir(personal).unwrap().count(), FILES.len() + 1);
        assert!(older_backups(root).is_empty());
        inspect(root, OLD, true).unwrap();
        assert!(update_folders(root, STAGE).is_empty());
    }

    #[test]
    fn permits_adding_authenticode_and_requires_a_matching_publisher_afterwards() {
        for installed in [None, Some(PUBLISHER)] {
            let (root, work, current) = example_with(installed, Some(PUBLISHER));
            eligible(&current).unwrap();
            Prepared::new(work, &current, NEW)
                .unwrap()
                .install()
                .unwrap();
            let (_, publisher) = inspect(root.path(), NEW, true).unwrap();
            assert_eq!(publisher.as_deref(), Some(PUBLISHER));
            let (_, old) = inspect(&backup(root.path()), OLD, true).unwrap();
            assert_eq!(old.as_deref(), installed);
        }
    }

    #[test]
    fn rejects_removed_or_changed_authenticode_despite_consistent_checksums() {
        for update in [None, Some("BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB")] {
            let (root, work, current) = example_with(Some(PUBLISHER), update);
            eligible(&current).unwrap();
            assert!(Prepared::new(work, &current, NEW).is_err());
            let (_, publisher) = inspect(root.path(), OLD, true).unwrap();
            assert_eq!(publisher.as_deref(), Some(PUBLISHER));
        }
    }

    #[test]
    fn rejects_old_equal_and_noncanonical_versions_before_installation() {
        for version in ["0.0.0", OLD, "08.9.10", "65536.0.0", "8.9.10-alpha"] {
            let (root, work, current) = example();
            package(&work.path().join("next"), version, UCRT, None);
            assert!(Prepared::new(work, &current, version).is_err());
            inspect(root.path(), OLD, true).unwrap();
        }
    }

    #[test]
    fn requires_the_expected_portable_metadata_and_exact_manifest() {
        let (root, work, current) = example();
        assert!(eligible(&root.path().join("rustcapx-cli.exe")).is_err());
        assert!(Prepared::new(work, &current, "1.2.3").is_err());
        let info = root.path().join(INFO);
        let text = fs::read_to_string(&info).unwrap();
        let signed = text
            .replace("unsigned", "signed")
            .replace("none", PUBLISHER);
        for bad in [
            text.replace("unsigned", "signed"),
            text.replace("none", PUBLISHER),
            text.replace("none", "NONE"),
            text.replace("Authenticode publisher: none", ""),
            signed.replace(PUBLISHER, "1234"),
            signed.replace(PUBLISHER, &"Z".repeat(40)),
            text.replace(MSVC, "other"),
            format!("{text}Target: {UCRT}\n"),
            format!("{text}RustCapX {NEW}, signed preview\n"),
            format!("{text}Authenticode publisher: none\n"),
            format!("{text}authenticode publisher:{PUBLISHER}\n"),
        ] {
            assert!(metadata(&bad, OLD).is_err());
        }
        let path = root.path().join(SUMS);
        let sums = fs::read_to_string(&path).unwrap();
        for bad in [
            sums.replace("Cargo.lock", "README.md"),
            sums.replace("README.md", "../README.md"),
            sums.lines().skip(1).collect::<Vec<_>>().join("\n"),
            format!("{sums}extra\n"),
        ] {
            fs::write(&path, bad).unwrap();
            assert!(eligible(&current).is_err());
        }
        fs::remove_file(path).unwrap();
        assert!(eligible(&current).is_err());
    }

    #[test]
    fn checks_both_packages_at_preparation_and_again_at_installation() {
        for staged in [false, true] {
            for late in [false, true] {
                let (root, work, current) = example();
                let dir = if staged {
                    work.path().join("next")
                } else {
                    root.path().to_owned()
                };
                let path = dir.join("LICENSE");
                if late {
                    let ready = Prepared::new(work, &current, NEW).unwrap();
                    // Even a replacement with a consistent manifest has a different digest.
                    package(&dir, "9.0.0", MSVC, None);
                    assert!(ready.install().is_err());
                } else {
                    fs::write(path, b"edited").unwrap();
                    assert!(Prepared::new(work, &current, NEW).is_err());
                }
                assert_eq!(fs::read_dir(root.path()).unwrap().count(), FILES.len());
            }
        }
    }

    #[test]
    fn rejects_aliases_unexpected_entries_and_unrelated_staging_roots() {
        let (root, work, current) = example();
        fs::hard_link(root.path().join("README.md"), root.path().join("alias")).unwrap();
        assert!(eligible(&current).is_err());
        fs::remove_file(root.path().join("alias")).unwrap();
        fs::write(work.path().join("next/other.txt"), b"extra").unwrap();
        assert!(Prepared::new(work, &current, NEW).is_err());
        let (_other, wrong_work, _) = example();
        assert!(Prepared::new(wrong_work, &current, NEW).is_err());
    }

    #[test]
    fn failed_last_move_rolls_back_in_reverse_order() {
        let (root, work, current) = example();
        let ready = Prepared::new(work, &current, NEW).unwrap();
        let mut moves = 0;
        let answer = ready.install_with(|from, to| {
            moves += 1;
            if moves == FILES.len() * 2 {
                assert_eq!(to, current);
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            local::rename(from, to)
        });
        assert!(
            answer
                .unwrap_err()
                .to_string()
                .contains("Original files restored")
        );
        assert_eq!(moves, 4 * FILES.len() - 1);
        inspect(root.path(), OLD, true).unwrap();
        // Neither the staged package nor an empty backup stays behind.
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), FILES.len());
    }

    #[test]
    fn conflicting_file_survives_failed_rollback_and_backup_remains() {
        let (root, work, current) = example();
        let ready = Prepared::new(work, &current, NEW).unwrap();
        let blocker = root.path().join("README.md");
        let mut inserted = false;
        let failure = ready
            .install_with(|from, to| {
                if to == blocker && !inserted {
                    fs::write(&blocker, b"unrelated").unwrap();
                    inserted = true;
                }
                local::rename(from, to)
            })
            .unwrap_err();
        let saved = backup(root.path());
        let details = failure.to_string();
        assert!(details.contains("Rollback incomplete"));
        assert!(details.contains(&saved.display().to_string()));
        assert_eq!(fs::read(blocker).unwrap(), b"unrelated");
        assert_eq!(
            fs::read_to_string(saved.join("README.md")).unwrap(),
            format!("{OLD} README.md")
        );
        assert_eq!(
            fs::read_to_string(current).unwrap(),
            format!("{OLD} {DESKTOP}")
        );
    }

    #[test]
    fn never_reports_success_if_a_different_file_was_placed_at_the_final_name() {
        let (root, work, current) = example();
        let ready = Prepared::new(work, &current, NEW).unwrap();
        let mut substituted = false;
        let error = ready
            .install_with(|from, to| {
                if to == current && !substituted {
                    substituted = true;
                    return fs::write(to, b"unrelated");
                }
                local::rename(from, to)
            })
            .unwrap_err();
        assert!(error.to_string().contains("Rollback incomplete"));
        assert_eq!(fs::read(current).unwrap(), b"unrelated");
        assert_eq!(
            fs::read_to_string(backup(root.path()).join(DESKTOP)).unwrap(),
            format!("{OLD} {DESKTOP}")
        );
    }

    #[cfg(windows)]
    #[test]
    fn locked_desktop_restores_preceding_files() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        let (root, work, current) = example();
        let ready = Prepared::new(work, &current, NEW).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&current)
            .unwrap();
        let result = ready.install().unwrap_err();
        drop(lock);
        assert!(result.to_string().contains(DESKTOP));
        inspect(root.path(), OLD, true).unwrap();
    }

    /// Click the real controls. GPUI knows their texts only with debug assertions.
    #[cfg(debug_assertions)]
    mod controls {
        use super::*;
        use crate::desktop::language::Language;
        use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};

        struct Window {
            test: TestAppContext,
            app: Entity<Desktop>,
            view: VisualTestContext,
        }

        impl Window {
            /// The narrowest window that the host allows.
            fn new(app: Desktop) -> Self {
                let mut test = TestAppContext::builder()
                    .with_seed(0)
                    .with_text_system(gpui_platform_windows::text_system().unwrap())
                    .build();
                let (app, view) = test.add_window_view(|_, _| app);
                view.simulate_resize(size(px(940.), px(852.)));
                test.run_until_parked_with_frame();
                Self { test, app, view }
            }

            fn shows(&mut self, text: &'static str) -> bool {
                let Some(bounds) = self.view.debug_bounds(text) else {
                    return false;
                };
                assert!(bounds.right() <= px(940.), "{text} is cut off");
                true
            }

            fn click(&mut self, text: &'static str) {
                let bounds = self.view.debug_bounds(text);
                let place = bounds.unwrap_or_else(|| panic!("No {text}")).center();
                self.view
                    .simulate_mouse_move(place, None, Modifiers::none());
                self.view.simulate_click(place, Modifiers::none());
                self.test.run_until_parked_with_frame();
            }
        }

        impl Drop for Window {
            fn drop(&mut self) {
                self.test.quit();
                self.test.run_until_parked();
            }
        }

        #[test]
        fn the_exit_prompt_installs_a_waiting_update_before_it_closes() {
            for (answer, unsaved) in [
                ("Close RustCapX", false),
                ("Discard changes and close", true),
            ] {
                for (mode, version) in [(Mode::Notify, OLD), (Mode::OnExit, NEW)] {
                    let (root, mut app) = waiting();
                    app.prefs.updates = mode;
                    app.records[0].unsaved = unsaved;
                    app.confirm_close = true;
                    let mut window = Window::new(app);
                    window.click(answer);
                    assert_eq!(
                        window.shows("Installing RustCapX"),
                        mode == Mode::OnExit,
                        "{answer}"
                    );
                    window.app.update(&mut window.test, |app, _| finish(app));
                    inspect(root.path(), version, true).unwrap();
                }
            }
        }

        #[test]
        fn settings_say_what_administrator_rights_prevent() {
            let notice = "RustCapX runs as administrator and can only check for updates. Start it without administrator rights to install them.";
            let automatic = "Check daily, download automatically and install on a normal exit.";
            for language in Language::ALL {
                let (_root, mut app) = waiting();
                app.prefs.language = language;
                app.select_page(Page::Settings);
                let current = app.updates.executable.take();
                app.updates.locate(current.clone(), true);
                let mut window = Window::new(app);
                assert!(window.shows(language.text(notice)), "{language:?}");
                assert!(!window.shows(language.text(automatic)));
                window.app.update(&mut window.test, |app, cx| {
                    app.updates.locate(current, false);
                    cx.notify();
                });
                window.test.run_until_parked_with_frame();
                assert!(!window.shows(language.text(notice)));
                assert!(window.shows(language.text(automatic)));
            }
        }

        #[test]
        fn settings_offer_to_delete_older_backups() {
            let (root, _work, current) = example();
            let old = [1, 2].map(|day| old_backup(root.path(), "0.1.0", day));
            let mut app = Desktop::default();
            app.updates.locate(Some(current), false);
            app.prefs.language = Language::German;
            app.select_page(Page::Settings);
            let mut window = Window::new(app);
            assert!(
                window
                    .shows("Ältere Sicherungen: 1 (1 MB). Die neueste Sicherung bleibt erhalten.")
            );
            window.click("Ältere Sicherungen löschen");
            assert!(!window.shows("Ältere Sicherungen löschen"));
            assert!(!old[0].exists() && old[1].is_dir());
        }
    }
}
