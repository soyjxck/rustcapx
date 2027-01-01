//! Windows only. Feed and asset data are never interpreted as PowerShell.
use super::{
    feed::{self, Release},
    install::{self, Prepared},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    io::Read,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
};

const FEED: &str = "https://api.github.com/repos/soyjxck/rustcapx/releases?per_page=30";
const FETCH: &str = include_str!("fetch.ps1");
const VERIFY: &str = include_str!("verify.ps1");

fn system_dir() -> Result<PathBuf> {
    let mut buf = [0u16; 512];
    // SAFETY: buf is writable for exactly the number of UTF-16 units supplied.
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    ensure!(n > 0 && n < buf.len(), "Windows system folder unavailable.");
    Ok(PathBuf::from(OsString::from_wide(&buf[..n])))
}

#[derive(Clone, Copy)]
enum Job<'a> {
    Feed,
    Signature(&'a Release),
    Archive(&'a Release),
    Verify(&'a Release, &'a Path),
}

fn run(script: &'static str, work: &Path, job: Job<'_>, cancel: &AtomicBool) -> Result<String> {
    let verifying = matches!(job, Job::Verify(..));
    let dir = system_dir()?;
    let mut command = Command::new(dir.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    command
        .current_dir(dir)
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("RUSTCAPX_UPDATE_WORK", work)
        .env_remove("RUSTCAPX_UPDATE_SIZE");
    match job {
        Job::Feed => command.env("RUSTCAPX_UPDATE_URL", FEED),
        Job::Signature(asset) => command
            .env("RUSTCAPX_UPDATE_URL", asset.signature_url())
            .env("RUSTCAPX_UPDATE_SIZE", "64"),
        Job::Archive(asset) => command
            .env("RUSTCAPX_UPDATE_URL", asset.download_url())
            .env("RUSTCAPX_UPDATE_SIZE", asset.size.to_string()),
        Job::Verify(asset, current) => command
            .env("RUSTCAPX_UPDATE_CURRENT", current)
            .env("RUSTCAPX_UPDATE_VERSION", &asset.version)
            .env(
                "RUSTCAPX_UPDATE_KIND",
                if asset.authenticode {
                    "signed"
                } else {
                    "unsigned"
                },
            )
            .env("RUSTCAPX_UPDATE_SHA256", &asset.sha256),
    };
    ensure!(!cancel.load(Ordering::Relaxed), "Update canceled.");
    let mut child = command
        .spawn()
        .context("Could not start Windows PowerShell.")?;
    let timeout = Duration::from_secs(if verifying {
        150
    } else if matches!(job, Job::Archive(_)) {
        105
    } else {
        30
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if !cancel.load(Ordering::Relaxed) && start.elapsed() < timeout => {
                thread::sleep(Duration::from_millis(100))
            }
            other => {
                let _ = child.kill();
                let _ = child.wait();
                other.context("Could not wait for Windows PowerShell.")?;
                bail!("Update canceled or timed out.");
            }
        }
    };
    match status.code() {
        Some(0) => {}
        _ if verifying => bail!(
            "RustCapX could not verify the project signature or package. Run without elevation and check for a new release."
        ),
        Some(44) if matches!(job, Job::Feed) => bail!(
            "The public RustCapX release feed is unavailable. The repository may still be private."
        ),
        Some(44) => bail!("This release is no longer available. Check again."),
        Some(43) => bail!("GitHub has limited requests. Try again later."),
        _ => bail!("Could not download from GitHub. Check your connection and try again."),
    }
    let mut reply = String::new();
    if let Some(pipe) = child.stdout.take() {
        pipe.take(256).read_to_string(&mut reply)?;
    }
    Ok(reply.trim().to_ascii_lowercase())
}

pub(super) fn check(cancel: &AtomicBool) -> Result<Option<Release>> {
    let temp = tempfile::Builder::new()
        .prefix("rustcapx-feed-")
        .tempdir()?;
    run(FETCH, temp.path(), Job::Feed, cancel)?;
    let mut bytes = Vec::new();
    std::fs::File::open(temp.path().join("feed.json"))?
        .take(3 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 3 * 1024 * 1024,
        "The release feed is too large."
    );
    feed::latest(&bytes, env!("CARGO_PKG_VERSION"))
}

pub(super) fn prepare(current: &Path, release: &Release, cancel: &AtomicBool) -> Result<Prepared> {
    install::eligible(current)?;
    let work = tempfile::Builder::new()
        .prefix(".rustcapx-update-")
        .tempdir_in(current.parent().context("No program folder.")?)
        .context("RustCapX needs a writable program folder.")?;
    run(FETCH, work.path(), Job::Signature(release), cancel)?;
    run(FETCH, work.path(), Job::Archive(release), cancel)?;
    let manifest = run(VERIFY, work.path(), Job::Verify(release, current), cancel)?;
    let prepared = Prepared::new(work, current, &release.version)?;
    ensure!(
        manifest == prepared.verified_manifest(),
        "The verified files changed. Download the update again."
    );
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_helper_passes_paths_as_data_and_receives_only_the_receipt() {
        let path = Path::new(r"C:\test & ' example\雪");
        let reply = run(
            "[Console]::WriteLine($env:RUSTCAPX_UPDATE_WORK.Length); [Console]::WriteLine('A1B2')",
            path,
            Job::Feed,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            reply.lines().collect::<Vec<_>>(),
            [
                path.to_string_lossy().encode_utf16().count().to_string(),
                "a1b2".into()
            ]
        );
    }
    #[test]
    fn a_missing_project_signature_cannot_stage_an_update() {
        let root = tempfile::tempdir().unwrap();
        let current = root.path().join("rustcapx.exe");
        std::fs::write(&current, b"unsigned fixture").unwrap();
        std::fs::write(root.path().join("payload.zip"), b"unused").unwrap();
        let release = Release {
            tag: "v1.2.3".into(),
            version: "1.2.3".into(),
            size: 6,
            sha256: "a1".repeat(32),
            authenticode: false,
        };
        let failed = run(
            VERIFY,
            root.path(),
            Job::Verify(&release, &current),
            &AtomicBool::new(false),
        );
        assert!(failed.is_err());
        assert!(!root.path().join("next").exists());
    }

    #[test]
    fn cancelled_requests_never_call_the_service() {
        assert!(
            check(&AtomicBool::new(true))
                .unwrap_err()
                .to_string()
                .contains("canceled")
        );
    }
}
