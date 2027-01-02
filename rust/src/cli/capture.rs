//! One recording with native DXGI and Direct3D 9 tracing or a user-selected PresentMon console.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::iter;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Error, Result, anyhow, bail};

use super::args::CaptureArgs;
use super::{ensure_new_capture, note, saved, warn};
use crate::model::{Run, Session, Window};
use crate::native_capture::NoNativeEvents;
use crate::recording::{ActiveCapture, Readings, Sampling};
use crate::{edit, storage};

/// How soon the end of the recording or a Ctrl+C is noticed.
const POLL: Duration = Duration::from_millis(100);
/// How often the recorded time is shown. PresentMon delivers its rows no faster.
const PROGRESS: Duration = Duration::from_secs(1);
/// Allow several automatic ETW flushes before asking for the final buffers.
const NATIVE_WAIT: Duration = Duration::from_secs(4);
/// A recording that is too large for one file is halved until its parts are not. A day with every
/// sensor source takes four to eight files. If far smaller parts are refused, their size is not why.
const MAX_PARTS: f64 = 256.0;
const FRAMES_ONLY: &str = "The saved copy contains the frames without sensor readings.";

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

/// Saves a finished recording. It cannot be repeated and nothing else has it. So it goes to another
/// folder if its own fails and into several files if it is too large for one. If all of it fits
/// nowhere, its frames are saved without the sensor readings.
fn keep(output: &Path, session: &Session) -> Result<()> {
    let keeper = Keeper {
        output,
        folders: folders(output),
        store: &store,
        wait: &ask,
        warn: &warn,
        is_waiting: true,
    };
    keeper.keep(session)
}

/// Where a recording can go: the folder the user chose, those in which the desktop app keeps its
/// recordings and its settings, and two more that may be on another drive.
fn folders(output: &Path) -> Vec<PathBuf> {
    let of_the_user = |variable: &str| {
        let folder = PathBuf::from(env::var_os(variable)?);
        folder.is_absolute().then_some(folder)
    };
    let library = |folder: PathBuf| folder.join("RustCapX").join("Recordings");
    let others = [
        of_the_user("USERPROFILE").map(|home| library(home.join("Documents"))),
        of_the_user("LOCALAPPDATA").map(library),
        env::current_dir().ok(),
        Some(env::temp_dir().join("RustCapX")),
    ];
    let chosen = output.parent().unwrap_or(Path::new("")).to_owned();
    let others = others.into_iter().flatten();
    iter::once(chosen).chain(others).collect()
}

/// Saves a recording under this name, or under a free one if the name was taken in the meantime.
/// The folder is created again if it is gone.
fn store(folder: &Path, name: &OsStr, session: &Session) -> Result<PathBuf> {
    let path = folder.join(name);
    fs::create_dir_all(folder).with_context(|| format!("Could not save {}", path.display()))?;
    let Err(error) = storage::save_new(&path, session) else {
        return Ok(path);
    };
    let reason = error.downcast_ref::<io::Error>().map(io::Error::kind);
    if reason != Some(io::ErrorKind::AlreadyExists) {
        return Err(error);
    }
    warn(format_args!("{error:#}"));
    storage::save_unique(folder, session)
}

/// Waits until somebody has made room for the recording. `false` if nobody is there to do it.
fn ask() -> bool {
    let mut terminal = io::stderr();
    if !(io::stdin().is_terminal() && terminal.is_terminal()) {
        return false;
    }
    let _ = write!(
        terminal,
        "All of the recording is still in memory. Make room on a drive and press Enter to try \
         again, or type q to give up: "
    );
    let mut answer = String::new();
    let length = io::stdin().read_line(&mut answer).unwrap_or(0);
    length > 0 && !answer.trim().eq_ignore_ascii_case("q")
}

/// Whether a folder or its disk is the reason why a recording was not saved. Otherwise it is the
/// recording itself, mostly its size, and every other folder would refuse it as well.
fn is_about_the_folder(error: &Error) -> bool {
    error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<io::Error>())
        .any(|error| error.kind() != io::ErrorKind::FileTooLarge)
}

