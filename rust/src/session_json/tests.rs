use super::*;
use crate::edit::{self, SOURCES};
use crate::model::{Frame, Run, Sample, SensorTrack, Window};
use serde_json::{Value, json};

/// A capture of CapFrameX 1.9.3 with frame generation. Every object also has a member that version
/// does not know.
const CURRENT: &str = r#"{"Hash":"5E1F","Info":{"AppVersion":"1.9.3.3",
"Id":"8f9f8c95-f1c1-4a38-90b4-61c74a40df35","Processor":"Ryzen 7 9800X3D","GameName":"Harbor",
"ProcessName":"Harbor.exe","CreationDate":"2026-12-30T01:43:12.1234567Z","Motherboard":null,
"OS":"Windows 11","GPUDriverVersion":"","GPU":"GeForce RTX 4090","Comment":"first try",
"ApiInfo":"D3D12","Future":7},"Runs":[{"Hash":"A1","PresentMonRuntime":"unknown","CaptureData":{
"TimeInSeconds":[0.0,0.01,0.0101,0.02],"MsBetweenPresents":[9.8,9.9,0.1,9.9],
"MsInPresentAPI":[0.2,0.0,0.1,0.2],"MsBetweenDisplayChange":[10.0,5.0,5.0,0.0],
"MsUntilRenderComplete":[0.0,0.0,0.0,0.0],"MsUntilDisplayed":[12.0,12.5,17.5,0.0],
"QPCTime":[0.0,0.0,0.0,0.0],"PresentMode":[3,3,3,0],"AllowsTearing":[0,0,0,1],
"SyncInterval":[0,0,0,1],"Dropped":[false,false,false,true],
"FrameType":["Application","AMD FSR-FG","Application",null],"PcLatency":["NaN",31.5,31.0,"NaN"],
"AnimationError":["NaN",0.0,-0.4,0.2],"GpuActive":[7.5,0.0,7.25,7.0],"CpuActive":[0.0,0.0,0.0,0.0],
"LayerIndex":[-1,1,1,0],"MsFuture":[1,2,3,4]},"SensorData":null,"SensorData2":{
"MeasureTime":{"Name":"MeasureTime","Type":"Time","StableIdentifier":null,"Values":[-0.031,0.219]},
"BetweenMeasureTime":{"Name":"BetweenMeasureTime","Type":"Time","StableIdentifier":null,
"Values":[-0.031,0.25]},"/gpu-nvidia/0/power/0":{"Name":"GPU Power","Type":"Power",
"StableIdentifier":"GeForce RTX 4090/power/GPU Power","Values":["NaN",350.5]},
"/amdcpu/0/load/0":{"Name":"CPU Total","Type":"Load","StableIdentifier":null,
"Values":[33.5,34.0]}},"RTSSFrameTimes":null,"PmdGpuPower":null,"PmdCpuPower":null,
"PmdSystemPower":null,"SampleTime":0,"Future":[1]}],"Cloud":true}"#;

type Readings<'a> = &'a [(f64, Option<f64>)];

fn parse(record: &Value) -> Session {
    read(record.to_string().as_bytes()).unwrap()
}

/// Reads a record of CapFrameX with this run.
fn read_run(run: Value) -> (Run, Vec<String>) {
    let mut session = parse(&json!({ "Runs": [run] }));
    (session.runs.remove(0), session.warnings)
}

fn written(session: &Session) -> Value {
    let mut record = Vec::new();
    write(&mut record, session).unwrap();
    serde_json::from_slice(&record).unwrap()
}

/// Not by way of a [`Value`], which sorts the sensors.
fn reopened(session: &Session) -> Session {
    let mut record = Vec::new();
    write(&mut record, session).unwrap();
    read(record.as_slice()).unwrap()
}

fn track([key, name, kind, unit]: [&str; 4], readings: Readings) -> SensorTrack {
    let samples = readings.iter();
    SensorTrack {
        key: key.into(),
        name: name.into(),
        kind: kind.into(),
        unit: unit.into(),
        samples: samples
            .map(|&(time_s, value)| Sample { time_s, value })
            .collect(),
    }
}

/// One frame per time, 10 ms apart as far as they know.
fn frames(times: &[f64]) -> Vec<Frame> {
    let frame = |time_s: &f64| Frame {
        time_s: *time_s,
        present_ms: Some(10.0),
        ..Frame::default()
    };
    times.iter().map(frame).collect()
}

fn entries(value: Value) -> Metadata {
    serde_json::from_value(value).unwrap()
}

#[test]
fn a_recent_record_keeps_every_value_and_every_gap() {
    let session = read(format!("\u{FEFF}{CURRENT}").as_bytes()).unwrap();

    assert_eq!(session.title, "Harbor");
    assert_eq!(session.comment, "first try");
    assert_eq!(session.created, "2026-12-30T01:43:12.1234567Z");
    assert_eq!(session.cpu, "Ryzen 7 9800X3D");
    assert_eq!(session.gpu, "GeForce RTX 4090");
    let metadata = json!({
        "AppVersion": "1.9.3.3", "Id": "8f9f8c95-f1c1-4a38-90b4-61c74a40df35", "Hash": "5E1F",
        "OS": "Windows 11", "ApiInfo": "D3D12", "Future": 7, "Root": { "Cloud": true },
    });
    assert_eq!(session.metadata, entries(metadata));
    let note = "1 of 4 frames have a GPU busy time of 0. CapFrameX also stores a missing one as 0";
    assert_eq!(session.warnings, [note]);

    let run = &session.runs[0];
    assert_eq!(run.id.application, "Harbor.exe");
    assert_eq!((run.id.pid, run.id.swap_chain.as_str()), (0, ""));
    assert_eq!(run.runtime, "");
    let shown = Frame {
        dropped: Some(false),
        frame_type: Some("Application".into()),
        present_mode: Some("Hardware: Independent Flip".into()),
        sync_interval: Some(0),
        tearing: Some(false),
        ..Frame::default()
    };
    let expected = [
        Frame {
            present_ms: Some(9.8),
            display_ms: Some(10.0),
            gpu_busy_ms: Some(7.5),
            in_present_ms: Some(0.2),
            until_displayed_ms: Some(12.0),
            ..shown.clone()
        },
        Frame {
            time_s: 0.01,
            present_ms: Some(9.9),
            display_ms: Some(5.0),
            gpu_busy_ms: Some(0.0),
            latency_ms: Some(31.5),
            animation_ms: Some(0.0),
            in_present_ms: Some(0.0),
            until_displayed_ms: Some(12.5),
            frame_type: Some("AMD FSR-FG".into()),
            layer: Some(1),
            ..shown.clone()
        },
        Frame {
            time_s: 0.0101,
            present_ms: Some(0.1),
            display_ms: Some(5.0),
            gpu_busy_ms: Some(7.25),
            latency_ms: Some(31.0),
            animation_ms: Some(-0.4),
            in_present_ms: Some(0.1),
            until_displayed_ms: Some(17.5),
            layer: Some(1),
            ..shown
        },
        Frame {
            time_s: 0.02,
            present_ms: Some(9.9),
            gpu_busy_ms: Some(7.0),
            animation_ms: Some(0.2),
            in_present_ms: Some(0.2),
            dropped: Some(true),
            sync_interval: Some(1),
            tearing: Some(true),
            layer: Some(0),
            ..Frame::default()
        },
    ];
    assert_eq!(run.frames, expected);

    // In the order of the file, by which CapFrameX chooses between sensors of one name.
    let power = ["/gpu-nvidia/0/power/0", "GPU Power", "Power", "W"];
    let load = ["/amdcpu/0/load/0", "CPU Total", "Load", "%"];
    let expected = [
        track(power, &[(-0.031, None), (0.219, Some(350.5))]),
        track(load, &[(-0.031, Some(33.5)), (0.219, Some(34.0))]),
    ];
    assert_eq!(run.sensors, expected);
    let stable = "GeForce RTX 4090/power/GPU Power";
    let extras = json!({
        "Hash": "A1", "Future": [1], "CaptureData": { "MsFuture": [1, 2, 3, 4] },
        "SensorData2": { "/gpu-nvidia/0/power/0": { "StableIdentifier": stable } },
    });
    assert_eq!(run.extras, entries(extras));
}

