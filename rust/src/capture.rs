//! Records one process with the PresentMon console the user chose.
//!
//! [`CaptureHandle::start`] runs PresentMon for exactly one process ID, in a trace session of its
//! own, and reads the rows from its standard output. A worker looks after it until PresentMon has
//! exited, its pipes are read to the end and its trace session is gone, whatever happens in
//! between. Other PresentMon instances and their sessions are left alone. Nothing is injected, no
//! file is written, and no rights are asked for: Windows lets administrators and members of the
//! group "Performance Log Users" record.
//!
//! Every swap chain of the process becomes a [`Run`] of its own, and none is dropped. Its frames
//! are in the order of their presents, also where PresentMon wrote them in another one. A capture
//! that goes wrong after its first frame still returns what it recorded, with a warning, and its
//! `capture` entry in [`Session::metadata`] says how it ended.
//! It identifies the console by file name, the version it was built as (`presentmon_version`) and
//! whole-file SHA-256 (`presentmon_sha256`). Unknown values are null.

mod console;
mod identity;
mod live;
mod recorder;
pub(crate) mod stream;
mod supervisor;
mod system;
#[cfg(test)]
mod tests;

use crate::{
    model::{Metadata, Run, Session},
    native_capture::FREE_A_SESSION,
    recording::{silence, spacing_s, uncovered},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::{Local, SecondsFormat};
use console::Console;
use identity::Identity;
use live::Live;
use recorder::Recorder;
use serde_json::json;
use std::{
    io::Read,
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    process::{self, Command},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use supervisor::{End, FIRST_FRAME_WAIT, Losses, Outcome, Signal, supervise, time_limit};
use system::Target;

/// The longest recording. One that is meant to run until it is stopped can ask for this.
pub const MAX_DURATION: Duration = Duration::from_secs(24 * 60 * 60);

/// This counter is also the time base of both live frame sources.
pub(crate) fn performance_clock_ms() -> Option<f64> {
    let stamp = system::qpc_ms();
    (stamp.is_finite() && stamp > 0.).then_some(stamp)
}

/// PresentMon has a line or two to say. More than this is not kept.
const MAX_MESSAGE_BYTES: usize = 16 * 1024;
/// What it says if Windows has no room for its trace session, `ERROR_NO_SYSTEM_RESOURCES`.
const NO_SESSION_LEFT: &str = "failed to start trace session: error code 1450";

/// What to record, and with what.
#[derive(Debug, Clone)]
pub struct CaptureOptions {
    /// Full path of a PresentMon 2 console executable. It is not searched for.
    pub executable: PathBuf,
    /// The process to record. No other process gets into the recording, not even one of the same
    /// name.
    pub pid: u32,
    /// Length of the recording, counted from the first frame. At most [`MAX_DURATION`].
    pub duration: Duration,
    /// Also record the PC latency of games that report it.
    pub pc_latency: bool,
}

/// A running capture.
///
/// Dropping it discards the recording. That ends PresentMon before it returns, normally within
/// milliseconds, so a program should drop its captures before it exits. If it crashes instead,
/// PresentMon ends by itself: with the recorded process, or some seconds after twice the duration.
#[derive(Debug)]
pub struct CaptureHandle {
    recorder: Arc<Mutex<Recorder>>,
    signals: Sender<Signal>,
    worker: Option<JoinHandle<Result<Session>>>,
}

impl CaptureHandle {
    /// Starts PresentMon. The first batch can take several seconds to arrive.
    ///
    /// Fails if the options cannot work, for example because no such process runs or the
    /// executable is not a PresentMon console. What PresentMon itself objects to, such as missing
    /// rights, is the result of [`Self::try_finish`].
    pub fn start(options: CaptureOptions) -> Result<Self> {
        Self::start_with_mode(options, false)
    }

    pub(crate) fn start_with_mode(options: CaptureOptions, monitor_only: bool) -> Result<Self> {
        ensure!(options.pid != 0, "The process ID has to be positive");
        ensure!(
            !options.duration.is_zero() && options.duration <= MAX_DURATION,
            "A recording has to be longer than 0 and at most {} hours long",
            MAX_DURATION.as_secs() / 3600
        );
        let console = Console::open(&options.executable)?;
        let session = session_name();
        let limit = time_limit(options.duration);
        let arguments = console.arguments(options.pid, &session, limit, options.pc_latency)?;
        let target = Target::open(options.pid)?;
        // Each of them has a place that PresentMon may need.
        #[cfg(windows)]
        crate::native_capture::end_abandoned_sessions();

        // Once, on the bytes already read for option checks, before the trace or its clocks start.
        let identity = if monitor_only {
            Identity::default()
        } else {
            console.identity()
        };
        let mut recorder = Recorder::new(options.pid, target.name(), options.duration);
        if monitor_only {
            recorder.keep_recent();
        }
        let recorder = Arc::new(Mutex::new(recorder));
        let text = Arc::new(Mutex::new(Vec::new()));
        let (signals, received) = mpsc::channel();

        let mut command = Command::new(&options.executable);
        command.args(arguments);
        // Not the folder this program happens to be in, which may be one for downloads.
        if let Some(folder) = options.executable.parent() {
            command.current_dir(folder);
        }
        let (mut live, output, messages) = Live::start(command, session, target, received)?;
        // So far nobody could put another program in the place of the one that was looked at.
        drop(console);
        spawn("presentmon-output", {
            let (recorder, signals) = (Arc::clone(&recorder), signals.clone());
            move || read_output(output, &recorder, &signals)
        })?;
        spawn("presentmon-messages", {
            let (text, signals) = (Arc::clone(&text), signals.clone());
            move || {
                read_messages(messages, &text);
                let _ = signals.send(Signal::MessagesClosed);
            }
        })?;
        let worker = spawn("capture", {
            let recorder = Arc::clone(&recorder);
            let created = Local::now().to_rfc3339_opts(SecondsFormat::Millis, false);
            move || {
                let outcome = supervise(&mut live, options.duration);
                drop(live);
                let recorder = mem::take(&mut *lock(&recorder));
                let messages = split_messages(&lock(&text));
                conclude(&options, identity, created, recorder, &outcome, messages)
            }
        })?;
        Ok(Self {
            recorder,
            signals,
            worker: Some(worker),
        })
    }

    /// Ends the recording early. Returns at once; [`Self::try_finish`] has the result as soon as
    /// the last rows have arrived. Further calls change nothing.
    pub fn stop(&self) {
        let now_s = performance_clock_ms().map(|ms| ms / 1e3);
        let mut recorder = lock(&self.recorder);
        recorder.stopped_s = recorder.stopped_s.or(now_s);
        drop(recorder);
        // Without a receiver the capture has ended already.
        let _ = self.signals.send(Signal::Stop);
    }

    /// The result, once. `None` while the capture runs and after the result was handed over.
    pub fn try_finish(&mut self) -> Option<Result<Session>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        let result = self.worker.take()?.join();
        Some(result.unwrap_or_else(|_| Err(anyhow!("The capture failed unexpectedly"))))
    }

    /// The latest frames, at most 1500, of the swap chain the process presents most with right now.
    /// `None` before the first frame and after the end.
    ///
    /// PresentMon delivers rows about once per second, so asking more often shows the same frames.
    pub fn preview(&self) -> Option<Run> {
        lock(&self.recorder).preview()
    }

    /// Time covered by accepted frame rows across all swap chains. Startup and delivery
    /// delays are outside this clock. A single row is distinct from no rows at all.
    pub fn recorded_seconds(&self) -> Option<f64> {
        let recorder = lock(&self.recorder);
        (recorder.received != 0).then(|| recorder.length_s())
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn revision(&self) -> u64 {
        lock(&self.recorder).received
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.signals.send(Signal::Abort);
            // Without this wait, a program that exits now would leave PresentMon behind.
            let _ = worker.join();
        }
    }
}

/// A name that no other trace session has. PresentMon refuses to start for one that exists.
fn session_name() -> String {
    static CAPTURES: AtomicU32 = AtomicU32::new(0);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!(
        "RustCapX-{}-{:x}-{}",
        process::id(),
        time.as_millis(),
        CAPTURES.fetch_add(1, Ordering::Relaxed)
    )
}

fn spawn<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<JoinHandle<T>> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
        .with_context(|| format!("Could not start the thread {name}"))
}

