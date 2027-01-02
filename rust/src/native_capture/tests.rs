//! Whole captures that only exist on paper: the bytes of events go in, a session comes out. Nothing
//! here calls Windows, starts a trace or looks at another process.

use super::calls::{DO_NOT_WAIT, OCCLUDED, STILL_DRAWING, TEST};
use super::events::{
    D3D9, D3D9_START, D3D9_STOP, DXGI, Event, Identity, LOST_EVENT, PRESENT_START, PRESENT_STOP,
    Providers, Recorder, Subscription,
};
use super::timeline::{Lost, Span};
use super::worker::{Control, Host, Job, Request, Worker, supervise};
use super::*;
use anyhow::anyhow;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

const PID: u32 = 4711;
/// At 10 MHz, the usual frequency of the performance counter.
const FREQUENCY: i64 = 10_000_000;
const MS: i64 = FREQUENCY / 1000;
/// When every recording begins.
const START: i64 = 77 * FREQUENCY;

/// Results of a call.
const OK: u32 = 0;
const DEVICE_REMOVED: u32 = 0x887A_0005;
/// Two swap chains.
const A: u64 = 0xA;
const B: u64 = 0xB;

/// The moment so many milliseconds after the start of the recording.
fn at(ms: f64) -> i64 {
    START + (ms * MS as f64).round() as i64
}

fn ticks(duration: Duration) -> i64 {
    duration.as_micros() as i64 * MS / 1000
}

/// An event on its way from the recorded process.
#[derive(Debug, Clone)]
struct Wire {
    provider: u128,
    identity: Identity,
    pid: u32,
    thread: u32,
    qpc: i64,
    payload: Vec<u8>,
}

impl Wire {
    fn event(&self) -> Event<'_> {
        Event {
            provider: self.provider,
            identity: self.identity,
            pid: self.pid,
            thread: self.thread,
            qpc: self.qpc,
            pointer: 8,
            payload: &self.payload,
        }
    }

    fn is_start(&self) -> bool {
        self.identity == PRESENT_START.identity
    }
}

/// The start of a call in a 64-bit process.
fn begins(thread: u32, swap_chain: u64, flags: u32, ms: f64) -> Wire {
    let mut payload = swap_chain.to_le_bytes().to_vec();
    // Flags, SyncInterval, DirtyRects, ScrollRects.
    for field in [flags, 1, 0, 0] {
        payload.extend(field.to_le_bytes());
    }
    Wire {
        provider: DXGI,
        identity: PRESENT_START.identity,
        pid: PID,
        thread,
        qpc: at(ms),
        payload,
    }
}

fn returns(thread: u32, result: u32, ms: f64) -> Wire {
    Wire {
        identity: PRESENT_STOP.identity,
        payload: result.to_le_bytes().to_vec(),
        ..begins(thread, 0, 0, ms)
    }
}

/// A call that takes 2 ms.
fn call(thread: u32, swap_chain: u64, result: u32, ms: f64) -> [Wire; 2] {
    [
        begins(thread, swap_chain, 0, ms),
        returns(thread, result, ms + 2.0),
    ]
}

/// The same thread and address as the first DXGI stream, but the D3D9 wire format.
fn d3d9_call(ms: f64, flags: u32, result: u32) -> [Wire; 2] {
    let mut payload = A.to_le_bytes().to_vec();
    payload.extend(flags.to_le_bytes());
    [
        Wire {
            provider: D3D9,
            identity: D3D9_START.identity,
            payload,
            ..begins(1, A, 0, ms)
        },
        Wire {
            provider: D3D9,
            identity: D3D9_STOP.identity,
            ..returns(1, result, ms + 4.0)
        },
    ]
}

/// What ETW itself writes behind a gap.
fn notice(ms: f64) -> Wire {
    Wire {
        provider: LOST_EVENT,
        identity: Identity {
            id: 0,
            version: 0,
            opcode: 32,
            task: 0,
        },
        pid: 0,
        payload: Vec::new(),
        ..begins(0, 0, 0, ms)
    }
}

/// 100 frames in every second, the first one 5 ms after the start.
fn steady(seconds: u32) -> Vec<Wire> {
    (0..100 * seconds)
        .flat_map(|n| call(1, A, OK, 10.0 * f64::from(n) + 5.0))
        .collect()
}

/// A recording of two seconds.
fn job() -> Job {
    let duration = Duration::from_secs(2);
    Job {
        application: "game.exe".to_owned(),
        pid: PID,
        duration,
        span: Span::new(START, duration, FREQUENCY).unwrap(),
        warnings: Vec::new(),
    }
}

/// Windows during a capture. Its clock moves when the worker waits.
struct Script {
    now: i64,
    recorder: Arc<Mutex<Recorder>>,
    control: Arc<Control>,
    /// The events in the order of delivery, each with the time at which it is due.
    deliveries: VecDeque<(i64, Wire)>,
    /// When the recorded process exits.
    exits: Option<i64>,
    /// When another program ends the trace session.
    ended_elsewhere: Option<i64>,
    /// When the caller stops the capture, or drops it.
    stops: Option<i64>,
    gives_up: Option<i64>,
    /// How long ETW needs for the last events. `None` if it never gets done.
    lag: Option<i64>,
    lost: Lost,
    /// Why Windows does not end the session.
    refusal: Option<&'static str>,
    delivery_error: Option<&'static str>,
    /// How often the worker ended the session, and when that worked.
    ends: usize,
    ended: Option<i64>,
    closed: bool,
}

