//! Replace only the signed portable package. The caller verifies the release and
//! Authenticode signatures. Local checksums tie each move to the reviewed bytes.

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

const INFO: &str = "BUILD-INFO.txt";
const SUMS: &str = "SHA256SUMS.txt";
const DESKTOP: &str = "rustcap.exe";
const MAX_SIZE: u64 = 256 * 1024 * 1024;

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
    "rustcap-cli.exe",
    "rustcap-mcp.exe",
    SUMS,
    DESKTOP,
];

type Hashes = BTreeMap<&'static str, String>;

pub(super) struct Prepared {
    work: TempDir,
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
            && current.file_name().is_some_and(|s| s == DESKTOP)
            && !current
                .components()
                .any(|c| c == std::path::Component::ParentDir),
        "Updates need the installed rustcap.exe from a signed portable package."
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

fn metadata(info: &str, version: &str) -> Result<()> {
    let header = format!("RustCap {version}, signed preview");
    ensure!(
        info.lines().next() == Some(header.as_str()),
        "Expected RustCap {version} from a signed portable preview."
    );
    let field = |prefix: &str| {
        let mut values = info.lines().filter_map(|l| l.strip_prefix(prefix));
        match (values.next(), values.next()) {
            (Some(value), None) => Some(value),
            _ => None,
        }
    };
    ensure!(
        matches!(
            field("Target: "),
            Some(
                "x86_64-pc-windows-msvc, release profile, static C runtime"
                    | "x86_64-pc-windows-gnullvm, release profile, Windows UCRT"
            )
        ),
        "Expected a Windows x64 portable package."
    );
    ensure!(
        field("Authenticode publisher: ")
            .is_some_and(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())),
        "Missing or invalid publisher in the portable package."
    );
    Ok(())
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

fn inspect(folder: &Path, version: &str, full: bool) -> Result<Hashes> {
    directory(folder)?;
    let sums = text(&folder.join(SUMS)).context("Missing or unreadable portable checksums.")?;
    let mut total = sums.len() as u64;
    let mut lines = sums.lines();
    let mut hashes = Hashes::new();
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
            metadata(&info, version)?;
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
    Ok(hashes)
}

/// Cheap preflight for the settings page. No program or license bodies are hashed.
pub(super) fn eligible(current: &Path) -> Result<()> {
    inspect(location(current)?, env!("CARGO_PKG_VERSION"), false).map(|_| ())
}

impl Prepared {
    pub(super) fn new(work: TempDir, current: &Path, version: &str) -> Result<Self> {
        let root = location(current)?.to_owned();
        ensure!(
            work.path().parent() == Some(&root),
            "Stage the update inside the portable folder."
        );
        let old = inspect(&root, env!("CARGO_PKG_VERSION"), true)?;
        let next = work.path().join("next");
        let new = inspect(&next, version, true)?;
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
            .prefix("RustCap-backup-")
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
                bail!(
                    "{error:#}. Original files restored. Close other RustCap programs and try again."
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

    const OLD: &str = env!("CARGO_PKG_VERSION");
    const NEW: &str = "8.9.10";
    const MSVC: &str = "x86_64-pc-windows-msvc, release profile, static C runtime";
    const UCRT: &str = "x86_64-pc-windows-gnullvm, release profile, Windows UCRT";

    // These text fixtures never contain executable code or need an actual signature.
    fn package(folder: &Path, version: &str, target: &str) {
        let mut lines = Vec::new();
        for name in FILES.into_iter().filter(|&n| n != SUMS) {
            let bytes = if name == INFO {
                format!(
                    "RustCap {version}, signed preview\nTarget: {target}\nAuthenticode publisher: {}\n",
                    "A".repeat(40)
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

    fn example() -> (TempDir, TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let current = root.path().join(DESKTOP);
        package(root.path(), OLD, MSVC);
        let work = tempfile::tempdir_in(root.path()).unwrap();
        let next = work.path().join("next");
        fs::create_dir(&next).unwrap();
        package(&next, NEW, UCRT);
        (root, work, current)
    }

    fn backup(root: &Path) -> PathBuf {
        fs::read_dir(root)
            .unwrap()
            .flatten()
            .find(|d| {
                d.file_name()
                    .to_string_lossy()
                    .starts_with("RustCap-backup-")
            })
            .unwrap()
            .path()
    }

    #[test]
    fn updates_just_the_package_and_keeps_a_recoverable_old_copy() {
        let (root, work, current) = example();
        let data = root.path().join("RustCap-Data");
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
    fn requires_the_expected_signed_version_and_exact_manifest() {
        let (root, work, current) = example();
        assert!(eligible(&root.path().join("rustcap-cli.exe")).is_err());
        assert!(Prepared::new(work, &current, "1.2.3").is_err());
        let info = root.path().join(INFO);
        let text = fs::read_to_string(&info).unwrap();
        for bad in [
            text.replace("signed", "unsigned"),
            text.replace(&"A".repeat(40), "none"),
            text.replace(MSVC, "other"),
            format!("{text}Target: {UCRT}\n"),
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
                    package(&dir, "9.0.0", MSVC);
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
}
