//! Tests of the handle and of what becomes of a recording. None of them starts a program.

use super::*;
use crate::model::{Frame, StreamId};
use std::{
    io,
    sync::{atomic::AtomicBool, mpsc::Receiver},
};

const PID: u32 = 4242;

fn options() -> CaptureOptions {
    CaptureOptions {
        // There is no such file, so nothing can be started by accident.
        executable: std::env::current_exe()
            .unwrap()
            .with_file_name("no such PresentMon.exe"),
        pid: PID,
        duration: Duration::from_secs(20),
        pc_latency: false,
    }
}

fn push(recorder: &mut Recorder, pid: u32, chain: &str, time_s: f64) {
    let id = StreamId {
        application: "Game.exe".into(),
        pid,
        swap_chain: chain.into(),
    };
    let frame = Frame {
        time_s,
        present_ms: Some(100.0),
        ..Default::default()
    };
    recorder.push(id, "DXGI".into(), frame, None);
}

/// So many frames at 10 FPS. The recording is complete after 201 of them.
fn recording(frames: u32) -> Recorder {
    let mut recorder = Recorder::new(PID, None, options().duration);
    for step in 0..frames {
        push(&mut recorder, PID, "0xA", 100.0 + f64::from(step) / 10.0);
    }
    recorder
}

/// A capture that went well apart from the way it ended.
fn outcome(end: End) -> Outcome {
    Outcome {
        end,
        exit_code: Some(0),
        terminated: false,
        output_closed: true,
        output_error: None,
        losses: Some(Losses {
            events: 0,
            buffers: 0,
        }),
        session_error: None,
    }
}

const CREATED: &str = "2026-12-30T02:00:00.000+00:00";

fn session(recorder: Recorder, outcome: &Outcome) -> Session {
    conclude(
        &options(),
        Identity::default(),
        CREATED.into(),
        recorder,
        outcome,
        Vec::new(),
    )
    .unwrap()
}

/// What is said about a capture without any frame.
fn failure(outcome: &Outcome, messages: &[u8]) -> String {
    let messages = split_messages(messages);
    let result = conclude(
        &options(),
        Identity::default(),
        CREATED.into(),
        recording(0),
        outcome,
        messages,
    );
    result.unwrap_err().to_string()
}

/// A capture whose worker does this instead of looking after PresentMon.
fn capture(
    work: impl FnOnce(Receiver<Signal>) -> Result<Session> + Send + 'static,
) -> CaptureHandle {
    let (signals, received) = mpsc::channel();
    let worker = spawn("test", move || work(received)).unwrap();
    CaptureHandle {
        recorder: Arc::default(),
        signals,
        worker: Some(worker),
    }
}