impl Script {
    /// ETW hands over its buffers once per second, and what is left after the end of the session.
    fn new(events: impl IntoIterator<Item = Wire>) -> Self {
        let due = |wire: &Wire| {
            let seconds = (wire.qpc - START).div_euclid(FREQUENCY) + 1;
            START + seconds * FREQUENCY
        };
        Self {
            now: START,
            recorder: Arc::new(Mutex::new(Recorder::new(PID, 1000, Providers::BOTH))),
            control: Arc::default(),
            deliveries: events.into_iter().map(|wire| (due(&wire), wire)).collect(),
            exits: None,
            ended_elsewhere: None,
            stops: None,
            gives_up: None,
            lag: Some(20 * MS),
            lost: Lost::default(),
            refusal: None,
            delivery_error: None,
            ends: 0,
            ended: None,
            closed: false,
        }
    }

    /// Follows the capture to its end.
    fn play(&mut self, job: Job) -> Result<Session> {
        lock(&self.recorder)
            .ledger
            .begin(job.span.start, job.span.end);
        let (recorder, control) = (Arc::clone(&self.recorder), Arc::clone(&self.control));
        let result = supervise(self, job, &recorder, &control);
        // Nobody else ends the session, and the worker does so once at most.
        assert!(self.ends <= 1);
        if result.is_ok() {
            assert_eq!(self.ends, 1);
            assert!(self.closed);
            // An event that comes even later is taken by nobody.
            let mut recorder = lock(&self.recorder);
            recorder.record(&begins(1, A, 0, 1.0).event());
            assert_eq!(recorder.ledger.newest(), None);
        }
        result
    }

    /// When the trace session was over, whoever ended it.
    fn over(&self) -> Option<i64> {
        let elsewhere = self.ended_elsewhere.filter(|at| *at <= self.now);
        [self.ended, elsewhere].into_iter().flatten().min()
    }

    /// Moves the clock and lets everything happen that is due by then.
    fn move_to(&mut self, moment: i64) {
        self.now = self.now.max(moment);
        let due = self.now.min(self.over().unwrap_or(i64::MAX));
        while self.deliveries.front().is_some_and(|(at, _)| *at <= due) {
            if let Some((_, wire)) = self.deliveries.pop_front() {
                lock(&self.recorder).record(&wire.event());
            }
        }
        // As `Worker::stop` and the drop of a worker do it.
        if let Some(at) = self.stops.filter(|at| *at <= self.now) {
            lock(&self.recorder).ledger.cut(at);
            self.control.change(|request| {
                request.stopped.get_or_insert(at);
            });
        }
        if self.gives_up.is_some_and(|at| at <= self.now) {
            self.control.change(|request| request.abandoned = true);
        }
    }
}

impl Host for Script {
    fn now(&mut self) -> i64 {
        self.now
    }

    fn target_exited(&mut self) -> bool {
        self.exits.is_some_and(|at| at <= self.now)
    }

    fn delivered(&mut self, patience: Duration) -> bool {
        self.move_to(self.now + ticks(patience));
        let (Some(over), Some(lag)) = (self.over(), self.lag) else {
            return false;
        };
        if self.now < over + lag {
            return false;
        }
        // All that was written before the end of the session.
        while let Some((_, wire)) = self.deliveries.pop_front() {
            if wire.qpc <= over {
                lock(&self.recorder).record(&wire.event());
            }
        }
        true
    }

    fn wait(&mut self, control: &Control, patience: Duration) -> Request {
        // A wish wakes the worker up.
        let moment = [self.stops, self.gives_up]
            .into_iter()
            .flatten()
            .filter(|at| *at > self.now)
            .fold(self.now + ticks(patience), i64::min);
        self.move_to(moment);
        control.wait(Duration::ZERO)
    }

    fn end_session(&mut self) -> Result<Option<Lost>> {
        self.ends += 1;
        // That takes a moment, in which the process goes on.
        self.move_to(self.now + 5 * MS);
        if self.over().is_some() {
            return Ok(None);
        }
        if let Some(reason) = self.refusal {
            return Err(anyhow!(reason));
        }
        self.ended = Some(self.now);
        Ok(Some(self.lost))
    }

    fn end_delivery(&mut self) -> Option<anyhow::Error> {
        self.closed = true;
        self.delivery_error.map(|reason| anyhow!(reason))
    }
}

#[test]
fn a_whole_capture_becomes_a_recording() {
    // The process goes on after the end of the window.
    let mut script = Script::new(steady(3));
    let session = script.play(job()).unwrap();
    assert!(session.warnings.is_empty(), "{:?}", session.warnings);
    assert_eq!(session.title, "game");
    assert_eq!(session.runs.len(), 1);
    let run = &session.runs[0];
    assert_eq!(run.id.swap_chain, "0xA");
    assert_eq!(run.frames.len(), 200);
    assert_eq!(run.frames[0].time_s, 0.005);
    assert_eq!(run.frames[0].present_ms, None);
    for frame in &run.frames[1..] {
        assert_eq!(frame.present_ms, Some(10.0));
    }
    for frame in &run.frames {
        assert_eq!(frame.in_present_ms, Some(2.0));
        assert_eq!((frame.display_ms, frame.dropped), (None, None));
        assert_eq!((&frame.frame_type, frame.tearing), (&None, None));
    }
    let capture = &session.metadata["capture"];
    assert_eq!(capture["end"], "complete");
    assert_eq!(capture["covered_s"], 2.0);
    assert_eq!(capture["results"], "recorded");
    assert_eq!(script.ended, Some(job().span.end + 5 * MS));
}

