//! Records the frame times of one process without PresentMon, from the events that DXGI and
//! Direct3D 9 write to Event Tracing for Windows (ETW).
//!
//! [`NativeCapture::start`] opens a real-time trace session of its own and requests `Present_Start`
//! and `Present_Stop` from `dxgi.dll` and `d3d9.dll` for one process. These events mark the start
//! and return of a Present call. The session ends with the recording,
//! whether that is over, stopped, failed or dropped. Nothing is injected, installed or written to a
//! file, no rights are changed, no other process is looked at, and the sessions of other programs
//! are left alone.
//!
//! # What a frame is
//!
//! - One call of `Present` that the runtime did not refuse. Its frame time is the time since the
//!   previous one on the same runtime and swap chain, as in PresentMon's `MsBetweenPresents`.
//!   `in_present_ms` is how long the call took, as in `MsInPresentAPI`.
//! - **A refused call is none.** When a process tries a frame again because the GPU was busy, the
//!   frame time ends with the call that the runtime took. DXGI tests and D3D9 calls flagged
//!   DONOTFLIP, UPDATEOVERLAYONLY or HIDEOVERLAY are excluded. The D3D9 start event does not
//!   report a sync interval, so it stays empty.
//! - **Not a displayed frame.** The events do not tell whether a frame reached the display, was
//!   dropped or was made by a frame generation. These fields stay empty, and the frames that a
//!   frame generation presents through either runtime count like all others.
//! - A frame the runtime called invisible, for example when another window covered it, counts
//!   as well. It is counted separately and not marked as dropped.
//! - A call that has begun but whose return is missing counts, too. It has no result and no
//!   `in_present_ms`.
//! - Each runtime and swap-chain address gets a [`Run`] of its own. When the two runtimes use
//!   the same address, the D3D9 stream ID gets a `D3D9:` prefix. Within one runtime, a new
//!   chain at a reused address continues the old run. The same underlying frame may generate
//!   calls in both runtimes, so the combined call count does not measure unique frames.
//! - Both ends of the recording belong to it, and time 0 is its start in every run. The first frame
//!   of a run has no frame time, because the call before it lies outside.
//! - Nothing is filled in. If ETW reports lost events, the frame times across the gap are missing.
//!   Its total count of losses is in the metadata and, unless it is zero, in the warnings.
//!
//! # What the recording says about itself
//!
//! [`Run::extras`] counts the calls on the swap chain of a run. An entry that would be zero is left
//! out.
//!
//! | Entry | Calls |
//! |---|---|
//! | `test_presents` | with `DXGI_PRESENT_TEST`, counted nowhere else |
//! | `no_flip_presents` | D3D9 calls excluded for no flip or overlay control |
//! | `still_drawing_presents` | refused with `DXGI_ERROR_WAS_STILL_DRAWING` or `D3DERR_WASSTILLDRAWING` |
//! | `failed_presents` | refused with another error; the code of the first is `first_error` |
//! | `not_visible_presents` | frames the runtime called invisible |
//! | `presents_without_result` | that are frames although their return is missing |
//! | `do_not_wait_presents`, `allow_tearing_presents` | with this flag, refused or not |
//! | `intervals_lost` | that are frames without a frame time because events were lost before them |
//!
//! A call that was still going on at the end has no return to miss, so it is not among those.
//!
//! `capture` in [`Session::metadata`] has the same counts for all swap chains together below
//! `calls`, also those of swap chains without any frame, and besides others:
//!
//! - `results`: `recorded`, `missing` if not a single return arrived, or `unavailable` if this
//!   version of Windows describes the event in an unknown way. In the last two cases refused calls
//!   count as frames, as a warning says.
//! - `return_tracking` reports separately for `DXGI` and `D3D9` whether the session requested
//!   returns. A mixed session may receive results for only one runtime.
//! - `results_unreadable`: returns that were not laid out as published and were ignored.
//! - `returns_without_start`: returns of a known thread that belong to no call. If ETW reported no
//!   loss, a warning says so. It is only a hint: whether a runtime writes such a return by itself
//!   has not been checked with a real trace.
//! - `swap_chains`: how many the process called `Present` with.
//! - `calls_left_out` and `calls_forgotten`, only if there are any: calls on swap chains beyond
//!   4096, and those that a monitoring no longer holds.
//!
//! # What it cannot record
//!
//! - OpenGL, most Vulkan programs and DXGI multi-plane overlay presents, which have different
//!   events.
//! - A process that loads its runtime only after the start. ETW switches the events on where it
//!   finds the provider at that moment.
//! - Anything without the right to record events, which administrators and members of the group
//!   "Performance Log Users" have.
//! - A provider with an unknown `Present_Start` layout, or D3D9 with an unknown `Present_Stop`
//!   layout. Either runtime can work without the other. If neither can be enabled the capture
//!   fails. See the sources in `events.rs`.
//!
//! # How the session ends
//!
//! A session belongs to Windows, not to the program that started it. Dropping a capture ends it
//! before the drop returns, so a program has to drop its captures before it exits, also when it
//! uses [`std::process::exit`]. One that is killed leaves its session behind. That records nothing
//! once the recorded process has exited, but it remains one of the eight that Windows lets record
//! each enabled provider at the same time. So the next capture ends it: its name has the ID of the
//! process that started it, and when no process has this ID any more, nobody can miss the session.
//! If another program got the ID, it goes on until that exits, Windows shuts down or
//! `logman stop "<name>" -ets` ends it. RustCapX never ends the session of any other program.

