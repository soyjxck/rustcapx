use super::*;
use crate::edit;
use crate::model::{Frame, Sample};
use std::fmt::Display;

mod clocks;
mod late_rows;
mod timing;

/// Synthetic recordings made by rust/tools/generate_recordings.py.
const FOLDER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../fixtures/synthetic/recordings/"
);
const PRESENTMON: &str = "SyntheticPresentMon.csv";
const NO_TIMES: &str = "SyntheticPresentMonNoTime.csv";
const OCAT: &str = "SyntheticOCAT.csv";
const WITH_HEADER: &str = "SyntheticHeader.csv";
const DUAL_GPU: &str = "SyntheticFrameViewDual.csv";
const BATTERY: &str = "SyntheticFrameViewBattery.csv";
const FRAMEVIEW_2X: &str = "SyntheticFrameView2x.csv";
const FRAMEVIEW_6X: &str = "SyntheticFrameView6x.csv";

/// The header of the small tables below.
const HEADER: &str = "Application,ProcessID,SwapChainAddress,Runtime,Dropped,TimeInSeconds,\
                      MsBetweenPresents,MsBetweenDisplayChange,MsUntilDisplayed";

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(format!("{FOLDER}{name}")).unwrap_or_else(|error| panic!("{name}: {error}"))
}

#[track_caller]
fn open(name: &str) -> Session {
    let session = read(&bytes(name)[..]).unwrap();
    assert!(only_run(&session).is_synthetic(), "{name}");
    session
}

#[track_caller]
fn import(text: &str) -> Session {
    read(text.as_bytes()).unwrap()
}

#[track_caller]
fn failure(text: &str) -> String {
    format!("{:#}", read(text.as_bytes()).unwrap_err())
}

/// A frame that was shown and lasted 10 ms.
fn row(time_s: f64) -> String {
    format!("Game.exe,7,0xA1,DXGI,0,{time_s},10,10,20")
}

fn table(rows: impl IntoIterator<Item = String>) -> String {
    let mut table = format!("{HEADER}\n");
    for row in rows {
        table.push_str(&row);
        table.push('\n');
    }
    table
}

#[track_caller]
fn only_run(session: &Session) -> &Run {
    assert_eq!(session.runs.len(), 1);
    &session.runs[0]
}

fn times(run: &Run) -> Vec<f64> {
    run.frames.iter().map(|frame| frame.time_s).collect()
}

fn intervals(run: &Run) -> Vec<Option<f64>> {
    run.frames.iter().map(|frame| frame.present_ms).collect()
}

/// The session has just these warnings, of which a part of the text is given.
#[track_caller]
fn assert_warnings(session: &Session, expected: &[&str]) {
    let warnings = &session.warnings;
    let mut pairs = warnings.iter().zip(expected);
    let is_expected = pairs.all(|(warning, part)| warning.contains(part));
    assert!(
        is_expected && warnings.len() == expected.len(),
        "{warnings:#?}"
    );
}

#[test]
fn a_capframex_table_has_the_details_above_it() {
    let session = open(WITH_HEADER);
    assert_eq!(session.title, "Test Tiles");
    assert_eq!(only_run(&session).id.application, "Tiles.exe");
    assert_eq!(session.comment, "Synthetic run");
    assert_eq!(session.created, "2001-02-03T04:05:06");
    assert_eq!(session.cpu, "Test CPU A");
    assert_eq!(session.gpu, "Test GPU A");
    for (name, value) in [
        ("Motherboard", "Test Board A"),
        ("OS", "Test OS"),
        ("SystemRam", "16 GB 3200 MT/s"),
        ("BaseDriverVersion", "101"),
        ("DriverPackage", "test-driver"),
        ("GPUCount", "1"),
        ("GpuCoreClock", "1500"),
        ("GpuMemoryClock", "6000"),
        ("GPU Memory (MB)", "8192"),
        ("ProcessName", "Tile Renderer"),
    ] {
        assert_eq!(session.metadata[name], value, "{name}");
    }
    // What has a field of its own is not told twice, so an edit of the comment is complete.
    for name in ["Comment", "GameName", "CreationDate", "Processor", "GPU"] {
        assert!(!session.metadata.contains_key(name), "{name}");
    }
    assert_warnings(&session, &[]);
}

#[test]
fn a_dropped_frame_has_no_display_times() {
    let session = open(WITH_HEADER);
    let run = only_run(&session);
    assert_eq!(run.frames.len(), 200);
    assert_eq!(
        run.frames[1],
        Frame {
            time_s: 0.003873,
            present_ms: Some(3.873),
            display_ms: Some(7.673),
            in_present_ms: Some(0.25),
            until_displayed_ms: Some(12.5),
            render_complete_ms: Some(3.125),
            dropped: Some(false),
            present_mode: Some("Composed: Copy with GPU GDI".into()),
            sync_interval: Some(0),
            tearing: Some(false),
            ..Frame::default()
        }
    );
    let mut dropped = 0;
    for (index, frame) in run.frames.iter().enumerate() {
        let was_shown = index % 2 == 1;
        assert_eq!(frame.dropped, Some(!was_shown));
        dropped += usize::from(!was_shown);
        assert_eq!(frame.display_ms.is_some(), was_shown);
        assert_eq!(frame.until_displayed_ms.is_some(), was_shown);
        assert!(frame.present_ms.is_some() && frame.render_complete_ms.is_some());
    }
    assert_eq!(dropped, 100);
}

#[test]
fn ocat_has_the_details_in_the_first_row_only() {
    let session = open(OCAT);
    assert_eq!(session.title, "Grid.exe");
    assert_eq!(session.comment, "Synthetic run");
    assert_eq!(session.created, "");
    assert_eq!(session.cpu, "Test CPU A");
    assert_eq!(session.gpu, "Test GPU A");
    for (name, value) in [
        ("Motherboard", "Test Board A"),
        ("SystemRam", "16 GB 3200 MT/s"),
        ("BaseDriverVersion", "101"),
        ("DriverPackage", "test-driver"),
        ("GpuCoreClock", "1500"),
    ] {
        assert_eq!(session.metadata[name], value, "{name}");
    }
    // The file has a "-" there.
    assert!(!session.metadata.contains_key("GpuMemoryClock"));
    assert_eq!(session.metadata["csv"]["layout"], "OCAT");
    assert_warnings(&session, &[]);

    let run = only_run(&session);
    assert_eq!(run.frames.len(), 128);
    assert_eq!(run.frames[127].time_s, 1.269268);
    assert_eq!(run.extras["time_origin_s"], 0.125);

    // End the first row before its optional comment.
    let text = String::from_utf8(bytes(OCAT)).unwrap();
    let without_comment = import(&text.replacen(",Synthetic run", "", 1));
    assert_eq!(without_comment.comment, "");
    assert_eq!(without_comment.runs, session.runs);
    assert_eq!(import(&text.replace('\n', "\r\n")), session);
}

#[test]
fn without_a_time_column_the_intervals_place_the_frames() {
    // The same recording with and without its times.
    let (timed, untimed) = (open(PRESENTMON), open(NO_TIMES));
    assert_warnings(&timed, &[]);
    assert_warnings(&untimed, &["no time column"]);
    let (timed, untimed) = (only_run(&timed), only_run(&untimed));
    assert_eq!(timed.extras["time_origin_s"], 2.5);
    assert!(!untimed.extras.contains_key("time_origin_s"));
    assert_eq!(timed.frames.len(), 1024);
    assert_eq!(untimed.frames.len(), 1024);
    assert_eq!(timed.frames[1023].time_s, 13.227864);
    assert!((untimed.frames[1023].time_s - 13.227854).abs() < 1e-9);
    for (timed, untimed) in timed.frames.iter().zip(&untimed.frames) {
        // The sum of the intervals has their rounding errors.
        assert!((timed.time_s - untimed.time_s).abs() < 2e-5);
        let moved = Frame {
            time_s: timed.time_s,
            ..untimed.clone()
        };
        assert_eq!(*timed, moved);
    }

    // Only the first frame can do without an interval. Corrupt the same
    // fixture in memory so all the checked-in CSVs remain analyzable.
    let text = String::from_utf8(bytes(NO_TIMES)).unwrap();
    let first_missing = text.replacen(",8.333,", ",NA,", 1);
    let session = import(&first_missing);
    let run = only_run(&session);
    assert_eq!(run.frames[0].present_ms, None);
    assert_eq!(run.frames[1..], untimed.frames[1..]);
    let second_missing = first_missing.replacen(",8.334,", ",NA,", 1);
    assert!(failure(&second_missing).starts_with("Line 3 has no present interval"));
}

#[test]
fn a_short_file_without_a_last_line_break_is_complete() {
    let data = bytes("SyntheticShort.csv");
    assert!(!data.ends_with(b"\n"));
    let session = read(&data[..]).unwrap();
    assert!(only_run(&session).is_synthetic());
    assert_eq!(only_run(&session).frames.len(), 5);
    assert_warnings(&session, &["frames is only 5"]);
}

#[test]
fn frameview_readings_have_the_names_of_a_capframex_capture() {
    let session = open(FRAMEVIEW_2X);
    assert_eq!(session.cpu, "Test CPU 24");
    assert_eq!(session.gpu, "Test GPU 2");
    assert_eq!(session.metadata["ResolutionInfo"], "2560x1440");
    assert_eq!(session.metadata["csv"]["layout"], "FrameView");
    assert_warnings(&session, &[]);

    let run = only_run(&session);
    let labels: Vec<_> = run
        .sensors
        .iter()
        .map(|track| (&*track.name, &*track.kind, &*track.unit))
        .collect();
    // The log has no reading of a second graphics card, a PCAT, an AMD card or a battery.
    assert_eq!(
        labels[..12],
        [
            ("Frame Gen Multiplier", "Factor", "x"),
            ("GPU Core", "Clock", "MHz"),
            ("GPU Memory", "Clock", "MHz"),
            ("GPU Core", "Load", "%"),
            ("GPU Core", "Temperature", "°C"),
            ("GPU Chip Power", "Power", "W"),
            ("GPU Board Power (excl. USB-C)", "Power", "W"),
            ("GPU Power", "Power", "W"),
            ("CPU Average", "Clock", "MHz"),
            ("CPU Total", "Load", "%"),
            ("CPU Package", "Temperature", "°C"),
            ("CPU Package", "Power", "W"),
        ]
    );
    assert_eq!(labels.len(), 36);
    assert_eq!(labels[35], ("CPU Logical Core 23", "Load", "%"));

    let frame = &run.frames[0];
    assert_eq!(frame.latency_ms, Some(22.0));
    assert_eq!(frame.render_complete_ms, Some(4.25));
    assert_eq!(frame.until_displayed_ms, Some(15.3));
}