/// What a thread left behind when it panicked is still worth more than nothing.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads the rows to the end and tells the supervisor, also when a row makes this thread panic.
fn read_output(output: impl Read, recorder: &Mutex<Recorder>, signals: &Sender<Signal>) {
    let report = |signal| {
        // Without a receiver the capture has ended, and only the pipe is still open.
        let _ = signals.send(signal);
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        recorder::record(output, recorder, report)
    }))
    .unwrap_or_else(|_| Err(anyhow!("PresentMon's output could not be processed")));
    report(Signal::OutputClosed(
        result.map_err(|error| format!("{error:#}")),
    ));
}

/// Reads PresentMon's messages to the end and keeps the first ones.
fn read_messages(mut messages: impl Read, text: &Mutex<Vec<u8>>) {
    let mut buffer = [0; 1024];
    while let Ok(count @ 1..) = messages.read(&mut buffer) {
        let mut text = lock(text);
        let room = MAX_MESSAGE_BYTES - text.len();
        text.extend_from_slice(&buffer[..count.min(room)]);
    }
}

/// PresentMon's messages. It breaks a long one into lines and indents all but the first.
fn split_messages(text: &[u8]) -> Vec<String> {
    let mut messages: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(text).lines() {
        let part = line.trim();
        if part.is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace)
            && let Some(message) = messages.last_mut()
        {
            message.push(' ');
            message.push_str(part);
        } else {
            messages.push(part.to_owned());
        }
    }
    messages
}

