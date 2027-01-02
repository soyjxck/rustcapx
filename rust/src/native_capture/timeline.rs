//! The capture window, the frames inside it, and the session made of them. Nothing here calls
//! Windows. All times are ticks of `QueryPerformanceCounter`, the clock of the events.

use super::calls::{Account, Call, Chain, Ledger, Present, Runtime, Tally};
use super::events::{Providers, Subscription};
use crate::model::{Frame, Metadata, Run, Session, StreamId};
use crate::recording::spacing_s;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

/// The worker looks at least this often for a process that exited or a session that ended.
const POLL: Duration = Duration::from_millis(100);

/// The most frames a preview shows.
const PREVIEW_FRAMES: usize = 1500;
/// It shows the swap chain that presented most in this time. A game that replaces its swap chain
/// would otherwise disappear from it until the new one has more frames than the old one.
const PREVIEW_CHOICE_S: f64 = 2.0;
/// After this time, the last frames of a process are not its current ones any more, although it
/// keeps calling: a minimized one may only test its swap chain, and a runtime may refuse all calls of
/// one whose graphics card is gone.
const PREVIEW_AGE_S: f64 = 3.0;

/// A stretch of time. Both ends belong to it, as in [`crate::model::Window`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub start: i64,
    pub end: i64,
    /// Ticks per second.
    pub frequency: i64,
}

/// What the worker knows each time it wakes up.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Signals {
    pub now: i64,
    /// When the caller asked to stop.
    pub stopped: Option<i64>,
    /// The events cannot be trusted.
    pub fault: bool,
    /// How far the recording reaches, if it takes no more frames.
    pub full: Option<i64>,
    /// ETW delivers no more events.
    pub session_ended: bool,
    pub target_exited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// Sleep, but no longer than this, and look again.
    Wait(Duration),
    End(End),
    /// End without a recording.
    GiveUp,
}

/// Why a recording ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// It covers the whole duration.
    Complete,
    Stopped,
    FrameLimit,
    SessionEnded,
    TargetExited,
}

/// As many ticks as fit into a time, if they can be counted.
fn ticks(duration: Duration, frequency: i64) -> Option<i64> {
    let frequency = u128::try_from(frequency)
        .ok()
        .filter(|frequency| *frequency > 0)?;
    let ticks = duration.as_nanos().checked_mul(frequency)?;
    i64::try_from(ticks / 1_000_000_000).ok()
}

impl Span {
    pub(super) fn new(start: i64, duration: Duration, frequency: i64) -> Result<Self> {
        let end = ticks(duration, frequency)
            .and_then(|ticks| start.checked_add(ticks))
            .context("The performance counter cannot time this capture")?;
        Ok(Self {
            start,
            end,
            frequency,
        })
    }

    /// The moment that comes so long after another one.
    pub(super) fn after(&self, moment: i64, wait: Duration) -> i64 {
        moment.saturating_add(ticks(wait, self.frequency).unwrap_or(i64::MAX))
    }

    fn seconds(&self, ticks: i64) -> f64 {
        ticks as f64 / self.frequency as f64
    }

    fn milliseconds(&self, ticks: i64) -> f64 {
        ticks as f64 * 1000.0 / self.frequency as f64
    }

    /// Whether the capture goes on. A stop that comes with or after the end of the window changes
    /// nothing.
    pub(super) fn step(&self, signals: &Signals) -> Step {
        if signals.fault {
            return Step::GiveUp;
        }
        let end = if signals.stopped.is_some_and(|at| at < self.end) {
            End::Stopped
        } else if signals.now >= self.end {
            End::Complete
        } else if signals.full.is_some() {
            End::FrameLimit
        } else if signals.session_ended {
            End::SessionEnded
        } else if signals.target_exited {
            End::TargetExited
        } else {
            let left = Duration::from_secs_f64(self.seconds(self.end - signals.now));
            // Never zero: the worker must not spin through the last fraction of a millisecond.
            return Step::Wait(left.clamp(Duration::from_millis(1), POLL));
        };
        Step::End(end)
    }

    /// The part of the window that a recording covers which ends like this.
    pub(super) fn cut(self, end: End, signals: &Signals) -> Self {
        let last = match end {
            End::Stopped => signals.stopped,
            // The events arrive late, so the process has made more calls since then.
            End::FrameLimit => signals.full,
            End::Complete | End::SessionEnded | End::TargetExited => None,
        };
        let last = last.unwrap_or(signals.now);
        Self {
            end: last.clamp(self.start, self.end),
            ..self
        }
    }
}

/// The frames of one swap chain, and what became of all calls on it.
struct Stream {
    run: Run,
    tally: Tally,
}

/// Splits the frames by swap chain and times every stream on its own. The one with the most comes
/// first.
fn streams(
    mut calls: Vec<Call>,
    chains: &BTreeMap<Chain, Tally>,
    span: &Span,
    application: &str,
    pid: u32,
) -> Vec<Stream> {
    calls.sort_by_key(|call| (call.present.chain(), call.present.qpc));
    let mut streams: Vec<Stream> = calls
        .chunk_by(|a, b| a.present.chain() == b.present.chain())
        .map(|calls| {
            let chain @ (runtime, address) = calls[0].present.chain();
            let tally = chains.get(&chain).copied().unwrap_or_default();
            // StreamId has no runtime field. Preserve the original hexadecimal address
            // except for a colliding D3D9 stream, leaving existing DXGI IDs intact.
            let swap_chain =
                if runtime == Runtime::D3d9 && chains.contains_key(&(Runtime::Dxgi, address)) {
                    format!("D3D9:0x{address:X}")
                } else {
                    format!("0x{address:X}")
                };
            let id = StreamId {
                application: application.to_owned(),
                pid,
                swap_chain,
            };
            Stream {
                run: run(id, calls, &tally, span),
                tally,
            }
        })
        .collect();
    // Of equally long streams, the one that presented first comes first.
    streams.sort_by(|a, b| {
        let (a, b) = (&a.run.frames, &b.run.frames);
        let by_length = b.len().cmp(&a.len());
        by_length.then_with(|| a[0].time_s.total_cmp(&b[0].time_s))
    });
    streams
}

/// The latest frames of the swap chain that the process presents most with right now, timed as
/// they will be in its run.
pub(super) fn preview(latest: Ledger, span: &Span, application: &str, pid: u32) -> Option<Run> {
    let newest_s = span.seconds(latest.newest()? - span.start);
    let Account { frames, chains, .. } = latest.close();
    let streams = streams(frames, &chains, span, application, pid);
    let last_s = streams
        .iter()
        .filter_map(|stream| stream.run.frames.last())
        .map(|frame| frame.time_s)
        .fold(f64::NEG_INFINITY, f64::max);
    if newest_s - last_s > PREVIEW_AGE_S {
        return None;
    }
    let runs = streams.into_iter().map(|stream| stream.run);
    let mut run = runs.max_by_key(|run| {
        let recent = run
            .frames
            .iter()
            .rev()
            .take_while(|frame| frame.time_s >= last_s - PREVIEW_CHOICE_S);
        (recent.count(), run.frames.len(), run.runtime == "DXGI")
    })?;
    let surplus = run.frames.len().saturating_sub(PREVIEW_FRAMES);
    run.frames.drain(..surplus);
    Some(run)
}