use crate::model::{Run, Session};
use anyhow::{Error, Result, ensure};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use worker::Worker;

// Only `etw` and the start of a worker know Windows, so the other tests run everywhere.
#[cfg_attr(not(windows), allow(dead_code))]
mod calls;
#[cfg(windows)]
mod etw;
#[cfg_attr(not(windows), allow(dead_code))]
mod events;
#[cfg(test)]
mod tests;
#[cfg_attr(not(windows), allow(dead_code))]
mod timeline;
#[cfg_attr(not(windows), allow(dead_code))]
mod worker;

/// The longest recording. One that is meant to run until it is stopped can ask for this.
pub const MAX_DURATION: Duration = Duration::from_secs(24 * 60 * 60);

/// The most frames one recording holds: almost six hours at 144 FPS, which take about 720 MB. It
/// ends there with a warning. Tests and refused calls do not count.
#[cfg(windows)]
const MAX_FRAMES: usize = 3_000_000;
/// The latest events that a monitoring holds. A call has two.
#[cfg(windows)]
const MONITOR_EVENTS: usize = 20_000;

/// A running capture.
///
/// Dropping it discards the recording and ends its trace session before it returns. If Windows is
/// slow to stop delivering events, that can take two to three seconds.
pub struct NativeCapture {
    worker: Worker,
}

/// A trace that drained normally without any native Present events. The CLI
/// can distinguish this case from ETW errors and rejected calls without
/// parsing diagnostic text. A user stop must still inhibit any retry.
#[derive(Debug)]
pub(crate) struct NoNativeEvents {
    pub(crate) covered_s: f64,
    pub(crate) reason: String,
}

impl fmt::Display for NoNativeEvents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for NoNativeEvents {}

/// Windows runs only so many trace sessions at the same time, and only eight of them can record a
/// provider. All these places are taken.
#[derive(Debug)]
pub(crate) struct SessionsTaken(String);

impl fmt::Display for SessionsTaken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SessionsTaken {}

/// What helps against that.
pub(crate) const FREE_A_SESSION: &str = "Close other capture tools. If one of them was killed, its trace session goes on until \
     Windows restarts. In an elevated terminal, logman query -ets lists all sessions and logman \
     stop <name> -ets ends one. Those of RustCapX begin with RustCapX-";