/// Turns the recording into a session. Frames are kept whatever went wrong around them, which
/// becomes a warning. Only a capture without any frame is an error, with the same details.
fn conclude(
    options: &CaptureOptions,
    identity: Identity,
    created: String,
    mut recorder: Recorder,
    outcome: &Outcome,
    mut messages: Vec<String>,
) -> Result<Session> {
    ensure!(outcome.end != End::Aborted, "The capture was discarded");
    let end = if recorder.is_full() {
        End::Full
    } else {
        outcome.end
    };
    let tally = mem::take(&mut recorder.tally);
    let duration_s = options.duration.as_secs_f64();
    let covered_s = recorder.length_s();
    // Every other reason for the end already says how far the frames reach.
    let length_s = match end {
        End::Full => Some(duration_s),
        End::Stopped => recorder.stopped_after_s(),
        _ => None,
    };
    let last_present_s = recorder.last_present_s();
    let monitor_only = recorder.monitor_only;
    let runs = recorder.into_runs();
    let unreadable = tally.first_unreadable.map(|reason| {
        let rows = rows(tally.unreadable);
        format!("PresentMon wrote {rows} that could not be read. The first one: {reason}.")
    });

    // It concerns names and the end of the process, which are found out here without these rights.
    messages.retain(|message| !message.starts_with("warning: PresentMon requires elevated"));

    let Some(run) = runs.first() else {
        let mut reasons = vec![no_frame(options.pid, outcome) + "."];
        if never_recorded(outcome) {
            reasons.push(
                "PresentMon opened no trace session and had to be terminated. It may have been \
                 waiting for a message box or a virus scanner."
                    .into(),
            );
        } else if outcome.terminated {
            reasons.push("PresentMon had to be terminated.".into());
        }
        reasons.extend(lost_events(
            outcome,
            "its frames may be among them. A trace session that another program left behind can \
             cause this until it is ended or Windows restarts",
        ));
        reasons.extend(broken_output(outcome));
        reasons.extend(unreadable);
        if messages
            .iter()
            .any(|message| message.contains(NO_SESSION_LEFT))
        {
            reasons.push(format!("All trace sessions are taken. {FREE_A_SESSION}."));
        }
        // Without a session nothing is left of it, whatever Windows answers for its name.
        let had_session = !messages
            .iter()
            .any(|message| message.starts_with("error: failed to start trace session"));
        reasons.extend(left_behind(outcome, had_session));
        reasons.extend(messages.into_iter().map(quote));
        bail!("{}", reasons.join(" "));
    };
    let title = match run.id.application.as_str() {
        "" => format!("Process {}", options.pid),
        name => without_exe(name).to_owned(),
    };

    let mut warnings = Vec::new();
    warnings.extend(incomplete(end, outcome).map(|reason| {
        format!("The recording ends after {covered_s:.1} of {duration_s:.1} s: {reason}.")
    }));
    // A monitoring has forgotten its first frames, and nobody evaluates it.
    if !monitor_only {
        warnings.extend(length_s.and_then(|length_s| {
            let quiet_s = length_s - last_present_s;
            silence(0.0, quiet_s, length_s, spacing_s(&run.frames))
        }));
        warnings.extend(describe_gaps(&runs));
    }
    warnings.extend(lost_events(outcome, "frames may be missing or wrong"));
    if outcome.terminated {
        warnings.push("PresentMon had to be terminated. The last frames may be missing.".into());
    } else if !outcome.output_closed {
        warnings.push("PresentMon's output stayed open. The last frames may be missing.".into());
    }
    warnings.extend(broken_output(outcome));
    warnings.extend(left_behind(outcome, true));
    warnings.extend(unreadable);
    if tally.foreign > 0 {
        let rows = rows(tally.foreign);
        warnings.push(format!(
            "PresentMon also wrote {rows} of other processes, left out here."
        ));
    }
    if tally.late > 0 {
        let rows = rows(tally.late);
        let order = if tally.timed {
            " by their presents and the intervals around the late ones counted again"
        } else {
            ", but the intervals around the late ones may be wrong"
        };
        warnings.push(format!(
            "PresentMon wrote {rows} after a later one. The frames were sorted{order}."
        ));
    }
    let derived_intervals = tally.note.is_some();
    warnings.extend(tally.note);
    if runs.iter().any(|run| {
        let runtime = run.runtime.trim();
        runtime.is_empty()
            || runtime.eq_ignore_ascii_case("Other")
            || runtime.eq_ignore_ascii_case("Unknown")
    }) {
        warnings.push(
            "PresentMon did not identify the graphics runtime for at least one run. \
             An unspecified runtime cannot distinguish Vulkan from OpenGL or other APIs. \
             Check the game's graphics settings to verify the renderer."
                .into(),
        );
    }
    if runs.len() > 1 {
        warnings.push(describe_swap_chains(&runs));
    }
    warnings.extend(messages.into_iter().map(quote));

    let losses = outcome.losses;
    let capture = json!({
        "source": "PresentMon",
        "executable": options.executable.file_name().map(|name| name.to_string_lossy()),
        "presentmon_version": identity.version,
        "presentmon_sha256": identity.sha256,
        "pid": options.pid,
        "pc_latency": options.pc_latency,
        "duration_s": duration_s,
        "covered_s": covered_s,
        "end": end_name(end),
        "presentmon_exit_code": outcome.exit_code,
        "rows_outside": tally.outside,
        "rows_foreign": tally.foreign,
        "rows_unreadable": tally.unreadable,
        "rows_late": tally.late,
        "derived_intervals": derived_intervals,
        // Null if unknown.
        "events_lost": losses.map(|losses| losses.events),
        "buffers_lost": losses.map(|losses| losses.buffers),
    });
    Ok(Session {
        title,
        created,
        runs,
        metadata: Metadata::from([("capture".to_owned(), capture)]),
        warnings,
        ..Default::default()
    })
}