/// The way of a recording to the disk. The tests have disks and users of their own.
struct Keeper<'a> {
    /// What the user asked for.
    output: &'a Path,
    /// Where it can go, the most promising folder first.
    folders: Vec<PathBuf>,
    store: &'a dyn Fn(&Path, &OsStr, &Session) -> Result<PathBuf>,
    wait: &'a dyn Fn() -> bool,
    warn: &'a dyn Fn(String),
    /// Nobody has given up so far.
    is_waiting: bool,
}

impl Keeper<'_> {
    fn keep(mut self, session: &Session) -> Result<()> {
        let name = self.output.file_name().unwrap_or_default();
        let Err(error) = self.save(name, session) else {
            return Ok(());
        };
        let whole = f64::NEG_INFINITY..f64::INFINITY;
        let frames = frames_in(session, &whole);
        let Some(frames) = frames.filter(|_| !is_about_the_folder(&error)) else {
            return Err(error);
        };
        let shortest_s = (frames.end - frames.start) / MAX_PARTS;
        let Some([first, second]) = halves(session, &whole, shortest_s) else {
            return self.save_frames(name, session, error);
        };

        (self.warn)(format!("{error:#}"));
        note("The recording is saved in several files instead");
        let stem = self.output.file_stem().unwrap_or_default();
        let stem = stem.to_string_lossy();
        let mut result = Ok(());
        let mut number = 1;
        // What is not saved yet, the earliest stretch last.
        let mut open = vec![second, first];
        while let Some(stretch) = open.pop() {
            let name = format!("{stem}-part{number}.json");
            let part = part(session, &stretch, number, frames.start);
            let kept = match self.save(name.as_ref(), &part) {
                Err(error) if !is_about_the_folder(&error) => {
                    if let Some([first, second]) = halves(session, &stretch, shortest_s) {
                        open.extend([second, first]);
                        continue;
                    }
                    self.save_frames(name.as_ref(), &part, error)
                }
                kept => kept,
            };
            // After one that is lost, the others can still be saved.
            result = result.and(kept);
            number += 1;
        }
        result
    }

    /// Saves one file in the first folder that takes it. If none does, somebody may make room. Its
    /// frames do not wait for that, because they are the smaller part and may fit at once.
    fn save(&mut self, name: &OsStr, session: &Session) -> Result<()> {
        let mut has_frames = false;
        loop {
            let Err(error) = self.place(name, session) else {
                return Ok(());
            };
            if !is_about_the_folder(&error) {
                return Err(error);
            }
            if !has_frames
                && let Some(frames) = without_sensors(session, &error)
                && self.place(&frames_name(name), &frames).is_ok()
            {
                has_frames = true;
                (self.warn)(FRAMES_ONLY.to_owned());
            }
            self.is_waiting = self.is_waiting && (self.wait)();
            if !self.is_waiting {
                return if has_frames { Ok(()) } else { Err(error) };
            }
        }
    }

    /// Saves the frames of a recording that is refused for its sensor readings. One without any
    /// fails with this error.
    fn save_frames(&mut self, name: &OsStr, session: &Session, error: Error) -> Result<()> {
        match without_sensors(session, &error) {
            Some(frames) => {
                (self.warn)(format!("{error:#}"));
                self.save(&frames_name(name), &frames)?;
                (self.warn)(FRAMES_ONLY.to_owned());
                Ok(())
            }
            None => Err(error),
        }
    }

    /// Tries every folder once. One that fails comes last from then on.
    fn place(&mut self, name: &OsStr, session: &Session) -> Result<()> {
        let mut failure = anyhow!("There is no folder for the recording");
        for _ in 0..self.folders.len() {
            match (self.store)(&self.folders[0], name, session) {
                Ok(path) => {
                    saved(&path, session);
                    return Ok(());
                }
                Err(error) if is_about_the_folder(&error) => {
                    (self.warn)(format!("{error:#}"));
                    self.folders.rotate_left(1);
                    failure = error;
                }
                Err(error) => return Err(error),
            }
        }
        Err(failure)
    }
}

