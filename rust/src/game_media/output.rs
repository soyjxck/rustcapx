//! Create one random, same-directory temporary file. A completed result is published once.
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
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

    pub fn publish(self) -> Result<PathBuf> {
        self.part.persist_noclobber(&self.final_path).map_err(|_| {
            anyhow::anyhow!("Cannot save this capture. Existing files were left intact.")
        })?;
        Ok(self.final_path)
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
}