/// The frames of one swap chain, sorted by time.
///
/// Only what the events say is filled in. They cannot tell whether a frame was displayed, dropped
/// or generated, so these fields stay empty. A runtime calling a frame invisible is no exception: it
/// is counted, but nobody followed the frame to the display.
fn run(id: StreamId, calls: &[Call], tally: &Tally, span: &Span) -> Run {
    let mut frames = Vec::with_capacity(calls.len());
    let mut previous: Option<&Present> = None;
    let mut unknown = 0_u64;
    for Call { present, returned } in calls {
        // If events were lost in between, so may calls have been, and the time since the previous
        // known one is no frame time.
        let predecessor = previous.filter(|previous| previous.losses == present.losses);
        unknown += u64::from(previous.is_some() && predecessor.is_none());
        frames.push(Frame {
            time_s: span.seconds(present.qpc - span.start),
            present_ms: predecessor.map(|p| span.milliseconds(present.qpc - p.qpc)),
            in_present_ms: returned.map(|r| span.milliseconds(r.qpc - present.qpc)),
            qpc_ms: Some(span.milliseconds(present.qpc)),
            sync_interval: present
                .sync_interval
                .and_then(|value| i32::try_from(value).ok()),
            ..Frame::default()
        });
        previous = Some(present);
    }
    let mut extras: Metadata = counts(tally)
        .chain([("intervals_lost", unknown)])
        .filter(|(_, count)| *count > 0)
        .map(|(name, count)| (name.to_owned(), Value::from(count)))
        .collect();
    if let Some((_, error)) = tally.first_error {
        extras.insert("first_error".to_owned(), Value::from(code(error)));
    }
    // Time 0 is the start of the capture in every run. This entry moves along when a run is cut,
    // so that parts of streams recorded side by side can still be lined up.
    extras.insert("capture_offset_s".to_owned(), Value::from(0.0));
    Run {
        id,
        runtime: calls[0].present.runtime.name().to_owned(),
        frames,
        extras,
        ..Run::default()
    }
}

/// The names under which the counts of calls are saved.
fn counts(tally: &Tally) -> impl Iterator<Item = (&'static str, u64)> {
    [
        ("test_presents", tally.tests),
        ("still_drawing_presents", tally.still_drawing),
        ("failed_presents", tally.failed),
        ("not_visible_presents", tally.not_visible),
        ("presents_without_result", tally.unanswered),
        ("do_not_wait_presents", tally.do_not_wait),
        ("allow_tearing_presents", tally.allow_tearing),
    ]
    .into_iter()
    .chain((tally.no_flip > 0).then_some(("no_flip_presents", tally.no_flip)))
}

fn code(error: u32) -> String {
    format!("0x{error:08X}")
}

/// The name of an error that `Present` is documented to return, or its code.
fn describe(error: u32) -> String {
    let name = match error {
        0x887A_0001 => "DXGI_ERROR_INVALID_CALL",
        0x887A_0005 => "DXGI_ERROR_DEVICE_REMOVED",
        0x887A_0006 => "DXGI_ERROR_DEVICE_HUNG",
        0x887A_0007 => "DXGI_ERROR_DEVICE_RESET",
        0x8876_0868 => "D3DERR_DEVICELOST",
        0x8876_086C => "D3DERR_INVALIDCALL",
        0x8876_0870 => "D3DDDIERR_DEVICEREMOVED",
        _ => return code(error),
    };
    name.to_owned()
}

/// What ETW counted as not delivered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Lost {
    pub events: u32,
    pub buffers: u32,
}

/// How a capture went, apart from the calls.
#[derive(Debug)]
pub(super) struct Outcome {
    pub application: String,
    pub pid: u32,
    /// What the caller asked for.
    pub duration: Duration,
    /// What the recording covers.
    pub span: Span,
    pub end: End,
    /// `None` if the session ended without telling.
    pub lost: Option<Lost>,
    /// Notices about lost events within the stream.
    pub notices: u32,
    /// The providers and events the session successfully enabled.
    pub providers: Providers,
    /// Returns that were not laid out as published.
    pub unreadable: u64,
    /// What else went wrong, in whole sentences.
    pub warnings: Vec<String>,
}

/// What is known about the ends of the calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Results {
    Recorded,
    /// The session asked for them, and not a single one came.
    Missing,
    /// Windows describes them in an unknown way, so the session did not ask.
    Unavailable,
}

impl Results {
    fn of(account: &Account, returns: bool) -> Self {
        if !returns {
            Self::Unavailable
        } else if account.returns == 0 && account.total().unanswered > 0 {
            Self::Missing
        } else {
            Self::Recorded
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Recorded => "recorded",
            Self::Missing => "missing",
            Self::Unavailable => "unavailable",
        }
    }

    fn warning(self, runtime: &str) -> Option<String> {
        let reason = match self {
            Self::Recorded => return None,
            Self::Missing => "Windows did not report how the Present calls ended.",
            Self::Unavailable => {
                "This version of Windows describes the end of a Present call in a way RustCapX \
                 does not know, so it was not recorded."
            }
        };
        Some(format!(
            "{reason} Calls that {runtime} refused count as frames here, and the time inside Present is \
             missing."
        ))
    }
}