#[test]
fn a_game_that_stops_presenting_before_the_end_is_reported() {
    // Frames for one second, then nothing for the second half of the window.
    let session = Script::new(steady(1)).play(job()).unwrap();
    assert_eq!(session.runs[0].frames.last().unwrap().time_s, 0.995);
    assert_eq!(session.metadata["capture"]["end"], "complete");
    assert_eq!(session.metadata["capture"]["covered_s"], 2.0);
    assert_eq!(
        session.warnings,
        [
            "No frame came in the last 1.0 of 2.0 s. The results do not include this time, even if \
          the game froze."
        ]
    );

    // The same freeze goes on when the user gives up.
    let mut script = Script::new(steady(1));
    script.stops = Some(at(1_800.0));
    let session = script.play(job()).unwrap();
    assert!(session.warnings[0].starts_with("No frame came in the last 0.8 of 1.8 s."));
}

#[test]
fn the_order_in_which_etw_delivers_changes_nothing() {
    let written = steady(2);
    let expected = Script::new(written.clone()).play(job()).unwrap();
    // Every third event comes from another processor, whose buffers are delivered last.
    let (late, early): (Vec<_>, Vec<_>) = written
        .into_iter()
        .enumerate()
        .partition(|(n, _)| n % 3 == 0);
    let delivered = early.into_iter().chain(late).map(|(_, wire)| wire);
    assert_eq!(Script::new(delivered).play(job()).unwrap(), expected);
}

#[test]
fn tries_that_dxgi_refuses_change_neither_the_frames_nor_their_times() {
    // Every 10 ms the process tries three times to present a frame, and the third one works.
    let events = (0..200).flat_map(|n| {
        let ms = 10.0 * f64::from(n);
        [(0.0, STILL_DRAWING), (1.0, STILL_DRAWING), (2.0, OK)]
            .into_iter()
            .flat_map(move |(later, result)| {
                [
                    begins(1, A, DO_NOT_WAIT, ms + later),
                    returns(1, result, ms + later + 0.5),
                ]
            })
    });
    let session = Script::new(events).play(job()).unwrap();
    assert!(session.warnings.is_empty(), "{:?}", session.warnings);
    let run = &session.runs[0];
    assert_eq!(run.frames.len(), 200);
    assert_eq!(run.frames[0].time_s, 0.002);
    for frame in &run.frames[1..] {
        assert_eq!(frame.present_ms, Some(10.0));
        assert_eq!(frame.in_present_ms, Some(0.5));
    }
    assert_eq!(run.extras["still_drawing_presents"], 400);
    assert_eq!(run.extras["do_not_wait_presents"], 600);
}

#[test]
fn d3d9_times_accepted_presents_without_assuming_a_sync_interval() {
    let events = [
        d3d9_call(0.0, 1, OK),
        d3d9_call(5.0, 1, 0x8876_021C),  // D3DERR_WASSTILLDRAWING
        d3d9_call(10.0, 0, 0x8876_0868), // D3DERR_DEVICELOST
        d3d9_call(15.0, 4, OK),          // D3DPRESENT_DONOTFLIP
        d3d9_call(20.0, 0x20, OK),       // D3DPRESENT_UPDATEOVERLAYONLY
        d3d9_call(25.0, 0x40, OK),       // D3DPRESENT_HIDEOVERLAY
        d3d9_call(30.0, 8, 0x0876_0878), // FLIPRESTART, S_PRESENT_OCCLUDED
        d3d9_call(40.0, 0x100, OK),      // FORCEIMMEDIATE
    ];
    let session = Script::new(events.into_iter().flatten())
        .play(job())
        .unwrap();
    assert_eq!(session.runs.len(), 1);
    let run = &session.runs[0];
    assert_eq!(run.runtime, "D3D9");
    assert_eq!(run.id.swap_chain, "0xA");
    assert_eq!(run.frames.len(), 3);
    assert_eq!(run.frames[0].present_ms, None);
    assert_eq!(run.frames[1].present_ms, Some(30.0));
    assert_eq!(run.frames[2].present_ms, Some(10.0));
    for frame in &run.frames {
        assert_eq!(frame.in_present_ms, Some(4.0));
        assert_eq!(frame.sync_interval, None);
        assert_eq!(frame.dropped, None);
        assert_eq!(frame.display_ms, None);
    }
    assert_eq!(run.extras["do_not_wait_presents"], 2);
    assert_eq!(run.extras["no_flip_presents"], 3);
    assert_eq!(run.extras["still_drawing_presents"], 1);
    assert_eq!(run.extras["failed_presents"], 1);
    assert_eq!(run.extras["not_visible_presents"], 1);
    assert!(!run.extras.contains_key("test_presents"));
    let capture = &session.metadata["capture"];
    assert_eq!(capture["source"], "RustCapX (D3D9 events)");
    assert_eq!(capture["results"], "recorded");
    assert_eq!(capture["calls"]["frames"], 3);
    assert_eq!(capture["calls"]["no_flip_presents"], 3);
    assert!(!capture["frame"].as_str().unwrap().contains("DXGI"));
    assert!(session.warnings[0].contains("D3DERR_DEVICELOST"));
    assert!(session.warnings[1].starts_with("According to D3D9"));
}