#[test]
fn frameview_keeps_each_latency_and_reports_the_multiplier_as_a_sensor() {
    for (file, multiplier, count) in [(FRAMEVIEW_2X, 2.0, 1536), (FRAMEVIEW_6X, 6.0, 180)] {
        let session = open(file);
        assert_warnings(&session, &[]);
        let run = only_run(&session);
        assert_eq!(run.frames.len(), count);
        let factor = run
            .sensors
            .iter()
            .find(|t| t.key == "framegenmultiplier")
            .unwrap();
        assert!(factor.samples.iter().all(|s| s.value == Some(multiplier)));
        for (index, frame) in (0_u32..).zip(&run.frames) {
            let latency = f64::from(22_000 + (index * 97) % 5000) / 1000.0;
            assert_eq!(frame.latency_ms, Some(latency));
            assert_eq!(frame.frame_type, None);
        }
    }
}

#[test]
fn the_samples_tell_the_readings_of_every_row() {
    for (file, tracks) in [
        (DUAL_GPU, 4),
        (FRAMEVIEW_6X, 29),
        (BATTERY, 7),
        (FRAMEVIEW_2X, 36),
    ] {
        let text = String::from_utf8(bytes(file)).unwrap();
        let mut lines = text.lines().skip_while(|line| line.starts_with("//"));
        let header = lines.next().unwrap().to_lowercase().replace(' ', "");
        let header: Vec<&str> = header.split(',').collect();
        let rows: Vec<Vec<&str>> = lines
            .map(|line| line.split(',').map(str::trim).collect())
            .collect();

        let session = open(file);
        let run = only_run(&session);
        assert_eq!(run.frames.len(), rows.len());
        assert_eq!(run.sensors.len(), tracks, "{file}");
        for track in &run.sensors {
            let column = header.iter().position(|name| *name == track.key).unwrap();
            let sign = match track.name.as_str() {
                "Discharge Rate" => -1.0,
                _ => 1.0,
            };
            let mut next = 0;
            for (frame, row) in run.frames.iter().zip(&rows) {
                let logged = row[column].parse::<f64>().ok().map(|value| sign * value);
                while track.samples[next].time_s < frame.time_s {
                    next += 1;
                }
                // The row is a sample or lies on the line between two equal ones.
                let sample = track.samples[next];
                assert_eq!(sample.value, logged, "{file}: {}", track.name);
                if sample.time_s > frame.time_s {
                    assert_eq!(track.samples[next - 1].value, logged);
                }
            }
            assert!(track.samples.len() < rows.len() / 4);
            // A record of CapFrameX has one time axis for all sensors.
            let times = |track: &crate::model::SensorTrack| {
                let samples = track.samples.iter();
                samples.map(|sample| sample.time_s).collect::<Vec<_>>()
            };
            assert_eq!(times(track), times(&run.sensors[0]));
        }
    }
}

#[test]
fn the_busiest_card_is_the_one_of_the_game() {
    // The idle adapter comes first in the log.
    let session = open(DUAL_GPU);
    let run = only_run(&session);
    let load = |name: &str| {
        let mut loads = run.sensors.iter().filter(|track| track.kind == "Load");
        let track = loads.find(|track| track.name == name).unwrap();
        (track.key.as_str(), track.samples[0].value)
    };
    assert_eq!(load("GPU Core"), ("gpu1util(%)", Some(100.0)));
    assert_eq!(load("GPU0 Core"), ("gpu0util(%)", Some(0.0)));
    assert_eq!(session.gpu, "Test GPU B");
    assert_eq!(session.cpu, "Test CPU B");
    assert!(run.frames.iter().all(|frame| frame.latency_ms.is_none()));
    assert_warnings(&session, &["one AMD power value"]);
    assert!(
        run.sensors
            .iter()
            .any(|t| t.name == "AMD Power (unassigned)" && !t.samples.is_empty())
    );
    assert!(crate::sensors::gpu_power(run).is_none());
}

#[test]
fn a_table_saved_by_a_spreadsheet_keeps_its_details() {
    let session = open(BATTERY);
    assert_eq!(session.title, "Test Mobile");
    assert_eq!(session.comment, "Battery mode");
    assert_eq!(session.created, "2002-03-04T05:06:07");
    assert_eq!(session.cpu, "Test Mobile CPU");
    assert_eq!(session.gpu, "Test Mobile GPU");
    // The file has the name of this detail and nothing behind it.
    assert!(!session.metadata.contains_key("Motherboard"));

    // On battery. The first three rows have no reading.
    let run = only_run(&session);
    let mut tracks = run.sensors.iter();
    let discharge = tracks.find(|track| track.name == "Discharge Rate").unwrap();
    let samples = discharge.samples.iter();
    let samples: Vec<_> = samples.map(|s| (s.time_s, s.value)).collect();
    assert_eq!(
        samples[..3],
        [(0.0, None), (0.012, None), (0.018, Some(12.375))]
    );
    assert!(samples[2..].iter().all(|(_, value)| *value == Some(12.375)));

    let quoted = format!(
        "\"//Comment=slow, \"\"loud\"\"\",,,\n,,,\n{}",
        table([row(1.0)])
    );
    assert_eq!(import(&quoted).comment, "slow, \"loud\"");
}

/// The 32 columns of the current CapFrameX with two rows. Without PC latency they are 31.
const CURRENT: [(&str, &str, &str); 32] = [
    ("Application", "Game.exe", "Game.exe"),
    ("ProcessID", "4242", "4242"),
    ("SwapChainAddress", "0x1F2E3D4C", "0x1F2E3D4C"),
    ("PresentRuntime", "DXGI", "DXGI"),
    ("SyncInterval", "0", "0"),
    ("PresentFlags", "512", "512"),
    ("VidPnSourceId", "0", "0"),
    ("LayerIndex", "0", "1"),
    ("AllowsTearing", "1", "1"),
    (
        "PresentMode",
        "Composed: Flip",
        "Hardware: Independent Flip",
    ),
    ("FrameType", "Application", "Intel XeSS-FG"),
    // In milliseconds, whatever the name says.
    ("TimeInSeconds", "16700.0000", "16716.6667"),
    ("MsBetweenSimulationStart", "NA", "16.6000"),
    ("MsBetweenPresents", "0.0000", "16.6667"),
    ("MsBetweenDisplayChange", "NA", "16.6000"),
    ("MsInPresentAPI", "0.2000", "0.2100"),
    ("MsRenderPresentLatency", "7.4000", "7.5000"),
    ("MsUntilDisplayed", "NA", "20.2500"),
    ("MsPCLatency", "NA", "41.5000"),
    ("CPUStartQPCTimeInMs", "9000000.0000", "9000016.6667"),
    ("MsBetweenAppStart", "NA", "16.7000"),
    ("MsCPUBusy", "6.4000", "6.5000"),
    ("MsCPUWait", "0.2000", "0.2100"),
    ("MsGPULatency", "2.5000", "2.5000"),
    ("MsGPUTime", "9.7500", "9.7500"),
    ("MsGPUBusy", "NA", "0.0000"),
    ("MsGPUWait", "0.5000", "0.5000"),
    ("MsAnimationError", "NA", "-0.1250"),
    ("AnimationTime", "0.0000", "16.6000"),
    ("MsFlipDelay", "NA", "0.0000"),
    ("MsInstrumentedLatency", "NA", "NA"),
    ("PresentId", "0", "77"),
];

fn current(with_latency: bool) -> String {
    let (mut header, mut first, mut second) = (Vec::new(), Vec::new(), Vec::new());
    for (name, a, b) in CURRENT {
        if with_latency || name != "MsPCLatency" {
            header.push(name);
            first.push(a);
            second.push(b);
        }
    }
    [header, first, second]
        .map(|cells| cells.join(","))
        .join("\r\n")
}

#[test]
fn the_current_columns_are_read_with_and_without_pc_latency() {
    for with_latency in [true, false] {
        let session = import(&current(with_latency));
        let run = only_run(&session);
        assert_eq!(run.runtime, "DXGI");
        assert_eq!(run.extras["time_origin_s"], 9000.0);
        assert_eq!(
            run.frames,
            [
                Frame {
                    cpu_busy_ms: Some(6.4),
                    in_present_ms: Some(0.2),
                    render_complete_ms: Some(7.4),
                    qpc_ms: Some(9_000_000.0),
                    frame_type: Some("Application".into()),
                    present_mode: Some("Composed: Flip".into()),
                    sync_interval: Some(0),
                    tearing: Some(true),
                    // Present ID 0 says that the layer is unknown.
                    layer: None,
                    ..Frame::default()
                },
                Frame {
                    time_s: 0.0166667,
                    present_ms: Some(16.6667),
                    display_ms: Some(16.6),
                    gpu_busy_ms: Some(0.0),
                    cpu_busy_ms: Some(6.5),
                    latency_ms: with_latency.then_some(41.5),
                    animation_ms: Some(-0.125),
                    in_present_ms: Some(0.21),
                    until_displayed_ms: Some(20.25),
                    render_complete_ms: Some(7.5),
                    qpc_ms: Some(9_000_016.666_7),
                    // PresentMon 2 has no such column.
                    dropped: None,
                    frame_type: Some("Intel XeSS-FG".into()),
                    present_mode: Some("Hardware: Independent Flip".into()),
                    sync_interval: Some(0),
                    tearing: Some(true),
                    layer: Some(1),
                }
            ]
        );
        let columns = &session.metadata["csv"];
        assert_eq!(columns["fields"]["time_s"], "CPUStartQPCTimeInMs");
        let left_out = columns["left_out"].as_array().unwrap();
        assert!(left_out.contains(&json!("TimeInSeconds")));
        assert!(!left_out.contains(&json!("PresentId")));
        assert_warnings(&session, &["frames is only 2"]);
    }
}