/// The finished recording. Only one without any frame is an error.
pub(super) fn session(account: Account, outcome: Outcome) -> Result<Session> {
    let Outcome {
        application,
        pid,
        duration,
        span,
        end,
        lost,
        notices,
        providers,
        unreadable,
        mut warnings,
    } = outcome;
    let duration_s = duration.as_secs_f64();
    let covered_s = span.seconds(span.end - span.start);
    let dxgi = account
        .chains
        .keys()
        .any(|(runtime, _)| *runtime == Runtime::Dxgi);
    let d3d9 = account
        .chains
        .keys()
        .any(|(runtime, _)| *runtime == Runtime::D3d9);
    let (source, api, runtime) = match (dxgi, d3d9) {
        (true, true) => ("DXGI and D3D9", "DXGI or D3D9", "the runtime"),
        (false, true) => ("D3D9", "D3D9", "D3D9"),
        _ => ("DXGI", "DXGI", "DXGI"),
    };
    let results = Results::of(&account, d3d9 || providers.dxgi == Subscription::Calls);
    let total = account.total();
    let Account {
        frames: calls,
        chains,
        strays,
        left_out,
        forgotten,
        monitored,
        ..
    } = account;
    let frames = calls.len();
    warnings.extend(incomplete_events(lost, notices));

    let streams = streams(calls, &chains, &span, &application, pid);
    if streams.is_empty() {
        let attempted = match (dxgi, d3d9) {
            (false, false) if providers.dxgi == Subscription::Disabled => "D3D9",
            (false, false) if providers.d3d9 != Subscription::Disabled => "DXGI or D3D9",
            _ => api,
        };
        let reason = no_frame(end, &application, pid, covered_s, &total, attempted);
        warnings.insert(0, reason);
        bail!("{}", warnings.join(" "));
    }
    if let Some(reason) = cut_short(end, frames) {
        warnings.insert(
            0,
            format!("The recording ends after {covered_s:.1} of {duration_s:.1} s: {reason}."),
        );
    }
    warnings.extend(results.warning(runtime));
    if dxgi && d3d9 {
        warnings.push(
            "DXGI and D3D9 calls are timed separately. A game using both runtimes may report \
             the same frame twice. Do not add their frame counts."
                .to_owned(),
        );
        if providers.dxgi == Subscription::Starts {
            warnings.push(
                "DXGI returns were unavailable. Refused DXGI calls may count as frames.".to_owned(),
            );
        }
    }
    if unreadable > 0 {
        warnings.push(format!(
            "Reports on the ends of Present calls were not laid out as published and have been \
             ignored ({unreadable})."
        ));
    }
    for (index, stream) in streams.iter().enumerate() {
        // A run that is taken out of the recording keeps the warnings with its number.
        let number = match streams.len() {
            1 => String::new(),
            _ => format!("Run {}: ", index + 1),
        };
        let notes = notes(stream, results).into_iter();
        warnings.extend(notes.map(|note| number.clone() + &note));
    }
    // A monitoring has forgotten its first frames, and nobody evaluates it.
    if !monitored {
        warnings.extend(silence(&streams, covered_s));
    }
    // If Windows reports a loss, that explains them.
    if strays > 0 && notices == 0 && lost == Some(Lost::default()) {
        warnings.push(format!(
            "Present calls ended that nobody saw begin ({strays}). Frame times around them may \
             span more than one call."
        ));
    }
    if left_out > 0 {
        warnings.push(format!(
            "The process used more than {} swap chains. Calls with the others were left out \
             ({left_out}).",
            chains.len()
        ));
    }
    if streams.len() > 1 {
        warnings.push(format!(
            "The process presented with {} swap chains, each a run of its own.",
            streams.len()
        ));
    }

    let mut calls = Metadata::from([("frames".to_owned(), Value::from(frames))]);
    calls.extend(counts(&total).map(|(name, count)| (name.to_owned(), Value::from(count))));
    let mut capture = json!({
        "source": format!("RustCapX ({source} events)"),
        "frame": format!(
            "The start of a {api} Present call, {} {runtime} refused it. Whether the frame was \
             displayed is unknown, and frames that a frame generation presents are not told apart.",
            if results == Results::Recorded { "unless" } else { "even if" }
        ),
        "pid": pid,
        "duration_s": duration_s,
        "covered_s": covered_s,
        "end": match end {
            End::Complete => "complete",
            End::Stopped => "stopped",
            End::FrameLimit => "frame limit",
            End::SessionEnded => "trace session ended",
            End::TargetExited => "process exited",
        },
        // Time 0 of the runs on the performance counter.
        "qpc_start": span.start,
        "qpc_frequency": span.frequency,
        // Null if unknown.
        "events_lost": lost.map(|lost| lost.events),
        "buffers_lost": lost.map(|lost| lost.buffers),
        "loss_notices": notices,
        // A mixed session can have stop events for only one runtime.
        // This reports subscription capability, not receipt of every return.
        "return_tracking": {
            "DXGI": providers.dxgi == Subscription::Calls,
            "D3D9": providers.d3d9 == Subscription::Calls,
        },
        "results": results.name(),
        "results_unreadable": unreadable,
        "returns_without_start": strays,
        // On all swap chains together, also on those that have no frame and so no run.
        "calls": calls,
        "swap_chains": chains.len(),
    });
    if let Some((_, error)) = total.first_error {
        capture["first_error"] = code(error).into();
    }
    if left_out > 0 {
        capture["calls_left_out"] = left_out.into();
    }
    if forgotten > 0 {
        capture["calls_forgotten"] = forgotten.into();
    }
    Ok(Session {
        title: without_exe(&application).to_owned(),
        runs: streams.into_iter().map(|stream| stream.run).collect(),
        metadata: Metadata::from([("capture".to_owned(), capture)]),
        warnings,
        ..Session::default()
    })
}

/// What the reader of one run has to know about its calls, in whole sentences. That the GPU was
/// busy is no reason for one: the process asked to be told, and such a call is no frame.
fn notes(stream: &Stream, results: Results) -> Vec<String> {
    let Stream { run, tally } = stream;
    let runtime = &run.runtime;
    let frames = run.frames.len();
    let mut notes = Vec::new();
    if let Some((_, error)) = tally.first_error {
        notes.push(format!(
            "{runtime} refused Present calls with an error ({}, the first one with {}). They are no \
             frames.",
            tally.failed,
            describe(error)
        ));
    }
    if tally.not_visible > 0 {
        notes.push(format!(
            "According to {runtime}, frames were not visible ({} of {frames}), as when a window is \
             covered or minimized. They count all the same.",
            tally.not_visible
        ));
    }
    if tally.unanswered > 0 && results == Results::Recorded {
        notes.push(format!(
            "It is unknown how some Present calls ended ({} of {frames}). They count as frames, \
             even if {runtime} refused them.",
            tally.unanswered
        ));
    }
    notes
}

/// What the frames do not show because the process called no `Present` at the start or the end of the
/// recording. The swap chains count together: a game that replaces its own goes on presenting.
fn silence(streams: &[Stream], covered_s: f64) -> Option<String> {
    let times = || {
        let frames = streams.iter().flat_map(|stream| &stream.run.frames);
        frames.map(|frame| frame.time_s)
    };
    let first_s = times().fold(f64::INFINITY, f64::min);
    let last_s = times().fold(f64::NEG_INFINITY, f64::max);
    let busiest = streams.first()?;
    crate::recording::silence(
        first_s,
        covered_s - last_s,
        covered_s,
        spacing_s(&busiest.run.frames),
    )
}

/// Why a recording is shorter than asked for, unless the caller wanted it so.
fn cut_short(end: End, frames: usize) -> Option<String> {
    match end {
        End::Complete | End::Stopped => None,
        End::FrameLimit => Some(format!("it holds {frames} frames, the most it can")),
        End::SessionEnded => {
            Some("the trace session ended, although RustCapX did not stop it".to_owned())
        }
        End::TargetExited => Some("the process exited".to_owned()),
    }
}