/// Why a capture did not start, in words that are fit for the MCP server. The error itself can
/// contain the name of a process.
pub(crate) fn start_advice(error: &Error) -> String {
    if error.is::<SessionsTaken>() {
        return format!(
            "Native capture could not start because other trace sessions have taken all places \
             Windows has for them. {FREE_A_SESSION}."
        );
    }
    "Native capture could not start. Check that the granted process is running on Windows and \
     this account already has ETW access."
        .to_owned()
}

/// The process that a trace session was started by, which its name tells. `None` if it is not from
/// RustCapX.
///
/// This module calls a session `RustCapX-DXGI-<process ID>-<number>`, and PresentMon is told to
/// call its own `RustCapX-<process ID>-<time>-<number>`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn session_owner(name: &str) -> Option<u32> {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let is_time = |text: &str| u64::from_str_radix(text, 16).is_ok();
    let parts: Vec<&str> = name.split('-').collect();
    let pid = match parts[..] {
        ["RustCapX", "DXGI", pid, number] if is_number(number) => pid,
        ["RustCapX", pid, time, number] if is_time(time) && is_number(number) => pid,
        _ => return None,
    };
    pid.parse().ok().filter(|_| is_number(pid))
}

/// Ends the trace sessions of every RustCapX that was killed, also those of its PresentMon.
#[cfg(windows)]
pub(crate) fn end_abandoned_sessions() {
    etw::end_abandoned();
}

/// Hold the original process ID across the gap between two independent
/// traces, including while opening the user-selected console executable.
#[cfg(windows)]
pub(crate) fn pin_target(pid: u32) -> Result<impl Fn() -> bool> {
    let target = etw::Target::open(pid)?;
    Ok(move || !target.exited())
}

impl NativeCapture {
    /// Starts to record a process. The recording begins right before this function returns.
    ///
    /// Fails, and leaves nothing running, if the duration is zero or longer than [`MAX_DURATION`],
    /// no such process runs, the rights are missing, or neither runtime has a usable provider.
    /// On anything but Windows it always fails.
    pub fn start(pid: u32, duration: Duration) -> Result<Self> {
        Self::start_with_mode(pid, duration, false)
    }

    pub(crate) fn start_with_mode(
        pid: u32,
        duration: Duration,
        monitor_only: bool,
    ) -> Result<Self> {
        ensure!(pid != 0, "The process ID has to be positive");
        ensure!(
            !duration.is_zero() && duration <= MAX_DURATION,
            "A recording has to be longer than 0 and at most {} hours long",
            MAX_DURATION.as_secs() / 3600
        );
        let worker = Worker::start(pid, duration, monitor_only)?;
        Ok(Self { worker })
    }

    /// Ends the recording now. Returns at once. [`Self::try_finish`] has the result as soon as
    /// Windows has handed over the last events, which can take a few seconds. Further calls change
    /// nothing.
    pub fn stop(&self) {
        self.worker.stop();
    }

    /// The result, once. `None` while the capture runs and after the result was handed over.
    ///
    /// A recording that ended early, because the process exited for example, is still a result, and
    /// its warnings say so. It is an error if there is no frame at all or the events were not what
    /// they claimed to be. [`Session::created`] and the names of the hardware stay empty.
    pub fn try_finish(&mut self) -> Option<Result<Session>> {
        self.worker.try_finish()
    }

    /// The latest frames, at most 1500, of the swap chain the process presents most with right now.
    /// `None` before the first frame, after the end, and while the process has presented nothing
    /// for three seconds although it kept calling.
    ///
    /// Windows hands over the events about once per second, so asking more often shows the same
    /// frames.
    pub fn preview(&self) -> Option<Run> {
        self.worker.preview()
    }

    pub(crate) fn has_events(&self) -> bool {
        self.worker.has_events()
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn revision(&self) -> u64 {
        self.worker.revision()
    }
}

impl fmt::Debug for NativeCapture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeCapture").finish_non_exhaustive()
    }
}

/// What a thread left behind when it panicked is still sound: every change is a single step, and
/// a panic while an event is filed fails the capture.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