/// The columns of all that CapFrameX recorded before: with PresentMon 1.5, 1.7, 1.9 and 2.2, twice
/// with 2.3, with 2.3.1, 2.4 and two later builds, and with 1.10 in its helper for Windows 7.
const FORMER: [&str; 11] = [
    "Application,ProcessID,SwapChainAddress,Runtime,SyncInterval,PresentFlags,AllowsTearing,\
     PresentMode,WasBatched,DwmNotified,Dropped,TimeInSeconds,MsBetweenPresents,\
     MsBetweenDisplayChange,MsInPresentAPI,MsUntilRenderComplete,MsUntilDisplayed,QPCTime",
    "Application,ProcessID,SwapChainAddress,Runtime,SyncInterval,PresentFlags,Dropped,\
     TimeInSeconds,msInPresentAPI,msBetweenPresents,AllowsTearing,PresentMode,\
     msUntilRenderComplete,msUntilDisplayed,msBetweenDisplayChange,WasBatched,DwmNotified,QPCTime",
    "Application,ProcessID,SwapChainAddress,Runtime,SyncInterval,PresentFlags,Dropped,\
     TimeInSeconds,msInPresentAPI,msBetweenPresents,AllowsTearing,PresentMode,\
     msUntilRenderComplete,msUntilDisplayed,msBetweenDisplayChange,WasBatched,DwmNotified,\
     msUntilRenderStart,msGPUActive,QPCTime",
    "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,\
     PresentMode,CPUStartQPCTime,FrameTime,CPUBusy,CPUWait,GPULatency,GPUTime,GPUBusy,GPUWait,\
     DisplayLatency,DisplayedTime,AnimationError",
    "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,\
     PresentMode,FrameType,CPUStartQPCTime,FrameTime,CPUBusy,CPUWait,GPULatency,GPUTime,GPUBusy,\
     GPUWait,DisplayLatency,DisplayedTime,AnimationError,AnimationTime",
    "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,\
     PresentMode,CPUStartQPCTime,FrameTime,CPUBusy,CPUWait,GPULatency,GPUTime,GPUBusy,GPUWait,\
     DisplayLatency,DisplayedTime,AnimationError,AnimationTime",
    "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,\
     PresentMode,TimeInSeconds,MsBetweenSimulationStart,MsBetweenPresents,MsBetweenDisplayChange,\
     MsInPresentAPI,MsRenderPresentLatency,MsUntilDisplayed,MsPCLatency,CPUStartQPCTimeInMs,\
     MsBetweenAppStart,MsCPUBusy,MsCPUWait,MsGPULatency,MsGPUTime,MsGPUBusy,MsGPUWait,\
     MsAnimationError,AnimationTime",
    "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,\
     PresentMode,TimeInSeconds,MsBetweenSimulationStart,MsBetweenPresents,MsBetweenDisplayChange,\
     MsInPresentAPI,MsRenderPresentLatency,MsUntilDisplayed,CPUStartQPCTimeInMs,MsBetweenAppStart,\
     MsCPUBusy,MsCPUWait,MsGPULatency,MsGPUTime,MsGPUBusy,MsGPUWait,MsAnimationError,\
     AnimationTime,MsFlipDelay",
    "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,\
     PresentMode,TimeInSeconds,MsBetweenSimulationStart,MsBetweenPresents,MsBetweenDisplayChange,\
     MsInPresentAPI,MsRenderPresentLatency,MsUntilDisplayed,MsPCLatency,CPUStartQPCTimeInMs,\
     MsBetweenAppStart,MsCPUBusy,MsCPUWait,MsGPULatency,MsGPUTime,MsGPUBusy,MsGPUWait,\
     MsAnimationError,AnimationTime,MsFlipDelay,EtwBufferFillPct,EtwBuffersInUse,EtwTotalBuffers,\
     EtwEventsLost,EtwBuffersLost",
    "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,\
     PresentMode,FrameType,TimeInSeconds,MsBetweenSimulationStart,MsBetweenPresents,\
     MsBetweenDisplayChange,MsInPresentAPI,MsRenderPresentLatency,MsUntilDisplayed,MsPCLatency,\
     CPUStartQPCTimeInMs,MsBetweenAppStart,MsCPUBusy,MsCPUWait,MsGPULatency,MsGPUTime,MsGPUBusy,\
     MsGPUWait,MsAnimationError,AnimationTime,MsFlipDelay,MsInstrumentedLatency,EtwBufferFillPct,\
     EtwBuffersInUse,EtwTotalBuffers,EtwEventsLost,EtwBuffersLost",
    "Application,ProcessID,SwapChainAddress,Runtime,SyncInterval,PresentFlags,Dropped,\
     TimeInSeconds,msInPresentAPI,msBetweenPresents,QPCTime",
];

/// What a column has for the frame at `at_ms`, or a question mark if nobody may read it.
fn former_cell(column: &str, at_ms: f64, has_cpu_start: bool) -> String {
    let text = match column.to_ascii_lowercase().as_str() {
        "application" => "Game.exe",
        "processid" => "4242",
        "swapchainaddress" => "0xA1",
        "runtime" | "presentruntime" => "D3D9",
        "syncinterval" => "1",
        "allowstearing" | "dropped" => "0",
        "presentmode" => "Composed: Flip",
        "frametype" => "Application",
        "msbetweenpresents" | "frametime" => "16.5",
        "msbetweendisplaychange" | "displayedtime" => "16.25",
        "msinpresentapi" => "0.5",
        "msuntilrendercomplete" | "msrenderpresentlatency" => "7.5",
        "msuntildisplayed" => "20.25",
        // From the start of the CPU work, 6.5 ms before the present call.
        "displaylatency" => "26.75",
        "cpubusy" | "mscpubusy" => "6.5",
        "gpubusy" | "msgpubusy" | "msgpuactive" => "9.25",
        "animationerror" | "msanimationerror" => "-0.125",
        "mspclatency" => "41.5",
        "msbetweenappstart" | "msbetweensimulationstart" => "16.5",
        "msinstrumentedlatency" => "NA",
        "cpustartqpctime" | "cpustartqpctimeinms" => return at_ms.to_string(),
        "qpctime" => return (at_ms * 1e4).to_string(),
        "timeinseconds" if !has_cpu_start => return (at_ms / 1e3).to_string(),
        _ => "?",
    };
    text.to_owned()
}

#[test]
fn everything_capframex_recorded_before_is_read_by_its_names() {
    for header in FORMER {
        let has = |names: &[&str]| {
            let mut columns = header.split(',');
            columns.any(|column| names.iter().any(|name| column.eq_ignore_ascii_case(name)))
        };
        let has_cpu_start = has(&["CPUStartQPCTime", "CPUStartQPCTimeInMs"]);
        let mut text = header.to_owned();
        for index in 0..6 {
            let at_ms = 100_000.0 + 16.5 * f64::from(index);
            let columns = header.split(',');
            let cells: Vec<String> = columns
                .map(|column| former_cell(column, at_ms, has_cpu_start))
                .collect();
            text.push('\n');
            text.push_str(&cells.join(","));
        }

        let session = import(&text);
        // PresentMon 2.2 and 2.3.
        let has_presents = has(&["MsBetweenPresents"]);
        if has_presents {
            assert_warnings(&session, &["frames is only 6"]);
        } else {
            let expected = ["from CPUStartQPCTime + CPUBusy and", "frames is only 6"];
            assert_warnings(&session, &expected);
        }
        let run = only_run(&session);
        assert_eq!((run.id.pid, run.runtime.as_str()), (4242, "D3D9"));
        assert_eq!(run.frames.len(), 6);
        for (index, frame) in (0_u32..).zip(&run.frames) {
            let expected = Frame {
                time_s: f64::from(index) * 165_000.0 / 1e7,
                present_ms: (has_presents || index > 0).then_some(16.5),
                display_ms: has(&["MsBetweenDisplayChange", "DisplayedTime"]).then_some(16.25),
                gpu_busy_ms: has(&["GPUBusy", "MsGPUBusy", "msGPUActive"]).then_some(9.25),
                cpu_busy_ms: has(&["CPUBusy", "MsCPUBusy"]).then_some(6.5),
                latency_ms: has(&["MsPCLatency"]).then_some(41.5),
                animation_ms: has(&["AnimationError", "MsAnimationError"]).then_some(-0.125),
                in_present_ms: has(&["MsInPresentAPI"]).then_some(0.5),
                until_displayed_ms: has(&["MsUntilDisplayed", "DisplayLatency"]).then_some(20.25),
                render_complete_ms: has(&["MsUntilRenderComplete", "MsRenderPresentLatency"])
                    .then_some(7.5),
                qpc_ms: Some(100_000.0 + 16.5 * f64::from(index)),
                dropped: has(&["Dropped"]).then_some(false),
                frame_type: has(&["FrameType"]).then(|| "Application".to_owned()),
                present_mode: has(&["PresentMode"]).then(|| "Composed: Flip".to_owned()),
                sync_interval: Some(1),
                tearing: has(&["AllowsTearing"]).then_some(false),
                layer: None,
            };
            assert_eq!(*frame, expected, "{header}");
        }
    }
}