#[test]
fn names_match_in_any_casing() {
    // As the web API of CapFrameX writes them.
    let session = parse(&json!({
        "hash": "5E1F",
        "Info": { "gameName": "Harbor", "hags": "Enabled", "os": "Windows 11", "gpu": "RTX" },
        "Runs": [{
            "presentMonRuntime": "DXGI",
            "CaptureData": { "timeInSeconds": [0.0], "msBetweenPresents": [10.0], "gpuActive": [5.0] },
            "SensorData2": {
                "MeasureTime": { "name": "MeasureTime", "type": "Time", "values": [0.5] },
                "/gpu/0": { "name": "GPU Core", "type": "Clock", "values": [2850.0] },
            },
        }],
    }));

    assert_eq!(
        (session.title.as_str(), session.gpu.as_str()),
        ("Harbor", "RTX")
    );
    let metadata = json!({ "Hash": "5E1F", "HAGS": "Enabled", "OS": "Windows 11" });
    assert_eq!(session.metadata, entries(metadata));
    let run = &session.runs[0];
    assert_eq!(run.runtime, "DXGI");
    assert_eq!(run.frames[0].present_ms, Some(10.0));
    assert_eq!(run.frames[0].gpu_busy_ms, Some(5.0));
    let clock = ["/gpu/0", "GPU Core", "Clock", "MHz"];
    assert_eq!(run.sensors, [track(clock, &[(0.5, Some(2850.0))])]);
}

