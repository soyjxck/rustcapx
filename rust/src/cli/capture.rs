//! One recording with native DXGI and Direct3D 9 tracing or a user-selected PresentMon console.

use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use super::args::CaptureArgs;
use super::{ensure_new_capture, note, saved, warn};
use crate::model::Session;
use crate::native_capture::NoNativeEvents;
use crate::recording::{ActiveCapture, Readings, Sampling};
use crate::storage;

/// How soon the end of the recording or a Ctrl+C is noticed.
const POLL: Duration = Duration::from_millis(100);
/// How often the recorded time is shown. PresentMon delivers its rows no faster.
const PROGRESS: Duration = Duration::from_secs(1);
/// Allow several automatic ETW flushes before asking for the final buffers.
const NATIVE_WAIT: Duration = Duration::from_secs(4);

pub(super) fn record(args: &CaptureArgs) -> Result<()> {
    ensure_savable(&args.output)?;
    // The library takes nothing but a full path, so that no other PresentMon can be meant.
    let executable = args
        .presentmon
        .as_ref()
        .map(|path| {
            std::path::absolute(path).with_context(|| format!("Could not use {}", path.display()))
        })
        .transpose()?;
    anyhow::ensure!(
        args.native == executable.is_none(),
        "Choose one capture backend"
    );

    let _watch = interrupt::watch()?;
    let session = if args.try_native_first {
        anyhow::ensure!(
            executable.is_some() && !args.pc_latency,
            "--try-native-first requires --presentmon and cannot record PC latency"
        );
        #[cfg(windows)]
        let alive = crate::native_capture::pin_target(args.pid)?;
        note(format_args!(
            "Trying native DXGI and D3D9 tracing first. A PresentMon retry starts a fresh recording."
        ));
        let native = attempt(args, None, true);
        retry_if_silent(
            native,
            interrupt::closing() || interrupt::presses() != 0,
            || {
                #[cfg(windows)]
                anyhow::ensure!(alive(), "Process {} exited before the retry", args.pid);
                attempt(args, executable, false)
            },
        )?
    } else {
        attempt(args, executable, false)?
    };
    for text in &session.warnings {
        warn(text);
    }
    keep(&args.output, &session)
}

/// Only called with an explicit console path and an opt-in to retry. The
/// native trace and its sensor workers have already been released.
fn retry_if_silent(
    native: Result<Session>,
    interrupted: bool,
    retry: impl FnOnce() -> Result<Session>,
) -> Result<Session> {
    let Err(error) = native else {
        return native;
    };
    let Some(silent) = error
        .downcast_ref::<NoNativeEvents>()
        .filter(|_| !interrupted)
    else {
        return Err(error);
    };
    let seconds = silent.covered_s;
    let reason = format!("No native DXGI or D3D9 Present events arrived in {seconds:.2} s.");
    note(format_args!(
        "{reason} Switching to PresentMon. The initial wait and switch are excluded."
    ));
    let mut session = retry().with_context(|| format!("{reason} PresentMon retry failed"))?;
    if let Some(capture) = session.metadata.get_mut("capture") {
        capture["fallback"] = serde_json::json!({
            "reason": "no native Present events",
            "native_covered_s": seconds,
            "fresh_recording": true,
        });
    }
    session.warnings.push(format!(
        "{reason} This recording starts at the first PresentMon frame. The native wait and \
         time switching sources are missing. The absence of native events does not identify the renderer."
    ));
    Ok(session)
}

fn attempt(args: &CaptureArgs, executable: Option<PathBuf>, probe: bool) -> Result<Session> {
    let handle = ActiveCapture::start(args.pid, args.duration, executable, args.pc_latency, false)?;
    // Native tracing already runs while the optional sensor sources start.
    let probe_started = (probe && args.duration > NATIVE_WAIT).then(Instant::now);
    let recorder = Sampling::for_capture(
        args.sensor_ms.unwrap_or(500),
        args.sensors,
        args.hwinfo,
        args.logical_cpu,
        args.rustburner,
    )
    .map(|sources| Readings::start(sources, false));
    let seconds = args.duration.as_secs_f64();
    note(format_args!(
        "recording process {} for {seconds} s, Ctrl+C ends it early",
        args.pid
    ));
    if matches!(&handle, ActiveCapture::Console(_)) {
        note(format_args!(
            "Waiting for PresentMon. The timer starts with the first recorded frame."
        ));
    }
    let mut session = wait(handle, seconds, probe_started)?;
    if let Some(recorder) = recorder {
        recorder.finish(&mut session);
    }
    Ok(session)
}