fn quote(message: String) -> String {
    format!("PresentMon: {message}")
}

fn rows(count: usize) -> String {
    match count {
        1 => "1 row".into(),
        _ => format!("{count} rows"),
    }
}

/// What Windows lost, if it lost anything, and what that means.
fn lost_events(outcome: &Outcome, meaning: &str) -> Option<String> {
    let Losses { events, buffers } = outcome.losses.filter(Losses::any)?;
    Some(format!(
        "Windows lost trace events ({events}) and buffers ({buffers}), so {meaning}."
    ))
}

/// Why the last rows of PresentMon could not be read, unless that is what ended the capture.
fn broken_output(outcome: &Outcome) -> Option<String> {
    let error = outcome.output_error.as_ref()?;
    if outcome.end == End::OutputFailed {
        return None;
    }
    Some(format!(
        "PresentMon's output broke off. The last frames may be missing: {error}."
    ))
}

/// What may go on running, which the user has to know however the capture went.
fn left_behind(outcome: &Outcome, had_session: bool) -> Vec<String> {
    let mut warnings = Vec::new();
    if outcome.exit_code.is_none() {
        warnings.push("PresentMon does not react and may still be running.".into());
    }
    if let Some(error) = outcome.session_error.as_ref().filter(|_| had_session) {
        warnings.push(format!(
            "PresentMon's trace session could not be ended and may run until Windows restarts: \
             {error}."
        ));
    }
    warnings
}