#[test]
fn a_record_of_2020_has_its_sensors_in_the_old_block() {
    let (run, notes) = read_run(json!({
        "IsVR": false,
        "CaptureData": {
            "TimeInSeconds": [0.0, 0.0166],
            "MsBetweenPresents": [16.6, 16.6],
            "Dropped": [false, true],
            "PresentFlags": [0, 512],
        },
        "SensorData": {
            "MeasureTime": [0.25, 0.5],
            "BetweenMeasureTimes": [0.25, 0.25],
            "CpuUsage": [30, 40],
            "GpuPowerLimit": [true, false],
            "GpuTBPSim": [220, 230],
            "IsInGpuLimit": [false, true],
            "CpuTemp": [],
        },
    }));

    let expected = [
        track(
            ["CpuLoad", "CPU Total", "Load", "%"],
            &[(0.25, Some(30.0)), (0.5, Some(40.0))],
        ),
        track(
            ["GpuTBPSim", "GPU TBP Sim", "Power", "W"],
            &[(0.25, Some(220.0)), (0.5, Some(230.0))],
        ),
        track(
            ["GPUPowerLimit", "GPU Power Limit", "Factor", ""],
            &[(0.25, Some(1.0)), (0.5, Some(0.0))],
        ),
    ];
    assert_eq!(run.sensors, expected);
    assert_eq!(run.frames[1].dropped, Some(true));
    // There were no such arrays yet.
    assert_eq!(
        (run.frames[1].tearing, run.frames[1].gpu_busy_ms),
        (None, None)
    );
    let extras = json!({
        "IsVR": false,
        "CaptureData": { "PresentFlags": [0, 512] },
        "SensorData": { "IsInGpuLimit": [false, true] },
    });
    assert_eq!(run.extras, entries(extras));
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn zeros_alone_are_a_column_nobody_recorded() {
    let (run, notes) = read_run(json!({ "CaptureData": {
        "TimeInSeconds": [0.0, 0.01],
        "MsBetweenPresents": [10.0, 10.0],
        "MsInPresentAPI": [0.0, 0.0],
        "MsBetweenDisplayChange": [0.0, 0.0],
        "QPCTime": [0.0, 0.0],
        "PresentMode": [0, 0],
        "AllowsTearing": [0, 0],
        "SyncInterval": [0, 0],
        "PcLatency": [0.0, 30.0],
        "GpuActive": [0.0, 0.0],
        "LayerIndex": [],
    } }));

    let mut expected = frames(&[0.0, 0.01]);
    // Until January 2025 CapFrameX stored a missing latency as 0.
    expected[1].latency_ms = Some(30.0);
    assert_eq!(run.frames, expected);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn arrays_of_other_lengths_leave_gaps_and_a_note() {
    let (run, notes) = read_run(json!({ "CaptureData": {
        "TimeInSeconds": [0.0, 0.01, 0.02],
        "MsBetweenPresents": [10.0, 10.0, 10.0, 10.0],
        "FrameType": ["Application"],
        "GpuActive": [],
        "CpuActive": null,
    } }));

    let mut expected = frames(&[0.0, 0.01, 0.02]);
    expected[0].frame_type = Some("Application".into());
    assert_eq!(run.frames, expected);
    let note = "The run has 3 frames, but arrays of other lengths: MsBetweenPresents (4), \
                FrameType (1). Missing values stay empty, surplus ones are left out";
    assert_eq!(notes, [note]);
}

#[test]
fn without_usable_times_the_intervals_are_summed_up() {
    for times in [json!([]), json!(["NaN", 0.25, 0.25, 0.75])] {
        let (run, notes) = read_run(json!({ "CaptureData": {
            "TimeInSeconds": times,
            "MsBetweenPresents": [1000.0, 250.0, "NaN", 500.0],
        } }));

        let times: Vec<f64> = run.frames.iter().map(|frame| frame.time_s).collect();
        assert_eq!(times, [0.0, 0.25, 0.25, 0.75]);
        assert_eq!(run.frames[2].present_ms, None);
        assert_eq!(notes.len(), 1, "{notes:?}");
    }
}

#[test]
fn every_run_of_an_aggregate_gets_its_own_clock_back() {
    let run = |frames: [f64; 2], measured: Value, gaps: Value| {
        json!({
            "CaptureData": { "TimeInSeconds": frames, "MsBetweenPresents": [10.0, 10.0] },
            "SensorData2": {
                "MeasureTime": { "Name": "MeasureTime", "Type": "Time", "Values": measured },
                "BetweenMeasureTime": { "Name": "BetweenMeasureTime", "Type": "Time", "Values": gaps },
                "/cpu/0": { "Name": "CPU Package", "Type": "Power", "Values": [80.0, 90.0] },
            },
        })
    };
    let session = parse(&json!({ "Runs": [
        run([0.0, 0.01], json!([0.1, 0.35]), json!([0.1, 0.25])),
        // CapFrameX adds the sensor intervals to the last measurement and not to the last frame.
        run([0.02, 0.03], json!([0.45, 0.7]), json!([0.1, 0.25])),
        // Another program may have moved the sensors along with the frames.
        run([0.04, 0.05], json!([0.14, 0.39]), json!([0.1, 0.25])),
    ] }));

    let power = ["/cpu/0", "CPU Package", "Power", "W"];
    for run in &session.runs {
        assert_eq!(run.frames, frames(&[0.0, 0.01]));
        assert_eq!(
            run.sensors,
            [track(power, &[(0.1, Some(80.0)), (0.35, Some(90.0))])]
        );
    }
    assert!(session.warnings.is_empty(), "{:?}", session.warnings);
}

#[test]
fn counter_times_become_milliseconds_if_their_unit_is_certain() {
    let read = |times: Value| {
        read_run(json!({ "CaptureData": {
            "TimeInSeconds": [0.0, 0.01, 0.02],
            "MsBetweenPresents": [0.0, 10.0, 10.0],
            "QPCTime": times,
        } }))
    };
    let times =
        |run: &Run| -> Vec<Option<f64>> { run.frames.iter().map(|frame| frame.qpc_ms).collect() };

    let (run, notes) = read(json!([1_000_000.0, 1_100_000.0, 1_200_000.0]));
    assert_eq!(times(&run), [Some(100.0), Some(110.0), Some(120.0)]);
    assert!(run.extras.is_empty() && notes.is_empty());

    // An older processor with a counter of 3.58 MHz.
    let stored = json!([1_000_000.0, 1_035_795.0, 1_071_590.0]);
    let (run, notes) = read(stored.clone());
    assert_eq!(times(&run), [None; 3]);
    assert_eq!(run.extras["CaptureData"]["QPCTime"], stored);
    assert_eq!(notes.len(), 1, "{notes:?}");

    let session = Session {
        runs: vec![run],
        ..Session::default()
    };
    let record = written(&session);
    assert_eq!(record["Runs"][0]["CaptureData"]["QPCTime"], stored);
    assert_eq!(parse(&record), session);
}

#[test]
fn power_and_rtss_series_keep_their_own_rate() {
    let mut run = json!({
        "CaptureData": { "TimeInSeconds": [0.0, 0.01], "MsBetweenPresents": [10.0, 10.0] },
        "PmdGpuPower": [300.5, "NaN", 310.0],
        "PmdSystemPower": [500.0, 510.0, 520.0],
        "RTSSFrameTimes": [16.5, 16.25],
        "SampleTime": 10,
    });
    let (read, notes) = read_run(run.clone());

    let gpu = [PMD_GPU_POWER, "PMD GPU power", "Power", "W"];
    let system = [PMD_SYSTEM_POWER, "PMD system power", "Power", "W"];
    let expected = [
        track(
            gpu,
            &[(0.0, Some(300.5)), (0.01, None), (0.02, Some(310.0))],
        ),
        track(
            system,
            &[(0.0, Some(500.0)), (0.01, Some(510.0)), (0.02, Some(520.0))],
        ),
    ];
    assert_eq!(read.sensors, expected);
    assert_eq!(
        read.extras,
        entries(json!({ RTSS_FRAME_TIMES: [16.5, 16.25] }))
    );
    assert_eq!(notes.len(), 1, "{notes:?}");

    let session = Session {
        runs: vec![read],
        ..Session::default()
    };
    let record = written(&session);
    for name in [
        "PmdGpuPower",
        "PmdCpuPower",
        "PmdSystemPower",
        "SampleTime",
        "RTSSFrameTimes",
    ] {
        assert_eq!(record["Runs"][0][name], run[name], "{name}");
    }

    // Without a sample time nobody knows when the power was measured.
    run["SampleTime"] = json!(0);
    let (read, notes) = read_run(run.clone());
    assert!(read.sensors.is_empty());
    assert_eq!(read.extras["PmdGpuPower"], run["PmdGpuPower"]);
    assert_eq!(notes.len(), 3, "{notes:?}");
}

#[test]
fn sensors_without_measure_times_are_kept_aside() {
    let sensor = json!({ "Name": "GPU Core", "Type": "Load", "Values": [97.0, "NaN"] });
    let (run, notes) = read_run(json!({
        "CaptureData": { "TimeInSeconds": [0.0], "MsBetweenPresents": [10.0] },
        "SensorData2": { "/gpu/0": sensor },
    }));

    assert!(run.sensors.is_empty());
    assert_eq!(run.extras["SensorData2"]["/gpu/0"], sensor);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let session = Session {
        runs: vec![run],
        ..Session::default()
    };
    let record = written(&session);
    assert_eq!(record["Runs"][0]["SensorData2"]["/gpu/0"], sensor);
    assert_eq!(parse(&record), session);
}

/// A session with what the format has no place for: gaps and zeros side by side, clocks that do not
/// start with the first frame, streams, units, sensors with times of their own and taken names.
fn session() -> Session {
    let presents = [(0.002, None), (0.0125, Some(10.5)), (0.0231, Some(10.6))];
    let counter = [1_005.123_4, 1_015.623_4, 1_026.223_4];
    let presents = presents.into_iter().zip(counter);
    let native = Run {
        id: StreamId {
            application: "Harbor.exe".into(),
            pid: 4711,
            swap_chain: "0x1F".into(),
        },
        runtime: "DXGI".into(),
        frames: presents
            .map(|((time_s, present_ms), qpc_ms)| Frame {
                time_s,
                present_ms,
                qpc_ms: Some(qpc_ms),
                sync_interval: Some(0),
                ..Frame::default()
            })
            .collect(),
        ..Run::default()
    };

    let imported = Run {
        id: StreamId {
            application: "Other.exe".into(),
            ..StreamId::default()
        },
        frames: vec![
            Frame {
                present_ms: Some(10.0),
                display_ms: Some(0.0),
                gpu_busy_ms: Some(0.0),
                animation_ms: Some(0.0),
                in_present_ms: Some(0.0),
                until_displayed_ms: Some(0.0),
                dropped: Some(true),
                frame_type: Some("Application".into()),
                present_mode: Some("Composed: Future".into()),
                sync_interval: Some(-1),
                tearing: Some(false),
                ..Frame::default()
            },
            Frame {
                time_s: 0.0101,
                display_ms: Some(12.25),
                gpu_busy_ms: Some(7.5),
                latency_ms: Some(30.5),
                animation_ms: Some(-0.25),
                render_complete_ms: Some(3.5),
                layer: Some(0),
                ..Frame::default()
            },
            Frame {
                time_s: 0.0202,
                present_ms: Some(10.1),
                latency_ms: Some(0.0),
                in_present_ms: Some(0.125),
                until_displayed_ms: Some(11.0),
                render_complete_ms: Some(0.0),
                dropped: Some(false),
                frame_type: Some("AMD FSR-FG".into()),
                present_mode: Some("Hardware: Independent Flip".into()),
                sync_interval: Some(1),
                tearing: Some(true),
                layer: Some(2),
                ..Frame::default()
            },
        ],
        sensors: vec![
            track(
                ["/gpu/0/power/0", "GPU Power", "Power", "W"],
                &[(-0.25, Some(250.0)), (0.0, None), (0.25, Some(251.5))],
            ),
            track(
                ["/gpu/0/load/0", "GPU Core", "Load", "%"],
                &[(-0.25, None), (0.0, Some(97.0)), (0.25, Some(98.0))],
            ),
            // A log with two readings of one instant.
            track(
                ["GPU Power [W]", "GPU Power (log)", "Power", "W"],
                &[(0.0101, Some(240.0)), (0.0101, Some(241.0)), (0.02, None)],
            ),
            track(["fps", "Overlay", "", "fps"], &[(0.25, Some(99.5))]),
            track(["/cpu/0/load/0", "CPU Total", "Load", "%"], &[]),
            // A cut left it between two values of the grid.
            track(
                [PMD_GPU_POWER, "PMD GPU power", "Power", "W"],
                &[
                    (-0.0005, Some(300.0)),
                    (0.0005, None),
                    (0.0015, Some(301.0)),
                ],
            ),
        ],
        extras: entries(json!({
            "time_origin_s": 12.5,
            "Hash": "OLD",
            "$kind": 1,
            "sampletime": "taken",
            "CaptureData": { "PresentFlags": [0, 512, 0] },
            "SensorData2": { "/gpu/0/power/0": { "StableIdentifier": "RTX/power/GPU Power" } },
            "RTSSFrameTimes": [16.5, 16.25],
        })),
        ..Run::default()
    };

    let empty = Run {
        frames: vec![Frame::default()],
        ..Run::default()
    };
    Session {
        title: "Harbor".into(),
        comment: "\"quoted\"\nand {[".into(),
        created: "2026-12-30T01:43:12.123456789+01:00".into(),
        cpu: "Ryzen 7 9800X3D".into(),
        gpu: "GeForce RTX 4090".into(),
        runs: vec![native, imported, empty],
        metadata: entries(json!({
            "OS": "Windows 11",
            "HAGS": true,
            "Gpu": "taken",
            "AppVersion": "1.9.3.3",
            "Id": "of the import",
            "Hash": "OLD",
            "$ref": "x",
            "capture": { "pid": 4711 },
            "Root": { "Cloud": true },
        })),
        warnings: vec!["Windows lost 3 trace events".into()],
    }
}

#[test]
fn concurrent_streams_do_not_become_a_legacy_aggregate() {
    let stream = |app: &str, count: usize, ms: f64| Run {
        id: StreamId {
            application: app.into(),
            ..Default::default()
        },
        frames: (0..count)
            .map(|n| Frame {
                time_s: n as f64 * ms / 1000.,
                present_ms: Some(ms),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut data = Session {
        runs: vec![
            stream("Compositor.exe", 5, 20.),
            stream("Game.exe", 10, 10.),
        ],
        metadata: entries(json!({"capture": {"source": "PresentMon", "pid": 7}})),
        ..Default::default()
    };
    let json = written(&data);
    assert_eq!(json["Info"]["ProcessName"], "Game.exe");
    assert_eq!(json["Runs"].as_array().unwrap().len(), 1);
    assert_eq!(
        json["Runs"][0]["CaptureData"]["TimeInSeconds"]
            .as_array()
            .unwrap()
            .len(),
        10
    );
    assert_eq!(json["NativeStreams"].as_array().unwrap().len(), 1);
    // Earlier versions wrote a single place as a number, and still read it.
    assert_eq!(json[NATIVE]["primary_stream"], json!(1));
    assert_eq!(reopened(&data), data);
    data.metadata.insert(SOURCES.into(), json!([]));
    let group = written(&data);
    assert_eq!(group["Runs"].as_array().unwrap().len(), 2);
    assert!(group.get("NativeStreams").is_none());
    assert_eq!(reopened(&data), data);
}

/// A stream with this many frames per second. Binary numbers and whole nanoseconds both hold the
/// times of 64 or 128 exactly, so neither a cut nor the place in a record changes them.
fn stream(application: &str, rate: u32, count: u32) -> Run {
    let frame = |number: u32| Frame {
        time_s: f64::from(number) / f64::from(rate),
        present_ms: Some(1000.0 / f64::from(rate)),
        ..Frame::default()
    };
    Run {
        id: StreamId {
            application: application.into(),
            ..StreamId::default()
        },
        frames: (0..count).map(frame).collect(),
        ..Run::default()
    }
}

/// Streams that one capture recorded side by side.
fn capture(created: &str, runs: Vec<Run>) -> Session {
    Session {
        title: "Harbor".into(),
        created: created.into(),
        runs,
        metadata: entries(json!({ "capture": { "source": "PresentMon", "pid": 4711 } })),
        ..Session::default()
    }
}

/// Two captures of a game and the compositor, which are not in the same order.
fn captures() -> [Session; 2] {
    let first = vec![stream("Harbor.exe", 64, 50), stream("dwm.exe", 64, 30)];
    let second = vec![stream("dwm.exe", 64, 31), stream("Harbor.exe", 64, 52)];
    [
        capture("2026-12-30T10:00:00Z", first),
        capture("2026-12-30T11:00:00Z", second),
    ]
}

/// What `rustcapx-cli trim --remove` leaves of a session.
fn without(session: &Session, start_s: f64, end_s: f64) -> Session {
    let (mut runs, mut original) = (Vec::new(), Vec::new());
    for (index, run) in session.runs.iter().enumerate() {
        let parts = edit::exclude(run, Window { start_s, end_s }).unwrap();
        original.extend(std::iter::repeat_n(index, parts.len()));
        runs.extend(parts);
    }
    let mut rest = session.clone();
    edit::project(&mut rest, &original);
    rest.runs = runs;
    rest
}

/// The number of frames of each run in a member of a record.
fn lengths(record: &Value, member: &str) -> Vec<usize> {
    let runs = record[member].as_array().into_iter().flatten();
    let length = |run: &Value| run["CaptureData"]["Dropped"].as_array().unwrap().len();
    runs.map(length).collect()
}

#[test]
fn a_cut_leaves_all_parts_of_the_main_stream_in_the_record() {
    // The compositor ended before the cut. Its one part is the longest, but the game has more
    // frames.
    let runs = vec![stream("dwm.exe", 128, 77), stream("Harbor.exe", 64, 80)];
    let mut cut = without(&capture("2026-12-30T10:00:00Z", runs), 0.625, 0.640625);
    assert_eq!(legacy_runs(&cut), [1, 2]);
    assert_eq!(parallel_primary(&cut), Some(1));

    let record = written(&cut);
    check(&record);
    assert_eq!(lengths(&record, "Runs"), [40, 38]);
    assert_eq!(lengths(&record, STREAMS), [77]);
    assert_eq!(record["Info"]["ProcessName"], "Harbor.exe");
    // The second part follows the first one.
    let times = &record["Runs"][1]["CaptureData"]["TimeInSeconds"];
    assert_eq!(times[0], json!(0.625));
    assert_eq!(reopened(&cut), cut);

    // Whoever only wants to know whether streams ran side by side need not pass their frames.
    for run in &mut cut.runs {
        run.frames.clear();
    }
    assert_eq!(parallel_primary(&cut), Some(0));
}

#[test]
fn a_merge_has_one_stream_of_every_source_in_the_record() {
    let [mut first, mut second] = captures();
    for frame in &mut first.runs[1].frames {
        frame.gpu_busy_ms = Some(2.5);
    }
    let both = edit::combine(&[&first, &second], "Both").unwrap();
    assert_eq!(legacy_runs(&both), [0, 3]);
    let groups = [Some(0), Some(0), Some(1), Some(1)];
    assert_eq!(parallel_groups(&both), groups);
    assert_eq!(parallel_primary(&both), None);

    let record = written(&both);
    check(&record);
    assert_eq!(lengths(&record, "Runs"), [50, 52]);
    assert_eq!(lengths(&record, STREAMS), [30, 31]);
    assert_eq!(record["Info"]["ProcessName"], "Harbor.exe");
    // Only the compositor has a busy time, so the game does not look as if it lacked one.
    let busy = |member: &str| record[member][0]["CaptureData"]["GpuActive"][0].clone();
    assert_eq!((busy("Runs"), busy(STREAMS)), (json!(0.0), json!(2.5)));
    let opened = reopened(&both);
    assert_eq!(opened, both);
    assert_eq!(written(&opened), record);

    // Two CSV files from the same second say the same about themselves.
    second.created = first.created.clone();
    let both = edit::combine(&[&first, &second], "Both").unwrap();
    assert_eq!(legacy_runs(&both), [0, 3]);
    let twice = edit::combine(&[&first, &first], "Twice").unwrap();
    assert_eq!(legacy_runs(&twice), [0, 2]);
}

#[test]
fn runs_chosen_one_by_one_still_belong_to_their_recordings() {
    let [first, second] = captures();
    let merged = |chosen: &[(&Session, usize)]| edit::combine_selected(chosen, "Chosen").unwrap();
    let all = merged(&[(&first, 0), (&second, 0), (&first, 1), (&second, 1)]);
    let groups = [Some(0), Some(1), Some(0), Some(1)];
    assert_eq!(parallel_groups(&all), groups);
    assert_eq!(legacy_runs(&all), [0, 3]);
    assert_eq!(reopened(&all), all);
    // One stream of each capture ran beside nothing in this merge.
    assert_eq!(legacy_runs(&merged(&[(&first, 1), (&second, 1)])), [0, 1]);

    // The repetitions of a benchmark, from files of the same second.
    let [a, b] = [7, 8].map(|pid| {
        let mut run = stream("Harbor.exe", 64, 50 - pid);
        run.id.pid = pid;
        capture("2026-12-30T10:00:00Z", vec![run])
    });
    assert_eq!(legacy_runs(&merged(&[(&a, 0), (&b, 0)])), [0, 1]);
}

#[test]
fn recordings_stay_apart_in_merges_of_cuts_and_of_merges() {
    let [first, mut second] = captures();
    second.metadata = entries(json!({ "csv": { "layout": "PresentMon" } }));
    let cut = without(&first, 0.25, 0.265625);
    let both = edit::combine(&[&first, &second], "Both").unwrap();
    let all = edit::combine(&[&both, &cut], "All").unwrap();
    // The cut has two parts of the game and then two of the compositor.
    assert_eq!(legacy_runs(&all), [0, 3, 4, 5]);
    let record = written(&all);
    check(&record);
    assert_eq!(lengths(&record, "Runs"), [50, 52, 16, 32]);
    assert_eq!(lengths(&record, STREAMS), [30, 31, 16, 12]);
    assert_eq!(reopened(&all), all);

    // Only the cut still has both streams here.
    let chosen = [(&all, 7), (&all, 5), (&all, 4), (&all, 1), (&all, 3)];
    let chosen = edit::combine_selected(&chosen, "Chosen").unwrap();
    assert_eq!(legacy_runs(&chosen), [1, 2, 3, 4]);
    assert_eq!(reopened(&chosen), chosen);
}

#[test]
fn an_edited_merge_keeps_its_recordings_by_their_numbers() {
    let [first, second] = captures();
    let both = edit::combine(&[&first, &second], "Both").unwrap();
    let groups = parallel_groups(&both);
    // Every run falls into two parts, and nothing else is left of what the sources said.
    let mut cut = without(&both, 0.25, 0.265625);
    let row =
        |run: usize| json!({ "first_run": run, "run_count": 1, PARALLEL_GROUP: groups[run / 2] });
    cut.metadata = entries(json!({ SOURCES: (0..8).map(row).collect::<Value>() }));
    assert_eq!(legacy_runs(&cut), [0, 1, 6, 7]);
    let record = written(&cut);
    check(&record);
    assert_eq!(lengths(&record, "Runs"), [16, 32, 16, 34]);
    assert_eq!(reopened(&cut), cut);

    // They also count in another merge, and there apart from those of other sources.
    let all = edit::combine(&[&second, &cut, &cut], "All").unwrap();
    let kept = [1, 2, 3, 8, 9, 10, 11, 16, 17];
    assert_eq!(legacy_runs(&all), kept);
}

#[test]
fn metadata_that_make_no_sense_hide_no_run() {
    let mut session = Session {
        runs: vec![
            stream("A.exe", 64, 3),
            stream("B.exe", 64, 2),
            stream("C.exe", 64, 1),
        ],
        ..Session::default()
    };
    let recording = json!({ "capture": { "source": "PresentMon" } });
    let odd = json!({ "capture": "PresentMon", "csv": { "layout": 1 }, PARALLEL_STREAMS: 1 });
    for sources in [
        json!("text"),
        json!({ "first_run": 0, "run_count": 3, "metadata": recording }),
        json!([null, 7, "text", [], {}]),
        json!([{ "metadata": recording }]),
        json!([{ "first_run": 0, "metadata": recording }]),
        json!([{ "first_run": 0, "run_count": "3", "metadata": recording }]),
        json!([{ "first_run": 0, "run_count": -3, "metadata": recording }]),
        json!([{ "first_run": 0.5, "run_count": 3, "metadata": recording }]),
        json!([{ "first_run": 3, "run_count": 3, "metadata": recording }]),
        json!([{ "first_run": 1, "run_count": u64::MAX, "metadata": recording }]),
        json!([{ "first_run": u64::MAX, "run_count": 3, "metadata": recording }]),
        json!([{
            "first_run": 0, "run_count": 3, "source_first_run": u64::MAX, "metadata": recording
        }]),
        json!([{ "first_run": 0, "run_count": 3, "metadata": odd }]),
        json!([{ "first_run": 0, "run_count": 3, "metadata": { SOURCES: recording } }]),
        json!([{ "first_run": 0, "run_count": 3, PARALLEL_GROUP: -1 }]),
    ] {
        session.metadata = entries(json!({ SOURCES: sources }));
        assert_eq!(legacy_runs(&session), [0, 1, 2], "{sources}");
        assert_eq!(reopened(&session), session);
    }

    // The second row claims a run of the first one, which leaves the last run on its own.
    session.metadata = entries(json!({ SOURCES: [
        { "first_run": 0, "run_count": 2, "metadata": recording },
        { "first_run": 1, "run_count": 2, "metadata": recording },
    ] }));
    assert_eq!(legacy_runs(&session), [0, 2]);
    // A merge of merges, about as deep as JSON is read. An earlier version saved it like this.
    let mut nested = recording.clone();
    for _ in 0..30 {
        nested = json!({ SOURCES: [{ "first_run": 0, "run_count": 3, "metadata": nested }] });
    }
    session.metadata = entries(nested);
    assert_eq!(legacy_runs(&session), [0]);
    let opened = reopened(&session);
    assert_eq!(
        (&opened.runs, legacy_runs(&opened)),
        (&session.runs, vec![0])
    );
    let mut lists = 0;
    let mut sources = &opened.metadata[SOURCES];
    while let Some(row) = sources.get(0) {
        lists += 1;
        if row["metadata"] == recording {
            break;
        }
        sources = &row["metadata"][SOURCES];
    }
    assert_eq!(lists, 8);
    // So CapFrameX can read the next copy.
    let mut record = Vec::new();
    write(&mut record, &opened).unwrap();
    assert!(check_text(&record, &opened).is_ok());
}

/// Whether CapFrameX and this program can read the text of a record again.
fn check_text(record: &[u8], session: &Session) -> Result<()> {
    super::check(record, session, true)
}

#[test]
fn a_record_of_capframex_cannot_lose_a_run_to_its_metadata() {
    // All its runs have the name of one process, whatever another program wrote into `Info`.
    let run = json!({ "CaptureData": {
        "TimeInSeconds": [0.0, 0.01], "MsBetweenPresents": [10.0, 10.0],
    } });
    let session = parse(&json!({
        "Info": { "ProcessName": "Harbor.exe", PARALLEL_STREAMS: true },
        "Runs": [run, run, run],
    }));
    assert_eq!(legacy_runs(&session), [0, 1, 2]);
    assert_eq!(parallel_primary(&session), None);
    assert!(written(&session).get(STREAMS).is_none());
}

#[test]
fn streams_without_a_clear_place_are_refused() {
    let runs = vec![
        stream("Harbor.exe", 64, 3),
        stream("dwm.exe", 64, 4),
        stream("Harbor.exe", 64, 5),
        stream("dwm.exe", 64, 2),
    ];
    let session = capture("2026-12-30T10:00:00Z", runs);
    let mut record = written(&session);
    assert_eq!(record[NATIVE]["primary_stream"], json!([0, 2]));
    assert_eq!(parse(&record), session);

    for places in [
        "null", "0", "[]", "[0]", "[0,0]", "[2,0]", "[0,4]", "[0,1,2]", "[0,-1]", "[0,2.5]", "{}",
    ] {
        let mut record = record.clone();
        record[NATIVE]["primary_stream"] = places.parse().unwrap();
        assert!(read(record.to_string().as_bytes()).is_err(), "{places}");
    }
    let streams = record.as_object_mut().unwrap().remove(STREAMS);
    assert!(read(record.to_string().as_bytes()).is_err());
    // Nor may something else have dropped the places.
    record[STREAMS] = streams.unwrap();
    record.as_object_mut().unwrap().remove(NATIVE).unwrap();
    assert!(read(record.to_string().as_bytes()).is_err());
}

#[test]
fn a_saved_session_opens_as_it_was() {
    let session = session();
    let opened = reopened(&session);
    assert_eq!(opened, session);
    // Saving it again changes nothing either.
    assert_eq!(written(&opened), written(&session));
}

#[test]
fn a_number_that_is_none_is_a_gap_after_saving() {
    let mut session = session();
    session.runs[1].frames[1].gpu_busy_ms = Some(f64::NAN);
    session.runs[1].frames[1].display_ms = Some(f64::INFINITY);
    session.runs[1].sensors[1].samples[1].value = Some(f64::NAN);
    check(&written(&session));

    let opened = reopened(&session);
    assert_eq!(opened.runs[1].frames[1].gpu_busy_ms, None);
    assert_eq!(opened.runs[1].frames[1].display_ms, None);
    assert_eq!(opened.runs[1].sensors[1].samples[1].value, None);
}

/// Checks what Newtonsoft.Json needs to read a record and CapFrameX to show it.
fn check(record: &Value) {
    let unique = |value: &Value| {
        let members = value.as_object().unwrap();
        let mut names: Vec<String> = members.keys().map(|name| name.to_lowercase()).collect();
        names.sort();
        names.dedup();
        // The reader would take one of two names that differ in their casing for the other.
        assert_eq!(names.len(), members.len());
        assert!(names.iter().all(|name| !name.starts_with('$')));
    };
    let is_double = |value: &Value| value.is_f64() || value == "NaN";
    let doubles = |value: &Value, count: usize| {
        let values = value.as_array().unwrap();
        assert_eq!(values.len(), count);
        assert!(values.iter().all(is_double), "{values:?}");
    };

    unique(record);
    assert_eq!(record["Hash"].as_str().unwrap().len(), 32);
    let info = &record["Info"];
    unique(info);
    let version = info["AppVersion"].as_str().unwrap().split('.');
    assert!((2..=4).contains(&version.clone().count()));
    assert!(version.clone().all(|part| part.parse::<u16>().is_ok()));
    let id = info["Id"].as_str().unwrap().split('-');
    assert!(id.map(str::len).eq([8_usize, 4, 4, 4, 12]));
    let names = ["GameName", "ProcessName", "Comment", "Processor", "GPU"];
    assert!(names.iter().all(|name| info[name].is_string()));
    assert!(
        INFO.iter()
            .all(|name| info[name].is_null() || info[name].is_string())
    );

    let mut end = 0.0;
    for run in record["Runs"].as_array().unwrap() {
        unique(run);
        assert!(run["Hash"].is_string() && run["PresentMonRuntime"].is_string());
        let capture = &run["CaptureData"];
        unique(capture);
        let times = capture["TimeInSeconds"].as_array().unwrap();
        let first = times[0].as_f64().unwrap();
        // CapFrameX puts the times of all runs one after the other.
        assert!(first >= end, "{first} {end}");
        end = times[times.len() - 1].as_f64().unwrap();

        for name in [
            "TimeInSeconds",
            "MsBetweenPresents",
            "MsInPresentAPI",
            "MsBetweenDisplayChange",
            "MsUntilRenderComplete",
            "MsUntilDisplayed",
            "QPCTime",
            "PcLatency",
            "AnimationError",
            "GpuActive",
            "CpuActive",
        ] {
            doubles(&capture[name], times.len());
        }
        for name in ["PresentMode", "AllowsTearing", "SyncInterval"] {
            let values = capture[name].as_array().unwrap();
            assert!(
                values.len() == times.len() && values.iter().all(Value::is_i64),
                "{name}"
            );
        }
        let dropped = capture["Dropped"].as_array().unwrap();
        assert!(dropped.len() == times.len() && dropped.iter().all(Value::is_boolean));
        assert!(
            capture["LayerIndex"]
                .as_array()
                .unwrap()
                .iter()
                .all(Value::is_i64)
        );
        let mut types = capture["FrameType"].as_array().unwrap().iter();
        assert!(types.all(|name| name.is_null() || name.is_string()));

        let sensors = run["SensorData2"].as_object().unwrap();
        let measured = sensors["MeasureTime"]["Values"].as_array().unwrap().len();
        assert!(sensors.contains_key("BetweenMeasureTime"));
        for sensor in sensors.values() {
            assert!(sensor["Name"].is_string() && sensor["Type"].is_string());
            doubles(&sensor["Values"], measured);
        }
        for name in [
            "PmdGpuPower",
            "PmdCpuPower",
            "PmdSystemPower",
            "RTSSFrameTimes",
        ] {
            let values = &run[name];
            let count = values.as_array().map(Vec::len);
            assert!(values.is_null() || count.is_some(), "{name}");
            if let Some(count) = count {
                doubles(values, count);
            }
        }
        assert!(run["SampleTime"].is_u64());
    }
}

#[test]
fn a_saved_record_is_one_that_capframex_reads() {
    let session = session();
    let record = written(&session);
    check(&record);
    let info = &record["Info"];
    assert_eq!(info["AppVersion"], "1.9.3.3");
    assert_eq!(info["ProcessName"], "Harbor.exe");
    assert_eq!(info["CreationDate"], "2026-12-30T01:43:12.1234567+01:00");

    let capture = &record["Runs"][1]["CaptureData"];
    // The run follows the first one, which ends 10.6 ms after its last frame.
    let first = capture["TimeInSeconds"][0].as_f64().unwrap();
    assert!((first - 0.0317).abs() < 1e-9, "{first}");
    assert_eq!(capture["MsBetweenDisplayChange"], json!([0.0, 12.25, 0.0]));
    assert_eq!(capture["GpuActive"], json!([0.0, 7.5, "NaN"]));
    assert_eq!(capture["Dropped"], json!([true, false, false]));
    assert_eq!(capture["PresentMode"], json!([10, 0, 3]));
    assert_eq!(capture["LayerIndex"], json!([-1, 0, 2]));
    assert_eq!(capture["PresentFlags"], json!([0, 512, 0]));
    // Nobody measured these, so they are what CapFrameX has for a column that is not there.
    assert_eq!(capture["CpuActive"], json!([0.0, 0.0, 0.0]));
    let first = &record["Runs"][0]["CaptureData"];
    assert_eq!(first["GpuActive"], json!(["NaN", "NaN", "NaN"]));
    assert_eq!(
        first["QPCTime"],
        json!([10_051_234.0, 10_156_234.0, 10_262_234.0])
    );

    let sensors = &record["Runs"][1]["SensorData2"];
    let load = &sensors["/gpu/0/load/0"];
    assert_eq!(
        load["Values"],
        json!(["NaN", 97.0, "NaN", "NaN", "NaN", 98.0])
    );
    let gaps = sensors["BetweenMeasureTime"]["Values"].as_array().unwrap();
    assert_eq!(gaps[0], json!(-0.25));
    assert_eq!(record["Runs"][1]["SampleTime"], json!(1));

    // One frame and nothing known about it is enough.
    let bare = Session {
        runs: vec![Run {
            frames: vec![Frame::default()],
            ..Run::default()
        }],
        ..Session::default()
    };
    let record = written(&bare);
    check(&record);
    assert_eq!(record["Info"]["AppVersion"], "0.0");
    assert!(record["Info"].get("CreationDate").is_none());
    assert_eq!(parse(&record), bare);
}

#[test]
fn what_capframex_saves_again_is_still_a_good_record() {
    let session = session();
    let mut record = written(&session);
    // It knows no member of that name.
    record.as_object_mut().unwrap().remove(NATIVE).unwrap();
    for run in record["Runs"].as_array_mut().unwrap() {
        run.as_object_mut().unwrap().remove(NATIVE).unwrap();
    }
    let opened = parse(&record);

    assert_eq!(opened.title, session.title);
    assert_eq!(opened.created, "2026-12-30T01:43:12.1234567+01:00");
    assert_eq!(opened.metadata["Hash"], record["Hash"]);
    assert_eq!(opened.runs.len(), 3);
    for (run, expected) in opened
        .runs
        .iter()
        .zip([[0.0, 0.0105, 0.0211], [0.0, 0.0101, 0.0202]])
    {
        for (frame, time_s) in run.frames.iter().zip(expected) {
            assert!((frame.time_s - time_s).abs() < 1e-9, "{}", frame.time_s);
        }
    }
    let frames = &opened.runs[1].frames;
    assert_eq!(frames[0].display_ms, None);
    assert_eq!(frames[2].gpu_busy_ms, None);
    assert_eq!(frames[1].dropped, Some(false));
    assert_eq!(frames[0].present_mode.as_deref(), Some("10"));
    // The sensors now have an empty sample wherever only another one was read.
    let readings = |run: &Run, key: &str| -> Vec<f64> {
        let track = run.sensors.iter().find(|track| track.key == key).unwrap();
        track
            .samples
            .iter()
            .filter_map(|sample| sample.value)
            .collect()
    };
    for SensorTrack { key, .. } in &session.runs[1].sensors {
        assert_eq!(
            readings(&opened.runs[1], key),
            readings(&session.runs[1], key),
            "{key}"
        );
    }
}

#[test]
fn every_content_has_an_identity_of_its_own() {
    let identity = |session: &Session| {
        let record = written(session);
        (record["Hash"].clone(), record["Info"]["Id"].clone())
    };
    let original = session();
    let (hash, id) = identity(&original);
    assert_eq!(identity(&original), (hash.clone(), id.clone()));

    let mut cut = original.clone();
    cut.runs[1].frames.pop();
    let mut renamed = original.clone();
    renamed.comment.push('!');
    let mut calmer = original;
    calmer.runs[1].sensors[0].samples[0].value = Some(249.0);
    for edited in [cut, renamed, calmer] {
        let (other_hash, other_id) = identity(&edited);
        assert!(other_hash != hash && other_id != id);
    }
}

#[test]
fn dates_are_written_as_dotnet_reads_them() {
    let mut session = session();
    for (created, expected) in [
        ("2026-12-30T01:33:00+00:00", json!("2026-12-30T01:33:00Z")),
        (
            "2026-12-30T01:33:00.5-05:30",
            json!("2026-12-30T01:33:00.5-05:30"),
        ),
        // CSV files do not name a time zone, and nor does the record then.
        ("2026-12-30T01:33:00", json!("2026-12-30T01:33:00")),
        ("yesterday", Value::Null),
        ("", Value::Null),
    ] {
        session.created = created.into();
        let record = written(&session);
        assert_eq!(record["Info"]["CreationDate"], expected);
        assert_eq!(parse(&record).created, created);
    }
    // .NET has no empty date.
    let unknown = json!({ "Info": { "CreationDate": "0001-01-01T00:00:00" }, "Runs": [] });
    assert_eq!(parse(&unknown).created, "");
}

#[test]
fn versions_that_dotnet_refuses_are_not_written() {
    let mut session = session();
    for (version, expected) in [
        ("1.9", "1.9"),
        ("1.9.3.3", "1.9.3.3"),
        ("1", "0.0"),
        ("1.9.3-beta", "0.0"),
        ("1.2.3.4.5", "0.0"),
        ("1.9999999999", "0.0"),
    ] {
        session.metadata.insert("AppVersion".into(), version.into());
        let record = written(&session);
        assert_eq!(record["Info"]["AppVersion"], expected);
        assert_eq!(parse(&record).metadata["AppVersion"], version);
    }
}

#[test]
fn power_that_does_not_fit_the_arrays_is_an_ordinary_sensor() {
    let power = [PMD_CPU_POWER, "PMD CPU power", "Power", "W"];
    let readings: [Readings; 3] = [
        // A pause, steps of half a millisecond, nothing at all.
        &[(0.0, Some(80.0)), (0.01, Some(81.0)), (0.5, Some(82.0))],
        &[(0.0, Some(80.0)), (0.0005, Some(81.0)), (0.001, Some(82.0))],
        &[],
    ];
    for readings in readings {
        let session = Session {
            runs: vec![Run {
                frames: frames(&[0.0, 0.01]),
                sensors: vec![track(power, readings)],
                ..Run::default()
            }],
            ..Session::default()
        };
        let record = written(&session);
        check(&record);
        assert_eq!(record["Runs"][0]["PmdCpuPower"], Value::Null);
        assert_eq!(record["Runs"][0]["SampleTime"], json!(0));
        assert_eq!(parse(&record), session);
    }
}

#[test]
fn sensors_with_one_key_stay_apart() {
    let power = ["power", "GPU Power", "Power", "W"];
    let mut session = Session {
        runs: vec![Run {
            frames: frames(&[0.0, 0.01]),
            sensors: vec![
                track(power, &[(0.0, Some(300.0))]),
                track(power, &[(0.0, Some(310.0))]),
                track(["MeasureTime", "Clock", "Time", "s"], &[(0.0, Some(1.0))]),
            ],
            ..Run::default()
        }],
        ..Session::default()
    };
    let opened = reopened(&session);
    session.runs[0].sensors[1].key.push('+');
    session.runs[0].sensors[2].key.push('+');
    assert_eq!(opened, session);
}

/// A track with readings at a steady rate from some time on, each with a value of its own.
fn steady(key: &str, from_s: f64, step_s: f64, count: u32) -> SensorTrack {
    let sample = |index: u32| Sample {
        time_s: from_s + f64::from(index) * step_s,
        value: Some(f64::from(index) / 8.0),
    };
    SensorTrack {
        key: key.into(),
        name: key.into(),
        kind: "Power".into(),
        unit: "W".into(),
        samples: (0..count).map(sample).collect(),
    }
}

#[test]
fn a_fast_power_log_fits_beside_many_sensors() {
    // Five minutes of a meter with 1000 packets per second, and 200 sensors read four times per
    // second.
    let mut sensors = vec![steady("GPU Power [W]", 0.0, 0.001, 300_000)];
    sensors.extend((0..200).map(|index| steady(&format!("/s/{index}"), 0.0005, 0.25, 1200)));
    let session = Session {
        runs: vec![Run {
            frames: frames(&[0.0, 300.0]),
            sensors,
            ..Run::default()
        }],
        ..Session::default()
    };
    let mut record = Vec::new();
    write(&mut record, &session).unwrap();
    // Every packet was a gap in each of the other sensors, which made 360 MB.
    assert!(record.len() < 12 << 20, "{} bytes", record.len());
    assert!(check_text(&record, &session).is_ok());
    assert!(read(record.as_slice()).unwrap() == session);
}

#[test]
fn a_fast_sensor_keeps_its_readings_and_capframex_gets_their_means() {
    // The sensors stop after 25 s, and the meter goes on. It misses a reading and has two at once.
    let mut meter = steady("GPU Power [W]", 0.1 + 0.2, 0.001, 60_000);
    meter.samples[1].value = None;
    meter.samples[7].time_s = meter.samples[6].time_s;
    let mut other = SensorTrack {
        key: "CPU Power [W]".into(),
        unit: "mW".into(),
        ..meter.clone()
    };
    other.samples[3].value = Some(-1.5);
    let slow = (0..20).map(|index| steady(&format!("/s/{index}"), 0.25, 0.25, 100));
    let run = Run {
        frames: frames(&[0.0, 30.0, 61.0]),
        sensors: [meter.clone()]
            .into_iter()
            .chain(slow)
            .chain([other])
            .collect(),
        ..Run::default()
    };
    // Neither on the clock of the first run nor on that of the second one.
    let session = Session {
        runs: vec![stream("Harbor.exe", 64, 50), run.clone(), run],
        ..Session::default()
    };
    assert!(reopened(&session) == session);

    let mut record = written(&session);
    check(&record);
    let sensors = &record["Runs"][1]["SensorData2"];
    let numbers = |key: &str| -> Vec<Option<f64>> {
        let values = sensors[key]["Values"].as_array().unwrap();
        values.iter().map(Value::as_f64).collect()
    };
    let times = numbers("MeasureTime");
    // The times of the sensors, and after them one every second.
    assert_eq!(times.len(), 135);
    let start_s = record["Runs"][1]["CaptureData"]["TimeInSeconds"][0]
        .as_f64()
        .unwrap();
    let elapsed = |slot: usize| times[slot].unwrap() - start_s;
    assert!((elapsed(99) - 25.0).abs() < 1e-9 && (elapsed(134) - 60.0).abs() < 0.05);
    let power = numbers("GPU Power [W]");
    // Nothing was read before the first slot. The second one has the readings from 0.3 to 0.5 s.
    assert_eq!(power[0], None);
    let first: Vec<f64> = meter.samples[..=200]
        .iter()
        .filter_map(|s| s.value)
        .collect();
    assert_eq!(power[1], Some(first.iter().sum::<f64>() / 200.0));
    // A mean of a ramp lies half a second before the slot.
    let (slot, reading) = (120, power[120].unwrap() * 8.0 / 1000.0);
    assert!((elapsed(slot) - 0.3 - 0.5 - reading).abs() < 0.01);
    assert_eq!(numbers("/s/7")[99], Some(99.0 / 8.0));
    assert!(numbers("/s/7")[100..].iter().all(Option::is_none));

    // CapFrameX drops what it does not know.
    for run in record["Runs"].as_array_mut().unwrap() {
        run.as_object_mut().unwrap().remove(TRACKS);
        run.as_object_mut().unwrap().remove(NATIVE);
    }
    record.as_object_mut().unwrap().remove(NATIVE);
    let opened = parse(&record);
    let track = &opened.runs[1].sensors;
    let track = track.iter().find(|track| track.key == meter.key).unwrap();
    assert_eq!(track.samples.len(), 135);
    assert_eq!(track.samples[1].value, power[1]);
}

#[test]
fn sensors_with_clocks_of_their_own_never_outgrow_a_record() {
    // No two of them were read at the same time, as when a log has one reading per row.
    let sensors = (0..1500).map(|index| {
        let from_s = f64::from(index) / 1500.0;
        steady(&format!("/s/{index}"), from_s, 1.0, 3)
    });
    let session = Session {
        runs: vec![Run {
            frames: frames(&[0.0, 3.0]),
            sensors: sensors.collect(),
            ..Run::default()
        }],
        ..Session::default()
    };
    let record = written(&session);
    check(&record);
    let sensors = &record["Runs"][0]["SensorData2"];
    let slots = sensors["MeasureTime"]["Values"].as_array().unwrap().len();
    // Places for 1500 sensors at 4500 times would be 6.75 million.
    assert!(slots * 1500 <= 1_000_000, "{slots}");
    assert!(reopened(&session) == session);
}

#[test]
fn a_reading_without_a_time_is_left_out() {
    let sensor = |values: Value| json!({ "Name": "GPU Core", "Type": "Load", "Values": values });
    let record = json!({
        "CaptureData": { "TimeInSeconds": [0.0, 0.01], "MsBetweenPresents": [10.0, 10.0] },
        "SensorData2": {
            "MeasureTime": sensor(json!([0.25, "NaN", 0.75, null])),
            "/gpu/0": sensor(json!([97.0, 98.0, 99.0, 100.0])),
        },
        // Nobody can wait for the third value.
        "PmdGpuPower": [300.0, 301.0, 302.0],
        "SampleTime": 1e308,
    });
    let (run, notes) = read_run(record);
    let load = ["/gpu/0", "GPU Core", "Load", "%"];
    assert_eq!(
        run.sensors[0],
        track(load, &[(0.25, Some(97.0)), (0.75, Some(99.0))])
    );
    assert_eq!(
        notes,
        ["Sensor readings without a time: 2. They are left out"]
    );
    let mut times = run.sensors.iter().flat_map(|track| &track.samples);
    assert!(times.all(|sample| sample.time_s.is_finite()));

    // The same for a frame that is further away than a number can tell.
    let (run, notes) = read_run(json!({ "CaptureData": {
        "TimeInSeconds": [1.0, 1e302], "MsBetweenPresents": [10.0, 10.0],
    } }));
    assert_eq!(run.frames[1].time_s, 0.01);
    assert!(notes[0].contains("no usable frame times"), "{notes:?}");
}

#[test]
fn a_session_serialized_as_it_is_opens_too() {
    let session = session();
    let text = serde_json::to_string(&session).unwrap();
    assert_eq!(read(text.as_bytes()).unwrap(), session);
}

#[test]
fn a_record_may_be_utf_16() {
    let expected = read(CURRENT.as_bytes()).unwrap();
    let text = format!("\u{FEFF}{CURRENT}");
    let little: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let big: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    assert_eq!(read(little.as_slice()).unwrap(), expected);
    assert_eq!(read(big.as_slice()).unwrap(), expected);
}

#[test]
fn what_is_no_record_is_refused() {
    let cut_off = &CURRENT[..CURRENT.len() / 2];
    for text in [
        "",
        "[]",
        "{}",
        "Application,ProcessID",
        r#"{"Runs":null}"#,
        r#"{"Runs":[{"CaptureData":{"TimeInSeconds":{}}}]}"#,
        r#"{"OverlayEntries":[]}"#,
        cut_off,
    ] {
        assert!(read(text.as_bytes()).is_err(), "{text}");
    }
}

#[test]
fn nothing_is_written_that_capframex_could_not_open() {
    let mut empty = session();
    for run in &mut empty.runs {
        run.frames.clear();
    }
    let mut lost = session();
    lost.runs[1].frames[2].time_s = f64::NAN;
    for session in [Session::default(), empty, lost] {
        let mut record = Vec::new();
        assert!(write(&mut record, &session).is_err());
        assert!(record.is_empty());
    }
}