/// Finds out before the recording what would keep it from being saved after it. The same name with
/// another extension is written for a moment: it meets the same rules in the same folder, and
/// nobody takes it for a recording.
fn ensure_savable(output: &Path) -> Result<()> {
    ensure_new_capture(output)?;
    let mut probe = output.as_os_str().to_owned();
    probe.push(format!(".{}.tmp", std::process::id()));
    let probe = PathBuf::from(probe);
    storage::write_new(&probe, b"")
        .with_context(|| format!("A recording could not be saved as {}", output.display()))?;
    fs::remove_file(&probe).with_context(|| format!("Could not remove {}", probe.display()))
}

/// Waits for the end of the recording. The first Ctrl+C ends it early with the frames it has. The
/// second one discards it: dropping the handle also ends PresentMon and its trace session.
fn wait(
    mut handle: ActiveCapture,
    seconds: f64,
    mut probe_started: Option<Instant>,
) -> Result<Session> {
    let mut line = StatusLine::new();
    let mut stopping = false;
    let mut announced = false;
    let mut shown = Instant::now();
    let mut draining = false;
    line.show("waiting for the first frame");
    loop {
        if interrupt::closing() {
            // Console I/O is unreliable during a close event. Drop the
            // capture handle now, before releasing the handler thread.
            bail!("The console closed during recording");
        }
        if let Some(mut result) = handle.try_finish() {
            line.show("");
            if draining
                && let Ok(session) = &mut result
                && session.metadata["capture"]["end"] == "stopped"
            {
                session.warnings.push(
                    "Native frames arrived while ending the empty trace. The native recording \
                     ended early. Use --native for a full recording without the initial timeout."
                        .into(),
                );
            }
            return result;
        }
        match interrupt::presses() {
            0 => {}
            1 if stopping => {}
            1 => {
                stopping = true;
                handle.stop();
                line.show("waiting for the last frames");
            }
            _ => {
                line.show("");
                bail!("The recording was discarded");
            }
        }
        if !stopping && probe_started.is_some_and(|start| start.elapsed() >= NATIVE_WAIT) {
            probe_started = None;
            if let ActiveCapture::Native(native, _) = &handle
                && !native.has_events()
            {
                draining = true;
                stopping = true;
                handle.stop();
                line.show("checking the last native events");
            }
        }
        if !stopping
            && !announced
            && let ActiveCapture::Console(console) = &handle
            && console.recorded_seconds().is_some()
        {
            line.show("");
            note(format_args!(
                "PresentMon delivered the first frame. Stopping now saves the received frames."
            ));
            announced = true;
        }
        if line.enabled && !stopping && shown.elapsed() >= PROGRESS {
            shown = Instant::now();
            let covered = match &handle {
                ActiveCapture::Console(console) => console.recorded_seconds(),
                ActiveCapture::Native(..) => handle
                    .preview()
                    .and_then(|mut run| run.frames.pop())
                    .map(|f| f.time_s),
            };
            if let Some(elapsed) = covered {
                line.show(&format!("{elapsed:.1} of {seconds} s recorded"));
            }
        }
        thread::sleep(POLL);
    }
}

/// Saves a recording. It cannot be repeated, so if the name was taken in the meantime, it gets a
/// free one in the same folder.
fn keep(output: &Path, session: &Session) -> Result<()> {
    let Err(error) = storage::save_new(output, session) else {
        saved(output, session);
        return Ok(());
    };
    warn(format_args!("{error:#}"));
    let folder = output.parent().unwrap_or(Path::new(""));
    let path = storage::save_unique(folder, session)?;
    saved(&path, session);
    Ok(())
}

/// A line on the terminal that replaces itself. Nothing is written where there is no terminal.
struct StatusLine {
    enabled: bool,
    text: String,
}

impl StatusLine {
    fn new() -> Self {
        Self {
            enabled: io::stderr().is_terminal(),
            text: String::new(),
        }
    }

    fn show(&mut self, text: &str) {
        if self.enabled && text != self.text {
            // The spaces cover what is left of a longer line.
            let width = self.text.len();
            let _ = write!(io::stderr(), "\r{text:width$}\r{text}");
            self.text = text.to_owned();
        }
    }
}