#[test]
fn identical_threads_and_addresses_in_two_runtimes_stay_separate_even_in_preview() {
    // Starts and returns interleave. The next return is not always that of the last start.
    let events: Vec<_> = [
        call(1, A, OK, 0.0),
        d3d9_call(1.0, 1, OK),
        call(1, A, OK, 10.0),
        d3d9_call(11.0, 1, 0x8876_021C),
        d3d9_call(21.0, 0, OK),
    ]
    .into_iter()
    .flatten()
    .collect();
    let (mut worker, recorder, _) = launch();
    deliver(&recorder, &events);
    let preview = worker.preview().unwrap();
    assert_eq!(preview.runtime, "DXGI");
    worker.stop();
    let session = finish(&mut worker).unwrap();
    assert_eq!(session.runs.len(), 2);
    let (dxgi, d3d9) = (&session.runs[0], &session.runs[1]);
    assert_eq!(&preview, dxgi);
    assert_eq!(dxgi.id.swap_chain, "0xA");
    assert_eq!(d3d9.runtime, "D3D9");
    assert_ne!(dxgi.id, d3d9.id);
    assert_eq!(dxgi.frames.len(), 2);
    assert_eq!(d3d9.frames.len(), 2);
    assert_eq!(dxgi.frames[1].present_ms, Some(10.0));
    assert_eq!(d3d9.frames[1].present_ms, Some(20.0));
    assert_eq!(dxgi.frames[0].in_present_ms, Some(2.0));
    assert_eq!(d3d9.frames[0].in_present_ms, Some(4.0));
    assert_eq!(dxgi.frames[0].sync_interval, Some(1));
    assert!(!dxgi.extras.contains_key("still_drawing_presents"));
    assert_eq!(d3d9.extras["still_drawing_presents"], 1);
    let capture = &session.metadata["capture"];
    assert_eq!(capture["source"], "RustCapX (DXGI and D3D9 events)");
    assert_eq!(capture["return_tracking"]["DXGI"], true);
    assert_eq!(capture["return_tracking"]["D3D9"], true);
    assert_eq!(capture["swap_chains"], 2);
    assert_eq!(capture["returns_without_start"], 0);
    assert!(
        session
            .warnings
            .iter()
            .any(|note| note.contains("same frame twice"))
    );
}

#[test]
fn one_runtime_can_report_results_when_the_other_only_reports_starts() {
    let mut script = Script::new(
        call(1, A, DEVICE_REMOVED, 0.0)
            .into_iter()
            .chain(d3d9_call(1.0, 1, OK)),
    );
    lock(&script.recorder).providers.dxgi = Subscription::Starts;
    let session = script.play(job()).unwrap();
    let tracking = &session.metadata["capture"]["return_tracking"];
    assert_eq!(tracking["DXGI"], false);
    assert_eq!(tracking["D3D9"], true);
    assert_eq!(session.runs[0].frames[0].in_present_ms, None);
    assert_eq!(session.runs[1].frames[0].in_present_ms, Some(4.0));
    assert!(
        session
            .warnings
            .iter()
            .any(|note| note.contains("DXGI returns were unavailable"))
    );
}

#[test]
fn d3d9_preview_and_no_frame_diagnostics_use_the_actual_provider() {
    let (mut worker, recorder, _) = launch();
    deliver(&recorder, &d3d9_call(1.0, 1, OK));
    assert_eq!(worker.preview().unwrap().runtime, "D3D9");
    worker.stop();
    assert_eq!(finish(&mut worker).unwrap().runs[0].runtime, "D3D9");

    let missing = Script::new([]).play(job()).unwrap_err().to_string();
    assert!(missing.contains("no frame through DXGI or D3D9"));
    let refused = Script::new(d3d9_call(1.0, 1, 0x8876_021C))
        .play(job())
        .unwrap_err()
        .to_string();
    assert!(refused.contains("D3D9 refused all its Present calls"));
    assert!(refused.contains("GPU was still busy"));
    let no_flip = Script::new(d3d9_call(1.0, 4, OK))
        .play(job())
        .unwrap_err()
        .to_string();
    assert!(no_flip.contains("D3D9 calls that suppress a flip"));
}

#[test]
fn only_a_clean_empty_native_trace_allows_a_console_retry() {
    let empty = Script::new([]).play(job()).unwrap_err();
    let silent = empty.downcast_ref::<NoNativeEvents>().unwrap();
    assert_eq!(silent.covered_s, 2.0);
    assert!(silent.reason.contains("--presentmon"));
    assert!(silent.reason.contains("OpenGL or Vulkan"));

    let mut early = Script::new([]);
    early.stops = Some(at(500.));
    let early = early.play(job()).unwrap_err();
    assert_eq!(
        early.downcast_ref::<NoNativeEvents>().unwrap().covered_s,
        0.5
    );

    let mut exited = Script::new([]);
    exited.exits = Some(at(20.));
    let mut lost = Script::new([]);
    lost.lost.events = 1;
    let mut failed = Script::new([]);
    failed.delivery_error = Some("delivery failed");
    let mut ended = Script::new([]);
    ended.ended_elsewhere = Some(at(20.));
    for mut script in [
        exited,
        lost,
        failed,
        ended,
        Script::new([notice(5.)]),
        Script::new([begins(1, A, TEST, 5.)]),
        Script::new(call(1, A, STILL_DRAWING, 5.)),
        Script::new(d3d9_call(5., 4, OK)),
        Script::new([returns(1, OK, 5.)]),
    ] {
        let error = script.play(job()).unwrap_err();
        assert!(!error.is::<NoNativeEvents>(), "{error}");
    }
}

