//! Create one random, same-directory temporary file. A completed result is published once.
use crate::storage::{self, Existing};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::{
    fs::File,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile};

pub(super) const MAX_BYTES: u64 = 80 * 1024 * 1024;

pub(super) struct Output {
    part: NamedTempFile,
    final_path: PathBuf,
}

impl Output {
    pub fn create(folder: &Path, extension: &'static str) -> Result<Self> {
        ensure!(
            folder.is_absolute() && folder.is_dir(),
            "Choose an existing destination folder."
        );
        let part = Builder::new()
            .prefix("RustCapX-")
            .rand_bytes(12)
            .suffix(".part")
            .tempfile_in(folder)
            .map_err(|_| anyhow::anyhow!("Cannot create a file in the selected folder."))?;
        let final_path = part.path().with_extension(extension);
        Ok(Self { part, final_path })
    }

    pub fn file(&self) -> &File {
        self.part.as_file()
    }

    pub fn sync(&self) -> Result<()> {
        let file = self.file();
        file.sync_all()
            .context("Cannot finish writing the media file.")?;
        ensure!(
            (1..=MAX_BYTES).contains(&file.metadata()?.len()),
            "Empty or oversized capture. Nothing saved."
        );
        Ok(())
    }

    /// A program that only holds the file for a moment does not get in the way. If the name
    /// stays out of reach, the finished capture remains under its temporary one.
    pub fn publish(self) -> Result<PathBuf> {
        let Err(failure) = storage::publish(self.part, &self.final_path, Existing::Keep) else {
            return Ok(self.final_path);
        };
        if failure.error.kind() == ErrorKind::AlreadyExists {
            bail!("Cannot save this capture. Existing files were left intact.");
        }
        let name = |path: &Path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let part = name(failure.file.path());
        // `keep` can fail as well, and dropping the file would delete it then.
        if let Err(mut kept) = failure.file.keep() {
            kept.file.disable_cleanup(true);
        }
        Err(anyhow!(
            "Windows refused the final name of the finished capture. It is in the selected folder as {part}. Rename it to {}.",
            name(&self.final_path)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn cancellation_failure_and_collisions_never_leave_partial_results() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Output::create(Path::new("relative"), "png").is_err());
        let failed = Output::create(dir.path(), "mp4").unwrap();
        assert!(failed.sync().is_err());
        drop(failed);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let out = Output::create(dir.path(), "png").unwrap();
        out.file().write_all(b"new").unwrap();
        out.sync().unwrap();
        let path = out.final_path.clone();
        fs::write(&path, b"existing").unwrap();
        assert!(out.publish().is_err());
        assert_eq!(fs::read(path).unwrap(), b"existing");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// Like a virus scanner that shares reading and writing, but not deleting or renaming.
    fn scanner(out: &Output) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        File::options()
            .read(true)
            .share_mode(3)
            .open(out.part.path())
            .unwrap()
    }

    fn finished(dir: &tempfile::TempDir) -> Output {
        let out = Output::create(dir.path(), "mp4").unwrap();
        out.file().write_all(b"finished").unwrap();
        out.sync().unwrap();
        out
    }

    #[test]
    fn a_scanner_holding_the_finished_file_for_a_moment_does_not_cost_the_clip() {
        let dir = tempfile::tempdir().unwrap();
        let out = finished(&dir);
        let scanner = scanner(&out);
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(scanner);
        });
        let saved = out.publish();
        release.join().unwrap();
        assert_eq!(fs::read(saved.unwrap()).unwrap(), b"finished");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_finished_clip_is_kept_and_named_when_it_cannot_get_its_final_name() {
        let dir = tempfile::tempdir().unwrap();
        for locked in [true, false] {
            let mut out = finished(&dir);
            let part = out.part.path().to_owned();
            // Nothing but `publish` itself protects a file that no other program holds.
            let scanner = locked.then(|| scanner(&out));
            if !locked {
                out.final_path = dir.path().join("gone").join("clip.mp4");
            }
            let target = out.final_path.clone();
            let message = out.publish().unwrap_err().to_string();
            drop(scanner);
            assert!(!target.exists());
            assert_eq!(fs::read(&part).unwrap(), b"finished");
            for path in [&part, &target] {
                let name = path.file_name().unwrap().to_str().unwrap();
                assert!(message.contains(name), "{message}");
            }
            assert!(!message.contains(dir.path().to_str().unwrap()));
        }
    }
}
