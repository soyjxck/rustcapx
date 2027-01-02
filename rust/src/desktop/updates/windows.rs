//! Windows only. Feed and asset data are never interpreted as PowerShell.
use super::{
    feed::{self, Release},
    install::{self, Prepared, Stage},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsString,
    io::Read,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Security::{
        CheckTokenMembership, CreateWellKnownSid, SECURITY_MAX_SID_SIZE,
        WinBuiltinAdministratorsSid,
    },
    System::{SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW},
};

const FEED: &str = "https://api.github.com/repos/soyjxck/rustcapx/releases?per_page=30";
const MAX_FEED: u64 = 3 * 1024 * 1024;
const FETCH: &str = include_str!("fetch.ps1");
const VERIFY: &str = include_str!("verify.ps1");

fn system_dir() -> Result<PathBuf> {
    let mut buf = [0u16; 512];
    // SAFETY: buf is writable for exactly the number of UTF-16 units supplied.
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    ensure!(n > 0 && n < buf.len(), "Windows system folder unavailable.");
    Ok(PathBuf::from(OsString::from_wide(&buf[..n])))
}

/// Whether this process has administrator rights, asked as verify.ps1 does.
pub(super) fn elevated() -> bool {
    let mut sid = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
    let mut size = SECURITY_MAX_SID_SIZE;
    let mut member = 0;
    // SAFETY: sid has room for the longest SID, and both outputs live through
    // the calls. Without a token Windows takes the one of this process.
    unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            ptr::null_mut(),
            sid.as_mut_ptr().cast(),
            &mut size,
        ) != 0
            && CheckTokenMembership(ptr::null_mut(), sid.as_mut_ptr().cast(), &mut member) != 0
            && member != 0
    }
}

#[derive(Clone, Copy)]
enum Job<'a> {
    Feed,
    Signature(&'a Release),
    Archive(&'a Release),
    Verify(&'a Release, &'a Path),
}

impl Job<'_> {
    /// A backstop. fetch.ps1 ends a stalled download itself and allows one that
    /// still receives data 20 s plus 4 KB/s. Add 15 s to start PowerShell.
    fn time_limit(self) -> Duration {
        let bytes = match self {
            Self::Feed => MAX_FEED,
            Self::Signature(_) => 64,
            Self::Archive(asset) => asset.size,
            Self::Verify(..) => return Duration::from_secs(150),
        };
        Duration::from_secs(35 + bytes / 4000)
    }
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
    let timeout = job.time_limit();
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
            "RustCapX could not verify the project signature or package. Check for a new release."
        ),
        Some(44) if matches!(job, Job::Feed) => bail!(
            "The public RustCapX release feed is unavailable. The repository may still be private."
        ),
        Some(44) => bail!("This release is no longer available. Check again."),
        Some(43) => bail!("GitHub has limited requests. Try again later."),
        Some(45) if matches!(job, Job::Feed) => bail!(
            "The Windows temporary folder (TEMP) must be on a local drive, without links or junctions."
        ),
        Some(45) => bail!("Update folders must be local, without links or junctions."),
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
        .take(MAX_FEED + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_FEED,
        "The release feed is too large."
    );
    feed::latest(&bytes, env!("CARGO_PKG_VERSION"))
}

pub(super) fn prepare(current: &Path, release: &Release, cancel: &AtomicBool) -> Result<Prepared> {
    install::eligible(current)?;
    let work = Stage::new(current.parent().context("No program folder.")?)?;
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
    use crate::desktop::language::Language;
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

    /// The script refuses this folder before it makes any request.
    #[test]
    fn an_unusable_temporary_folder_is_not_called_a_connection_problem() {
        let job = Job::Feed;
        let error = run(FETCH, Path::new("relative"), job, &AtomicBool::new(false)).unwrap_err();
        let text = *error.downcast_ref::<&'static str>().unwrap();
        assert!(text.contains("(TEMP)"), "{text}");
        assert_ne!(Language::German.text(text), text);
    }

    #[test]
    fn a_slow_download_gets_time_for_its_size() {
        let mut release = Release {
            tag: "v1.2.3".into(),
            version: "1.2.3".into(),
            size: 0,
            sha256: "a1".repeat(32),
            authenticode: false,
        };
        // 0.5.1 and the largest ZIP, both at 4 KB/s after the 20 s of the script.
        for size in [8_073_446, 64 * 1024 * 1024] {
            release.size = size;
            let limit = Job::Archive(&release).time_limit();
            assert!(limit > Duration::from_secs(20 + size / 4000));
        }
        assert!(Job::Feed.time_limit() > Duration::from_secs(20 + MAX_FEED / 4000));
    }

    #[test]
    fn the_desktop_and_the_verifier_agree_about_administrator_rights() {
        let functions = VERIFY.trim_end().strip_suffix("Confirm-RustCapXUpdate");
        let script = format!("{}Test-UpdateElevation", functions.unwrap());
        let script = Box::leak(script.into_boxed_str());
        let reply = run(script, Path::new("."), Job::Feed, &AtomicBool::new(false)).unwrap();
        assert_eq!(reply, elevated().to_string());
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