#[test]
fn the_final_etw_batch_can_still_supply_the_first_frame() {
    let mut script = Script::new(call(1, A, OK, 40.));
    script.stops = Some(at(500.));
    let session = script.play(job()).unwrap();
    assert_eq!(session.runs[0].frames.len(), 1);
    assert_eq!(session.metadata["capture"]["end"], "stopped");

    let (worker, recorder, _) = launch();
    assert!(!worker.has_events());
    deliver(&recorder, &[begins(1, A, TEST, 10.)]);
    assert!(worker.preview().is_none());
    assert!(worker.has_events());
}

#[test]
fn a_covered_window_still_has_frames_and_none_of_them_is_called_dropped() {
    let events = (0..100).flat_map(|n| {
        let result = if n < 60 { OK } else { OCCLUDED };
        call(1, A, result, 20.0 * f64::from(n))
    });
    let session = Script::new(events).play(job()).unwrap();
    let run = &session.runs[0];
    assert_eq!(run.frames.len(), 100);
    assert!(run.frames.iter().all(|frame| frame.dropped.is_none()));
    assert_eq!(run.extras["not_visible_presents"], 40);
    assert_eq!(session.warnings.len(), 1);
    assert!(session.warnings[0].contains("not visible (40 of 100)"));
}

#[test]
fn a_minimized_game_that_only_tests_its_swap_chain_has_no_frame() {
    let events = (0..20).flat_map(|n| {
        let ms = 100.0 * f64::from(n);
        [begins(1, A, TEST, ms), returns(1, OCCLUDED, ms + 0.1)]
    });
    let error = Script::new(events).play(job()).unwrap_err().to_string();
    assert!(error.contains("presented no frame"), "{error}");
    assert!(error.contains("only tested its swap chain"), "{error}");
}

#[test]
fn a_game_that_loses_its_graphics_card_goes_on_with_a_new_swap_chain() {
    let mut events = steady(1);
    events.extend((0..5).flat_map(|n| {
        let ms = 1_010.0 + 10.0 * f64::from(n);
        call(1, A, DEVICE_REMOVED, ms)
    }));
    events.extend((0..20).flat_map(|n| call(1, B, OK, 1_500.0 + 20.0 * f64::from(n))));
    let session = Script::new(events).play(job()).unwrap();
    assert_eq!(session.runs.len(), 2);
    let (old, new) = (&session.runs[0], &session.runs[1]);
    assert_eq!((old.frames.len(), new.frames.len()), (100, 20));
    assert_eq!(new.id.swap_chain, "0xB");
    // Both on one time line, and the first frame of the new one has no predecessor.
    assert_eq!(new.frames[0].time_s, 1.5);
    assert_eq!(new.frames[0].present_ms, None);
    assert_eq!(old.extras["failed_presents"], 5);
    assert!(!new.extras.contains_key("failed_presents"));
    assert!(session.warnings[0].starts_with("Run 1: DXGI refused Present calls with an error"));
    assert!(session.warnings[0].contains("DXGI_ERROR_DEVICE_REMOVED"));
}

#[test]
fn swap_chains_and_threads_are_told_apart() {
    let mut events = steady(2);
    // Another thread presents a second window every 100 ms. While it waits in there, it presents a
    // third one, twice.
    events.extend((0..20).flat_map(|n| {
        let ms = 100.0 * f64::from(n);
        [
            begins(2, B, 0, ms + 31.0),
            begins(2, 0xC, 0, ms + 32.0),
            returns(2, OK, ms + 33.0),
            begins(2, 0xC, 0, ms + 34.0),
            returns(2, OCCLUDED, ms + 38.0),
            returns(2, OK, ms + 40.0),
        ]
    }));
    // A thread of another process with the same ID, whose events are not asked for.
    let foreign = returns(1, DEVICE_REMOVED, 36.0);
    events.push(Wire {
        pid: PID + 4,
        ..foreign
    });
    events.sort_by_key(|wire| wire.qpc);
    let session = Script::new(events).play(job()).unwrap();
    let runs: Vec<_> = session
        .runs
        .iter()
        .map(|run| (run.id.swap_chain.as_str(), run.frames.len()))
        .collect();
    assert_eq!(runs, [("0xA", 200), ("0xC", 40), ("0xB", 20)]);
    let inside = |run: usize, frame: usize| session.runs[run].frames[frame].in_present_ms;
    assert_eq!(inside(0, 3), Some(2.0));
    assert_eq!((inside(1, 0), inside(1, 1)), (Some(1.0), Some(4.0)));
    assert_eq!(inside(2, 0), Some(9.0));
    assert_eq!(session.runs[1].extras["not_visible_presents"], 20);
    assert_eq!(session.metadata["capture"]["returns_without_start"], 0);
}

#[test]
fn a_gap_in_the_events_leaves_a_gap_in_the_frame_times() {
    // From the return of the call at 495 ms to the start of the one at 695 ms, all is lost.
    let (before, rest): (Vec<_>, Vec<_>) =
        steady(2).into_iter().partition(|wire| wire.qpc < at(496.0));
    let after = rest.into_iter().filter(|wire| wire.qpc >= at(696.0));
    let events = before.into_iter().chain([notice(700.0)]).chain(after);
    let mut script = Script::new(events);
    script.lost.events = 40;
    let session = script.play(job()).unwrap();
    let run = &session.runs[0];
    assert_eq!(run.frames.len(), 180);
    // The return behind the gap is that of a lost call, not of the last one before it.
    assert_eq!(run.frames[49].time_s, 0.495);
    assert_eq!(run.frames[49].in_present_ms, None);
    assert_eq!(run.frames[50].time_s, 0.705);
    assert_eq!(run.frames[50].present_ms, None);
    assert_eq!(run.frames[51].present_ms, Some(10.0));
    assert_eq!(run.extras["intervals_lost"], 1);
    assert_eq!(run.extras["presents_without_result"], 1);
    assert_eq!(session.metadata["capture"]["returns_without_start"], 1);
    assert_eq!(session.warnings.len(), 2, "{:?}", session.warnings);
    assert!(session.warnings[0].starts_with("Windows lost 40 trace events"));
    assert!(session.warnings[1].contains("(1 of 180)"));
}