/// The header of the tables below, which are those of PresentMon 2.1 to 2.3.
const CPU_HEADER: &str =
    "Application,ProcessID,SwapChainAddress,CPUStartTime,FrameTime,CPUBusy,CPUWait";

/// A frame that takes this long on the CPU, from its start on, and is presented in between.
fn cpu_row(start: impl Display, frame_ms: f64, busy_ms: f64) -> String {
    let wait_ms = frame_ms - busy_ms;
    format!("Game.exe,7,0xA1,{start},{frame_ms},{busy_ms},{wait_ms}")
}

fn cpu_table(rows: impl IntoIterator<Item = String>) -> String {
    let rows: Vec<String> = rows.into_iter().collect();
    format!("{CPU_HEADER}\n{}\n", rows.join("\n"))
}

/// Every frame takes 20 ms, of which the CPU works 4 and 12 ms in turns.
const UNEVEN_WORK: [(f64, f64, f64); 4] = [
    (0.0, 20.0, 4.0),
    (20.0, 20.0, 12.0),
    (40.0, 20.0, 4.0),
    (60.0, 20.0, 12.0),
];

#[test]
fn a_frame_time_of_the_cpu_is_no_present_interval() {
    let whole = cpu_table(UNEVEN_WORK.map(|(start, frame, busy)| cpu_row(start, frame, busy)));
    // The same without the columns that name the stream.
    let bare = "CPUStartTime,FrameTime,CPUBusy,CPUWait\n\
                0,20,4,16\n20,20,12,8\n40,20,4,16\n60,20,12,8\n";
    let worked_out = "from CPUStartTime + CPUBusy and FrameTime and are approximate";
    for (text, expected) in [
        (whole.as_str(), &[worked_out, "only 4"][..]),
        (
            bare,
            &["no ProcessID", "no SwapChain", worked_out, "only 4"][..],
        ),
    ] {
        let session = import(text);
        let run = only_run(&session);
        // The presents are at 4, 32, 44 and 72 ms.
        assert_eq!(intervals(run), [None, Some(28.0), Some(12.0), Some(28.0)]);
        // The time stays the one in the table.
        assert_eq!(times(run), [0.0, 0.02, 0.04, 0.06]);
        assert_eq!(run.extras["time_origin_s"], 0.0);
        assert_warnings(&session, expected);
        let columns = &session.metadata["csv"];
        assert_eq!(columns["layout"], "PresentMon");
        assert_eq!(columns["fields"]["time_s"], "CPUStartTime");
        assert_eq!(columns["fields"]["present_ms"], "CPUStartTime + CPUBusy");
        assert_eq!(columns["left_out"], json!(["CPUWait"]));
    }
}

#[test]
fn a_present_interval_in_the_table_comes_first() {
    let rows = UNEVEN_WORK.map(|(start, frame, busy)| cpu_row(start, frame, busy) + ",27.5");
    let text = cpu_table(rows).replacen("CPUWait", "CPUWait,MsBetweenPresents", 1);
    let session = import(&text);
    assert_eq!(intervals(only_run(&session)), [Some(27.5); 4]);
    assert_warnings(&session, &["only 4"]);
    let columns = &session.metadata["csv"];
    assert_eq!(columns["fields"]["present_ms"], "MsBetweenPresents");
    assert_eq!(columns["left_out"], json!(["FrameTime", "CPUWait"]));
}

#[test]
fn present_intervals_are_worked_out_within_one_stream() {
    let other = |start: f64, frame_ms: f64, busy_ms: f64| {
        cpu_row(start, frame_ms, busy_ms).replace("0xA1", "0xB2")
    };
    let session = import(&cpu_table([
        cpu_row(0.0, 20.0, 4.0),
        other(5.0, 30.0, 10.0),
        cpu_row(20.0, 20.0, 12.0),
        other(35.0, 30.0, 20.0),
        cpu_row(40.0, 20.0, 4.0),
    ]));
    let [first, second] = &session.runs[..] else {
        panic!("{:?}", session.runs);
    };
    assert_eq!(intervals(first), [None, Some(28.0), Some(12.0)]);
    assert_eq!(intervals(second), [None, Some(40.0)]);
}

#[test]
fn a_missing_row_leaves_one_interval_open() {
    // Sixtieths of a second do not add up in four decimals. One row is missing before the fourth of
    // these, and another one that took half a millisecond before the sixth.
    let rows = [
        (9_000_000.0, 16.6667, 6.4),
        (9_000_016.666_7, 16.6667, 6.5),
        (9_000_033.333_3, 16.6667, 6.4),
        (9_000_066.666_7, 16.6667, 6.5),
        (9_000_083.333_3, 10.0, 4.0),
        (9_000_093.833_3, 10.0, 6.0),
        (9_000_103.833_3, 10.0, 4.0),
    ];
    let rows = rows.map(|(start, frame, busy)| cpu_row(format!("{start:.4}"), frame, busy));
    let session = import(&cpu_table(rows));
    let run = only_run(&session);
    let expected = [
        None,
        Some(16.7667),
        Some(16.5667),
        None,
        Some(14.1667),
        None,
        Some(8.0),
    ];
    assert_eq!(intervals(run), expected);
    assert_eq!(times(run)[6], 0.1038333);
    assert_warnings(
        &session,
        &["approximate", "only 7", "without a present interval: 2."],
    );
}

#[test]
fn a_row_without_cpu_time_does_not_say_when_it_was_presented() {
    let rows = [
        ("0,20,4,16,Application,30", None, Some(26.0)),
        // Made by the driver from the present of the application. PresentMon 2.2 has AMD_AFMF.
        ("20,0,0,0,AMD AFMF,40", None, None),
        ("20,20,12,8,Application,50", Some(28.0), Some(38.0)),
        // Presented by a call of its own, so the next frame does not follow the last known one.
        ("40,0,0,0,Intel XeSS-FG,30", None, None),
        ("40,20,4,16,Application,30", None, Some(26.0)),
        ("60,20,12,8,Application,30", Some(28.0), Some(18.0)),
        // This one began to present before the frame above had returned.
        ("80,20,0,20,Application,30", None, None),
        ("100,20,4,16,Application,30", None, Some(26.0)),
        // More work than time is a contradiction.
        ("120,20,25,0,Application,30", None, Some(5.0)),
        ("140,20,4,16,Application,30", None, Some(26.0)),
        ("160,20,12,8,Application,30", Some(28.0), Some(18.0)),
    ];
    let mut text = CPU_HEADER.replace("CPUWait", "CPUWait,FrameType,DisplayLatency");
    for (row, ..) in rows {
        text += &format!("\nGame.exe,7,0xA1,{row}");
    }
    let session = import(&text);
    let run = only_run(&session);
    assert_eq!(intervals(run), rows.map(|(_, present, _)| present));
    let displayed: Vec<_> = run.frames.iter().map(|f| f.until_displayed_ms).collect();
    assert_eq!(displayed, rows.map(|(.., displayed)| displayed));
    let expected = ["approximate", "only 11", "without a present interval: 7."];
    assert_warnings(&session, &expected);
}