/// When the time of a run began, on the clock that all runs of a recording share.
fn began_s(run: &Run) -> f64 {
    let start_s = |name: &str| run.extras.get(name)?.as_f64();
    let presentmon_s = start_s("time_origin_s");
    let native_s = || start_s("capture_offset_s");
    presentmon_s.or_else(native_s).unwrap_or(0.0)
}

/// The times of the first and the last frame in a stretch of a recording.
fn frames_in(session: &Session, stretch: &Range<f64>) -> Option<Range<f64>> {
    let times = session.runs.iter().flat_map(|run| {
        let began_s = began_s(run);
        run.frames.iter().map(move |frame| began_s + frame.time_s)
    });
    let times = times.filter(|time_s| stretch.contains(time_s));
    times.fold(None, |found: Option<Range<f64>>, time_s| {
        let found = found.unwrap_or(time_s..time_s);
        Some(found.start.min(time_s)..found.end.max(time_s))
    })
}

/// Divides a stretch into two of the same length. Both have frames, as a file needs some. `None` if
/// it is too short for that.
fn halves(session: &Session, stretch: &Range<f64>, shortest_s: f64) -> Option<[Range<f64>; 2]> {
    let frames = frames_in(session, stretch)?;
    let length_s = frames.end - frames.start;
    let middle_s = frames.start + length_s / 2.0;
    (length_s > shortest_s && middle_s > frames.start)
        .then_some([stretch.start..middle_s, middle_s..stretch.end])
}

/// A stretch of a recording as one of its own, with all that was read meanwhile. The whole one has
/// its first frame at `first_s`.
fn part(session: &Session, stretch: &Range<f64>, number: usize, first_s: f64) -> Session {
    let runs = session.runs.iter().enumerate().filter_map(|(index, run)| {
        let began_s = began_s(run);
        // Both ends belong to a window, but the next part begins with this moment.
        let end_s = Some(stretch.end - began_s).filter(|end_s| end_s.is_finite());
        let window = Window {
            start_s: stretch.start - began_s,
            end_s: end_s.map_or(f64::INFINITY, f64::next_down),
        };
        // Not every swap chain has a frame in every part.
        Some((index, edit::cut(run, window).ok()?))
    });
    let mut part = edit::extract_parts(session, runs.collect());
    // An edited copy does not have the details of its capture. Here is no original that would.
    part.metadata.clone_from(&session.metadata);
    part.title = format!("{} · part {number}", session.title);
    if let Some(frames) = frames_in(session, stretch) {
        let (from_s, to_s) = (frames.start - first_s, frames.end - first_s);
        part.warnings.push(format!(
            "This is part {number} of a recording that was too large for one file, from \
             {from_s:.1} to {to_s:.1} s."
        ));
    }
    part
}

/// The name of a file with nothing but the frames of a recording.
fn frames_name(name: &OsStr) -> OsString {
    let stem = Path::new(name).file_stem().unwrap_or_default();
    let mut name = stem.to_owned();
    name.push("-frames.json");
    name
}