#[test]
fn without_returns_every_call_counts_and_the_recording_says_so() {
    let starts: Vec<_> = steady(2).into_iter().filter(Wire::is_start).collect();
    for (asked, results) in [(true, "missing"), (false, "unavailable")] {
        let mut script = Script::new(starts.clone());
        if !asked {
            lock(&script.recorder).providers.dxgi = Subscription::Starts;
        }
        let session = script.play(job()).unwrap();
        let run = &session.runs[0];
        assert_eq!(run.frames.len(), 200);
        for frame in &run.frames[1..] {
            assert_eq!((frame.present_ms, frame.in_present_ms), (Some(10.0), None));
        }
        assert_eq!(session.metadata["capture"]["results"], results);
        assert_eq!(session.warnings.len(), 1, "{:?}", session.warnings);
    }
}

#[test]
fn returns_that_cannot_be_read_cost_their_results_only() {
    let events = steady(2).into_iter().map(|wire| {
        // Those of the first second have a second field.
        if wire.is_start() || wire.qpc >= at(1_000.0) {
            return wire;
        }
        Wire {
            payload: vec![0; 8],
            ..wire
        }
    });
    let session = Script::new(events).play(job()).unwrap();
    let run = &session.runs[0];
    assert_eq!(run.frames.len(), 200);
    assert_eq!(run.frames[99].in_present_ms, None);
    assert_eq!(run.frames[100].in_present_ms, Some(2.0));
    let capture = &session.metadata["capture"];
    assert_eq!(capture["results"], "recorded");
    assert_eq!(capture["results_unreadable"], 100);
    assert_eq!(capture["calls"]["presents_without_result"], 100);
    assert_eq!(session.warnings.len(), 2, "{:?}", session.warnings);
    assert!(session.warnings[0].contains("not laid out as published"));
    assert!(session.warnings[1].contains("ended (100 of 200)"));
}

#[test]
fn a_start_that_cannot_be_trusted_ends_the_capture_without_a_recording() {
    let spoiled = |ms: f64| {
        steady(2).into_iter().map(move |mut wire| {
            if wire.is_start() && wire.qpc == at(ms) {
                wire.payload.truncate(23);
            }
            wire
        })
    };
    // It arrives after a second, and the capture ends at once.
    let mut script = Script::new(spoiled(505.0));
    let error = script.play(job()).unwrap_err().to_string();
    assert!(error.contains("not laid out as published"), "{error}");
    assert_eq!(script.ended, Some(at(1_005.0)));

    // It is among the last events, which arrive when the capture is already over.
    let mut script = Script::new(spoiled(1_105.0));
    script.stops = Some(at(1_200.0));
    let error = script.play(job()).unwrap_err().to_string();
    assert!(error.contains("not laid out as published"), "{error}");
    assert_eq!(script.ended, Some(at(1_205.0)));
}

#[test]
fn a_process_that_exits_inside_a_call_leaves_a_shorter_recording() {
    let events = steady(2).into_iter().filter(|wire| wire.qpc <= at(996.0));
    let mut script = Script::new(events);
    script.exits = Some(at(996.0));
    let session = script.play(job()).unwrap();
    assert_eq!(
        session.warnings,
        ["The recording ends after 1.0 of 2.0 s: the process exited."]
    );
    assert_eq!(session.metadata["capture"]["end"], "process exited");
    let run = &session.runs[0];
    assert_eq!(run.frames.len(), 100);
    assert_eq!(run.frames[98].in_present_ms, Some(2.0));
    // The last call never returned. That is no gap in the events.
    assert_eq!(run.frames[99].in_present_ms, None);
    assert!(!run.extras.contains_key("presents_without_result"));
}

#[test]
fn a_stop_cuts_the_recording_at_its_moment() {
    let mut script = Script::new(steady(3));
    // Inside the call that begins at 1235 ms.
    script.stops = Some(at(1_236.0));
    let session = script.play(job()).unwrap();
    assert!(session.warnings.is_empty(), "{:?}", session.warnings);
    let capture = &session.metadata["capture"];
    assert_eq!(capture["end"], "stopped");
    assert_eq!(capture["covered_s"], 1.236);
    let frames = &session.runs[0].frames;
    assert_eq!(frames.len(), 124);
    let last = frames.last().unwrap();
    // It began before the stop, so its return belongs to it, although that came after.
    assert_eq!((last.time_s, last.in_present_ms), (1.235, Some(2.0)));
}

#[test]
fn a_capture_without_a_frame_can_be_stopped() {
    let mut script = Script::new([]);
    script.stops = Some(START);
    let error = script.play(job()).unwrap_err().to_string();
    assert!(error.starts_with("The capture was stopped before game.exe (4711)"));
    assert_eq!(script.ends, 1);
}