/// Whether PresentMon did not get as far as its trace session. Otherwise there was one to end.
fn never_recorded(outcome: &Outcome) -> bool {
    outcome.terminated && outcome.losses.is_none() && outcome.session_error.is_none()
}

fn end_name(end: End) -> &'static str {
    match end {
        End::Full => "complete",
        End::FrameLimit => "frame limit",
        End::Stopped => "stopped",
        End::Aborted => "discarded",
        End::NoFrame => "first frame too late",
        End::Quiet => "process stopped presenting",
        End::TargetExited => "process exited",
        End::PresentMonExited => "PresentMon exited",
        End::OutputFailed => "output unusable",
    }
}

/// Why a recording is shorter than asked for, unless the user wanted it so.
fn incomplete(end: End, outcome: &Outcome) -> Option<String> {
    Some(match end {
        End::Full | End::Stopped | End::Aborted => return None,
        End::FrameLimit => format!("it holds {} frames, the most it can", recorder::MAX_FRAMES),
        End::NoFrame => format!(
            "its first frame came when the wait of {} s for it was over",
            FIRST_FRAME_WAIT.as_secs()
        ),
        // PresentMon can also hold frames back that were presented.
        End::Quiet => "no frame came after that".into(),
        End::TargetExited => "the process exited".into(),
        End::PresentMonExited => format!("PresentMon ended by itself with {}", exit_code(outcome)),
        End::OutputFailed => outcome.output_error.clone().unwrap_or_default(),
    })
}

/// Why there is nothing to return.
fn no_frame(pid: u32, outcome: &Outcome) -> String {
    let seconds = FIRST_FRAME_WAIT.as_secs();
    match outcome.end {
        End::Stopped => format!(
            "Capture stopped before RustCapX received a frame from PresentMon for process {pid}. \
             Initial results can take several seconds. Wait for the first frame before stopping"
        ),
        End::TargetExited => format!("Process {pid} exited without a usable frame from PresentMon"),
        End::PresentMonExited => {
            let code = exit_code(outcome);
            format!("PresentMon ended with {code} without a usable frame for process {pid}")
        }
        End::OutputFailed => outcome.output_error.clone().unwrap_or_default(),
        // The cause lies elsewhere, and the process may well have presented.
        _ if never_recorded(outcome) || outcome.losses.is_some_and(|losses| losses.any()) => {
            format!("PresentMon reported no frame of process {pid} within {seconds} s")
        }
        _ => format!(
            "PresentMon reported no frame of process {pid} within {seconds} s. It may be minimized, or only \
             the launcher of the game. Check the rendering process ID and retry during active gameplay. \
             Some Vulkan and OpenGL paths may produce no usable PresentMon rows"
        ),
    }
}

/// Windows ends a program that crashed with a code like 0xC0000005.
fn exit_code(outcome: &Outcome) -> String {
    match outcome.exit_code {
        Some(code @ 0..=0xFFFF) => format!("exit code {code}"),
        Some(code) => format!("exit code 0x{code:08X}"),
        None => "an unknown exit code".into(),
    }
}

/// A warning for every run with time between its frames that PresentMon said nothing about.
fn describe_gaps(runs: &[Run]) -> Vec<String> {
    let gaps = runs.iter().map(|run| uncovered(&run.frames)).enumerate();
    gaps.filter(|(_, (gaps, _))| *gaps > 0)
        .map(|(index, (gaps, gaps_s))| {
            // A run that is taken out of the recording keeps the warning with its number.
            let number = match runs.len() {
                1 => String::new(),
                _ => format!("Run {}: ", index + 1),
            };
            let plural = if gaps == 1 { "" } else { "s" };
            format!(
                "{number}PresentMon reported no frame for {gaps_s:.1} s, in {gaps} gap{plural}. \
                 The results do not include this time, even if the game froze."
            )
        })
        .collect()
}

fn describe_swap_chains(runs: &[Run]) -> String {
    // Record-wide notes can survive on a single-run copy. Each run already
    // has its own frame count and identifier, so don't repeat them here.
    format!(
        "The process presented with {} swap chains, each a run of its own.",
        runs.len()
    )
}

/// The name of an executable as the title of its recording.
fn without_exe(name: &str) -> &str {
    let path = Path::new(name);
    let is_exe = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
    if is_exe {
        &name[..name.len() - ".exe".len()]
    } else {
        name
    }
}