fn finish(capture: &mut CaptureHandle) -> Result<Session> {
    loop {
        if let Some(result) = capture.try_finish() {
            return result;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn options_that_cannot_work_start_nothing() {
    let refused = |change: fn(&mut CaptureOptions), reason: &str| {
        let mut options = options();
        change(&mut options);
        let error = CaptureHandle::start(options).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
    };
    refused(|options| options.pid = 0, "process ID");
    refused(|options| options.duration = Duration::ZERO, "longer than 0");
    refused(
        |options| options.duration = MAX_DURATION + Duration::from_millis(1),
        "24 hours",
    );
    refused(
        |options| options.executable = "PresentMon.exe".into(),
        "full path",
    );
    refused(|_| {}, "Could not read");
}

#[test]
fn every_capture_has_a_trace_session_of_its_own() {
    let names = [session_name(), session_name()];
    assert_ne!(names[0], names[1]);
    for name in names {
        assert!(name.starts_with("RustCapX-"));
        // Nothing that would need quotes on a command line.
        assert!(name.bytes().all(|b| b == b'-' || b.is_ascii_alphanumeric()));
        // If this program is killed, the next one finds out that the session was its.
        let owner = crate::native_capture::session_owner(&name);
        assert_eq!(owner, Some(process::id()));
    }
}

#[test]
fn the_result_is_handed_over_once() {
    let mut capture = capture(|signals| match signals.recv()? {
        Signal::Stop => Ok(Session::default()),
        signal => bail!("{signal:?}"),
    });
    assert!(capture.try_finish().is_none());
    assert!(capture.preview().is_none());
    capture.stop();
    assert_eq!(finish(&mut capture).unwrap(), Session::default());
    capture.stop();
    assert!(capture.try_finish().is_none());
}

#[test]
fn dropping_a_capture_waits_until_it_has_ended() {
    let ended = Arc::new(AtomicBool::new(false));
    let running = capture({
        let ended = Arc::clone(&ended);
        move |signals| {
            let aborted = signals.recv()? == Signal::Abort;
            thread::sleep(Duration::from_millis(30));
            ended.store(aborted, Ordering::Relaxed);
            bail!("discarded")
        }
    });
    drop(running);
    assert!(ended.load(Ordering::Relaxed));
}

#[test]
fn a_worker_that_panics_becomes_an_error() {
    let mut capture = capture(|_| panic!("on purpose"));
    assert!(finish(&mut capture).is_err());
    assert!(capture.try_finish().is_none());
}

#[test]
fn a_complete_recording_has_nothing_to_warn_about() {
    let complete = session(recording(205), &outcome(End::Full));
    assert_eq!(complete.warnings, Vec::<String>::new());
    assert_eq!(complete.title, "Game");
    assert_eq!(complete.created, CREATED);
    assert_eq!(complete.runs.len(), 1);
    assert_eq!(complete.runs[0].frames.len(), 201);

    let details = &complete.metadata["capture"];
    assert_eq!(details["end"], "complete");
    assert_eq!(details["pid"], PID);
    assert_eq!(details["executable"], "no such PresentMon.exe");
    assert_eq!(
        details.get("presentmon_version"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(
        details.get("presentmon_sha256"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(details["covered_s"], 20.0);
    assert_eq!(details["rows_outside"], 4);
    assert_eq!(details["events_lost"], 0);

    // The process exited, but only after the last rows had shown that nothing is missing.
    // PresentMon followed it and took the count of lost events along.
    let exited = Outcome {
        losses: None,
        ..outcome(End::TargetExited)
    };
    let exited = session(recording(205), &exited);
    assert_eq!(exited.warnings, Vec::<String>::new());
    assert_eq!(exited.metadata["capture"]["end"], "complete");
    assert!(exited.metadata["capture"]["events_lost"].is_null());
}

#[test]
fn an_unidentified_presentmon_runtime_retains_its_observed_timings() {
    let table = b"Application,ProcessID,SwapChainAddress,PresentRuntime,CPUStartQPCTimeInMs,MsBetweenPresents,MsInPresentAPI\n\
                  Game.exe,4242,0x0,Other,100000.0,NA,NA\n\
                  Game.exe,4242,0x0,Other,100012.5,12.5,NA\n";
    let recorder = Mutex::new(recording(0));
    recorder::record(&table[..], &recorder, |_| {}).unwrap();
    let data = session(recorder.into_inner().unwrap(), &outcome(End::Stopped));
    assert_eq!(data.metadata["capture"]["source"], "PresentMon");
    let run = &data.runs[0];
    assert_eq!(run.runtime, "Other");
    assert_eq!(run.frames.len(), 2);
    assert_eq!(run.frames[0].present_ms, None);
    assert_eq!(run.frames[1].present_ms, Some(12.5));
    assert_eq!(run.frames[1].qpc_ms, Some(100012.5));
    assert_eq!(run.frames[1].in_present_ms, None);
    assert_eq!(run.frames[1].display_ms, None);
    assert!(
        data.warnings
            .iter()
            .any(|s| s.contains("cannot distinguish Vulkan"))
    );
}

#[test]
fn a_stopped_recording_keeps_the_inspected_console_but_no_directory() {
    let mut options = options();
    options.executable = PathBuf::from("private-directory/PresentMon-9.exe");
    let identity = Identity {
        version: Some("2.6.1.17".into()),
        sha256: Some("ab".repeat(32)),
    };
    let result = conclude(
        &options,
        identity,
        CREATED.into(),
        recording(8),
        &outcome(End::Stopped),
        Vec::new(),
    )
    .unwrap();
    let details = &result.metadata["capture"];
    assert_eq!(details["executable"], "PresentMon-9.exe");
    assert_eq!(details["presentmon_version"], "2.6.1.17");
    assert_eq!(details["presentmon_sha256"], "ab".repeat(32));
    assert!(!details.to_string().contains("private-directory"));
}

#[test]
fn a_recording_that_ends_early_is_kept_and_says_why() {
    for (end, reason) in [
        (End::FrameLimit, "it holds 3000000 frames"),
        (End::Quiet, "no frame came after that"),
        (End::NoFrame, "its first frame came when the wait of 15 s"),
        (End::TargetExited, "the process exited"),
        (End::PresentMonExited, "exit code 0xC0000005"),
        (End::OutputFailed, "a line does not end"),
    ] {
        let outcome = Outcome {
            exit_code: Some(0xC000_0005_u32 as i32),
            output_error: (end == End::OutputFailed).then(|| "a line does not end".into()),
            ..outcome(end)
        };
        let session = session(recording(50), &outcome);
        assert_eq!(session.runs[0].frames.len(), 50);
        assert_eq!(session.warnings.len(), 1, "{:?}", session.warnings);
        let warning = &session.warnings[0];
        assert!(warning.starts_with("The recording ends after 4.9 of 20.0 s: "));
        assert!(warning.contains(reason), "{warning}");
        assert_ne!(session.metadata["capture"]["end"], "complete");
    }

    // The user wanted it so.
    let stopped = session(recording(50), &outcome(End::Stopped));
    assert_eq!(stopped.warnings, Vec::<String>::new());
    assert_eq!(stopped.metadata["capture"]["end"], "stopped");
    assert_eq!(stopped.metadata["capture"]["covered_s"], 4.9);
}

#[test]
fn a_stall_that_presentmon_leaves_out_is_reported() {
    // CX-PresentMon 2.6.1 forgets a swap chain 4 s after its last present. The first present after
    // the stall gets no row, and the next one is counted from it.
    let rows = |chain: &str, starts: &[i32]| -> String {
        let rows = starts.iter().flat_map(|start_ms| {
            (1..=100).map(move |index| {
                let presented = start_ms + 16 * index;
                let start = 500_000 + presented - 16;
                format!("Game.exe,4242,{chain},DXGI,{presented}.0000,{start}.1000,16.0000\n")
            })
        });
        rows.collect()
    };
    let recorded = |rows: String, monitor_only: bool| {
        let header = "Application,ProcessID,SwapChainAddress,PresentRuntime,TimeInMs,\
                      CPUStartQPCTimeInMs,MsBetweenPresents\n";
        let mut recorder = recording(0);
        if monitor_only {
            recorder.keep_recent();
        }
        let recorder = Mutex::new(recorder);
        recorder::record((header.to_owned() + &rows).as_bytes(), &recorder, |_| {}).unwrap();
        session(recorder.into_inner().unwrap(), &outcome(End::Stopped))
    };

    let data = recorded(rows("0xA", &[0, 8_000]), false);
    let frames = &data.runs[0].frames;
    let span_s = frames.last().unwrap().time_s - frames[0].time_s;
    let told_s = frames[1..]
        .iter()
        .filter_map(|frame| frame.present_ms)
        .sum::<f64>()
        / 1e3;
    assert!(span_s - told_s > 6.0, "{span_s} s, {told_s} s");
    let told = "PresentMon reported no frame for 6.4 s, in 1 gap. The results do not include this \
                time, even if the game froze.";
    assert_eq!(data.warnings, [told]);

    // It is about one of several swap chains, and there can be more than one stall.
    let several = rows("0xA", &[0, 1_600, 3_200]) + &rows("0xB", &[0, 8_000, 16_000]);
    let data = recorded(several, false);
    assert_eq!(data.runs[1].id.swap_chain, "0xB");
    let told = "Run 2: PresentMon reported no frame for 12.8 s, in 2 gaps.";
    assert!(data.warnings[0].starts_with(told), "{:?}", data.warnings);
    assert_eq!(data.warnings.len(), 2);
    assert_eq!(crate::edit::warnings_for_run(&data, 0).len(), 1);

    // Nobody evaluates a monitoring.
    let data = recorded(rows("0xA", &[0, 8_000]), true);
    assert!(data.warnings.is_empty(), "{:?}", data.warnings);
}

#[test]
fn a_silence_up_to_the_end_of_a_recording_is_reported() {
    // Frames for 14 s. The next ones come after the window, which is complete therefore.
    let mut recorder = recording(141);
    for time_s in [125.0, 125.1, 125.2] {
        push(&mut recorder, PID, "0xA", time_s);
    }
    let complete = session(recorder, &outcome(End::Full));
    assert_eq!(complete.metadata["capture"]["end"], "complete");
    let told = "No frame came in the last 5.9 of 20.0 s.";
    assert!(complete.warnings[0].starts_with(told));
    assert_eq!(complete.warnings.len(), 1);

    // The user stops the recording of a game that hangs, on the clock that its frames have.
    let stopped = |stopped_s: f64, qpc_ms: fn(f64) -> Option<f64>| {
        let mut recorder = recording(0);
        for step in 0..=140 {
            let time_s = 100.0 + f64::from(step) / 10.0;
            let id = StreamId {
                pid: PID,
                ..StreamId::default()
            };
            let frame = Frame {
                time_s,
                present_ms: Some(100.0),
                qpc_ms: qpc_ms(time_s),
                ..Frame::default()
            };
            recorder.push(id, "DXGI".into(), frame, None);
        }
        recorder.stopped_s = Some(stopped_s);
        session(recorder, &outcome(End::Stopped)).warnings
    };
    let same_clock = |time_s: f64| Some(time_s * 1e3);
    let warnings = stopped(118.0, same_clock);
    assert!(warnings[0].starts_with("No frame came in the last 3.9 of 18.0 s."));
    // The last rows can still be on their way when the time is over.
    let warnings = stopped(123.0, same_clock);
    assert!(warnings[0].starts_with("No frame came in the last 5.9 of 20.0 s."));
    type Interval = fn(f64) -> Option<f64>;
    let quiet: [(f64, Interval); 4] = [
        (114.3, same_clock),
        // Nothing is concluded from two clocks that differ.
        (118.0, |_| None),
        (118.0, |time_s| Some(time_s * 1e3 + 5_000.0)),
        (7.0, same_clock),
    ];
    for (stopped_s, qpc_ms) in quiet {
        assert!(stopped(stopped_s, qpc_ms).is_empty(), "{stopped_s}");
    }
}

#[test]
fn what_went_wrong_around_the_frames_becomes_a_warning() {
    let mut recorder = recording(50);
    push(&mut recorder, PID, "0xB", 101.0);
    push(&mut recorder, PID, "0xB", 100.5);
    push(&mut recorder, PID + 4, "0xA", 101.0);
    recorder.reject("a cell is no number");
    recorder.reject("another reason");
    recorder.tally.note = Some("The table has no present intervals.".into());
    let outcome = Outcome {
        exit_code: None,
        terminated: true,
        losses: Some(Losses {
            events: 30,
            buffers: 2,
        }),
        session_error: Some(io::Error::other("access denied")),
        ..outcome(End::Stopped)
    };
    let messages = vec!["warning: 12 overflowed present events detected.".to_owned()];
    let session = conclude(
        &options(),
        Identity::default(),
        CREATED.into(),
        recorder,
        &outcome,
        messages,
    )
    .unwrap();

    // Both swap chains are there, the busier one first.
    let frames: Vec<_> = session.runs.iter().map(|run| run.frames.len()).collect();
    assert_eq!(frames, [50, 2]);
    for (warning, expected) in session.warnings.iter().zip([
        "lost trace events (30) and buffers (2)",
        "had to be terminated",
        "may still be running",
        "could not be ended and may run until Windows restarts: access denied.",
        "wrote 2 rows that could not be read. The first one: a cell is no number.",
        "also wrote 1 row of other processes",
        "wrote 1 row after a later one. The frames were sorted",
        "The table has no present intervals.",
        "2 swap chains, each a run of its own.",
        "PresentMon: warning: 12 overflowed present events detected.",
    ]) {
        assert!(warning.contains(expected), "{warning}");
    }
    assert_eq!(session.warnings.len(), 10);
    assert_eq!(session.metadata["capture"]["rows_late"], 1);
    assert_eq!(session.metadata["capture"]["derived_intervals"], true);
    assert!(session.warnings.iter().all(|s| !s.contains("0xB")));
}

#[test]
fn a_warning_tells_what_became_of_late_rows() {
    for (presented_ms, consequence) in [
        ([None; 2], "may be wrong."),
        ([Some(20.0), Some(10.0)], "counted again."),
    ] {
        let mut recorder = recording(50);
        for (presented_ms, time_s) in presented_ms.into_iter().zip([101.05, 101.02]) {
            let id = StreamId {
                pid: PID,
                swap_chain: "0xB".into(),
                ..Default::default()
            };
            let frame = Frame {
                time_s,
                ..Default::default()
            };
            recorder.push(id, "DXGI".into(), frame, presented_ms);
        }
        let session = session(recorder, &outcome(End::Stopped));
        let late = "PresentMon wrote 1 row after a later one.";
        let warning = session.warnings.iter().find(|text| text.starts_with(late));
        let warning = warning.expect("a warning about the late row");
        assert!(warning.ends_with(consequence), "{warning}");
    }
}

#[test]
fn the_progress_clock_starts_with_data_and_counts_all_chains() {
    let handle = capture(|_| Ok(Session::default()));
    *lock(&handle.recorder) = recording(0);
    push(&mut lock(&handle.recorder), PID + 1, "0xB", 15.);
    assert_eq!(handle.recorded_seconds(), None);
    push(&mut lock(&handle.recorder), PID, "0xA", 60.);
    assert_eq!(handle.recorded_seconds(), Some(0.));
    push(&mut lock(&handle.recorder), PID, "0xB", 64.25);
    push(&mut lock(&handle.recorder), PID, "0xA", 61.);
    assert_eq!(handle.recorded_seconds(), Some(4.25));
    push(&mut lock(&handle.recorder), PID, "0xA", 85.);
    assert_eq!(handle.recorded_seconds(), Some(4.25));
}

#[test]
fn an_output_that_breaks_off_after_the_end_is_not_passed_over() {
    let broken = Outcome {
        output_error: Some("a line does not end".into()),
        ..outcome(End::Stopped)
    };
    let expected =
        "PresentMon's output broke off. The last frames may be missing: a line does not end.";
    assert_eq!(session(recording(50), &broken).warnings, [expected]);
    let error = failure(&broken, b"");
    assert!(
        error.contains("before RustCapX received a frame"),
        "{error}"
    );
    assert!(error.ends_with(expected), "{error}");
}

#[test]
fn a_capture_without_frames_fails_with_the_reason() {
    let denied = Outcome {
        exit_code: Some(6),
        ..outcome(End::PresentMonExited)
    };
    let messages = b"warning: PresentMon requires elevated privilege in order to query\r\n\
        \x20        processes that are short-running.\r\n\
        error: failed to start trace session: access denied.\r\n\
        \x20      PresentMon requires either administrative privileges or ...\r\n";
    assert_eq!(
        failure(&denied, messages),
        "PresentMon ended with exit code 6 without a usable frame for process 4242. PresentMon: \
         error: failed to start trace session: access denied. PresentMon requires either \
         administrative privileges or ..."
    );
    for (end, reason) in [
        (
            End::NoFrame,
            "PresentMon reported no frame of process 4242 within 15 s",
        ),
        (End::Stopped, "Wait for the first frame before stopping"),
        (
            End::TargetExited,
            "Process 4242 exited without a usable frame",
        ),
        (End::Aborted, "discarded"),
    ] {
        let error = failure(&outcome(end), b"");
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn a_full_list_of_trace_sessions_is_explained() {
    let refused = Outcome {
        exit_code: Some(6),
        losses: None,
        ..outcome(End::PresentMonExited)
    };
    let error = failure(
        &refused,
        b"error: failed to start trace session: error code 1450.\r\n",
    );
    for expected in [
        "All trace sessions are taken.",
        "logman query -ets",
        "logman stop <name> -ets",
        "PresentMon: error: failed to start trace session: error code 1450.",
    ] {
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn a_capture_without_frames_does_not_blame_the_process_for_other_causes() {
    const GUESS: &str = "It may be minimized";
    let nothing = failure(&outcome(End::NoFrame), b"");
    assert!(nothing.contains(GUESS), "{nothing}");

    // Windows drops the events, for example because nobody reads those of a crashed program.
    let blocked = Outcome {
        losses: Some(Losses {
            events: 62_000,
            buffers: 3,
        }),
        ..outcome(End::NoFrame)
    };
    let blocked = failure(&blocked, b"");
    for expected in [
        "PresentMon reported no frame of process 4242 within 15 s.",
        "lost trace events (62000) and buffers (3), so its frames may",
        "session that another program left behind",
    ] {
        assert!(blocked.contains(expected), "{blocked}");
    }
    assert!(!blocked.contains(GUESS), "{blocked}");

    // PresentMon hangs before it opens its trace session.
    let stalled = Outcome {
        exit_code: Some(1),
        terminated: true,
        losses: None,
        ..outcome(End::NoFrame)
    };
    let stalled = failure(&stalled, b"");
    let expected = "PresentMon opened no trace session and had to be terminated.";
    assert!(stalled.contains(expected), "{stalled}");
    assert!(!stalled.contains(GUESS), "{stalled}");
}

#[test]
fn what_presentmon_leaves_behind_is_told_without_frames_too() {
    let hanging = Outcome {
        exit_code: None,
        terminated: true,
        losses: None,
        session_error: Some(io::Error::other("RustCapX-1-a-0: access denied")),
        ..outcome(End::Stopped)
    };
    let error = failure(&hanging, b"");
    for expected in [
        "Capture stopped before RustCapX received a frame from PresentMon for process 4242.",
        "PresentMon had to be terminated.",
        "PresentMon does not react and may still be running.",
        "until Windows restarts: RustCapX-1-a-0: access denied.",
    ] {
        assert!(error.contains(expected), "{error}");
    }

    // A session that never was cannot be left behind.
    let messages = b"error: failed to start trace session: access denied.\r\n";
    let error = failure(&hanging, messages);
    assert!(error.contains("failed to start trace session"), "{error}");
    assert!(!error.contains("until Windows restarts"), "{error}");
}

#[test]
fn the_supervisor_learns_how_the_output_ended() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("on purpose")
        }
    }
    let end_of = |output: &mut dyn Read| {
        let (signals, received) = mpsc::channel();
        read_output(output, &Mutex::default(), &signals);
        received.recv().unwrap()
    };
    let done = end_of(&mut io::empty());
    assert_eq!(done, Signal::OutputClosed(Ok(())));
    let unusable = end_of(&mut &b"ProcessID,and,nothing,else\n"[..]);
    assert!(matches!(unusable, Signal::OutputClosed(Err(_))));
    let broken = end_of(&mut Broken);
    assert!(matches!(broken, Signal::OutputClosed(Err(_))));
}

#[test]
fn messages_are_joined_and_bounded() {
    let text = Mutex::new(Vec::new());
    let messages = b"warning: one\r\n         and more\r\n\r\nerror: two\r\n";
    read_messages(&messages[..], &text);
    let joined = ["warning: one and more", "error: two"];
    assert_eq!(split_messages(&lock(&text)), joined);
    let indented = split_messages(b"  from the start\n");
    assert_eq!(indented, ["from the start"]);

    // Everything is read, so that PresentMon never waits, but not everything is kept.
    let mut flood = io::repeat(b'x').take(1 << 20);
    read_messages(&mut flood, &text);
    assert_eq!(flood.limit(), 0);
    assert_eq!(lock(&text).len(), MAX_MESSAGE_BYTES);
}

#[test]
fn titles_lose_the_extension_only() {
    for (name, title) in [
        ("Game.exe", "Game"),
        ("Game.EXE", "Game"),
        ("Game-Win64-Shipping.exe", "Game-Win64-Shipping"),
        ("re2", "re2"),
        ("Game.v1", "Game.v1"),
        (".exe", ".exe"),
    ] {
        assert_eq!(without_exe(name), title);
    }
}