#[test]
fn a_discarded_capture_is_no_recording() {
    // The drop of the host ends the session, so nothing else has to.
    let mut script = Script::new(steady(2));
    script.gives_up = Some(at(300.0));
    let error = script.play(job()).unwrap_err().to_string();
    assert_eq!(error, "The capture was discarded");
    assert_eq!((script.now, script.ends), (at(300.0), 0));

    // Also while the last events are still on their way.
    let mut script = Script::new(steady(2));
    script.lag = None;
    script.gives_up = Some(at(2_500.0));
    let error = script.play(job()).unwrap_err().to_string();
    assert_eq!(error, "The capture was discarded");
    assert!(script.now < at(2_600.0));
    assert_eq!(script.ends, 1);
}

#[test]
fn a_session_that_another_program_ends_is_still_a_recording() {
    let mut script = Script::new(steady(2));
    script.ended_elsewhere = Some(at(1_000.0));
    script.lag = Some(0);
    let session = script.play(job()).unwrap();
    assert_eq!(session.runs[0].frames.len(), 100);
    let capture = &session.metadata["capture"];
    assert_eq!(capture["end"], "trace session ended");
    // The counters went with the session.
    assert!(capture["events_lost"].is_null());
    assert_eq!(session.warnings.len(), 2, "{:?}", session.warnings);
    assert!(session.warnings[0].contains("although RustCapX did not stop it"));
    assert!(session.warnings[1].starts_with("Windows did not say whether it lost"));
    assert_eq!(script.ended, None);
}

#[test]
fn a_delivery_that_never_ends_is_given_up() {
    let mut script = Script::new(steady(2));
    script.lag = None;
    let session = script.play(job()).unwrap();
    assert_eq!(session.runs[0].frames.len(), 200);
    assert_eq!(session.warnings.len(), 2);
    assert!(session.metadata["capture"]["events_lost"].is_null());
    assert!(session.metadata["capture"]["buffers_lost"].is_null());
    assert!(session.warnings[1].contains("Windows did not say whether"));
    assert!(session.warnings[0].starts_with("Windows did not deliver the last events in time."));
    // Ten seconds after the session was ended.
    assert_eq!(script.now, at(12_005.0));
}

#[test]
fn problems_with_windows_at_the_end_become_warnings() {
    let mut script = Script::new(steady(2));
    script.refusal = Some("The trace session could not be ended");
    script.delivery_error = Some("Windows stopped delivering trace events");
    let mut job = job();
    job.warnings.push("Said before.".to_owned());
    let session = script.play(job).unwrap();
    assert_eq!(session.runs[0].frames.len(), 200);
    let begin: Vec<_> = session
        .warnings
        .iter()
        .map(|warning| warning.split_inclusive('.').next().unwrap_or_default())
        .collect();
    assert_eq!(
        begin,
        [
            "Said before.",
            "The trace session could not be ended.",
            "Windows did not deliver the last events in time.",
            "Windows stopped delivering trace events.",
            "Windows did not say whether it lost trace events.",
        ]
    );
}

#[test]
fn a_full_recording_ends_with_the_last_call_it_took() {
    let mut script = Script::new(steady(2));
    script.recorder = Arc::new(Mutex::new(Recorder::new(PID, 50, Providers::BOTH)));
    let session = script.play(job()).unwrap();
    assert_eq!(
        session.warnings,
        ["The recording ends after 0.5 of 2.0 s: it holds 50 frames, the most it can."]
    );
    let frames = &session.runs[0].frames;
    assert_eq!(frames.len(), 50);
    assert_eq!(frames[49].in_present_ms, Some(2.0));
    let capture = &session.metadata["capture"];
    assert_eq!(capture["end"], "frame limit");
    // The return of the last call at 495 ms.
    assert_eq!(capture["covered_s"], 0.497);
    assert_eq!(capture["returns_without_start"], 0);
}

#[test]
fn a_monitoring_holds_the_latest_frames_only() {
    let mut script = Script::new(steady(2));
    lock(&script.recorder).ledger.keep_recent(40);
    let session = script.play(job()).unwrap();
    let frames = &session.runs[0].frames;
    assert!((20..=40).contains(&frames.len()), "{}", frames.len());
    assert_eq!(frames.last().unwrap().time_s, 1.995);
    let forgotten = session.metadata["capture"]["calls_forgotten"].as_u64();
    assert_eq!(forgotten, Some(200 - frames.len() as u64));
    // It was meant to be like this.
    assert!(session.warnings.is_empty(), "{:?}", session.warnings);
}

/// The middle of the window.
const NOON: i64 = START + FREQUENCY;

/// A capture whose clock stands still at noon, so that it goes on until somebody ends it.
struct Frozen {
    is_over: bool,
    /// Whether this was dropped, which is what ends a real session at the latest.
    gone: Arc<AtomicBool>,
}

impl Host for Frozen {
    fn now(&mut self) -> i64 {
        NOON
    }

    fn target_exited(&mut self) -> bool {
        false
    }

    fn delivered(&mut self, _patience: Duration) -> bool {
        self.is_over
    }

    fn wait(&mut self, control: &Control, patience: Duration) -> Request {
        control.wait(patience)
    }

    fn end_session(&mut self) -> Result<Option<Lost>> {
        self.is_over = true;
        Ok(Some(Lost::default()))
    }

    fn end_delivery(&mut self) -> Option<anyhow::Error> {
        None
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::SeqCst);
    }
}