fn incomplete_events(lost: Option<Lost>, notices: u32) -> Option<String> {
    match lost {
        Some(Lost {
            events: 0,
            buffers: 0,
        }) if notices == 0 => None,
        Some(Lost { events, buffers }) => Some(format!(
            "Windows lost {events} trace events and {buffers} buffers. Frame times are missing \
             where it reported the gap, and others may span more than one Present call."
        )),
        None => Some(
            "Windows did not say whether it lost trace events. If so, frame times may span more \
             than one Present call."
                .to_owned(),
        ),
    }
}

/// Why there is nothing to return.
fn no_frame(
    end: End,
    application: &str,
    pid: u32,
    covered_s: f64,
    total: &Tally,
    api: &str,
) -> String {
    let reason = match end {
        End::Stopped => {
            format!("The capture was stopped before {application} ({pid}) presented through {api}.")
        }
        End::TargetExited => {
            format!("{application} ({pid}) exited before it presented through {api}.")
        }
        End::SessionEnded => format!(
            "The trace session ended before {application} ({pid}) presented through {api}, \
             although RustCapX did not stop it."
        ),
        End::Complete | End::FrameLimit => format!(
            "{application} ({pid}) presented no frame through {api} within {covered_s:.1} s."
        ),
    };
    match (instead(total, api), end) {
        (Some(calls), _) => format!("{reason} {calls}"),
        (None, End::Complete | End::FrameLimit) => format!(
            "{reason} It may be minimized or only the launcher of the game. Verify the game PID \
             and start capture after rendering begins. For OpenGL or Vulkan, try a trusted \
             PresentMon 2 console (CLI: replace --native with --presentmon <EXE>). \
             Native tracing only observes DXGI and D3D9 Present calls."
        ),
        (None, _) => reason,
    }
}

/// What a process without any frame did, if it called `Present` at all.
fn instead(total: &Tally, api: &str) -> Option<String> {
    let refused = total.still_drawing + total.failed;
    let why = match total.first_error {
        Some((_, error)) => format!("the first error was {}", describe(error)),
        None => "the GPU was still busy".to_owned(),
    };
    if total.no_flip > 0 {
        let mut reason = format!(
            "D3D9 calls that suppress a flip or control an overlay were excluded ({}).",
            total.no_flip
        );
        if refused > 0 {
            reason.push_str(&format!(" Other calls were refused ({refused}, {why})."));
        }
        return Some(reason);
    }
    match (total.tests, refused) {
        (0, 0) => None,
        (tests, 0) => Some(format!(
            "It only tested its swap chain (calls with DXGI_PRESENT_TEST: {tests}), as programs do \
             while their window is not visible."
        )),
        (0, _) => Some(format!(
            "{api} refused all its Present calls ({refused}, {why})."
        )),
        (tests, _) => Some(format!(
            "It tested its swap chain (calls with DXGI_PRESENT_TEST: {tests}), and {api} refused \
             all its other Present calls ({refused}, {why})."
        )),
    }
}