/// Counts Ctrl+C during a recording. The third one ends rustcapx-cli at once, as Ctrl+C usually does.
#[cfg(windows)]
mod interrupt {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use windows_sys::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
        SetConsoleCtrlHandler,
    };
    use windows_sys::Win32::System::Threading::Sleep;

    static PRESSES: AtomicU32 = AtomicU32::new(0);
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static CLOSING: AtomicBool = AtomicBool::new(false);

    #[derive(Debug, PartialEq, Eq)]
    enum Signal {
        Interrupt,
        Close,
        Other,
    }

    fn classify(event: u32) -> Signal {
        match event {
            CTRL_C_EVENT | CTRL_BREAK_EVENT => Signal::Interrupt,
            CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => Signal::Close,
            _ => Signal::Other,
        }
    }

    /// Returning from a close handler can end the process immediately. Give
    /// the owning thread a bounded opportunity to release its trace first.
    unsafe extern "system" fn on_event(event: u32) -> i32 {
        match classify(event) {
            Signal::Interrupt => i32::from(PRESSES.fetch_add(1, Ordering::Relaxed) < 2),
            Signal::Close => {
                CLOSING.store(true, Ordering::Release);
                for _ in 0..150 {
                    if !ACTIVE.load(Ordering::Acquire) {
                        break;
                    }
                    // SAFETY: Sleep takes only a millisecond count. No locks or console calls.
                    unsafe { Sleep(20) };
                }
                1
            }
            Signal::Other => 0,
        }
    }

    pub struct Watch;

    pub fn watch() -> std::io::Result<Watch> {
        PRESSES.store(0, Ordering::Relaxed);
        CLOSING.store(false, Ordering::Release);
        ACTIVE.store(true, Ordering::Release);
        // SAFETY: the callback is a static function and accesses only static state.
        if unsafe { SetConsoleCtrlHandler(Some(on_event), 1) } == 0 {
            ACTIVE.store(false, Ordering::Release);
            return Err(std::io::Error::last_os_error());
        }
        Ok(Watch)
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            ACTIVE.store(false, Ordering::Release);
            // SAFETY: unregister exactly the function registered for the recording.
            unsafe { SetConsoleCtrlHandler(Some(on_event), 0) };
        }
    }

    pub fn closing() -> bool {
        CLOSING.load(Ordering::Acquire)
    }

    pub fn presses() -> u32 {
        PRESSES.load(Ordering::Relaxed)
    }

    #[test]
    fn classify_without_registering_a_real_console_handler() {
        for event in [CTRL_C_EVENT, CTRL_BREAK_EVENT] {
            assert_eq!(classify(event), Signal::Interrupt);
        }
        for event in [CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT] {
            assert_eq!(classify(event), Signal::Close);
        }
        assert_eq!(classify(u32::MAX), Signal::Other);
    }
}

#[cfg(not(windows))]
mod interrupt {
    pub struct Watch;

    pub fn watch() -> std::io::Result<Watch> {
        Ok(Watch)
    }

    pub fn closing() -> bool {
        false
    }

    pub fn presses() -> u32 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn silent() -> Result<Session> {
        Err(NoNativeEvents {
            covered_s: 3.75,
            reason: "No events".into(),
        }
        .into())
    }

    #[test]
    fn only_a_silent_uninterrupted_trace_retries() {
        let never = || -> Result<Session> { panic!("unexpected console launch") };
        let native = Session::default();
        assert_eq!(
            retry_if_silent(Ok(native.clone()), false, never).unwrap(),
            native
        );
        assert!(
            retry_if_silent(silent(), true, never)
                .unwrap_err()
                .is::<NoNativeEvents>()
        );
        // Even identical text is insufficient without the native worker's classification.
        let other = Err(anyhow::anyhow!("No events"));
        assert_eq!(
            retry_if_silent(other, false, never)
                .unwrap_err()
                .to_string(),
            "No events"
        );
    }

    #[test]
    fn a_retry_keeps_only_the_new_clock_and_discloses_the_gap() {
        let mut console = Session::default();
        console.metadata.insert(
            "capture".into(),
            serde_json::json!({
                "source": "PresentMon", "covered_s": 2.25
            }),
        );
        let result = retry_if_silent(silent(), false, || Ok(console)).unwrap();
        let capture = &result.metadata["capture"];
        assert_eq!(capture["source"], "PresentMon");
        assert_eq!(capture["covered_s"], 2.25);
        assert_eq!(capture["fallback"]["native_covered_s"], 3.75);
        assert_eq!(capture["fallback"]["fresh_recording"], true);
        assert!(result.warnings[0].contains("first PresentMon frame"));
        let failed = retry_if_silent(silent(), false, || bail!("bad console")).unwrap_err();
        let message = format!("{failed:#}");
        assert!(message.contains("3.75 s") && message.contains("bad console"));
    }

    #[test]
    fn an_output_is_checked_before_the_recording_and_leaves_no_trace() {
        let folder = TempDir::new().unwrap();
        let taken = folder.path().join("taken.json");
        storage::write_new(&taken, b"{}").unwrap();

        ensure_savable(&folder.path().join("run.json")).unwrap();
        for unusable in [
            taken.clone(),
            folder.path().join("run.csv"),
            folder.path().join("run"),
            folder.path().join("missing").join("run.json"),
        ] {
            assert!(ensure_savable(&unusable).is_err(), "{}", unusable.display());
        }
        let left: Vec<_> = fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(left, [taken]);
    }
}