/// A capture on a thread of its own, its recorder, and whether its host is gone.
fn launch() -> (Worker, Arc<Mutex<Recorder>>, Arc<AtomicBool>) {
    let recorder = Arc::new(Mutex::new(Recorder::new(PID, 1000, Providers::BOTH)));
    let gone = Arc::new(AtomicBool::new(false));
    let host = Frozen {
        is_over: false,
        gone: Arc::clone(&gone),
    };
    let worker = Worker::run(host, || NOON, Arc::clone(&recorder), job()).unwrap();
    (worker, recorder, gone)
}

fn deliver(recorder: &Mutex<Recorder>, events: &[Wire]) {
    for wire in events {
        lock(recorder).record(&wire.event());
    }
}

/// Waits for the end of a capture that somebody has ended.
fn finish(worker: &mut Worker) -> Result<Session> {
    let began = Instant::now();
    loop {
        if let Some(result) = worker.try_finish() {
            return result;
        }
        let patience = Duration::from_secs(60);
        assert!(began.elapsed() < patience, "the capture never ends");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_recording_is_handed_over_once() {
    let (mut worker, recorder, gone) = launch();
    assert!(worker.preview().is_none());
    assert!(worker.try_finish().is_none());
    deliver(&recorder, &steady(1));
    assert_eq!(worker.preview().unwrap().frames.len(), 100);
    assert!(worker.try_finish().is_none());
    #[cfg(feature = "desktop")]
    assert_eq!(worker.revision(), 100);

    worker.stop();
    worker.stop();
    let session = finish(&mut worker).unwrap();
    assert_eq!(session.runs[0].frames.len(), 100);
    let capture = &session.metadata["capture"];
    assert_eq!(capture["end"], "stopped");
    assert_eq!(capture["covered_s"], 1.0);
    // The session was over before anybody got the recording.
    assert!(gone.load(Ordering::SeqCst));

    // Nothing is left to show or to hand over, and a late stop finds nobody.
    worker.stop();
    assert!(worker.try_finish().is_none());
    assert!(worker.preview().is_none());
    #[cfg(feature = "desktop")]
    assert_eq!(worker.revision(), 100);
}

#[test]
fn a_preview_shows_the_frames_of_a_process_that_retries_each_one() {
    for monitors in [false, true] {
        let mut recorder = Recorder::new(PID, 1_000_000, Providers::BOTH);
        if monitors {
            recorder.ledger.keep_recent(20_000);
        }
        let recorder = Arc::new(Mutex::new(recorder));
        let host = Frozen {
            is_over: false,
            gone: Arc::default(),
        };
        let worker = Worker::run(host, || NOON, Arc::clone(&recorder), job()).unwrap();
        for frame in 0..90 {
            for attempt in 0..=500 {
                let ms = 10.0 * f64::from(frame) + 0.015 * f64::from(attempt);
                let result = if attempt == 500 { OK } else { STILL_DRAWING };
                deliver(
                    &recorder,
                    &[
                        begins(1, A, DO_NOT_WAIT, ms),
                        returns(1, result, ms + 0.005),
                    ],
                );
            }
        }
        let run = worker.preview().unwrap();
        assert_eq!(run.frames.len(), 90);
        assert!(run.frames[1..].iter().all(|f| f.present_ms == Some(10.0)));
        assert_eq!(run.extras["still_drawing_presents"], 45_000);
    }
}

#[test]
fn a_dropped_capture_is_over_before_the_drop_returns() {
    let (worker, recorder, gone) = launch();
    deliver(&recorder, &steady(1));
    assert!(!gone.load(Ordering::SeqCst));
    drop(worker);
    assert!(gone.load(Ordering::SeqCst));
}

#[test]
fn a_failed_capture_has_no_preview_left() {
    let (mut worker, recorder, _gone) = launch();
    deliver(&recorder, &steady(1));
    assert!(worker.preview().is_some());
    let mut unknown = begins(1, A, 0, 999.0);
    unknown.payload.clear();
    deliver(&recorder, &[unknown]);
    let error = finish(&mut worker).unwrap_err().to_string();
    assert!(error.contains("not laid out as published"), "{error}");
    assert!(worker.preview().is_none());
    assert!(worker.try_finish().is_none());
}

#[test]
fn a_session_tells_which_process_it_belongs_to() {
    for (name, owner) in [
        ("RustCapX-DXGI-4711-1", Some(4711)),
        ("RustCapX-DXGI-4711-20", Some(4711)),
        // What PresentMon is told to call its session.
        ("RustCapX-4711-19b6a3f0c2d-0", Some(4711)),
        // Others are left alone, however similar they look.
        ("RustCapX-DXGI-4711", None),
        ("RustCapX-DXGI-4711-1-copy", None),
        ("RustCapX-DXGI--1", None),
        ("RustCapX-DXGI-+4711-1", None),
        ("RustCapX-DXGI-47110000000-1", None),
        ("RustCapX-4711-time-0", None),
        ("My RustCapX-DXGI-4711-1", None),
        ("rustcapx", None),
        ("NT Kernel Logger", None),
        ("", None),
    ] {
        assert_eq!(session_owner(name), owner, "{name}");
    }
}

/// These are refused before Windows is asked for anything.
#[test]
fn impossible_captures_are_refused() {
    let second = Duration::from_secs(1);
    for (pid, duration) in [
        (0, second),
        (PID, Duration::ZERO),
        (PID, MAX_DURATION + Duration::from_nanos(1)),
        (PID, Duration::MAX),
    ] {
        let error = NativeCapture::start(pid, duration).unwrap_err().to_string();
        let reason = if pid == 0 { "process ID" } else { "24 hours" };
        assert!(error.contains(reason), "{error}");
    }
}