/// The frames of a recording that has sensor readings. The file says why these are missing, but not
/// in which folder there was no room for them.
fn without_sensors(session: &Session, error: &Error) -> Option<Session> {
    if session.runs.iter().all(|run| run.sensors.is_empty()) {
        return None;
    }
    let reason = error.root_cause().to_string();
    let reason = reason.trim_end_matches('.');
    let note = format!("The sensor readings of this recording could not be saved. {reason}.");
    let frames = |run: &Run| Run {
        id: run.id.clone(),
        runtime: run.runtime.clone(),
        frames: run.frames.clone(),
        sensors: Vec::new(),
        extras: run.extras.clone(),
    };
    Some(Session {
        title: session.title.clone(),
        comment: session.comment.clone(),
        created: session.created.clone(),
        cpu: session.cpu.clone(),
        gpu: session.gpu.clone(),
        runs: session.runs.iter().map(frames).collect(),
        metadata: session.metadata.clone(),
        warnings: session.warnings.iter().cloned().chain([note]).collect(),
    })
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
    use crate::model::{Frame, Sample, SensorTrack, StreamId};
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

    /// A recording of `hours` as the sources make it: two swap chains one after the other with a
    /// frame every minute, and two sensors that were read every five minutes.
    fn recording(hours: u32) -> Session {
        let run = |swap_chain: &str, minutes: Range<u32>| {
            let began_s = 60.0 * f64::from(minutes.start);
            let time_s = |minute: u32| 60.0 * f64::from(minute) - began_s;
            let sensor = |index: u32| SensorTrack {
                key: format!("/cpu/{index}"),
                name: format!("Core {index}"),
                kind: "Load".into(),
                unit: "%".into(),
                samples: minutes
                    .clone()
                    .step_by(5)
                    .map(|minute| Sample {
                        time_s: time_s(minute),
                        value: Some(f64::from(minute)),
                    })
                    .collect(),
            };
            Run {
                id: StreamId {
                    application: "Game.exe".into(),
                    pid: 7,
                    swap_chain: swap_chain.into(),
                },
                frames: minutes
                    .clone()
                    .map(|minute| Frame {
                        time_s: time_s(minute),
                        present_ms: Some(60_000.0),
                        qpc_ms: Some(1e6 + 60_000.0 * f64::from(minute)),
                        ..Frame::default()
                    })
                    .collect(),
                sensors: vec![sensor(0), sensor(1)],
                extras: [("time_origin_s".to_owned(), (1e3 + began_s).into())].into(),
                ..Run::default()
            }
        };
        let (change, end) = (20 * hours, 60 * hours);
        Session {
            title: "Game".into(),
            created: "2026-12-30T02:00:00.000+00:00".into(),
            runs: vec![run("0xB", change..end), run("0xA", 0..change)],
            metadata: [(
                "capture".to_owned(),
                serde_json::json!({"source": "PresentMon"}),
            )]
            .into(),
            warnings: vec!["Run 2: It began with the launcher.".into()],
            ..Session::default()
        }
    }

    fn values(session: &Session) -> usize {
        let tracks = session.runs.iter().flat_map(|run| &run.sensors);
        tracks.map(|track| track.samples.len()).sum()
    }

    fn frames(session: &Session) -> usize {
        session.runs.iter().map(|run| run.frames.len()).sum()
    }

    /// An error like those of `storage` when a disk fails.
    fn disk_error(code: i32) -> Error {
        Error::from(io::Error::from_raw_os_error(code)).context("Could not save the file")
    }

    /// Keeps a recording with other disks. They take a file or say why not.
    fn keep_with(
        output: &Path,
        others: &[&Path],
        session: &Session,
        disks: &dyn Fn(&Path, &Session) -> Result<()>,
        wait: &dyn Fn() -> bool,
    ) -> Result<()> {
        let chosen = output.parent().unwrap();
        let keeper = Keeper {
            output,
            folders: iter::once(chosen)
                .chain(others.iter().copied())
                .map(Path::to_owned)
                .collect(),
            store: &|folder, name, session| {
                disks(folder, session)?;
                store(folder, name, session)
            },
            wait,
            warn: &warn,
            is_waiting: true,
        };
        keeper.keep(session)
    }

    /// The names of the files in a folder, and what they hold.
    fn files(folder: &Path) -> Vec<(String, Session)> {
        let paths = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path());
        let mut files: Vec<_> = paths
            .map(|path| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (name, storage::open(&path).unwrap())
            })
            .collect();
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        files
    }

    const NOBODY: &dyn Fn() -> bool = &|| false;

    #[test]
    fn a_finished_recording_is_never_thrown_away() {
        let folder = TempDir::new().unwrap();
        // As many values as 130 tracks over 10 hours, with little memory.
        let sensors = (0..7_100_u32)
            .map(|index| SensorTrack {
                key: format!("/x/{index}"),
                name: format!("S{index}"),
                kind: "Load".into(),
                unit: "%".into(),
                samples: vec![Sample {
                    time_s: f64::from(index) / 8e3,
                    value: Some(1.0),
                }],
            })
            .collect();
        let session = Session {
            runs: vec![Run {
                frames: vec![Frame {
                    present_ms: Some(16.7),
                    ..Frame::default()
                }],
                sensors,
                ..Run::default()
            }],
            ..Session::default()
        };
        // The writer can keep sparse clocks separately. Losing their samples merely because
        // the union of timestamps is large would be a regression.
        keep(&folder.path().join("run.json"), &session).unwrap();
        let [(name, saved)] = &files(folder.path())[..] else {
            panic!("expected exactly one intact recording");
        };
        assert_eq!(name, "run.json");
        assert_eq!((frames(saved), values(saved)), (1, 7100));
        assert_eq!(saved.runs[0].sensors.len(), 7100);

        // Exercise the recovery path independently of the writer's choice of clock layout.
        let folder = TempDir::new().unwrap();
        let refuse_sensors = |_: &Path, part: &Session| {
            anyhow::ensure!(values(part) == 0, "Sensor storage limit reached");
            Ok(())
        };
        keep_with(
            &folder.path().join("run.json"),
            &[],
            &session,
            &refuse_sensors,
            NOBODY,
        )
        .unwrap();
        // A single frame cannot be divided, so it is saved without the readings.
        let [(name, saved)] = &files(folder.path())[..] else {
            panic!("not one file");
        };
        assert_eq!(name, "run-frames.json");
        assert_eq!((frames(saved), values(saved)), (1, 0));
        assert!(saved.warnings[0].contains("Sensor storage limit reached"));
        assert!(!saved.warnings[0].contains("run.json"));
    }

    #[test]
    fn a_recording_that_is_too_large_is_kept_in_parts_that_lack_nothing() {
        let folder = TempDir::new().unwrap();
        let session = recording(12);
        // 288 values. The file takes 80, which two halves of two halves have at most.
        let disks = |_: &Path, part: &Session| {
            anyhow::ensure!(values(part) <= 80, "Its sensors are too many");
            Ok(())
        };
        keep_with(
            &folder.path().join("run.json"),
            &[],
            &session,
            &disks,
            NOBODY,
        )
        .unwrap();
        let parts = files(folder.path());
        let names: Vec<_> = parts.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "run-part1.json",
                "run-part2.json",
                "run-part3.json",
                "run-part4.json"
            ]
        );
        assert_eq!(
            parts.iter().map(|(_, part)| frames(part)).sum::<usize>(),
            720
        );
        assert_eq!(
            parts.iter().map(|(_, part)| values(part)).sum::<usize>(),
            288
        );
        let mut minutes = Vec::new();
        for (index, (_, part)) in parts.iter().enumerate() {
            let title = format!("Game · part {}", index + 1);
            assert_eq!((&part.title, &part.created), (&title, &session.created));
            assert_eq!(part.metadata["capture"]["source"], "PresentMon");
            let note = part.warnings.last().unwrap();
            assert!(
                note.starts_with(&format!("This is part {} of", index + 1)),
                "{note}"
            );
            for run in &part.runs {
                // The frames and the readings beside them are still on the clock of the recording.
                let began_s = began_s(run) - 1e3;
                let minute = |time_s: f64| ((began_s + time_s) / 60.0).round();
                minutes.extend(run.frames.iter().map(|frame| minute(frame.time_s) as u32));
                for sample in run.sensors.iter().flat_map(|track| &track.samples) {
                    assert_eq!(sample.value, Some(minute(sample.time_s)));
                }
            }
        }
        minutes.sort_unstable();
        assert!(minutes.into_iter().eq(0..720));
        // The swap chains changed after four hours. Each part has those that it needs, and what is
        // said about one of them.
        let chains = parts.iter().map(|(_, part)| part.runs.len());
        assert!(chains.eq([1, 2, 1, 1]));
        assert_eq!(
            parts[0].1.warnings[0],
            "Before the cut: It began with the launcher."
        );
        assert_eq!(
            parts[1].1.warnings[0],
            "Run 2: Before the cut: It began with the launcher."
        );
        assert_eq!(parts[2].1.warnings.len(), 1);
        assert!(parts[1].1.warnings[1].ends_with("from 10800.0 to 21540.0 s."));
    }

    #[test]
    fn only_a_saved_copy_without_readings_gets_a_terminal_warning() {
        let mut session = recording(1);
        session.runs.truncate(1);
        session.runs[0].frames.truncate(1);
        let output = Path::new("run.json");
        // A single frame cannot be split. Either the writer or the disk can refuse its readings.
        for (disk, capacity, expected) in [
            (false, Some(0), 1),
            (true, Some(0), 1),
            (true, Some(usize::MAX), 0),
            (true, None, 0),
        ] {
            let warnings = std::cell::RefCell::new(Vec::new());
            let keeper = Keeper {
                output,
                folders: vec![PathBuf::new()],
                store: &|folder, name, part| {
                    if capacity.is_some_and(|limit| values(part) <= limit) {
                        Ok(folder.join(name))
                    } else if disk {
                        Err(disk_error(112))
                    } else {
                        bail!("Too many readings")
                    }
                },
                wait: NOBODY,
                warn: &|text| warnings.borrow_mut().push(text),
                is_waiting: true,
            };
            assert_eq!(keeper.keep(&session).is_ok(), capacity.is_some());
            let messages = warnings.into_inner();
            let notices = messages
                .iter()
                .filter(|text| text.contains("without sensor readings"));
            assert_eq!(notices.count(), expected, "{messages:?}");
        }
    }

    #[test]
    fn a_part_that_is_still_refused_goes_without_its_readings() {
        let folder = TempDir::new().unwrap();
        // Whatever the size, no file takes the reading of the minute 300.
        let disks = |_: &Path, part: &Session| {
            let tracks = part.runs.iter().flat_map(|run| &run.sensors);
            let mut samples = tracks.flat_map(|track| &track.samples);
            anyhow::ensure!(samples.all(|s| s.value != Some(300.0)), "It is odd");
            Ok(())
        };
        keep_with(
            &folder.path().join("run.json"),
            &[],
            &recording(12),
            &disks,
            NOBODY,
        )
        .unwrap();
        let parts = files(folder.path());
        assert_eq!(
            parts.iter().map(|(_, part)| frames(part)).sum::<usize>(),
            720
        );
        assert_eq!(
            parts.iter().map(|(_, part)| values(part)).sum::<usize>(),
            286
        );
        let bare: Vec<_> = parts.iter().filter(|(_, part)| values(part) == 0).collect();
        assert!(bare.iter().any(|(_, part)| {
            let note = part.warnings.last().unwrap();
            note == "The sensor readings of this recording could not be saved. It is odd."
        }));
        assert!(parts.len() < 20, "{}", parts.len());
    }

    #[test]
    fn a_disk_that_fails_sends_the_recording_to_the_next_folder() {
        // The disk is full, the drive is not ready, the share is gone, the medium is protected.
        for code in [112, 21, 53, 19] {
            let (chosen, other) = (TempDir::new().unwrap(), TempDir::new().unwrap());
            let disks = |folder: &Path, _: &Session| match folder == chosen.path() {
                true => Err(disk_error(code)),
                false => Ok(()),
            };
            let output = chosen.path().join("run.json");
            let session = recording(1);
            keep_with(&output, &[other.path()], &session, &disks, NOBODY).unwrap();
            assert!(files(chosen.path()).is_empty());
            let saved = files(other.path());
            assert_eq!(saved[0].0, "run.json");
            assert_eq!((frames(&saved[0].1), values(&saved[0].1)), (60, 24));
        }
    }

    #[test]
    fn parts_follow_each_other_to_the_folder_that_works() {
        let (chosen, other) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let attempts = std::cell::Cell::new(0);
        let disks = |folder: &Path, part: &Session| {
            anyhow::ensure!(values(part) <= 150, "Its sensors are too many");
            if folder == chosen.path() {
                attempts.set(attempts.get() + 1);
                return Err(disk_error(53));
            }
            Ok(())
        };
        let output = chosen.path().join("run.json");
        keep_with(&output, &[other.path()], &recording(12), &disks, NOBODY).unwrap();
        assert_eq!(files(other.path()).len(), 2);
        // A share that is gone takes its time to say so.
        assert_eq!(attempts.get(), 1);
    }

    #[test]
    fn a_recording_waits_for_room_as_long_as_somebody_is_there() {
        let asked = std::cell::Cell::new(0);
        let wait = || {
            asked.set(asked.get() + 1);
            true
        };
        // At first there is room for nothing, or for the frames alone.
        for (fits, names) in [
            (false, vec!["run.json"]),
            (true, vec!["run-frames.json", "run.json"]),
        ] {
            asked.set(0);
            let folder = TempDir::new().unwrap();
            let disks = |_: &Path, part: &Session| match asked.get() {
                2 => Ok(()),
                _ if fits && values(part) == 0 => Ok(()),
                _ => Err(disk_error(112)),
            };
            let output = folder.path().join("run.json");
            keep_with(&output, &[], &recording(1), &disks, &wait).unwrap();
            let saved = files(folder.path());
            assert_eq!(
                saved.iter().map(|(name, _)| name).collect::<Vec<_>>(),
                names
            );
            assert_eq!(values(&saved.last().unwrap().1), 24);
        }
    }

    #[test]
    fn without_room_for_all_of_it_the_frames_are_kept() {
        let folder = TempDir::new().unwrap();
        let output = folder.path().join("run.json");
        let asked = std::cell::Cell::new(0);
        let give_up = || {
            asked.set(asked.get() + 1);
            false
        };
        let disks = |_: &Path, part: &Session| match values(part) {
            0 => Ok(()),
            _ => Err(disk_error(112)),
        };
        keep_with(&output, &[], &recording(1), &disks, &give_up).unwrap();
        let [(name, saved)] = &files(folder.path())[..] else {
            panic!("not one file");
        };
        assert_eq!(name, "run-frames.json");
        assert_eq!((frames(saved), values(saved)), (60, 0));
        let note = saved.warnings.last().unwrap();
        assert!(note.starts_with("The sensor readings of this recording could not be saved."));
        assert!(!note.contains("Could not save the file"), "{note}");

        // Nobody is asked again after giving up, and the reason is that of the disk.
        asked.set(0);
        let full = |_: &Path, part: &Session| {
            anyhow::ensure!(values(part) <= 150, "Its sensors are too many");
            Err(disk_error(112))
        };
        let error = keep_with(&output, &[], &recording(12), &full, &give_up).unwrap_err();
        assert!(is_about_the_folder(&error));
        assert_eq!(asked.get(), 1);
        assert_eq!(files(folder.path()).len(), 1);
    }

    #[test]
    fn a_folder_that_is_gone_comes_back_and_a_taken_name_stays() {
        let folder = TempDir::new().unwrap();
        let output = folder
            .path()
            .join("deleted")
            .join("meanwhile")
            .join("run.json");
        keep(&output, &recording(1)).unwrap();
        let first = fs::read(&output).unwrap();
        keep(&output, &recording(2)).unwrap();
        assert_eq!(fs::read(&output).unwrap(), first);
        let saved = files(output.parent().unwrap());
        assert_eq!(saved.len(), 2);
        assert!(saved[0].0.starts_with("RustCapX-Game-"));
        assert_eq!(frames(&saved[0].1), 120);

        // Where a file has the name of the folder, nothing can be saved below it.
        let blocked = output.join("run.json");
        let other = TempDir::new().unwrap();
        let fine = |_: &Path, _: &Session| Ok(());
        keep_with(&blocked, &[other.path()], &recording(1), &fine, NOBODY).unwrap();
        assert_eq!(files(other.path())[0].0, "run.json");
    }

    #[test]
    fn a_recording_has_several_folders_to_go_to() {
        let folders = folders(Path::new("captures/run.json"));
        assert_eq!(folders[0], Path::new("captures"));
        assert!(folders.len() > 2);
        assert!(folders[1..].iter().all(|folder| folder.is_absolute()));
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