fn without_exe(name: &str) -> &str {
    let stem = name.len().saturating_sub(".exe".len());
    match name.split_at_checked(stem) {
        Some((stem, end)) if end.eq_ignore_ascii_case(".exe") && !stem.is_empty() => stem,
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::super::calls::{ALLOW_TEARING, DO_NOT_WAIT, OCCLUDED, Return, STILL_DRAWING, TEST};
    use super::*;

    /// 10 MHz, the usual frequency on Windows 10 and later: 10 000 ticks are 1 ms.
    const MHZ_10: i64 = 10_000_000;
    const MS: i64 = 10_000;

    const DEVICE_REMOVED: u32 = 0x887A_0005;

    /// Two seconds, starting at one second.
    fn window() -> Span {
        Span::new(MHZ_10, Duration::from_secs(2), MHZ_10).unwrap()
    }

    /// A call with the swap chain 0xA, `ms` milliseconds into the window.
    fn at(ms: i64) -> Present {
        Present {
            runtime: Runtime::Dxgi,
            qpc: MHZ_10 + ms * MS,
            swap_chain: 0xA,
            thread: 1,
            flags: 0,
            sync_interval: Some(0),
            losses: 0,
        }
    }

    fn on(swap_chain: u64, ms: i64) -> Present {
        Present {
            swap_chain,
            ..at(ms)
        }
    }

    /// Calls that return after 0.2 ms with these results. That of `None` is not seen.
    fn ledger(span: &Span, calls: &[(Present, Option<u32>)]) -> Ledger {
        let mut ledger = Ledger::new(usize::MAX);
        ledger.begin(span.start, span.end);
        for (present, result) in calls {
            ledger.start(*present);
            if let Some(result) = *result {
                ledger.stop(Return {
                    runtime: present.runtime,
                    qpc: present.qpc + MS / 5,
                    thread: present.thread,
                    result,
                    losses: present.losses,
                });
            }
        }
        ledger
    }

    fn answered(calls: &[(Present, Option<u32>)]) -> Account {
        ledger(&window(), calls).close()
    }

    /// The same with nothing but successful calls.
    fn successful(presents: &[Present]) -> Vec<(Present, Option<u32>)> {
        presents.iter().map(|present| (*present, Some(0))).collect()
    }

    fn runs(account: Account) -> Vec<Run> {
        let Account { frames, chains, .. } = account;
        streams(frames, &chains, &window(), "game.exe", 4711)
            .into_iter()
            .map(|stream| stream.run)
            .collect()
    }

    fn timed(presents: &[Present]) -> Vec<Run> {
        runs(answered(&successful(presents)))
    }

    fn intervals(run: &Run) -> Vec<Option<f64>> {
        run.frames.iter().map(|frame| frame.present_ms).collect()
    }

    fn outcome(end: End) -> Outcome {
        Outcome {
            application: "game.exe".into(),
            pid: 4711,
            duration: Duration::from_secs(2),
            span: window(),
            end,
            lost: Some(Lost::default()),
            notices: 0,
            providers: Providers {
                dxgi: Subscription::Calls,
                ..Providers::default()
            },
            unreadable: 0,
            warnings: Vec::new(),
        }
    }

    /// A capture that ends with the call so many milliseconds into the window.
    fn until(ms: i64) -> Outcome {
        let mut outcome = outcome(End::Complete);
        outcome.span.end = at(ms).qpc;
        outcome
    }

    /// The recording of these calls, which ends with the last one.
    fn recorded(calls: &[(Present, Option<u32>)]) -> Session {
        let last = calls.iter().map(|(present, _)| present.qpc).max();
        let mut outcome = outcome(End::Complete);
        outcome.span.end = last.unwrap_or(outcome.span.end);
        session(answered(calls), outcome).unwrap()
    }

    #[test]
    fn a_frame_lasts_from_one_present_to_the_next() {
        let runs = timed(&[at(0), at(10), at(26), at(27)]);
        assert_eq!(runs.len(), 1);
        assert_eq!(
            intervals(&runs[0]),
            [None, Some(10.0), Some(16.0), Some(1.0)]
        );
        let times: Vec<_> = runs[0].frames.iter().map(|frame| frame.time_s).collect();
        assert_eq!(times, [0.0, 0.01, 0.026, 0.027]);
        assert_eq!(runs[0].frames[0].qpc_ms, Some(1_000.0));
        assert_eq!(runs[0].frames[3].qpc_ms, Some(1_027.0));
        assert_eq!(runs[0].runtime, "DXGI");
        assert_eq!(
            runs[0].id,
            StreamId {
                application: "game.exe".into(),
                pid: 4711,
                swap_chain: "0xA".into(),
            }
        );
        // Nothing to count, only the place of the run in its capture.
        assert_eq!(runs[0].extras.len(), 1);
        assert_eq!(runs[0].extras["capture_offset_s"], 0.0);
    }

    #[test]
    fn swap_chains_are_timed_apart_and_the_busiest_comes_first() {
        // A second window presents between the frames of the game.
        let runs = timed(&[
            on(0xB, 1),
            on(0xA, 2),
            on(0xA, 12),
            on(0xB, 21),
            on(0xA, 22),
            on(0xA, 33),
        ]);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].id.swap_chain, "0xA");
        assert_eq!(
            intervals(&runs[0]),
            [None, Some(10.0), Some(10.0), Some(11.0)]
        );
        assert_eq!(runs[1].id.swap_chain, "0xB");
        assert_eq!(intervals(&runs[1]), [None, Some(20.0)]);
        // Both runs share one time line.
        assert_eq!(runs[1].frames[0].time_s, 0.001);
        assert_eq!(runs[0].frames[0].time_s, 0.002);
    }

    #[test]
    fn of_equally_busy_swap_chains_the_first_to_present_comes_first() {
        let runs = timed(&[on(0xB, 1), on(0xA, 2), on(0xA, 3), on(0xB, 4)]);
        let order: Vec<_> = runs.iter().map(|run| run.id.swap_chain.as_str()).collect();
        assert_eq!(order, ["0xB", "0xA"]);
    }

    #[test]
    fn a_thread_that_changes_processors_does_not_change_the_frames() {
        // The render thread moved to a second processor and back, and the buffer of the second one
        // was delivered first.
        let in_order = [at(0), at(10), at(20), at(30), at(40), at(50)];
        let by_processor = [at(20), at(30), at(0), at(10), at(40), at(50)];
        let runs = timed(&by_processor);
        assert_eq!(runs, timed(&in_order));
        assert_eq!(intervals(&runs[0])[1..], [Some(10.0); 5]);
    }

    #[test]
    fn only_presents_inside_the_window_count() {
        let window = window();
        let tick = |qpc| Present { qpc, ..at(0) };
        let runs = timed(&[
            tick(window.start - 1),
            tick(window.start),
            tick(window.start + 10 * MS),
            tick(window.end),
            tick(window.end + 1),
        ]);
        // Both ends belong to the window. The first frame has no interval although the present
        // before it is known, because that one lies outside.
        assert_eq!(intervals(&runs[0]), [None, Some(10.0), Some(1_990.0)]);
        assert_eq!(runs[0].frames[0].time_s, 0.0);
        assert_eq!(runs[0].frames[2].time_s, 2.0);
        assert!(timed(&[tick(window.start - 1), tick(window.end + 1)]).is_empty());
    }

    #[test]
    fn an_interval_across_lost_events_is_missing_on_every_swap_chain() {
        let later = |present: Present, losses| Present { losses, ..present };
        let runs = timed(&[
            on(0xA, 0),
            on(0xB, 5),
            on(0xA, 10),
            later(on(0xA, 50), 1),
            later(on(0xB, 55), 1),
            later(on(0xA, 60), 1),
            later(on(0xB, 65), 1),
            // Two notices in a row are one gap.
            later(on(0xA, 90), 3),
        ]);
        // Nobody knows whether the 40 and 30 ms were single frames. The frames themselves stay.
        assert_eq!(
            intervals(&runs[0]),
            [None, Some(10.0), None, Some(10.0), None]
        );
        assert_eq!(runs[0].extras["intervals_lost"], 2);
        assert_eq!(intervals(&runs[1]), [None, None, Some(10.0)]);
        assert_eq!(runs[1].extras["intervals_lost"], 1);
    }

    #[test]
    fn a_test_call_is_no_frame() {
        let test = |ms| Present {
            flags: TEST | ALLOW_TEARING,
            ..at(ms)
        };
        let runs = timed(&[test(1), at(10), test(15), test(16), at(20)]);
        assert_eq!(intervals(&runs[0]), [None, Some(10.0)]);
        assert_eq!(runs[0].extras["test_presents"], 3);
        assert!(!runs[0].extras.contains_key("allow_tearing_presents"));
        // A minimized game may do nothing else.
        assert!(timed(&[test(1), test(2)]).is_empty());
    }

    #[test]
    fn a_refused_call_lengthens_the_frame_instead_of_adding_one() {
        let busy = |ms| {
            let call = Present {
                flags: DO_NOT_WAIT,
                ..at(ms)
            };
            (call, Some(STILL_DRAWING))
        };
        let session = recorded(&[
            (at(0), Some(0)),
            // The process tries the next frame again until it is taken.
            busy(10),
            busy(11),
            busy(12),
            (at(14), Some(0)),
            (at(24), Some(0)),
        ]);
        let run = &session.runs[0];
        assert_eq!(intervals(run), [None, Some(14.0), Some(10.0)]);
        assert_eq!(run.extras["still_drawing_presents"], 3);
        assert_eq!(run.extras["do_not_wait_presents"], 3);
        assert!(!run.extras.contains_key("failed_presents"));
        // All is as the process wanted it.
        assert!(session.warnings.is_empty(), "{:?}", session.warnings);
        assert_eq!(session.metadata["capture"]["calls"]["frames"], 3);
    }

    #[test]
    fn an_error_is_no_frame_and_is_reported() {
        let session = recorded(&[
            (at(0), Some(0)),
            (at(10), Some(DEVICE_REMOVED)),
            (at(20), Some(0x8000_4005)),
            (at(500), Some(0)),
        ]);
        let run = &session.runs[0];
        assert_eq!(intervals(run), [None, Some(500.0)]);
        assert_eq!(run.extras["failed_presents"], 2);
        assert_eq!(run.extras["first_error"], "0x887A0005");
        assert_eq!(session.metadata["capture"]["first_error"], "0x887A0005");
        assert_eq!(session.warnings.len(), 1);
        assert!(session.warnings[0].contains("(2, the first one with DXGI_ERROR_DEVICE_REMOVED)"));
        assert_eq!(describe(0x8000_4005), "0x80004005");
    }

    #[test]
    fn an_invisible_frame_is_a_frame_that_nobody_calls_dropped() {
        let session = recorded(&[
            (at(0), Some(0)),
            (at(10), Some(OCCLUDED)),
            (at(20), Some(OCCLUDED)),
        ]);
        let run = &session.runs[0];
        assert_eq!(intervals(run), [None, Some(10.0), Some(10.0)]);
        assert_eq!(run.extras["not_visible_presents"], 2);
        for frame in &run.frames {
            assert_eq!((frame.dropped, frame.display_ms), (None, None));
        }
        assert_eq!(session.warnings.len(), 1);
        assert!(session.warnings[0].contains("not visible (2 of 3)"));
    }

    #[test]
    fn the_time_inside_a_call_ends_with_its_return() {
        let session = recorded(&[(at(0), Some(0)), (at(10), None), (at(20), Some(0))]);
        let run = &session.runs[0];
        let inside: Vec<_> = run.frames.iter().map(|frame| frame.in_present_ms).collect();
        assert_eq!(inside, [Some(0.2), None, Some(0.2)]);
        // The call itself is still one.
        assert_eq!(intervals(run), [None, Some(10.0), Some(10.0)]);
        assert_eq!(run.extras["presents_without_result"], 1);
        assert_eq!(session.warnings.len(), 1);
        assert!(session.warnings[0].contains("how some Present calls ended (1 of 3)"));
    }

    #[test]
    fn a_frame_claims_nothing_the_events_do_not_say() {
        let runs = timed(&[Present {
            flags: ALLOW_TEARING | DO_NOT_WAIT,
            sync_interval: Some(4),
            ..at(5)
        }]);
        // Everything else is None, above all display_ms, dropped, frame_type and tearing.
        assert_eq!(
            runs[0].frames,
            [Frame {
                time_s: 0.005,
                in_present_ms: Some(0.2),
                qpc_ms: Some(1_005.0),
                sync_interval: Some(4),
                ..Frame::default()
            }]
        );
        assert_eq!(runs[0].extras["allow_tearing_presents"], 1);
        assert_eq!(runs[0].extras["do_not_wait_presents"], 1);

        // No sync interval that DXGI accepts.
        let runs = timed(&[Present {
            sync_interval: Some(u32::MAX),
            ..at(5)
        }]);
        assert_eq!(runs[0].frames[0].sync_interval, None);
    }

    /// A preview of successful calls and then of others.
    fn shown(presents: &[Present], others: &[(Present, Option<u32>)]) -> Option<Run> {
        let span = Span::new(MHZ_10, Duration::from_secs(60), MHZ_10).unwrap();
        let mut calls = successful(presents);
        calls.extend(others);
        preview(ledger(&span, &calls), &span, "game.exe", 4711)
    }

    #[test]
    fn the_preview_follows_a_game_to_its_new_swap_chain() {
        assert_eq!(shown(&[], &[]), None);

        // 8 seconds at 100 FPS on the first swap chain, then 1.5 on the second.
        let mut presents: Vec<_> = (0..800).map(|n| on(0xA, n * 10)).collect();
        presents.extend((0..10).map(|n| on(0xB, 8_000 + n * 10)));
        assert_eq!(shown(&presents, &[]).unwrap().id.swap_chain, "0xA");
        presents.extend((10..150).map(|n| on(0xB, 8_000 + n * 10)));
        let run = shown(&presents, &[]).unwrap();
        assert_eq!(run.id.swap_chain, "0xB");
        assert_eq!(run.frames.len(), 150);
        // On the time line of the recording.
        assert_eq!(run.frames[0].time_s, 8.0);
    }

    #[test]
    fn the_preview_holds_the_latest_frames() {
        let presents: Vec<_> = (0..PREVIEW_FRAMES as i64 + 7).map(at).collect();
        let run = shown(&presents, &[]).unwrap();
        assert_eq!(run.frames.len(), PREVIEW_FRAMES);
        assert_eq!(run.frames[0].time_s, 0.007);
        // The frame before it is not shown, but its time is known.
        assert_eq!(run.frames[0].present_ms, Some(1.0));
    }

    #[test]
    fn the_preview_ends_when_a_process_keeps_calling_without_a_frame() {
        let presents: Vec<_> = (0..100).map(|n| at(n * 10)).collect();
        let test = |ms| Present {
            flags: TEST,
            ..at(ms)
        };
        // The last frame came at 990 ms. A minimized game tests its swap chain after that.
        for (call, result) in [(test(3_900), 0), (at(3_900), DEVICE_REMOVED)] {
            assert_eq!(
                shown(&presents, &[(call, Some(result))]).map(|run| run.frames.len()),
                Some(100)
            );
        }
        for (call, result) in [(test(4_000), 0), (at(4_000), DEVICE_REMOVED)] {
            assert_eq!(shown(&presents, &[(call, Some(result))]), None);
        }
        // With its next frame it is back.
        let run = shown(&presents, &[(test(4_000), Some(0)), (at(5_000), Some(0))]);
        assert_eq!(run.map(|run| run.frames.len()), Some(101));
        // It never presented.
        assert_eq!(shown(&[], &[(test(10), Some(0))]), None);
    }

    #[test]
    fn a_window_ends_on_the_tick_its_duration_says() {
        let span = |duration, frequency| Span::new(500, duration, frequency);
        assert_eq!(window().end - window().start, 2 * MHZ_10);
        // 3 579 545 Hz: a fraction of a tick is cut off.
        let odd = span(Duration::from_millis(1), 3_579_545).unwrap();
        assert_eq!(odd.end, 500 + 3_579);
        assert!(span(Duration::from_secs(1), 0).is_err());
        assert!(span(Duration::from_secs(1), -MHZ_10).is_err());
        assert!(span(Duration::MAX, MHZ_10).is_err());
        assert!(Span::new(i64::MAX - 5, Duration::from_secs(1), MHZ_10).is_err());

        assert_eq!(window().after(7, Duration::from_millis(3)), 7 + 3 * MS);
        assert_eq!(window().after(7, Duration::MAX), i64::MAX);
    }

    #[test]
    fn the_worker_wakes_up_for_the_end_of_the_window() {
        let window = window();
        let step = |now| {
            window.step(&Signals {
                now,
                ..Signals::default()
            })
        };
        assert_eq!(step(window.start), Step::Wait(POLL));
        assert_eq!(step(window.end - 100 * MS), Step::Wait(POLL));
        assert_eq!(
            step(window.end - 40 * MS),
            Step::Wait(Duration::from_millis(40))
        );
        // One tick before the end is still inside, and the wait is never zero.
        assert_eq!(step(window.end - 1), Step::Wait(Duration::from_millis(1)));
        assert_eq!(step(window.end), Step::End(End::Complete));
        assert_eq!(step(window.end + 1), Step::End(End::Complete));
    }

    #[test]
    fn a_stop_counts_only_before_the_end_of_the_window() {
        let window = window();
        let stopped = |now, at| {
            let signals = Signals {
                now,
                stopped: Some(at),
                ..Signals::default()
            };
            let Step::End(end) = window.step(&signals) else {
                panic!("the capture goes on");
            };
            (end, window.cut(end, &signals).end)
        };
        // The worker wakes up a little after the caller stopped. What was presented in between
        // does not count.
        let middle = window.start + 500 * MS;
        assert_eq!(stopped(middle + 7, middle), (End::Stopped, middle));
        let (start, end) = (window.start, window.end);
        assert_eq!(stopped(start, start), (End::Stopped, start));
        assert_eq!(stopped(end + 9, end - 1), (End::Stopped, end - 1));
        assert_eq!(stopped(end, end), (End::Complete, end));
        assert_eq!(stopped(end + 9, end + 8), (End::Complete, end));
    }

    #[test]
    fn the_first_reason_to_end_wins() {
        let window = window();
        let mut signals = Signals {
            now: window.end,
            stopped: Some(window.start),
            fault: true,
            full: Some(window.start + 3),
            session_ended: true,
            target_exited: true,
        };
        assert_eq!(window.step(&signals), Step::GiveUp);
        signals.fault = false;
        assert_eq!(window.step(&signals), Step::End(End::Stopped));
        signals.stopped = None;
        assert_eq!(window.step(&signals), Step::End(End::Complete));
        signals.now = window.start + 5;
        assert_eq!(window.step(&signals), Step::End(End::FrameLimit));
        // It reaches as far as the last event it took, not until now.
        assert_eq!(window.cut(End::FrameLimit, &signals).end, window.start + 3);
        signals.full = None;
        assert_eq!(window.step(&signals), Step::End(End::SessionEnded));
        assert_eq!(
            window.cut(End::SessionEnded, &signals).end,
            window.start + 5
        );
        signals.session_ended = false;
        assert_eq!(window.step(&signals), Step::End(End::TargetExited));
        signals.target_exited = false;
        assert_eq!(window.step(&signals), Step::Wait(POLL));
    }

    #[test]
    fn a_clean_capture_has_no_warnings() {
        for (end, name) in [(End::Complete, "complete"), (End::Stopped, "stopped")] {
            let calls = successful(&[at(0), at(1_990)]);
            let session = session(answered(&calls), outcome(end)).unwrap();
            assert!(session.warnings.is_empty(), "{:?}", session.warnings);
            assert_eq!(session.title, "game");
            assert_eq!(session.runs, timed(&[at(0), at(1_990)]));
            let capture = &session.metadata["capture"];
            assert_eq!(capture["end"], name);
            assert_eq!(capture["pid"], 4711);
            assert_eq!(capture["duration_s"], 2.0);
            assert_eq!(capture["covered_s"], 2.0);
            assert_eq!(capture["qpc_start"], MHZ_10);
            assert_eq!(capture["qpc_frequency"], MHZ_10);
            assert_eq!(capture["events_lost"], 0);
            assert_eq!(capture["results"], "recorded");
            assert_eq!(capture["results_unreadable"], 0);
            assert_eq!(capture["returns_without_start"], 0);
            assert_eq!(capture["swap_chains"], 1);
            assert_eq!(capture["calls"]["frames"], 2);
            assert_eq!(capture["calls"]["test_presents"], 0);
            for rare in ["first_error", "calls_left_out", "calls_forgotten"] {
                assert!(capture.get(rare).is_none(), "{rare}");
            }
        }
    }

    #[test]
    fn a_silence_at_either_end_is_reported() {
        let warnings = |presents: &[Present], monitored| {
            let account = Account {
                monitored,
                ..answered(&successful(presents))
            };
            let session = session(account, outcome(End::Complete)).unwrap();
            assert_eq!(session.metadata["capture"]["covered_s"], 2.0);
            session.warnings
        };
        // The game froze after 14 frames and came back when the recording was over.
        let frozen: Vec<_> = (0..14).map(|n| at(n * 10)).collect();
        let told = "No frame came in the last 1.9 of 2.0 s.";
        assert!(warnings(&frozen, false)[0].starts_with(told));
        let late: Vec<_> = (0..14).map(|n| at(1_860 + n * 10)).collect();
        let told = "No frame came in the first 1.9 of 2.0 s.";
        assert!(warnings(&late, false)[0].starts_with(told));
        // A monitoring only has the latest frames and is not evaluated.
        assert!(warnings(&late, true).is_empty());

        // The game replaced its swap chain, which the recording says anyway, and went on.
        let replaced: Vec<_> = (0..200)
            .map(|n| on(if n < 120 { 0xA } else { 0xB }, n * 10))
            .collect();
        let warnings = warnings(&replaced, false);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("2 swap chains"));
        // At two frames per second it takes that long until the next one.
        let slow = successful(&[at(400), at(900), at(1_400)]);
        let slow = session(answered(&slow), outcome(End::Complete)).unwrap();
        assert!(slow.warnings.is_empty(), "{:?}", slow.warnings);
    }

    #[test]
    fn an_early_end_is_reported_and_cuts_the_recording() {
        for (end, reason) in [
            (End::FrameLimit, "it holds 2 frames, the most it can"),
            (
                End::SessionEnded,
                "the trace session ended, although RustCapX did not stop it",
            ),
            (End::TargetExited, "the process exited"),
        ] {
            let mut outcome = outcome(end);
            outcome.span.end = outcome.span.start + 500 * MS;
            let calls = successful(&[at(0), at(10), at(900)]);
            let session = session(ledger(&outcome.span, &calls).close(), outcome).unwrap();
            assert_eq!(
                session.warnings,
                [format!("The recording ends after 0.5 of 2.0 s: {reason}.")]
            );
            assert_eq!(session.runs[0].frames.len(), 2);
            assert_eq!(session.metadata["capture"]["covered_s"], 0.5);
        }
    }

    #[test]
    fn losses_are_reported_even_if_windows_did_not_place_them() {
        let recorded = |lost, notices| {
            let mut outcome = until(10);
            outcome.lost = lost;
            outcome.notices = notices;
            session(answered(&successful(&[at(0), at(10)])), outcome).unwrap()
        };
        let counted = recorded(
            Some(Lost {
                events: 7,
                buffers: 1,
            }),
            0,
        );
        assert_eq!(counted.warnings.len(), 1);
        assert!(counted.warnings[0].starts_with("Windows lost 7 trace events and 1 buffers."));
        assert_eq!(counted.metadata["capture"]["events_lost"], 7);
        assert_eq!(counted.metadata["capture"]["buffers_lost"], 1);

        let noticed = recorded(Some(Lost::default()), 2);
        assert_eq!(noticed.warnings.len(), 1);
        assert_eq!(noticed.metadata["capture"]["loss_notices"], 2);

        // Another program ended the session, and the counters went with it.
        let unknown = recorded(None, 0);
        assert!(unknown.warnings[0].starts_with("Windows did not say"));
        assert!(unknown.metadata["capture"]["events_lost"].is_null());
    }

    #[test]
    fn a_call_that_only_ended_hints_at_a_loss_that_windows_did_not_report() {
        let recorded = |notices| {
            let mut ledger = ledger(&window(), &successful(&[at(0), at(20)]));
            // The start of a call at 10 ms is missing.
            ledger.stop(Return {
                runtime: Runtime::Dxgi,
                qpc: at(11).qpc,
                thread: 1,
                result: 0,
                losses: 0,
            });
            let mut outcome = until(20);
            outcome.notices = notices;
            session(ledger.close(), outcome).unwrap()
        };
        let silent = recorded(0);
        assert_eq!(silent.metadata["capture"]["returns_without_start"], 1);
        assert_eq!(silent.warnings.len(), 1);
        assert!(silent.warnings[0].starts_with("Present calls ended that nobody saw begin (1)."));
        // Nothing is guessed: the interval is the time between the known calls.
        assert_eq!(intervals(&silent.runs[0]), [None, Some(20.0)]);

        let reported = recorded(1);
        assert_eq!(reported.warnings.len(), 1);
        assert!(reported.warnings[0].starts_with("Windows lost"));
    }

    #[test]
    fn a_capture_without_results_says_that_it_counts_every_call() {
        let calls = [(at(0), None), (at(10), None), (at(20), None)];
        for (returns, name) in [(true, "missing"), (false, "unavailable")] {
            let mut outcome = until(20);
            if !returns {
                outcome.providers.dxgi = Subscription::Starts;
            }
            let session = session(answered(&calls), outcome).unwrap();
            let run = &session.runs[0];
            assert_eq!(intervals(run), [None, Some(10.0), Some(10.0)]);
            assert!(run.frames.iter().all(|frame| frame.in_present_ms.is_none()));
            assert_eq!(run.extras["presents_without_result"], 2);
            let capture = &session.metadata["capture"];
            assert_eq!(capture["results"], name);
            let frame = capture["frame"].as_str().unwrap();
            assert!(frame.contains("even if DXGI refused it"), "{frame}");
            // One sentence for all calls instead of one for every run.
            assert_eq!(session.warnings.len(), 1, "{name}");
            assert!(session.warnings[0].contains("Calls that DXGI refused count as frames"));
        }
    }

    #[test]
    fn a_warning_about_one_of_several_swap_chains_names_its_run() {
        let session = recorded(&[
            (on(0xA, 0), Some(0)),
            (on(0xB, 5), Some(OCCLUDED)),
            (on(0xA, 10), Some(0)),
            // Never presents anything, so it has no run.
            (on(0xC, 15), Some(DEVICE_REMOVED)),
            (on(0xA, 20), Some(0)),
        ]);
        assert_eq!(session.runs.len(), 2);
        assert_eq!(session.warnings.len(), 2);
        assert!(session.warnings[0].starts_with("Run 2: According to DXGI, frames were not"));
        assert!(session.warnings[1].contains("2 swap chains"));
        assert_eq!(crate::edit::warnings_for_run(&session, 0).len(), 1);
        let copied = crate::edit::warnings_for_run(&session, 1);
        assert!(copied[0].starts_with("According to DXGI"));

        let capture = &session.metadata["capture"];
        assert_eq!(capture["swap_chains"], 3);
        assert_eq!(capture["calls"]["failed_presents"], 1);
        assert_eq!(capture["first_error"], "0x887A0005");
    }

    #[test]
    fn calls_that_are_not_in_the_recording_are_mentioned() {
        let account = Account {
            left_out: 12,
            forgotten: 34,
            ..answered(&successful(&[at(0), at(10)]))
        };
        let session = session(account, until(10)).unwrap();
        assert_eq!(session.metadata["capture"]["calls_left_out"], 12);
        assert_eq!(session.metadata["capture"]["calls_forgotten"], 34);
        // A monitoring is expected to forget.
        assert_eq!(session.warnings.len(), 1);
        assert!(session.warnings[0].contains("left out (12)"));
    }

    #[test]
    fn a_capture_without_frames_says_why() {
        let failure = |end, calls: &[(Present, Option<u32>)]| {
            let mut outcome = outcome(end);
            outcome.warnings.push("A note.".into());
            let error = session(answered(calls), outcome).unwrap_err();
            error.to_string()
        };
        let late = failure(End::Complete, &[]);
        assert!(late.starts_with("game.exe (4711) presented no frame through DXGI within 2.0 s."));
        assert!(late.contains("It may be minimized"));
        assert!(late.ends_with(" A note."));
        assert_eq!(
            failure(End::TargetExited, &[]),
            "game.exe (4711) exited before it presented through DXGI. A note."
        );
        let stopped = failure(End::Stopped, &[]);
        assert!(stopped.starts_with("The capture was stopped before game.exe"));
        let ended = failure(End::SessionEnded, &[]);
        assert!(ended.starts_with("The trace session ended before game.exe"));

        // What is known is no guess.
        let test = Present {
            flags: TEST,
            ..at(5)
        };
        let minimized = failure(End::Complete, &[(test, Some(OCCLUDED))]);
        assert!(minimized.contains("It only tested its swap chain (calls with DXGI_PRESENT_TEST"));
        assert!(!minimized.contains("It may be minimized"));
        let busy = failure(End::Stopped, &[(at(5), Some(STILL_DRAWING))]);
        assert!(busy.contains("DXGI refused all its Present calls (1, the GPU was still busy)."));
        let removed = failure(
            End::TargetExited,
            &[(test, Some(0)), (at(10), Some(DEVICE_REMOVED))],
        );
        assert!(removed.contains(
            "all its other Present calls (1, the first error was DXGI_ERROR_DEVICE_REMOVED)."
        ));
    }

    #[test]
    fn the_title_is_the_name_of_the_program() {
        assert_eq!(without_exe("Game.EXE"), "Game");
        assert_eq!(without_exe("game"), "game");
        assert_eq!(without_exe("exe"), "exe");
        assert_eq!(without_exe(".exe"), ".exe");
        // Four bytes before the end is the middle of a letter.
        assert_eq!(without_exe("äöüa"), "äöüa");
    }
}