/// A time as the Intel PresentMon app writes it: four digits, without the zeros at their end.
fn four_digits(seconds: f64) -> String {
    let whole = seconds.max(1.0).log10() as usize + 1;
    let text = format!("{:.*}", 4 - whole, seconds);
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// A table of that app since version 2.3.1. It has the present intervals and beside them the start
/// of the CPU work, which is when the present before returned.
fn app_table(from_s: f64, intervals_ms: &[f64]) -> String {
    let mut table =
        "Application,ProcessID,SwapChainAddress,CPUStartTime,MsBetweenPresents".to_owned();
    let mut start_s = from_s;
    for interval_ms in intervals_ms {
        table += &format!("\nGame.exe,7,0xA1,{},{interval_ms}", four_digits(start_s));
        start_s += interval_ms / 1e3;
    }
    table + "\n"
}

#[test]
fn a_coarse_clock_does_not_spoil_the_present_intervals() {
    // 80 s at 125 FPS. After 10 s the clock has steps of 10 ms.
    let work_ms = |index: u32| [2.0, 6.0][index as usize % 2];
    let session = import(&cpu_table((0..10_000).map(|index| {
        let start = four_digits(f64::from(index) * 0.008);
        cpu_row(start, 8.0, work_ms(index))
    })));
    let run = only_run(&session);
    let (early, late) = (&run.frames[1000], &run.frames[9999]);
    assert_eq!((early.time_s, late.time_s), (8.0, 79.99));
    assert_eq!(run.frames[0].present_ms, None);
    for (index, frame) in (0..).zip(&run.frames).skip(1) {
        let expected = 8.0 - work_ms(index - 1) + work_ms(index);
        assert_eq!(frame.present_ms, Some(expected), "{index}");
    }
    let expected = [
        "multiplied by 1000, so that they agree with the frame times",
        "approximate",
        // From 10 s on.
        "assume no missing row: 8750. The time column is too coarse",
    ];
    assert_warnings(&session, &expected);
}

#[test]
fn seconds_with_four_digits_are_not_taken_for_milliseconds() {
    // No frame takes as long as the one before, so a step of the clock never tells an interval.
    // The app may have been running for a while when the recording begins.
    let work = [6.0, 11.0, 7.5, 9.5, 14.0, 8.0];
    for (from_s, seconds) in [(0.0, 20), (0.0, 150), (95.0, 10), (1000.0, 20), (5000.0, 5)] {
        // Six frames take 56 ms.
        let measured = work.repeat(seconds * 1000 / 56);
        let session = import(&app_table(from_s, &measured));
        let run = only_run(&session);
        let before = &measured[..measured.len() - 1];
        let started_s = from_s + before.iter().sum::<f64>() / 1e3;
        let last_s = run.frames.last().unwrap().time_s;
        // One step of the clock at that time.
        let step_s = 10_f64.powi(started_s.log10() as i32 - 3);
        assert!((from_s + last_s - started_s).abs() <= step_s, "{last_s}");
        assert_eq!(run.extras["time_origin_s"], from_s);
        assert!(
            intervals(run)
                .into_iter()
                .eq(measured.into_iter().map(Some))
        );
        let expected = "multiplied by 1000, so that they agree with the present intervals";
        assert_warnings(&session, &[expected]);
    }

    // A table with frame times instead, 20 s long and in steps of 1 s.
    let session = import(&cpu_table((0..2500).map(|index| {
        let start = four_digits(1000.0 + f64::from(index) * 0.008);
        cpu_row(start, 8.0, 3.0)
    })));
    let run = only_run(&session);
    assert_eq!(run.frames[2499].time_s, 20.0);
    assert!(run.frames[1..].iter().all(|f| f.present_ms == Some(8.0)));
    let expected = [
        "multiplied by 1000, so that they agree with the frame times",
        "approximate",
        "assume no missing row: 2499.",
    ];
    assert_warnings(&session, &expected);
}

#[test]
fn a_hang_at_the_end_is_not_taken_for_another_unit() {
    // The work on the last frame begins after 1 s, and it is presented a minute later. No other
    // interval is that of its step either, so only the sum of them can tell the unit.
    let mut measured = [6.0, 14.0].repeat(50);
    measured.push(60_000.0);
    let mut start_ms = 0.0;
    let rows = measured.iter().map(|interval_ms| {
        let row = format!("Game.exe,7,0xA1,{start_ms:.4},{interval_ms}");
        start_ms += interval_ms;
        row
    });
    let header = "Application,ProcessID,SwapChainAddress,CPUStartTime,MsBetweenPresents";
    let session = import(&format!(
        "{header}\n{}\n",
        rows.collect::<Vec<_>>().join("\n")
    ));
    assert_eq!(only_run(&session).frames[100].time_s, 1.0);
    assert_warnings(&session, &["do not agree"]);
}

#[test]
fn the_steps_of_a_clock_depend_on_its_digits() {
    let precision = |times: &[&str]| {
        let mut precision = Precision::default();
        for time in times {
            precision.read(time);
        }
        precision
    };
    // Always four decimals, as PresentMon's console writes them.
    let console = precision(&["0.0000", "16.6667", "60016.6667"]);
    let steps = [0.0, 16.6667, 60_016.7].map(|time| console.step(time));
    assert_eq!(steps, [1e-4; 3]);
    // Always four digits. A single time can have fewer.
    let app = precision(&["0", "0.01667", "9.5", "123.5", "1.235e+04"]);
    let steps = [5.0, 50.0, 500.0, 5000.0, 50_000.0].map(|time| app.step(time));
    assert_eq!(steps, [1e-3, 1e-2, 1e-1, 1.0, 10.0]);
}

#[test]
fn without_a_clock_that_can_be_read_the_present_intervals_are_missing() {
    for (name, first, second) in [
        ("CPUStartQPC", "90000000000", "90000200000"),
        (
            "CPUStartDateTime",
            "2024-7-3 9:05:09.123456700",
            "2024-7-3 9:05:09.143456700",
        ),
        ("Unknown", "?", "?"),
    ] {
        let rows = [
            cpu_row(first, 20.0, 4.0),
            cpu_row(second, 30.0, 12.0),
            cpu_row(second, 20.0, 4.0),
        ];
        let session = import(&cpu_table(rows).replacen("CPUStartTime", name, 1));
        let run = only_run(&session);
        assert!(intervals(run).iter().all(Option::is_none), "{name}");
        // A frame time leads to the next frame.
        assert_eq!(times(run), [0.0, 0.02, 0.05]);
        assert!(!run.extras.contains_key("time_origin_s"));
        let no_clock = match name {
            "Unknown" => "has no time column. The times are the sum of the frame times".to_owned(),
            _ => format!("has no time column in a supported format, only {name}."),
        };
        let expected = [no_clock.as_str(), "rows do not tell them", "only 3"];
        assert_warnings(&session, &expected);
        let fields = &session.metadata["csv"]["fields"];
        assert!(fields.get("present_ms").is_none() && fields.get("time_s").is_none());
    }

    // A table with present intervals keeps them.
    let text = table([row(1.0), row(1.01)]).replacen("TimeInSeconds", "TimeInQPC", 1);
    let session = import(&text);
    assert_eq!(intervals(only_run(&session)), [Some(10.0); 2]);
    assert_warnings(&session, &["only TimeInQPC. The times are", "only 2"]);

    let rows = [cpu_row("?", 20.0, 4.0), cpu_row("?", 20.0, 4.0)];
    let text = cpu_table(rows).replacen("CPUStartTime", "CPUStartQPC", 1);
    let error = failure(&text.replacen(",20,", ",NA,", 1));
    assert!(error.starts_with("Line 3 follows a frame"), "{error}");
}

#[test]
fn presentmon_2_0_has_the_parts_of_a_frame_time() {
    let header = "Application,ProcessID,SwapChainAddress,Runtime,CPUStartTime,CPUBusy,CPUWait";
    let rows = UNEVEN_WORK.map(|(start, frame, busy)| {
        let wait = frame - busy;
        format!("Game.exe,7,0xA1,DXGI,{start:.6},{busy:.6},{wait:.6}")
    });
    let session = import(&format!("{header}\n{}\n", rows.join("\n")));
    let run = only_run(&session);
    assert_eq!(intervals(run), [None, Some(28.0), Some(12.0), Some(28.0)]);
    assert_warnings(&session, &["CPUBusy and CPUWait and are", "only 4"]);
    assert_eq!(session.metadata["csv"]["left_out"], json!([]));
}

#[test]
fn the_frame_time_of_another_program_stays_an_interval() {
    // Its clock is not the start of the CPU work, or it has none and nothing about the CPU.
    let rows = (0..4).map(|i| cpu_row(1.0 + f64::from(i) / 100.0, 10.0, 4.0));
    let timed = cpu_table(rows).replacen("CPUStartTime", "TimeInSeconds", 1);
    let untimed = "Application,ProcessID,SwapChainAddress,FrameTime\n".to_owned()
        + &"Game.exe,7,0xA1,10\n".repeat(4);
    for (text, expected) in [
        (timed, &["only 4"][..]),
        (untimed, &["sum of the present intervals", "only 4"][..]),
    ] {
        let session = import(&text);
        let run = only_run(&session);
        assert_eq!(intervals(run), [Some(10.0); 4]);
        assert_eq!(times(run), [0.0, 0.01, 0.02, 0.03]);
        assert_warnings(&session, expected);
        let columns = &session.metadata["csv"];
        assert_eq!(columns["fields"]["present_ms"], "FrameTime");
    }
}

#[test]
fn a_live_table_without_present_intervals_needs_its_rows_in_order() {
    let record = |text: &str| text.split(',').collect::<StringRecord>();
    let header = record(&CPU_HEADER.replace("CPUStartTime", "CPUStartQPCTime"));
    let parser = RowParser::new(&header).unwrap();
    let mut reader = RowReader::new(&header).unwrap();
    let mut found = Vec::new();
    for (start, frame_ms, busy_ms) in UNEVEN_WORK {
        // Another swap chain between the rows changes nothing.
        for chain in ["0xA1", "0xB2"] {
            let start = format!("{:.4}", 9_000_000.0 + start);
            let row = record(&cpu_row(start, frame_ms, busy_ms).replace("0xA1", chain));
            let (id, runtime, frame) = reader.parse(&row).unwrap();
            // A row alone does not tell the interval, and a frame time is not taken for one.
            let alone = parser.parse(&row).unwrap();
            assert_eq!(alone.2.present_ms, None);
            let present_ms = frame.present_ms;
            let frame = Frame {
                present_ms: None,
                ..frame
            };
            assert_eq!(alone, (id, runtime, frame));
            found.push(present_ms);
        }
    }
    let twice = [None, Some(28.0), Some(12.0), Some(28.0)].map(|ms| [ms; 2]);
    assert_eq!(found, twice.concat());
    assert!(reader.note().unwrap().contains("are approximate"));

    // For all other tables both do the same.
    let header = record(HEADER);
    let parser = RowParser::new(&header).unwrap();
    let mut reader = RowReader::new(&header).unwrap();
    let row = record(&row(12.5));
    assert_eq!(reader.parse(&row).unwrap(), parser.parse(&row).unwrap());
    assert_eq!(reader.note(), None);
}

#[test]
fn a_counter_of_another_frequency_is_left_out() {
    // 2.8 MHz, as on older systems. The table does not say it.
    let rows = (0..6).map(|i| format!("{},{}", row(f64::from(i) / 100.0), 28_000 * i));
    let text = table(rows).replacen("MsUntilDisplayed", "MsUntilDisplayed,QPCTime", 1);
    let session = import(&text);
    let run = only_run(&session);
    assert!(run.frames.iter().all(|frame| frame.qpc_ms.is_none()));
    let columns = &session.metadata["csv"];
    assert_eq!(columns["left_out"], json!(["QPCTime"]));
    assert!(columns["fields"].get("qpc_ms").is_none());
}

#[test]
fn every_stream_of_a_recording_is_a_run() {
    // Three synthetic processes in the PresentMon 1.5 layout.
    let session = import(
        "Application,ProcessID,SwapChainAddress,Runtime,SyncInterval,PresentFlags,AllowsTearing,\
         PresentMode,Dropped,TimeInSeconds,MsBetweenPresents,MsBetweenDisplayChange,\
         MsInPresentAPI,MsUntilRenderComplete,MsUntilDisplayed\n\
         Tiles.exe,101,0xA1,DXGI,0,0,0,Composed: Copy with GPU GDI,0,0.015625,8,8,1,5,16\n\
         Grid.exe,102,0xA2,DXGI,1,0,0,Hardware: Legacy Flip,0,0.012500,8.25,8.25,0.25,1,7\n\
         Grid.exe,102,0xA2,DXGI,1,0,0,Hardware: Legacy Flip,0,0.020875,8.375,8.375,0.2,1,7\n\
         Test Panel.exe,103,0x0,Other,-1,0,0,Composed: Copy with GPU GDI,0,0.15,60,60,0,0.5,15\n",
    );
    let runs: Vec<_> = session
        .runs
        .iter()
        .map(|run| (&*run.id.application, run.id.pid, &*run.runtime, times(run)))
        .collect();
    assert_eq!(
        runs,
        [
            ("Grid.exe", 102, "DXGI", vec![0.0, 0.008375]),
            ("Tiles.exe", 101, "DXGI", vec![0.0]),
            ("Test Panel.exe", 103, "Other", vec![0.0]),
        ]
    );
    assert_eq!(session.title, "Grid.exe");
    assert_eq!(session.runs[0].extras["time_origin_s"], 0.0125);
    assert_eq!(session.runs[1].extras["time_origin_s"], 0.015625);
    assert_eq!(session.runs[2].frames[0].sync_interval, Some(-1));
    // No time in the present call is a measurement.
    assert_eq!(session.runs[2].frames[0].in_present_ms, Some(0.0));
    assert_warnings(
        &session,
        &[
            "Run 1: The recording had 3 streams",
            "Run 1: The number of frames is only 2",
            "Run 2: The number of frames is only 1",
            "Run 3: The number of frames is only 1",
        ],
    );

    // Two instances of a game, one of them with a second swap chain.
    let rows = [
        row(1.0),
        row(1.01).replace(",7,", ",8,"),
        row(1.02).replace("0xA1", "0xB2"),
        row(1.03),
    ];
    let session = import(&table(rows));
    let ids: Vec<_> = session
        .runs
        .iter()
        .map(|run| (run.id.pid, &*run.id.swap_chain, run.frames.len()))
        .collect();
    assert_eq!(ids, [(7, "0xA1", 2), (8, "0xA1", 1), (7, "0xB2", 1)]);
}

#[test]
fn a_note_about_one_run_follows_it_and_names_no_stream() {
    // A chat beside the game. One of its rows is late, and it pauses once.
    let chat = |index: u32| {
        let pause_s = if index > 12 { 250.0 } else { 0.0 };
        let row = row(f64::from(index) / 100.0 + pause_s);
        row.replace("Game.exe,7,0xA1", "Chat.exe,1234,0xC4A7")
    };
    let mut chats: Vec<String> = (0..25).map(chat).collect();
    chats.swap(3, 4);
    let game = (0..30).map(|index| row(f64::from(index) / 100.0));
    let session = import(&table(game.chain(chats)));
    assert_warnings(
        &session,
        &[
            "Run 1: The recording had 2 streams of frames, each a run of its own.",
            "Run 2: Rows that were not in the order of time: 1. The frames were sorted by their \
             presents",
            "Run 2: Time and present intervals do not agree",
        ],
    );
    for note in &session.warnings {
        for private in ["Game", "Chat", "1234", "0x"] {
            assert!(!note.contains(private), "{note}");
        }
    }

    // A copy of one run has its own notes, without a number that would mean another run there.
    let of_the_game = edit::warnings_for_run(&session, 0);
    assert_eq!(of_the_game.len(), 1);
    assert!(of_the_game[0].starts_with("The recording had 2 streams of frames"));
    assert!(of_the_game[0].ends_with("This is the one with the most."));
    let of_the_chat = edit::warnings_for_run(&session, 1);
    assert_eq!(of_the_chat.len(), 2);
    assert!(of_the_chat[0].starts_with("Rows that were not in the order of time: 1."));
    assert!(of_the_chat[1].ends_with("250.2 s with 0.2 s of intervals."));
}

#[test]
fn what_the_rows_of_one_run_have_wrong_is_not_told_with_another() {
    // The chat beside the game has a row below 0, and one with a text where a reading belongs.
    let mut text = "Application,ProcessID,SwapChainAddress,TimeInSeconds,MsBetweenPresents,\
                    GPU0Util(%),CPUUtil(%)"
        .to_owned();
    for index in 0..30 {
        let time_s = f64::from(index) / 100.0;
        text += &format!("\nGame.exe,7,0xA1,{time_s},10,90,50");
        let (interval, load) = match index {
            3 => ("-5", "90"),
            5 => ("10", "Chat.exe 0xC4A7"),
            _ => ("10", "90"),
        };
        if index < 25 {
            text += &format!("\nChat.exe,1234,0xC4A7,{time_s},{interval},{load},50");
        }
    }
    for text in [text.replace('\n', "\r\n"), text] {
        let session = import(&text);
        assert_warnings(
            &session,
            &[
                "Run 1: The recording had 2 streams of frames",
                "Run 2: Rows with a duration below 0: 1, the first in line 9.",
                "Run 2: Readings are missing where the log has no number: GPU0Util(%). Line 13 has \
                 'Chat.exe 0xC4A7'.",
            ],
        );
        let of_the_game = edit::warnings_for_run(&session, 0);
        assert_eq!(of_the_game.len(), 1);
        assert!(of_the_game[0].starts_with("The recording had 2 streams"));
        assert_eq!(edit::warnings_for_run(&session, 1).len(), 2);
    }
}

#[test]
fn a_table_that_cannot_tell_streams_apart_says_so() {
    let session = import("Application,TimeInSeconds,MsBetweenPresents\nGame.exe,1,10\n");
    assert_eq!(only_run(&session).id.pid, 0);
    assert_warnings(
        &session,
        &[
            "no ProcessID column",
            "no SwapChainAddress column",
            "only 1",
        ],
    );
}

#[test]
fn a_display_interval_of_a_shown_frame_can_be_zero() {
    // The first two frames came on screen together at 1.024 s. The third one never did.
    let rows = [
        "Tiles.exe,101,0xA1,DXGI,0,1.000,8,16,24",
        "Tiles.exe,101,0xA1,DXGI,0,1.008,8,0,16",
        "Tiles.exe,101,0xA1,DXGI,1,1.016,0,0,0",
    ];
    let session = import(&table(rows.map(str::to_owned)));
    let frames = &only_run(&session).frames;
    assert_eq!(frames[1].display_ms, Some(0.0));
    assert_eq!(frames[2].display_ms, None);
    assert_eq!(frames[2].until_displayed_ms, None);
    assert_eq!(frames[2].present_ms, None);
}

#[test]
fn a_duration_below_zero_is_missing_and_reported() {
    let rows = [row(1.0), "Game.exe,7,0xA1,DXGI,0,1.01,-5,10,20".to_owned()];
    let session = import(&table(rows));
    let frames = &only_run(&session).frames;
    assert_eq!(frames[1].present_ms, None);
    assert_eq!(frames[1].display_ms, Some(10.0));
    assert_warnings(&session, &["below 0: 1, the first in line 3", "only 2"]);
}

#[test]
fn a_log_full_of_durations_below_zero_names_its_first_line() {
    // Finding a line reads the file from its start. For every one of these rows, that is 2 GB.
    let bad = |i: u32| {
        let time_s = f64::from(i) / 100.0;
        format!("Game.exe,7,0xA1,DXGI,0,{time_s},10,-5,20")
    };
    let rows = [row(0.0)].into_iter().chain((1..10_000).map(bad));
    let session = import(&table(rows));
    let frames = &only_run(&session).frames;
    assert_eq!(frames.len(), 10_000);
    assert!(frames[1..].iter().all(|frame| frame.display_ms.is_none()));
    assert_warnings(&session, &["below 0: 9999, the first in line 3"]);
}

#[test]
fn an_error_names_the_line_and_the_column() {
    for (bad, expected) in [
        (
            "Game.exe,7,0xA1,DXGI,0,1.01,ten,10,20",
            "Line 3: MsBetweenPresents is 'ten', not a number",
        ),
        (
            "Game.exe,7,0xA1,DXGI,0,1.01,inf,10,20",
            "Line 3: MsBetweenPresents is not finite",
        ),
        (
            "Game.exe,7,0xA1,DXGI,0,NA,10,10,20",
            "Line 3: TimeInSeconds is missing",
        ),
        (
            "Game.exe,,0xA1,DXGI,0,1.01,10,10,20",
            "Line 3: ProcessID is missing",
        ),
        (
            "Game.exe,-7,0xA1,DXGI,0,1.01,10,10,20",
            "Line 3: ProcessID is '-7', not a whole number",
        ),
        (
            "Game.exe,7,0xA1,DXGI,yes,1.01,10,10,20",
            "Line 3: Dropped is 'yes', not a whole number",
        ),
        ("Game.exe,7,0xA1,DXGI", "Line 3: the row has 4 of 9 columns"),
        (
            "Game.exe,7,0xA1,DXGI,0,1.01,10,10,20,5",
            "Line 3: the row has 10 columns and the header 9",
        ),
        (HEADER, "Line 3 is a second header"),
        (
            "Game.exe,7,0xA1,DXGI,0,-9,10,10,20",
            "jumps back by 10.0 s at its frame 2",
        ),
    ] {
        let error = failure(&table([row(1.0), bad.to_owned(), row(1.02)]));
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn lines_are_counted_from_the_start_of_the_file() {
    let text = format!("//GameName=Game\n\n{HEADER}\n{}\n\nbroken\n", row(1.0));
    for text in [text.replace('\n', "\r\n"), text] {
        let error = failure(&text);
        assert!(error.starts_with("Line 6: the row has 1 of 9"), "{error}");
    }
}

#[test]
fn a_file_without_a_table_of_frames_is_refused() {
    for (text, expected) in [
        ("", "no table"),
        ("//GameName=Game\n", "no table"),
        (HEADER, "no frames"),
        (
            "Application;ProcessID\nGame.exe;7\n",
            "not a table of frames",
        ),
        ("Application,ProcessID\nGame.exe,7\n", "no present interval"),
        (
            "Application,FrameTime,frametime\nGame.exe,10,10\n",
            "two columns named 'FrameTime'",
        ),
        ("Application\0", "NUL"),
    ] {
        let error = failure(text);
        assert!(error.contains(expected), "{text:?}: {error}");
    }
}

#[test]
fn a_last_line_that_breaks_off_is_left_out() {
    let whole = table((0..30).map(|i| row(f64::from(i) / 100.0)));
    let cut = &whole[..whole.len() - ",10,20\n".len()];
    let session = import(cut);
    assert_eq!(only_run(&session).frames.len(), 29);
    assert_warnings(&session, &["breaks off in line 31"]);

    // With a line break behind it, the line is complete and wrong.
    let error = failure(&format!("{cut}\n"));
    assert!(error.contains("Line 31: the row has 7 of 9"), "{error}");
}

#[test]
fn a_file_can_be_in_utf_16_or_an_old_code_page() {
    let text = String::from_utf8(bytes(PRESENTMON)).unwrap();
    let mut utf_16 = vec![0xFF, 0xFE];
    utf_16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(read(&utf_16[..]).unwrap(), open(PRESENTMON));

    let mut old = b"//Comment=Pr\xFCfung\n".to_vec();
    old.extend(table([row(1.0)]).bytes());
    let session = read(&old[..]).unwrap();
    assert_eq!(session.comment, "Prüfung");
    assert_warnings(&session, &["Windows-1252", "only 1"]);
}

#[test]
fn late_rows_are_put_in_order() {
    let rows = [1.0, 1.01, 1.03, 1.02, 1.04].map(row);
    let session = import(&table(rows));
    assert_eq!(times(only_run(&session)), [0.0, 0.01, 0.02, 0.03, 0.04]);
    assert_warnings(&session, &["not in the order of time: 1", "only 5"]);
    // The only run needs no number.
    assert!(session.warnings[0].starts_with("Rows that were not"));
}

#[test]
fn milliseconds_in_a_column_of_seconds_are_converted() {
    let session = import(&table((0..30).map(|i| row(5000.0 + 10.0 * f64::from(i)))));
    let run = only_run(&session);
    assert_eq!(run.frames[29].time_s, 0.29);
    assert_eq!(run.extras["time_origin_s"], 5.0);
    assert_warnings(&session, &["multiplied by 0.001"]);
}

#[test]
fn a_pause_is_not_taken_for_another_unit() {
    // It makes the recording a thousand times as long as the sum of its intervals.
    let pause = |i: i32| if i > 12 { 250.0 } else { 0.0 };
    let session = import(&table(
        (0..25).map(|i| row(f64::from(i) / 100.0 + pause(i))),
    ));
    assert_eq!(only_run(&session).frames[24].time_s, 250.24);
    assert_warnings(&session, &["do not agree"]);
}

#[test]
fn a_comma_in_the_name_does_not_move_the_columns() {
    let name = "Test 10,000, Tiles.exe";
    let rows = [1.0, 1.01].map(|time_s| row(time_s).replace("Game.exe", name));
    let session = import(&table(rows));
    let run = only_run(&session);
    assert_eq!((run.id.application.as_str(), run.id.pid), (name, 7));
    assert_eq!(times(run), [0.0, 0.01]);

    // The empty cells of a spreadsheet are no part of a name.
    let session = import(&table([row(1.0) + ",,", row(1.01)]));
    assert_eq!(only_run(&session).id.application, "Game.exe");

    // They do not hide its commas either, nor does a last value that is missing.
    let rows = [
        format!("{name},7,0xA1,DXGI,0,1,10,10,20,,,"),
        format!("{name},7,0xA1,DXGI,0,1.01,10,,"),
    ];
    let session = import(&table(rows));
    let run = only_run(&session);
    assert_eq!((run.id.application.as_str(), run.id.pid), (name, 7));
    assert_eq!(times(run), [0.0, 0.01]);
    let shown: Vec<_> = run.frames.iter().map(|f| f.until_displayed_ms).collect();
    assert_eq!(shown, [Some(20.0), None]);
}

#[test]
fn empty_cells_behind_the_last_column_are_no_data() {
    let rows = (0..3).map(|i| row(f64::from(i) / 100.0));
    let capframex = format!("//GameName=Game\n{}", table(rows));
    let ocat = String::from_utf8(bytes(OCAT)).unwrap();
    let mangohud = "os,cpu,kernel,cpuscheduler\n\
                    Test OS,Test CPU A,6.17.1,powersave\n\
                    fps,frametime,cpu_load,elapsed\n\
                    100,10,20,1000000000\n\
                    50,20,21,1020000000\n";
    let silkhz = pacing(&[(16_683, 9_000), (20_100, 0)], 0);
    for text in [&*capframex, &*ocat, mangohud, &*silkhz] {
        let session = import(text);
        for cells in [",", ",,,"] {
            // A spreadsheet fills all lines up to the widest one, the header as well.
            let padded: String = text.lines().map(|l| format!("{l}{cells}\r\n")).collect();
            assert!(import(&padded) == session, "{}", &padded[..40]);
        }
    }
}

#[test]
fn a_value_behind_the_last_column_is_an_error() {
    let name = "Test 10,000, Tiles.exe";
    for (text, expected) in [
        (
            table([row(1.0), row(1.01) + ",,5"]),
            "Line 3: the row has 11 columns and the header 9",
        ),
        (
            table([row(1.0), row(1.01).replace("Game.exe", name) + ",,5"]),
            "Line 3: the row has 11 columns and the header 9",
        ),
        // The header has the column but no name for it.
        (
            format!("{HEADER},\n{},5\n", row(1.0)),
            "Line 2: the row has 10 columns and the header 9",
        ),
        // The line break between two rows is missing. The first one is not the name of a game.
        (
            table([row(1.0), row(1.01) + &row(1.02)]),
            "Line 3: the row has 17 columns and the header 9",
        ),
    ] {
        let error = failure(&text);
        assert!(error.starts_with(expected), "{error}");
    }
}

#[test]
fn a_live_row_keeps_the_recorded_clock() {
    let record = |text: &str| text.split(',').collect::<StringRecord>();
    let parser = RowParser::new(&record(HEADER)).unwrap();
    let (id, runtime, frame) = parser.parse(&record(&row(12.5))).unwrap();
    assert_eq!((&*id.application, id.pid), ("Game.exe", 7));
    assert_eq!((&*id.swap_chain, &*runtime), ("0xA1", "DXGI"));
    assert_eq!((frame.time_s, frame.present_ms), (12.5, Some(10.0)));

    for name in [
        "Application",
        "ProcessID",
        "SwapChainAddress",
        "TimeInSeconds",
        "MsBetweenPresents",
    ] {
        let header = record(&HEADER.replace(name, "Unknown"));
        assert!(RowParser::new(&header).is_err(), "{name}");
    }
}

#[test]
fn a_reading_that_is_no_number_costs_no_frame() {
    let session = import(
        "Application,ProcessID,SwapChainAddress,Resolution,TimeInSeconds,MsBetweenPresents,\
         GPU0Util (%),NV Pwr(W) (API),PCAT Power Total(W)\n\
         Game.exe,7,0xA1,1920x1080,1.00,250,90,290,300\n\
         Game.exe,7,0xA1,1920x1080,1.25,250,error,290,300\n\
         Game.exe,7,0xA1,2560x1440,1.50,250,92,290,300\n",
    );
    let run = only_run(&session);
    assert_eq!(run.frames.len(), 3);
    assert_eq!(run.extras["resolution"], "1920x1080, 2560x1440");
    // What was measured at the card comes before what its driver says.
    let names: Vec<_> = run.sensors.iter().map(|track| &*track.name).collect();
    assert_eq!(names, ["GPU Power (PCAT)", "GPU Core", "GPU Power"]);
    let load: Vec<_> = run.sensors[1].samples.iter().map(|s| s.value).collect();
    assert_eq!(load, [Some(90.0), None, Some(92.0)]);
    assert_warnings(&session, &["Line 3 has 'error'", "only 3"]);
}

#[test]
fn many_columns_without_numbers_make_one_note() {
    let mut text =
        "Application,ProcessID,SwapChainAddress,TimeInSeconds,MsBetweenPresents".to_owned();
    for core in 0..6 {
        text += &format!(",CPUCoreUtil%[ {core}]");
    }
    text = text + "\nGame.exe,7,0xA1,1,10" + &",error".repeat(6);
    let session = import(&text);
    let expected = "CPUCoreUtil%[ 2], CPUCoreUtil%[ 3], 2 more. Line 2 has 'error'.";
    assert_warnings(&session, &[expected, "only 1"]);
}

#[test]
fn rows_around_a_change_and_a_pause_are_kept() {
    let mut readings = Readings::default();
    let time = |i: u32| f64::from(i) / 100.0;
    for i in (0..=35).chain([80, 81]) {
        readings.push(time(i), &[Some(1.0), None], true);
    }
    readings.push(time(82), &[Some(1.0), Some(2.0)], true);
    readings.finish();
    let kept = [0, 10, 20, 30, 35, 80, 81, 82].map(time);
    assert_eq!(readings.times, kept);
    let samples = readings.take(1);
    assert_eq!(samples.len(), 8);
    assert_eq!((samples[6].time_s, samples[6].value), (0.81, None));
    assert_eq!((samples[7].time_s, samples[7].value), (0.82, Some(2.0)));
    let samples = readings.take(0);
    assert!(samples.len() == 8 && samples.iter().all(|s| s.value == Some(1.0)));
}

#[test]
fn notes_of_capframex_above_the_table_become_warnings() {
    let text = format!("//Ignore=true\r\n{}\r\n", current(true));
    let expected = ["only 2", "next to a .json record"];
    assert_warnings(&import(&text), &expected);

    let text = "//GameName=Game\n//CreationDate=30.03.2019\n//IsAggregated=True\n".to_owned()
        + &table((0..20).map(|i| row(f64::from(i) / 100.0)));
    let session = import(&text);
    assert_eq!((&*session.title, &*session.created), ("Game", "30.03.2019"));
    assert_warnings(&session, &["joins several runs"]);
}

/// What `FrameSnapshot::write_csv` of SilkHz writes for intervals and waits in microseconds.
fn pacing(intervals: &[(u32, u32)], lost: u32) -> String {
    let ms = |us: u32| format!("{}.{:03}", us / 1000, us % 1000);
    let mut text = "sample,elapsed_ms,frametime_ms,wait_ms,requested_fps,local_ceiling_fps,\
                    dropped_intervals\r\n"
        .to_owned();
    let mut elapsed = 0;
    for (sample, &(interval, wait)) in (1..).zip(intervals) {
        elapsed += interval;
        let times = [elapsed, interval, wait].map(ms).join(",");
        text.push_str(&format!("{sample},{times},59.94,144,{lost}\r\n"));
    }
    text
}

#[test]
fn silkhz_has_the_wait_of_every_interval() {
    let intervals = [
        (16_683, 9_000),
        (16_683, 9_000),
        (20_100, 0),
        (13_266, 4_500),
    ];
    let text = pacing(&intervals, 0);
    let session = import(&text);
    let run = only_run(&session);
    assert_eq!(run.id, StreamId::default());
    assert_eq!(times(run), [0.0, 0.016683, 0.036783, 0.050049]);
    let presents: Vec<_> = run.frames.iter().map(|frame| frame.present_ms).collect();
    assert_eq!(presents, [16.683, 16.683, 20.1, 13.266].map(Some));

    let [wait] = &run.sensors[..] else {
        panic!("{:?}", run.sensors);
    };
    assert_eq!((&*wait.name, &*wait.unit), ("Pacing Wait", "ms"));
    let waits: Vec<_> = wait.samples.iter().map(|s| s.value).collect();
    assert_eq!(waits, [9.0, 9.0, 0.0, 4.5].map(Some));
    assert_eq!(run.extras["requested_fps"], 59.94);
    assert_eq!(run.extras["local_ceiling_fps"], 144);
    assert_eq!(run.extras["dropped_intervals"], 0);
    assert_warnings(&session, &["releases of the pacing wait", "only 4"]);

    let lossy = import(&pacing(&intervals, 3));
    assert_warnings(&lossy, &["pacing wait", "lost 3 intervals", "only 4"]);

    let mut lines: Vec<&str> = text.lines().collect();
    lines.remove(2);
    let error = failure(&lines.join("\n"));
    assert!(error.starts_with("Interval 2 of the export"), "{error}");
}

#[test]
fn mangohud_has_a_table_for_the_system_first() {
    let session = import(
        "os,cpu,gpu,ram,kernel,driver,cpuscheduler\n\
         Test OS,Test CPU A,Test GPU A,32784344,6.17.1,Test Driver 1.2,powersave\n\
         fps,frametime,cpu_load,gpu_load,elapsed\n\
         100,10,20,90,1000000000\n\
         50,20,21,91,1020000000\n\
         100,10,22,92,1030000000\n",
    );
    assert_eq!(session.cpu, "Test CPU A");
    assert_eq!(session.gpu, "Test GPU A");
    assert_eq!(session.metadata["OS"], "Test OS");
    assert_eq!(session.metadata["SystemRam"], "31.3 GB");
    assert_eq!(session.metadata["BaseDriverVersion"], "Test Driver 1.2");
    let run = only_run(&session);
    assert_eq!(run.id, StreamId::default());
    assert_eq!(times(run), [0.0, 0.02, 0.03]);
    assert_eq!(run.frames[1].present_ms, Some(20.0));
    assert_eq!(run.sensors.len(), 2);
    assert_eq!(run.sensors[0].name, "CPU Total");
    assert_eq!(run.sensors[1].name, "GPU Core");
    assert_eq!(
        run.sensors[1].samples[1],
        Sample {
            time_s: 0.02,
            value: Some(91.)
        }
    );
    assert_warnings(&session, &["MangoHud", "only 3"]);
}

#[test]
fn mango_sensor_units_gaps_and_load_statistics() {
    let session = import(
        "fps,frametime,cpu_load,cpu_power,gpu_load,cpu_temp,gpu_temp,gpu_core_clock,gpu_mem_clock,gpu_vram_used,gpu_power,ram_used,swap_used,process_rss,cpu_mhz,elapsed\n\
        100,10,20,56,96,54,67,2400,10100,7.2,300,12.4,0,2.25,4200,10000000\n\
        100,10,30,57,98,53,66,2400,10100,7.2,,12.5,0,2.3,4250,20000000\n",
    );
    let run = only_run(&session);
    assert_eq!(run.sensors.len(), 13);
    let power = crate::sensors::gpu_power(run).unwrap();
    assert_eq!(power.key, "gpu_power");
    assert_eq!(power.unit, "W");
    assert_eq!(power.samples[1].value, None);
    assert_eq!(run.sensors[7].unit, "GiB");
    assert_eq!(run.sensors[11].samples[0].value, Some(2.25));
    assert_eq!(
        crate::sensors::summarize(&run.sensors[2], None)
            .unwrap()
            .gpu_load_limit_pct,
        Some(50.)
    );
}

#[test]
fn input_width_is_limited_before_allocating_sensor_streams() {
    let log = format!("frametime,{}\n10,1\n", "x,".repeat(MAX_COLUMNS));
    assert!(
        read(log.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("columns")
    );
}

#[test]
fn a_long_frameview_log_is_read() {
    // Nine minutes at 240 FPS. FrameView has a column for each of 64 processors, and this PC has 4.
    let mut text = "Application,ProcessID,SwapChainAddress,TimeInSeconds,MsBetweenPresents,\
                    MsBetweenSimulationStart,GPU0Util(%),CPUUtil(%)"
        .to_owned();
    for core in 0..64 {
        text += &format!(",CPUCoreUtil%[{core:2}]");
    }
    let empty = ",NA".repeat(60);
    for index in 0..125_000_u32 {
        let time_s = f64::from(index) / 240.0;
        // The load changes twice per second.
        let load = 90 + index / 120 % 2;
        text += &format!("\nGame.exe,7,0xA1,{time_s:.6},4.167,4.1,{load},50,10,20,30,40{empty}");
    }
    let session = import(&text);
    let run = only_run(&session);
    assert_eq!(run.frames.len(), 125_000);
    assert_eq!(run.sensors.len(), 7);
    let load = &run.sensors[0].samples;
    assert!((5_200..7_500).contains(&load.len()), "{}", load.len());
    assert_warnings(&session, &[]);
}

#[test]
fn only_columns_with_a_reading_count() {
    let mut readings = Readings::default();
    for index in 0..1000_u32 {
        let late = (index >= 900).then_some(1.0);
        readings.push(
            f64::from(index),
            &[Some(f64::from(index)), None, late],
            true,
        );
    }
    readings.finish();
    assert_eq!(readings.cells(), 2 * 1000);
    let late = readings.take(2);
    assert_eq!(late.len(), 1000);
    assert_eq!((late[899].value, late[900].value), (None, Some(1.0)));
    assert!(readings.take(1).is_empty());
}

#[test]
fn a_freeze_that_is_in_no_interval_is_told() {
    // One minute at 50 FPS. PresentMon forgot the swap chain while the game loaded, and counted the
    // first present after that from nothing.
    let recording = |frozen_s: [f64; 2]| {
        let frozen_s = move |index: u32| match index {
            0..1000 => 0.0,
            1000..2000 => frozen_s[0],
            _ => frozen_s[0] + frozen_s[1],
        };
        let row = move |index: u32| {
            let time_s = f64::from(index) / 50.0 + frozen_s(index);
            format!("Game.exe,7,0xA1,DXGI,0,{time_s:.6},20,20,20")
        };
        import(&table((0..3000).map(row)))
    };
    assert_warnings(&recording([0.0, 0.0]), &[]);
    // A few lost rows.
    assert_warnings(&recording([0.15, 0.0]), &[]);
    assert_warnings(
        &recording([5.0, 0.0]),
        &[
            "do not agree, as after a long pause or with missing rows: no interval covers the 5.0 s \
           after 20.0 s. The results leave them out.",
        ],
    );
    assert_warnings(
        &recording([1.0, 4.0]),
        &["no interval covers 5.0 s in 2 places, the longest with 4.0 s after 41.0 s."],
    );
    // A frame that took as long is no hole.
    let mut rows: Vec<String> = (0..1000).map(|i| row(f64::from(i) / 100.0)).collect();
    rows.push("Game.exe,7,0xA1,DXGI,0,14.99,5000,10,20".to_owned());
    rows.extend((1..1000).map(|i| row(14.99 + f64::from(i) / 100.0)));
    assert_warnings(&import(&table(rows)), &[]);
}

#[test]
fn the_resolutions_of_a_run_are_told_up_to_a_number() {
    let row = |index: u32| {
        let (time_s, resolution) = (f64::from(index) / 100.0, index % 40);
        format!("Game.exe,7,0xA1,{resolution}x{resolution},{time_s},10\n")
    };
    let header =
        "Application,ProcessID,SwapChainAddress,Resolution,TimeInSeconds,MsBetweenPresents\n";
    let told = |rows: u32| {
        let session = import(&(header.to_owned() + &(0..rows).map(row).collect::<String>()));
        session.runs[0].extras["resolution"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let most: Vec<String> = (0..16).map(|index| format!("{index}x{index}")).collect();
    assert_eq!(told(16), most.join(", "));
    assert_eq!(told(100), most.join(", ") + " and more");
}

#[test]
fn lines_above_a_table_are_read_up_to_a_number() {
    let lines: String = (0..2000)
        .map(|index| format!("//Detail {index}=1\n"))
        .collect();
    let session = import(&(lines + &table([row(1.0)])));
    assert_eq!(only_run(&session).frames.len(), 1);
    let details = session.metadata.keys();
    assert_eq!(
        details.filter(|name| name.starts_with("Detail")).count(),
        1000
    );
}
