//! Black-box regression tests of the public record API.
//!
//! Some cases reproduce failures found in the C# application. The lettered references
//! identify findings in the original capture, desktop, operations and sensor reviews.
//!
//! Default tests open the public CSVs in `fixtures/synthetic/recordings`. The ignored
//! tests require a local copy of the original `fixtures/recordings`. Run these with
//! `cargo test --test regression -- --ignored`. Expected statistics were calculated
//! independently from the CSV decimals. Percentiles use Hyndman-Fan type 8.
//! FPS percentiles operate on rates. The lows convert the mean of the slowest 1 % or 0.1 % of
//! the durations to FPS.

use rustcapx::model::{
    Frame, Metrics, Run, Sample, SensorTrack, Session, StreamId, Timing, Window,
};
use rustcapx::{
    analysis, csv_import, edit, export, pace_lab, pacer, sensors, session_json, storage,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::thread;

const FRAMEVIEW_2X: &str = "SyntheticFrameView2x.csv";
const FRAMEVIEW_6X: &str = "SyntheticFrameView6x.csv";
const DUAL_GPU: &str = "SyntheticFrameViewDual.csv";
const BATTERY: &str = "SyntheticFrameViewBattery.csv";
const PRESENTMON: &str = "SyntheticPresentMon.csv";
const NO_TIMES: &str = "SyntheticPresentMonNoTime.csv";
const HEADER: &str = "SyntheticHeader.csv";
const OCAT: &str = "SyntheticOCAT.csv";

const RESIDENT_EVIL: &str = "CapFrameXFileWithHeader.csv";
const METRO: &str = "OCAT-MetroExodus.exe-2019-02-20T101522.csv";
const FAR_CRY: &str = "PresentMonTestOutputFilename.csv";
const FAR_CRY_WITHOUT_TIMES: &str = "InvalidColumnFile.csv";
const STALKER: &str = "FrameView_Stalker2-Win64-Shipping.exe_2026_11_01T112546_Log.csv";
const MAFIA: &str = "FrameView_MafiaTheOldCountry.exe_2026_11_02T152324_Log.csv";
const RTX_SPARK: &str = "FrameView_RtxSparkN1X_Trimmed.csv";

/// Independent CSV answers. FrameView reports 2x and valid display timings for
/// all 1,500 rows in the final HUD window. P1 from Present would be 68.01 FPS.
#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn replay_of_generated_frames_uses_measured_display_lows_and_recent_pc_latency() {
    check_replay(
        open(&fixture(STALKER)),
        105.31228195,
        98.73552702,
        28.37756284,
    );
}

#[cfg(feature = "desktop")]
#[test]
fn replay_uses_the_last_1500_display_intervals_and_last_second_of_latency() {
    // The opening frames include deliberately slow displays. Including them
    // would lower P1 to 133.33 FPS. Using Present would lower it to 78.36 FPS.
    check_replay(
        sample(FRAMEVIEW_2X),
        154.059466954,
        153.961427530,
        24.550586826,
    );
}

#[cfg(feature = "desktop")]
fn check_replay(mut data: Session, p1: f64, low: f64, latency: f64) {
    let run = &mut data.runs[0];
    let end = run.frames.last().unwrap().time_s;
    let hud = rustcapx::overlay::Readout::recent(Some(run), &[], end, false);
    assert_eq!(hud.stats_timing, Timing::Display);
    assert_close(hud.p1.unwrap(), p1, 0.001, "Display P1");
    assert_close(hud.low1_fps.unwrap(), low, 0.001, "Display 1% low");
    assert!(hud.stutter_pct.unwrap() < 1.);
    assert_close(hud.latency_ms.unwrap(), latency, 0.001, "recent PC latency");
    for frame in &mut run.frames {
        if end - frame.time_s <= 1.0 {
            frame.latency_ms = None;
        }
    }
    let missing = rustcapx::overlay::Readout::recent(Some(run), &[], end, false);
    assert!(missing.latency_ms.is_none());
    assert_eq!(missing.low1_fps, hud.low1_fps);
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn frameview_multiplier_and_bursts_do_not_change_the_source_or_create_frame_labels() {
    check_bursts(
        [
            STALKER,
            "FrameView_AmdRyzen9850X3D_Trimmed.csv",
            MAFIA,
            FAR_CRY,
        ]
        .map(|file| open(&fixture(file))),
        3652,
    );
}

#[test]
fn two_and_six_present_bursts_do_not_create_frame_labels() {
    check_bursts(
        [FRAMEVIEW_2X, FRAMEVIEW_6X, DUAL_GPU, PRESENTMON].map(sample),
        1536,
    );
}

fn check_bursts([two, six, unlabelled, conventional]: [Session; 4], displays: usize) {
    for (data, factor) in [(&two, 2.), (&six, 6.)] {
        let run = &data.runs[0];
        let p = analysis::presentation_pattern(run, None);
        assert_eq!(p.peak_reported_multiplier, Some(factor));
        assert!(p.caution() && p.estimated_presents_per_burst.is_some());
        assert_eq!(p.generated_labels, 0);
        assert_eq!(
            analysis::effective_timing(run, Timing::Application),
            Timing::Present
        );
        if factor == 2. {
            assert_eq!(p.display_intervals, displays);
            assert!(
                analysis::analyze(run, Timing::Present, None)
                    .unwrap()
                    .stutter_pct
                    > 97.
            );
            assert_eq!(
                analysis::analyze(run, Timing::Display, None)
                    .unwrap()
                    .stutter_pct,
                0.
            );
        }
    }
    // Half the intervals are sub-millisecond with an unreported multiplier.
    // A timing hint alone cannot identify the cause.
    let hint = analysis::presentation_pattern(&unlabelled.runs[0], None);
    assert_eq!(hint.estimated_presents_per_burst, Some(2.));
    assert_eq!(hint.peak_reported_multiplier, None);
    assert_eq!(hint.generated_labels, 0);
    assert!(hint.reason().contains("possible"));
    assert!(!analysis::presentation_pattern(&conventional.runs[0], None).caution());
}

/// Text that identifies a person or a PC and must not leave it in a shared file.
const MACHINE: &str = "FICTIONAL-PC";
const USER: &str = "fictional-user";
const NOTE: &str = "private-fixture-note";

// ---------------------------------------------------------------------------------------------
// CSV import and timing regressions
// ---------------------------------------------------------------------------------------------

/// What a capture file holds.
struct Capture {
    file: PathBuf,
    /// Executable, process ID and swap chain.
    id: (&'static str, u32, &'static str),
    runtime: &'static str,
    /// CPU and GPU, empty where the file names none.
    hardware: (&'static str, &'static str),
    /// From the first to the last frame.
    seconds: f64,
    dropped: usize,
    present: Expected,
    display: Expected,
}

/// The positive intervals of one timing source.
struct Expected {
    valid: usize,
    sum_ms: f64,
    /// Shortest, longest, P99 and P99.9.
    times_ms: [f64; 4],
    /// P1, P0.1, 1% low and 0.1% low.
    rates_fps: [f64; 4],
    /// Sample deviation for synthetic inputs. Original long recordings use
    /// population deviation, within 0.1% of the sample value.
    stddev_ms: f64,
    /// Stuttering frames and their time. `None` where presents come in bursts of generated frames,
    /// which the rule of the original does not fit.
    stutter: Option<(usize, f64)>,
}

impl Capture {
    #[track_caller]
    fn check(&self) -> Session {
        let session = open(&self.file);
        let run = only_run(&session);
        let (application, pid, swap_chain) = self.id;
        assert_eq!(
            (run.id.application.as_str(), run.id.pid),
            (application, pid)
        );
        assert!(
            run.id.swap_chain.eq_ignore_ascii_case(swap_chain),
            "{:?}",
            run.id
        );
        assert_eq!(run.runtime, self.runtime);
        // A file that names no hardware must not get that of this PC.
        assert_eq!((session.cpu.trim(), session.gpu.trim()), self.hardware);

        let steps = spacing(run);
        assert_close(steps.iter().sum(), self.seconds, 1e-6, "seconds");
        assert!(
            steps.iter().all(|&step| step > 0.0),
            "a frame without a time of its own"
        );
        let dropped = run
            .frames
            .iter()
            .filter(|frame| frame.dropped == Some(true));
        assert_eq!(dropped.count(), self.dropped, "dropped frames");
        self.present.check(run, Timing::Present);
        self.display.check(run, Timing::Display);
        session
    }
}

impl Expected {
    #[track_caller]
    fn check(&self, run: &Run, timing: Timing) {
        let m = metrics(run, timing, None);
        let what = |name: &str| format!("{timing:?} {name} of {}", run.id.application);
        assert_eq!(m.valid, self.valid, "{}", what("intervals"));
        assert_eq!(m.valid + m.missing, run.frames.len(), "{}", what("rows"));
        let average = 1000.0 * self.valid as f64 / self.sum_ms;
        assert_close(m.avg_fps, average, 1e-6, &what("average"));
        let times_ms = [m.min_ms, m.max_ms, m.p99_ms, m.p999_ms];
        assert_values(
            &times_ms,
            &self.times_ms,
            &what("minimum, maximum, P99, P99.9"),
        );
        let rates_fps = [m.p1_fps, m.p01_fps, m.low1_fps, m.low01_fps];
        assert_values(
            &rates_fps,
            &self.rates_fps,
            &what("P1, P0.1, 1% low, 0.1% low"),
        );
        assert_close(
            m.stddev_ms,
            self.stddev_ms,
            self.stddev_ms * 1e-3,
            &what("deviation"),
        );
        if let Some((count, time_ms)) = self.stutter {
            assert_eq!(m.stutter_count, count, "{}", what("stutters"));
            assert_close(m.stutter_ms, time_ms, 1e-6, &what("stutter time"));
        }
    }
}

// Known answers calculated from the CSV decimal strings as exact fractions.
// P1 interpolates rates. The 1% low is the mean of the slowest 1 % of the durations.
#[test]
fn a_header_with_alternate_drops_keeps_present_and_display_apart() {
    let session = Capture {
        file: sample_path(HEADER),
        id: ("Tiles.exe", 1003, "0xA3"),
        runtime: "Synthetic",
        hardware: ("Test CPU A", "Test GPU A"),
        seconds: 0.795300,
        dropped: 100,
        present: Expected {
            valid: 200,
            sum_ms: 799.100,
            times_ms: [3.8, 4.198, 4.19399, 4.198],
            rates_fps: [238.436456523, 238.208670796, 238.293816275, 238.208670796],
            stddev_ms: 0.116106216,
            stutter: Some((0, 0.0)),
        },
        display: Expected {
            valid: 100,
            sum_ms: 799.100,
            times_ms: [7.673, 8.317, 8.31296, 8.317],
            rates_fps: [120.294151009, 120.235661897, 120.235661897, 120.235661897],
            stddev_ms: 0.174182071,
            stutter: Some((0, 0.0)),
        },
    }
    .check();
    assert_eq!(session.comment, "Synthetic run");
    assert_eq!(session.created, "2001-02-03T04:05:06");
    check_export(
        &session,
        [
            (Timing::Present, 250.282, "250.3"),
            (Timing::Display, 125.141, "125.1"),
        ],
    );
}

#[test]
fn ocat_reads_hardware_only_on_the_first_row() {
    let expected = || Expected {
        valid: 128,
        sum_ms: 1278.768,
        times_ms: [9.5, 10.491, 10.48545, 10.491],
        rates_fps: [95.370267764, 95.319797922, 95.319797922, 95.319797922],
        stddev_ms: 0.289308461,
        stutter: Some((0, 0.0)),
    };
    let session = Capture {
        file: sample_path(OCAT),
        id: ("Grid.exe", 1002, "0xA2"),
        runtime: "Synthetic",
        hardware: ("Test CPU A", "Test GPU A"),
        seconds: 1.269268,
        dropped: 0,
        present: expected(),
        display: expected(),
    }
    .check();
    assert_eq!(session.comment, "Synthetic run");
}

#[test]
fn presentmon_has_three_hitches_on_both_clocks() {
    Capture {
        file: sample_path(PRESENTMON),
        id: ("Pace.exe", 1001, "0xA1"),
        runtime: "Synthetic",
        hardware: ("", ""),
        seconds: 13.227864,
        dropped: 0,
        present: Expected {
            valid: 1024,
            sum_ms: 13236.187,
            times_ms: [8.333, 85., 14.484116667, 81.065666667],
            rates_fps: [69.041147079, 12.390196078, 30.123657615, 11.764705882],
            stddev_ms: 3.538128777,
            stutter: Some((3, 224.0)),
        },
        display: Expected {
            valid: 1024,
            sum_ms: 13236.187,
            times_ms: [7.583, 84.25, 15.22154, 80.852166667],
            rates_fps: [65.696377497, 12.408972870, 29.856182768, 11.869436202],
            stddev_ms: 3.605789429,
            stutter: Some((3, 223.25)),
        },
    }
    .check();
}

#[test]
fn burst_present_timing_does_not_replace_the_display_clock() {
    let session = Capture {
        file: sample_path(FRAMEVIEW_2X),
        id: ("Burst2.exe", 1004, "0xA4"),
        runtime: "Synthetic",
        hardware: ("Test CPU 24", "Test GPU 2"),
        seconds: 9.246618,
        dropped: 0,
        present: Expected {
            valid: 1536,
            sum_ms: 9246.818,
            times_ms: [0.2, 16.718, 12.782606667, 16.479711333],
            rates_fps: [78.231305339, 60.682552858, 69.570702386, 59.815767436],
            stddev_ms: 5.843248492,
            stutter: Some((768, 9093.218)),
        },
        display: Expected {
            valid: 1536,
            sum_ms: 9246.818,
            times_ms: [5.501, 8.459, 7.5, 8.459],
            rates_fps: [133.333333333, 118.217283367, 124.821089771, 118.217283367],
            stddev_ms: 0.352379829,
            stutter: Some((0, 0.0)),
        },
    }
    .check();
    let frames = &only_run(&session).frames;
    let latency: f64 = frames.iter().filter_map(|frame| frame.latency_ms).sum();
    assert_close(latency, 37_613.360, 1e-5, "PC latency of all frames");
}

#[test]
fn dual_gpu_capture_keeps_drops_and_a_display_stutter() {
    Capture {
        file: sample_path(DUAL_GPU),
        id: ("Dual.exe", 1005, "0xA5"),
        runtime: "Synthetic",
        hardware: ("Test CPU B", "Test GPU B"),
        seconds: 1.1698,
        dropped: 48,
        present: Expected {
            valid: 192,
            sum_ms: 1170.,
            times_ms: [0.2, 29.8, 11.8, 29.8],
            rates_fps: [84.745762712, 33.557046980, 48.076923077, 33.557046980],
            stddev_ms: 6.049530508,
            stutter: Some((96, 1150.8)),
        },
        display: Expected {
            valid: 144,
            sum_ms: 1170.,
            times_ms: [6., 24., 14.68, 24.],
            rates_fps: [74.027777778, 41.666666667, 41.666666667, 41.666666667],
            stddev_ms: 3.130886065,
            stutter: Some((1, 24.)),
        },
    }
    .check();
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn resident_evil_keeps_presented_and_displayed_frames_apart() {
    // 4,236 of 7,285 presents never reached the screen. The log gives them a display interval of 0,
    // which is no frame time. Counted as frames they turn 120 displayed FPS into 286.
    let session = Capture {
        file: fixture(RESIDENT_EVIL),
        id: ("re2.exe", 1936, "0x0000000076F3DB00"),
        runtime: "DXGI",
        hardware: (
            "Intel(R) Core(TM) i9-9900K CPU @ 3.60GHz",
            "NVIDIA GeForce RTX 2080 Ti",
        ),
        seconds: 25.43982,
        dropped: 4236,
        present: Expected {
            valid: 7285,
            sum_ms: 25443.206,
            times_ms: [2.714, 8.211, 3.86, 4.191965333],
            rates_fps: [259.067357513, 238.555286274, 248.556330355, 203.506119720],
            stddev_ms: 0.198308,
            stutter: Some((0, 0.0)),
        },
        display: Expected {
            valid: 3049,
            sum_ms: 25442.727,
            times_ms: [8.308, 8.376, 8.366, 8.374],
            rates_fps: [119.531436768, 119.417243850, 119.486685200, 119.402985075],
            stddev_ms: 0.011163,
            stutter: Some((0, 0.0)),
        },
    }
    .check();
    assert_eq!(session.comment, "Test");
    assert!(
        session.created.contains("2019-03-30"),
        "created {:?}",
        session.created
    );
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn metro_opens_although_only_its_first_row_names_the_hardware() {
    // OCAT writes the PC into the first row, which has 29 fields. The other 2,501 rows have 17.
    let session = Capture {
        file: fixture(METRO),
        id: ("MetroExodus.exe", 13840, "0x00000000215D7910"),
        runtime: "DXGI",
        hardware: (
            "Intel(R) Core(TM) i9-9900K CPU @ 3.60GHz",
            "GeForce RTX 2080 Ti",
        ),
        seconds: 25.376758,
        dropped: 0,
        present: Expected {
            valid: 2502,
            sum_ms: 25386.433,
            times_ms: [6.84, 17.945, 12.668153333, 14.652213],
            rates_fps: [78.938158234, 68.249732880, 73.733045086, 61.162079511],
            stddev_ms: 0.995839,
            stutter: Some((0, 0.0)),
        },
        display: Expected {
            valid: 2502,
            sum_ms: 25387.164,
            times_ms: [7.996, 18.668, 11.56193, 12.047666333],
            rates_fps: [86.490751583, 83.034984724, 83.238718656, 63.993856590],
            stddev_ms: 0.734891,
            stutter: Some((0, 0.0)),
        },
    }
    .check();
    assert_eq!(session.comment, "Test");
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn far_cry_shows_its_stutters() {
    Capture {
        file: fixture(FAR_CRY),
        id: ("FarCryNewDawn.exe", 9208, "0x00000259DAE0BCF0"),
        runtime: "DXGI",
        hardware: ("", ""),
        seconds: 15.239176,
        dropped: 0,
        present: Expected {
            valid: 1171,
            sum_ms: 15255.999,
            times_ms: [7.854, 80.095, 16.828673333, 79.912815333],
            rates_fps: [59.422391052, 12.513701300, 29.487869428, 12.485173856],
            stddev_ms: 3.556513,
            // 70.390, 79.734 and 80.095 ms
            stutter: Some((3, 230.219)),
        },
        display: Expected {
            valid: 1171,
            sum_ms: 15262.439,
            times_ms: [8.281, 108.477, 16.74, 95.873959333],
            rates_fps: [59.737156511, 10.609874800, 28.725657997, 9.218544023],
            stddev_ms: 5.715858,
            // 75.046, 83.504 and 108.477 ms
            stutter: Some((3, 267.027)),
        },
    }
    .check();
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn stalker_presents_generated_frames_in_bursts_and_displays_them_evenly() {
    // Frame generation 2x: the intervals between presents alternate between about 0.2 and 10.7 ms.
    let session = Capture {
        file: fixture(STALKER),
        id: ("Stalker2-Win64-Shipping.exe", 17544, "0x00000277AAA711A0"),
        runtime: "Other",
        hardware: ("Intel(R) Core(TM) Ultra 9 285K", "NVIDIA GeForce RTX 5090"),
        seconds: 19.990021,
        dropped: 0,
        present: Expected {
            valid: 3652,
            sum_ms: 19990.241,
            times_ms: [0.171, 17.609, 14.576013333, 15.642591],
            rates_fps: [68.605895838, 63.928073458, 66.637790291, 60.668567615],
            stddev_ms: 5.417032,
            stutter: None,
        },
        display: Expected {
            valid: 3652,
            sum_ms: 19989.320,
            times_ms: [3.83, 12.159, 9.41887, 11.194530333],
            rates_fps: [106.169955306, 89.329353181, 99.571565680, 85.108797413],
            stddev_ms: 1.056574,
            stutter: Some((0, 0.0)),
        },
    }
    .check();
    let frames = &only_run(&session).frames;
    let latency: f64 = frames.iter().filter_map(|frame| frame.latency_ms).sum();
    assert_close(latency, 105_873.920, 1e-5, "PC latency of all frames");
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn mafia_opens_with_its_dropped_frames() {
    Capture {
        file: fixture(MAFIA),
        id: ("MafiaTheOldCountry.exe", 3736, "0x00000000795BCC70"),
        runtime: "Other",
        hardware: (
            "AMD Ryzen 7 9800X3D 8-Core Processor",
            "AMD Radeon RX 9070 XT",
        ),
        seconds: 19.980433,
        dropped: 595,
        present: Expected {
            valid: 2244,
            sum_ms: 19980.540,
            times_ms: [0.077, 26.463, 22.79734, 25.122705],
            rates_fps: [43.864767206, 39.806458448, 42.118402487, 38.621222362],
            stddev_ms: 8.910725,
            stutter: None,
        },
        display: Expected {
            valid: 1649,
            sum_ms: 19977.483,
            times_ms: [6.923, 31.089, 20.924386667, 22.702922667],
            rates_fps: [47.791233486, 44.125114664, 45.013110068, 32.165717778],
            stddev_ms: 4.102973,
            stutter: Some((1, 31.089)),
        },
    }
    .check();
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn a_header_saved_by_a_spreadsheet_keeps_its_text() {
    // Every line of the comment block ends in more than a hundred commas.
    let session = open(&fixture(RTX_SPARK));
    assert_eq!(
        session.cpu.trim(),
        "NVIDIA RTX Spark N1X (6144-core GPU  20-core CPU)"
    );
    assert_eq!(session.gpu.trim(), "NVIDIA NPU");
    assert_eq!(session.comment.trim(), "fg preset c");
    let run = only_run(&session);
    assert_eq!(
        (run.id.application.as_str(), run.id.pid),
        ("007FirstLight.exe", 21952)
    );
    assert_eq!(run.frames.len(), 149);
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn channels_a_log_never_measured_are_absent_not_zero() {
    // C6: a missing column became an array of zeros. Far Cry has none of these columns, and Mafia
    // reads "NA" for the PC latency in every row.
    check_unmeasured_channels([FAR_CRY, MAFIA], |file| open(&fixture(file)));
}

#[test]
fn absent_columns_and_na_cells_keep_optional_timings_empty() {
    check_unmeasured_channels([PRESENTMON, DUAL_GPU], sample);
}

fn check_unmeasured_channels(files: [&str; 2], read: impl Fn(&str) -> Session) {
    for file in files {
        let session = read(file);
        for frame in &only_run(&session).frames {
            let busy = [frame.gpu_busy_ms, frame.cpu_busy_ms];
            assert_eq!(busy, [None; 2], "{file} at {} s", frame.time_s);
            let others = [frame.latency_ms, frame.animation_ms];
            assert_eq!(others, [None; 2], "{file} at {} s", frame.time_s);
        }
    }
}

#[test]
fn unknown_clock_reconstructs_the_spacing_of_the_presentmon_run() {
    let timed = sample(PRESENTMON);
    let untimed = sample(NO_TIMES);
    assert!(
        untimed
            .warnings
            .iter()
            .any(|note| note.contains("no time column"))
    );
    let run = only_run(&untimed);
    assert_eq!(run.frames.len(), 1024);
    assert_close(
        spacing(run).iter().sum(),
        13.227854,
        1e-6,
        "reconstructed span",
    );
    let reference = only_run(&timed);
    for (actual, source) in run.frames.iter().zip(&reference.frames) {
        assert_eq!(actual.present_ms, source.present_ms);
        assert_eq!(actual.display_ms, source.display_ms);
        // The timestamped CSV adds one microsecond every hundred rows.
        assert_close(actual.time_s, source.time_s, 0.000011, "elapsed time");
    }
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn a_log_without_times_never_gets_a_time_axis_of_zeros() {
    let session = open(&fixture(FAR_CRY_WITHOUT_TIMES));
    let run = only_run(&session);
    assert_eq!(run.frames.len(), 1171);
    assert_close(spacing(run).iter().sum(), 15.239188, 1e-6, "seconds");
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn frameview_sensors_keep_their_level_and_never_invent_a_reading() {
    // No sensor of these PCs ever reads 0. The columns of hardware they lack are "NA" throughout,
    // and so is the battery drain in the first three rows of the laptop.
    let expected: [SensorLevels<'_>; 2] = [
        // GPU board power, CPU package power and GPU load
        (
            STALKER,
            &[("W", 296.0, 1.5), ("W", 116.9, 2.0), ("%", 89.7, 1.0)],
        ),
        // Battery drain, which may be stored as a positive discharge rate
        (RTX_SPARK, &[("W", 12.677, 0.001)]),
    ];
    check_sensor_levels(&expected, |file| open(&fixture(file)));
}

#[test]
fn padded_frameview_header_and_sparse_battery_samples_survive_import() {
    let session = sample(BATTERY);
    assert_eq!(session.cpu, "Test Mobile CPU");
    assert_eq!(session.gpu, "Test Mobile GPU");
    assert_eq!(session.comment, "Battery mode");
    assert_eq!(session.created, "2002-03-04T05:06:07");
    let run = only_run(&session);
    assert_eq!(
        (run.id.application.as_str(), run.id.pid),
        ("Mobile.exe", 1006)
    );
    assert_eq!(run.frames.len(), 144);
    check_sensor_levels(
        &[
            (
                FRAMEVIEW_2X,
                &[("W", 180., 1.), ("W", 75., 1.), ("%", 90., 1.)],
            ),
            (BATTERY, &[("W", 12.375, 0.001)]),
        ],
        sample,
    );
}

type SensorLevels<'a> = (&'a str, &'a [(&'a str, f64, f64)]);

fn check_sensor_levels(expected: &[SensorLevels<'_>], read: impl Fn(&str) -> Session) {
    for &(file, levels) in expected {
        let session = read(file);
        let run = only_run(&session);
        for track in &run.sensors {
            assert!(
                !values(track).contains(&0.0),
                "{file}: {} reads 0",
                track.name
            );
        }
        for &(unit, level, tolerance) in levels {
            let found = run.sensors.iter().any(|track| {
                track.unit == unit && (mean(&values(track)).abs() - level).abs() <= tolerance
            });
            assert!(found, "{file}: no sensor of about {level} {unit}");
        }
    }
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn an_export_reports_the_requested_timing_of_a_real_capture() {
    let session = open(&fixture(RESIDENT_EVIL));
    check_export(
        &session,
        [
            (Timing::Present, 286.324, "286.3"),
            (Timing::Display, 119.838, "119.8"),
        ],
    );
}

fn check_export(session: &Session, expected: [(Timing, f64, &str); 2]) {
    for (timing, fps, text) in expected {
        let numbers = summary_numbers(session, timing);
        assert!(
            mentions(&numbers, fps),
            "{timing:?}: no {fps} in {numbers:?}"
        );
        let html = export::html(session, timing).expect("HTML report");
        assert!(html.contains(text), "{timing:?}: no {text} in the report");
    }
}

// ---------------------------------------------------------------------------------------------
// Streams, missing values and time
// ---------------------------------------------------------------------------------------------

#[test]
fn other_processes_and_swap_chains_stay_out_of_a_run() {
    // C1, C2: one row of a second Game.exe emptied the recording of the first one, and so did a
    // longer tail on another swap chain of the same process.
    let mut rows: Vec<Row> = (0..=100).map(|i| row(10.0 * f64::from(i))).collect();
    rows.insert(
        5,
        Row {
            pid: 8,
            interval_ms: 45.0,
            ..row(45.0)
        },
    );
    rows.extend((1..=150).map(|i| Row {
        chain: "0xB2",
        interval_ms: 30.0,
        ..row(1000.0 + 30.0 * f64::from(i))
    }));
    let session = import(&live_csv(LIVE_COLUMNS, &rows));

    assert_eq!(session.runs.len(), 3, "one run per process and swap chain");
    assert_eq!(stream(&session, 8, "A1").frames.len(), 1);
    for (chain, frames, interval_ms) in [("A1", 101, 10.0), ("B2", 150, 30.0)] {
        let run = stream(&session, 7, chain);
        let m = metrics(run, Timing::Present, None);
        assert_eq!(
            (run.frames.len(), m.valid),
            (frames, frames),
            "chain {chain}"
        );
        assert_values(&[m.min_ms, m.max_ms], &[interval_ms; 2], chain);
    }

    // C5: two swap chains of one process read 66.667 FPS live and 100 FPS in the file.
    let numbers = summary_numbers(&session, Timing::Present);
    for fps in [100.0, 1000.0 / 30.0] {
        assert!(mentions(&numbers, fps), "no {fps} FPS in {numbers:?}");
    }
    let process = 251_000.0 / (101.0 * 10.0 + 150.0 * 30.0);
    let everything = 252_000.0 / (101.0 * 10.0 + 150.0 * 30.0 + 45.0);
    for pooled in [process, everything] {
        assert!(
            !mentions(&numbers, pooled),
            "pooled {pooled} FPS in {numbers:?}"
        );
    }
}

#[test]
fn a_missing_gpu_value_is_neither_zero_nor_a_lost_frame() {
    // C6: "NA" reset the live windows and became 0 ms in the file, which halved a mean of 6 ms. The
    // column PresentRuntime was taken for the time in the present call, which lost the runtime.
    let rows =
        [(0.0, "6"), (10.0, "NA"), (20.0, "0"), (30.0, "")].map(|(after_ms, gpu_busy)| Row {
            gpu_busy,
            ..row(after_ms)
        });
    let without_latency = LIVE_COLUMNS.replace("MsPCLatency,", "");
    for (columns, latency) in [(LIVE_COLUMNS, Some(12.0)), (without_latency.as_str(), None)] {
        let session = import(&live_csv(columns, &rows));
        let run = only_run(&session);
        let gpu_busy: Vec<_> = run.frames.iter().map(|frame| frame.gpu_busy_ms).collect();
        assert_eq!(gpu_busy, [Some(6.0), None, Some(0.0), None]);
        assert_eq!(metrics(run, Timing::Present, None).valid, 4);
        assert_eq!(run.runtime, "DXGI");
        for frame in &run.frames {
            assert_eq!(
                (frame.in_present_ms, frame.latency_ms),
                (Some(0.5), latency)
            );
        }
    }
}

#[test]
fn a_present_without_layer_data_has_no_layer() {
    // PresentMon writes 0 for the layer and the PresentId of a present it saw in no overlay flip.
    let rows = [None, Some(0), Some(2)].map(|layer| Row { layer, ..row(0.0) });
    let session = import(&live_csv(LIVE_COLUMNS, &rows));
    let frames = &only_run(&session).frames;
    let layers: Vec<_> = frames.iter().map(|frame| frame.layer).collect();
    assert_eq!(layers, [None, Some(0), Some(2)]);
}

#[test]
fn a_dropout_of_a_sensor_stays_a_gap() {
    // S3: 300 W, two missing readings and 100 W averaged 200 W in one report and 260 W in another.
    let mut csv = String::from(
        "Application,ProcessID,SwapChainAddress,TimeInSeconds,MsBetweenPresents,GPU0Util(%),\
         NV Pwr(W) (API),GPU1Util(%)",
    );
    for (seconds, watts) in [(5.0, "300"), (5.25, "NA"), (5.5, "NA"), (5.75, "100")] {
        csv += &format!("\nGame.exe,7,0xA1,{seconds},250,90,{watts},NA");
    }
    let session = import(&csv);
    let sensors = &only_run(&session).sensors;
    let power: Vec<_> = sensors.iter().filter(|track| track.unit == "W").collect();
    assert_eq!(power.len(), 1, "the power column of {sensors:?}");
    assert_values(&values(power[0]), &[300.0, 100.0], "power");
    for track in sensors {
        assert!(
            !values(track).contains(&0.0),
            "{} reads 0 for a missing value",
            track.name
        );
    }
}

#[test]
fn intervals_that_are_no_positive_number_do_not_count() {
    // C5: presents of 10, 0 and 10 ms read 150 FPS in one place and 100 FPS in another.
    let m = summarize(&[10.0, 0.0, 10.0, -5.0, f64::NAN, f64::INFINITY]);
    assert_eq!((m.valid, m.missing), (2, 4));
    assert_values(
        &[m.min_ms, m.max_ms, m.avg_fps],
        &[10.0, 10.0, 100.0],
        "two frames",
    );

    let nothing: [&[f64]; 3] = [&[], &[0.0, -1.0], &[f64::NAN, f64::INFINITY]];
    for intervals in nothing {
        assert!(is_empty(analysis::summarize(intervals)), "{intervals:?}");
    }
}

#[test]
fn a_timing_source_is_never_replaced_by_another_one() {
    // C5: three presents of 10 ms, of which the second never reached the screen.
    for dropped in [None, Some(0.0)] {
        let mut run = steady(7, 10.0, 3);
        for (frame, display_ms) in run.frames.iter_mut().zip([Some(20.0), dropped, Some(20.0)]) {
            frame.display_ms = display_ms;
        }
        let presented = metrics(&run, Timing::Present, None);
        assert_eq!((presented.valid, presented.missing), (3, 0));
        assert_close(presented.avg_fps, 100.0, 1e-9, "presented");
        let displayed = metrics(&run, Timing::Display, None);
        assert_eq!((displayed.valid, displayed.missing), (2, 1));
        assert_close(displayed.avg_fps, 50.0, 1e-9, "displayed");
    }

    let run = steady(7, 10.0, 3);
    assert!(is_empty(analysis::analyze(&run, Timing::Display, None)));
    assert!(points(&run, Timing::Display, None).1.is_empty());
}

#[test]
fn a_series_keeps_every_value_at_its_own_time() {
    let mut run = run_of(&[(0.0, 10.0), (0.02, 20.0), (0.05, 30.0), (0.09, 40.0)]);
    run.frames[1].present_ms = None;
    let (times, intervals) = points(&run, Timing::Present, None);
    assert_values(&times, &[0.0, 0.05, 0.09], "times");
    assert_values(&intervals, &[10.0, 30.0, 40.0], "intervals");
    let (times, intervals) = points(&run, Timing::Present, window(0.02, 0.05));
    assert_values(&times, &[0.05], "times in the window");
    assert_values(&intervals, &[30.0], "intervals in the window");
}

#[test]
fn a_window_includes_both_ends_and_a_long_run_its_last_frame() {
    // P4: a summary that ended at 1,000 s read 100 FPS for a run of 60 FPS.
    let run = run_of(&[(999.99, 10.0), (1000.0, 10.0), (1000.03, 30.0)]);
    for (range, valid, fps) in [
        (None, 3, 60.0),
        (window(999.99, 1000.0), 2, 100.0),
        (window(1000.0, 1000.03), 2, 50.0),
        (window(1000.0, 1000.0), 1, 100.0),
    ] {
        let m = metrics(&run, Timing::Present, range);
        assert_eq!(m.valid, valid, "{range:?}");
        assert_close(m.avg_fps, fps, 1e-9, &format!("{range:?}"));
    }
    let later = analysis::analyze(&run, Timing::Present, window(1001.0, 2000.0));
    assert!(is_empty(later));

    let numbers = summary_numbers(&session_of("Long run", vec![run]), Timing::Present);
    assert!(mentions(&numbers, 60.0), "{numbers:?}");
}

#[test]
fn frames_may_share_a_start_time() {
    // C2: PresentMon gives the frames of a generated group one start time. Three equal times were
    // spread to 0, 0.1 and 0.1 ms.
    let session = import(&live_csv(LIVE_COLUMNS, &[0.0, 0.0, 0.0, 10.0].map(row)));
    assert_values(&spacing(only_run(&session)), &[0.0, 0.0, 0.01], "spacing");
}

#[test]
fn a_time_column_is_read_in_its_own_unit() {
    for (column, per_second) in [
        ("TimeInSeconds", 1.0),
        ("TimeInMs", 1000.0),
        ("CPUStartQPCTimeInMs", 1000.0),
        ("CPUStartTimeInMs", 1000.0),
    ] {
        let mut csv = format!("Application,ProcessID,SwapChainAddress,{column},MsBetweenPresents");
        for seconds in [10.0, 10.25, 10.5, 10.75] {
            csv += &format!("\nGame.exe,7,0xA1,{},250", seconds * per_second);
        }
        let session = import(&csv);
        assert_values(&spacing(only_run(&session)), &[0.25; 3], column);
    }
}

#[test]
fn columns_are_found_by_name_and_quoted_text_stays_one_field() {
    // C6: a reordered column or a comma in a name shifted the values of a whole row.
    let session = import(concat!(
        "MsBetweenPresents,Application,SwapChainAddress,MsGPUBusy,ProcessID,TimeInSeconds\n",
        "10,\"Game, \"\"Deluxe\"\".exe\",0xA1,6,7,1.00\n",
        "20,\"Game, \"\"Deluxe\"\".exe\",0xA1,7,7,1.02\n",
    ));
    let run = only_run(&session);
    assert_eq!(run.id.application, "Game, \"Deluxe\".exe");
    assert_eq!(run.id.pid, 7);
    assert_eq!(run.frames.len(), 2);
    for (frame, (present_ms, gpu_busy_ms)) in run.frames.iter().zip([(10.0, 6.0), (20.0, 7.0)]) {
        assert_eq!(frame.present_ms, Some(present_ms));
        assert_eq!(frame.gpu_busy_ms, Some(gpu_busy_ms));
    }
}

#[test]
fn a_log_cut_off_in_its_last_row_keeps_the_others() {
    let rows: Vec<Row> = (0..10).map(|i| row(10.0 * f64::from(i))).collect();
    let csv = live_csv(LIVE_COLUMNS, &rows);
    let last = csv.trim_end().rfind('\n').expect("several rows") + 1;
    let session = import(&csv[..last + "Game.exe,7,0xA1,DXGI,0".len()]);
    let m = metrics(only_run(&session), Timing::Present, None);
    assert_eq!(m.valid, 9);
    assert_close(m.avg_fps, 100.0, 1e-9, "average");
}

#[test]
fn application_timing_spans_the_generated_frames() {
    // Leaving the generated intervals out instead would shorten the run and raise the frame rate.
    let plain: Vec<Row> = (0..40).map(|i| row(10.0 * f64::from(i))).collect();
    let mut even = plain.clone();
    for row in even.iter_mut().skip(1).step_by(2) {
        row.frame_type = "AMD FSR-FG";
    }
    // A pair as PresentMon reports it: one start time, the generated frame 19.9 ms after the pair
    // before and the rendered one 0.1 ms after it.
    let pair = |i: i32| {
        let rendered = Row {
            interval_ms: 0.1,
            ..row(20.0 * f64::from(i))
        };
        let generated = Row {
            interval_ms: 19.9,
            frame_type: "Intel XeSS-FG",
            ..rendered
        };
        [generated, rendered]
    };
    let pairs: Vec<Row> = (0..20).flat_map(pair).collect();
    for (name, rows, rendered_fps) in [
        ("no generation", plain, 100.0),
        ("even", even, 50.0),
        ("pairs", pairs, 50.0),
    ] {
        let session = import(&live_csv(LIVE_COLUMNS, &rows));
        let run = only_run(&session);
        let presented = metrics(run, Timing::Present, None);
        assert_eq!(presented.valid, 40, "{name}");
        assert_close(presented.avg_fps, 100.0, 1e-6, name);
        let rendered = metrics(run, Timing::Application, None);
        assert_close(rendered.avg_fps, rendered_fps, 1e-6, name);
        assert_close(rendered.max_ms, 1000.0 / rendered_fps, 1e-6, name);
    }
}

// ---------------------------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------------------------

#[test]
fn an_even_average_does_not_hide_uneven_pacing() {
    // The control of the review: 10 ms against alternating 6 and 14 ms, both 100 FPS on average.
    let even = vec![10.0; 100];
    let uneven = [6.0, 14.0].repeat(50);
    for (intervals, slowest_ms) in [(even, 10.0), (uneven, 14.0)] {
        let m = summarize(&intervals);
        assert_close(m.avg_fps, 100.0, 1e-9, "average");
        let times_ms = [m.max_ms, m.p99_ms, m.p999_ms];
        assert_values(&times_ms, &[slowest_ms; 3], "maximum, P99, P99.9");
        let rates_fps = [m.p1_fps, m.p01_fps, m.low1_fps, m.low01_fps];
        assert_values(
            &rates_fps,
            &[1000.0 / slowest_ms; 4],
            "P1, P0.1, 1% low, 0.1% low",
        );
        // 4 ms for a population, 4.02 ms for a sample
        assert_close(m.stddev_ms, slowest_ms - 10.0, 0.03, "deviation");
        assert_eq!((m.stutter_count, m.stutter_ms), (0, 0.0));
    }
}

#[test]
fn averages_are_weighted_by_time() {
    // The mean of 100 and 33.3 FPS is 66.7, but two frames in 40 ms are 50 FPS.
    let m = summarize(&[10.0, 30.0]);
    assert_values(&[m.mean_ms, m.avg_fps], &[20.0, 50.0], "two frames");

    // The control of the review, for which the original reads a P1 of 66.833 FPS.
    let mut intervals = vec![10.0; 99];
    intervals.push(20.0);
    let m = summarize(&intervals);
    assert_close(m.avg_fps, 100_000.0 / 1010.0, 1e-9, "average");
    let rates_fps = [m.p1_fps, m.p01_fps, m.low1_fps, m.low01_fps];
    assert_values(
        &rates_fps,
        &[66.833333333, 50.0, 50.0, 50.0],
        "P1, P0.1, 1% low, 0.1% low",
    );
    assert_values(&[m.p99_ms, m.p999_ms], &[16.633333333, 20.0], "P99, P99.9");
}

#[test]
fn a_frame_limit_does_not_hide_the_slowest_frames() {
    // 60 FPS with thirty hitches. The 99 % percentile is the frame time of the limit, so a mean
    // of all frames at or above it was that of the run: 58.5 FPS as the 1% low.
    let mut intervals = vec![16.667; 6000];
    for hitch in 0..30 {
        intervals[100 + 190 * hitch] = 100.0;
    }
    let m = summarize(&intervals);
    let average = 6_000_000.0 / (5970.0 * 16.667 + 30.0 * 100.0);
    assert_close(m.avg_fps, average, 1e-9, "average");
    let low = 60_000.0 / (30.0 * 100.0 + 30.0 * 16.667);
    assert_values(&[m.low1_fps, m.low01_fps], &[low, 10.0], "1% and 0.1% low");

    // The simulated limit spaces the frames evenly, but none of the slow ones gets faster.
    let work: Vec<f64> = (0_u32..7000)
        .map(|index| match index % 200 {
            50 => 25.0,
            _ => 7.0 + 0.5 * f64::from(index % 5),
        })
        .collect();
    for policy in [
        pacer::Policy::Cadence,
        pacer::Policy::Balanced,
        pacer::Policy::Strict,
    ] {
        let trial = pace_lab::Trial::with_policy(90.0, &work, policy).expect("a simulation");
        let runs = trial.comparison().runs;
        let [alone, limited] = [0, 1].map(|index| metrics(&runs[index], Timing::Present, None));
        assert_close(alone.low1_fps, 1000.0 / 17.0, 1e-9, "work alone");
        assert!(limited.low1_fps < alone.low1_fps, "{policy:?}: {limited:?}");
    }
}

#[test]
fn a_stutter_counts_with_its_whole_time() {
    // C12: a stutter of 40 ms was shown as 30 ms, because its share was applied to another total.
    let m = summarize(&[10.0, 10.0, 40.0]);
    assert_eq!(m.stutter_count, 1);
    assert_values(
        &[m.stutter_ms, m.stutter_pct],
        &[40.0, 100.0 * 40.0 / 60.0],
        "short run",
    );

    let mut intervals = vec![10.0; 401];
    intervals[200] = 100.0;
    let m = summarize(&intervals);
    assert_eq!(m.stutter_count, 1);
    assert_values(
        &[m.stutter_ms, m.stutter_pct],
        &[100.0, 100.0 * 100.0 / 4100.0],
        "long run",
    );
}

#[test]
fn a_low_integral_ends_with_the_frame_that_reaches_its_share() {
    // C11: one frame of 10 ms is exactly 1% of a second, 0.2% of five and 0.1% of ten. The original
    // went on to the next frame and read 200 FPS.
    for (total_ms, share) in [(1000.0, 0.01), (5000.0, 0.002), (10_000.0, 0.001)] {
        for (slowest_ms, fps) in [(9.999, 200.0), (10.0, 100.0), (10.001, 1000.0 / 10.001)] {
            let mut intervals = vec![5.0; (total_ms / 5.0) as usize - 2];
            intervals.push(slowest_ms);
            let low = analysis::low_integral_fps(&intervals, share).expect("valid intervals");
            assert_close(low, fps, 1e-9, &format!("{slowest_ms} ms of {total_ms} ms"));
        }
    }
}

#[test]
fn a_histogram_counts_every_frame_once() {
    // C10: the numbers from 1 to 11 made 12 entries, and three equal intervals no class at all.
    let intervals: Vec<f64> = (1..=11).map(f64::from).collect();
    let classes = analysis::histogram(&intervals, 4);
    assert_eq!(
        classes.iter().map(|class| class.2).sum::<usize>(),
        11,
        "{classes:?}"
    );
    assert_eq!((classes[0].0, classes[classes.len() - 1].1), (1.0, 11.0));

    let equal = analysis::histogram(&[10.0; 3], 4);
    assert_eq!(
        equal.iter().map(|class| class.2).sum::<usize>(),
        3,
        "{equal:?}"
    );
    let nothing = analysis::histogram(&[0.0, f64::NAN], 4);
    assert_eq!(
        nothing.iter().map(|class| class.2).sum::<usize>(),
        0,
        "{nothing:?}"
    );
}

#[test]
fn power_is_averaged_over_time_and_not_over_gaps() {
    // C9: 15 readings of 100 W and five of 400 W, 100 ms apart. The original added up watts until
    // it had 2,000 of them instead of 2 s, so its average ended at 400 W.
    let step = (0..20).map(|i| {
        (
            f64::from(i) / 10.0,
            Some(if i < 15 { 100.0 } else { 400.0 }),
        )
    });
    let averages = sensors::moving_average(&track("GPU Power", step), 2.0);
    let last = averages.last().and_then(|sample| sample.value);
    assert_close(last.expect("an average"), 175.0, 1e-9, "average of 2 s");

    // S3: with the gaps filled from the readings beside them, 200 W became 260 W, and a range in
    // which nothing was read got the power of another time.
    let gaps = [
        (0.0, None),
        (0.25, Some(300.0)),
        (0.5, None),
        (0.75, None),
        (1.0, Some(100.0)),
    ];
    let power = track("GPU Power", gaps);
    let summary = sensors::summarize(&power, None).expect("two readings");
    assert_eq!((summary.valid, summary.missing), (2, 3));
    assert_close(summary.mean, 200.0, 1e-9, "mean");
    assert!(sensors::summarize(&power, window(0.4, 0.9)).is_none());
}

#[test]
fn efficiency_needs_a_reading_of_the_power() {
    // C7: without any data of the GPU the original showed the plain frame rate as that of the GPU.
    let mut run = steady(7, 10.0, 100);
    assert_eq!(sensors::fps_per_10w(&run, None, 100.0), None);
    run.sensors = vec![track("GPU Power", [(0.0, Some(250.0)), (0.5, Some(250.0))])];
    let efficiency = sensors::fps_per_10w(&run, None, 100.0);
    assert_close(efficiency.expect("a reading"), 4.0, 1e-9, "FPS per 10 W");
}

// ---------------------------------------------------------------------------------------------
// Trimming and combining
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn trimming_a_real_capture_keeps_exactly_the_selected_frames() {
    // Frames 111 to 430 lie from 2 to 6 s. The next ones are 0.9 ms or more outside.
    check_trim(
        &open(&fixture(FAR_CRY)),
        320,
        3.984044,
        [3996.653, 3997.096],
        [111, 740],
        [1.991748, 9.238303],
    );
}

#[test]
fn trimming_the_csv_preserves_both_clocks_and_splits_the_remaining_frames() {
    // Zero-based rows 153 to 461 lie in the selected four seconds.
    check_trim(
        &sample(PRESENTMON),
        309,
        3.993030,
        [4006.168, 4006.918],
        [153, 562],
        [1.993672, 7.217007],
    );
}

fn check_trim(
    session: &Session,
    count: usize,
    span: f64,
    sums: [f64; 2],
    outside: [usize; 2],
    spans: [f64; 2],
) {
    let run = only_run(session);
    let start = run.frames[0].time_s;
    let range = Window {
        start_s: start + 2.0,
        end_s: start + 6.0,
    };
    let cut = edit::cut(run, range).expect("trimmed run");

    assert_eq!((&cut.id, &cut.runtime), (&run.id, &run.runtime));
    assert_close(spacing(&cut).iter().sum(), span, 1e-6, "seconds");
    for (timing, sum_ms) in [Timing::Present, Timing::Display].into_iter().zip(sums) {
        let selected = metrics(run, timing, Some(range));
        assert_eq!(metrics(&cut, timing, None), selected, "{timing:?}");
        assert_eq!(selected.valid, count);
        assert_close(
            selected.avg_fps,
            count as f64 * 1000.0 / sum_ms,
            1e-6,
            "average",
        );
    }

    // C8: the inverse cut keeps the frames before and after the range, and no interval across it.
    let rest = edit::exclude(run, range).expect("runs beside the range");
    let frames: Vec<_> = rest.iter().map(|run| run.frames.len()).collect();
    assert_eq!(frames, outside);
    for (run, seconds) in rest.iter().zip(spans) {
        assert_close(
            spacing(run).iter().sum(),
            seconds,
            1e-6,
            "seconds beside the range",
        );
    }
}

#[test]
fn trimming_cuts_sensors_on_their_own_clock() {
    // C8: the last five frames of a run kept all twenty power readings and averaged 175 W, although
    // the power was 400 W throughout the kept part.
    let tenths = |i: i32| f64::from(i) / 10.0;
    let mut run = run_of(&(0..20).map(|i| (tenths(i), 100.0)).collect::<Vec<_>>());
    let gpu = (0..20).map(|i| (tenths(i), Some(if i < 15 { 100.0 } else { 400.0 })));
    let cpu = [
        (0.7, Some(60.0)),
        (1.6, None),
        (1.75, Some(90.0)),
        (2.5, Some(95.0)),
    ];
    run.sensors = vec![track("GPU Power", gpu), track("CPU Package", cpu)];
    let cut = edit::cut(
        &run,
        Window {
            start_s: 1.5,
            end_s: 1.9,
        },
    )
    .expect("trimmed run");

    assert_values(&spacing(&cut), &[0.1; 4], "frames");
    let (times, watts) = readings(&cut, "GPU Power");
    assert_values(&times, &[0.0, 0.1, 0.2, 0.3, 0.4], "times of the GPU power");
    assert_values(&watts, &[400.0; 5], "GPU power");
    let (times, watts) = readings(&cut, "CPU Package");
    assert_values(&times, &[0.25], "times of the CPU power");
    assert_values(&watts, &[90.0], "CPU power");
}

#[test]
fn a_window_without_frames_trims_to_nothing() {
    let run = steady(7, 10.0, 100);
    for (start_s, end_s) in [(5.0, 6.0), (0.5, 0.2), (f64::NAN, f64::NAN)] {
        // An error is the better answer, a run with frames would be a wrong one.
        if let Ok(cut) = edit::cut(&run, Window { start_s, end_s }) {
            assert!(cut.frames.is_empty(), "{start_s} to {end_s} s");
        }
    }
}

#[test]
fn edits_keep_the_real_spacing_of_the_frames() {
    // C8: frames at 0, 20 and 50 ms with intervals of 10, 20 and 30 ms moved to 0, 10 and 30 ms.
    let rows =
        [(0.0, 10.0), (20.0, 20.0), (50.0, 30.0), (90.0, 40.0)].map(|(after_ms, interval_ms)| {
            Row {
                interval_ms,
                ..row(after_ms)
            }
        });
    let session = import(&live_csv(LIVE_COLUMNS, &rows));
    let run = only_run(&session);
    assert_values(&spacing(run), &[0.02, 0.03, 0.04], "imported");

    // The range starts between two frames, so that rounding does not decide.
    let start_s = run.frames[0].time_s + 0.01;
    let cut = edit::cut(
        run,
        Window {
            start_s,
            end_s: start_s + 1.0,
        },
    )
    .expect("trimmed run");
    assert_values(&spacing(&cut), &[0.03, 0.04], "trimmed");

    let combined = edit::combine(&[&session, &session], "Twice").expect("combined runs");
    assert_eq!(combined.runs.len(), 2);
    for run in &combined.runs {
        assert_values(&spacing(run), &[0.02, 0.03, 0.04], "combined");
    }
}

#[test]
fn combining_keeps_every_run_whole() {
    // C8, S3: one run without sensors erased the sensors of all others, and readings moved onto its
    // time axis.
    let bare = session_of("Without sensors", vec![steady(8, 100.0, 30)]);
    let mut run = steady(7, 10.0, 100);
    let power = [
        (0.0, None),
        (0.25, Some(300.0)),
        (0.5, None),
        (0.75, Some(100.0)),
    ];
    run.sensors = vec![track("GPU Power", power)];
    let logged = session_of("With sensors", vec![run]);
    let combined = edit::combine(&[&bare, &logged], "Both").expect("combined runs");

    assert_eq!(combined.title, "Both");
    assert_eq!(combined.runs.len(), 2);
    for (before, after) in [&bare.runs[0], &logged.runs[0]]
        .into_iter()
        .zip(&combined.runs)
    {
        assert_eq!(after.id, before.id);
        assert_values(&spacing(after), &spacing(before), "frames");
        let whole = metrics(before, Timing::Present, None);
        assert_eq!(metrics(after, Timing::Present, None), whole);
        let (before, after) = (readings(before, "GPU Power"), readings(after, "GPU Power"));
        assert_values(&after.0, &before.0, "times of the readings");
        assert_values(&after.1, &before.1, "readings");
    }

    // 10 FPS for 3 s and 100 FPS for 1 s are 32.5 FPS together. Their plain mean is 55.
    let together = analysis::analyze_runs(&combined.runs, Timing::Present, None);
    let together = together.expect("metrics of both runs");
    assert_eq!(together.valid, 130);
    assert_close(together.avg_fps, 32.5, 1e-9, "average of both runs");
    let numbers = summary_numbers(&combined, Timing::Present);
    assert!(
        mentions(&numbers, 10.0) && mentions(&numbers, 100.0),
        "{numbers:?}"
    );
    assert!(
        !mentions(&numbers, 55.0),
        "a mean of two averages in {numbers:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------------------------

type Save = fn(&Path, &Session) -> anyhow::Result<()>;

/// The session after it was saved and opened again.
fn reopened(session: &Session, save: Save) -> Session {
    let folder = temporary_folder();
    let path = folder.path().join("record.json");
    save(&path, session).expect("saved record");
    open(&path)
}

/// Include separate and combined recordings with drops, sensors and burst timing.
fn captures() -> Vec<Session> {
    let files = [HEADER, DUAL_GPU, PRESENTMON, FRAMEVIEW_2X, BATTERY, OCAT];
    let mut captures: Vec<Session> = files.map(sample).into();
    let both = edit::combine(
        &[&captures[2], &captures[3]],
        "Conventional and burst timing",
    );
    captures.push(both.expect("combined runs"));
    captures
}

#[test]
fn an_archive_reads_back_exactly() {
    // A JSON reader that rounds twice changes each of the first three values.
    let digits = [
        3.7673384983993885,
        14.645790643329173,
        58.810490849554924,
        1.0 / 3.0,
    ];
    let full = Frame {
        time_s: digits[0],
        present_ms: Some(digits[1]),
        display_ms: Some(digits[2]),
        gpu_busy_ms: Some(digits[3]),
        cpu_busy_ms: Some(1e-12),
        latency_ms: Some(12.5),
        animation_ms: Some(-0.25),
        in_present_ms: Some(0.5),
        until_displayed_ms: Some(16.0),
        render_complete_ms: Some(8.0),
        qpc_ms: Some(123_456_789.012_345),
        dropped: Some(true),
        frame_type: Some("Intel XeSS-FG".into()),
        present_mode: Some("Hardware: Independent Flip".into()),
        sync_interval: Some(-1),
        tearing: Some(true),
        layer: Some(2),
    };
    // A measured 0 or false is something else than no measurement.
    let zeros = Frame {
        time_s: 4.0,
        present_ms: Some(0.0),
        gpu_busy_ms: Some(0.0),
        dropped: Some(false),
        frame_type: Some(String::new()),
        sync_interval: Some(0),
        tearing: Some(false),
        layer: Some(0),
        ..Default::default()
    };
    let nothing = Frame {
        time_s: 5.0,
        ..Default::default()
    };
    let notes =
        json!({ "nested": { "list": [1, 2.5, null, true, "\"\\\n"] }, "text": "Ω 录制 🎮" });
    let notes = BTreeMap::from([("notes".to_owned(), notes)]);
    let run = Run {
        id: StreamId {
            application: "Game.exe".into(),
            pid: u32::MAX,
            swap_chain: "0xA1".into(),
        },
        runtime: "DXGI".into(),
        frames: vec![full, zeros, nothing],
        sensors: vec![track(
            "GPU Power",
            [(-0.031, None), (0.219, Some(digits[2]))],
        )],
        extras: notes.clone(),
    };
    let session = Session {
        title: "Spiel \"Ω\" \\ 录制 🎮".into(),
        comment: "two\nlines".into(),
        created: "2026-12-30T01:02:03.456+01:00".into(),
        cpu: "CPU".into(),
        gpu: "GPU".into(),
        runs: vec![run, Run::default()],
        metadata: notes,
        warnings: vec!["One row was skipped".into()],
    };

    assert_eq!(reopened(&session, storage::save_archive), session);

    for session in captures() {
        check_archive(&session);
    }
}

fn check_archive(session: &Session) {
    let read = reopened(session, storage::save_archive);
    assert!(read == *session, "{} is not the same", session.title);
}

/// What a record in the format of the original application has to keep of a session.
fn content(mut session: Session, warnings: usize) -> Value {
    for run in &mut session.runs {
        // The sensors of a run share their times there, so each has an empty sample where only
        // others were read.
        for track in &mut run.sensors {
            track.samples.retain(|sample| sample.value.is_some());
        }
        // It may forget that no frame was dropped.
        if run.frames.iter().all(|frame| frame.dropped != Some(true)) {
            for frame in &mut run.frames {
                frame.dropped = None;
            }
        }
    }
    // It adds details of its own, a time zone to the date and notes about what was read.
    session.metadata.clear();
    session.created.truncate("2026-12-30T01:02:03".len());
    session.warnings.truncate(warnings);
    serde_json::to_value(session).expect("JSON")
}

#[test]
fn a_saved_capture_keeps_every_frame_and_reading() {
    for session in captures() {
        check_saved_capture(session);
    }
}

fn check_saved_capture(session: Session) {
    let (title, warnings) = (session.title.clone(), session.warnings.len());
    let saved = reopened(&session, storage::save_new);
    let (before, after) = (content(session, warnings), content(saved, warnings));
    let changed = differences(&before, &after, 1e-9);
    assert!(changed.is_empty(), "{title}: {changed:#?}");
}

#[test]
fn a_saved_capture_gives_the_same_results() {
    check_saved_results(&captures());
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn original_captures_survive_archive_and_legacy_round_trips() {
    let files = [RESIDENT_EVIL, MAFIA, FAR_CRY, STALKER];
    let mut sessions: Vec<_> = files.map(|file| open(&fixture(file))).into();
    let both = edit::combine(&[&sessions[2], &sessions[3]], "Far Cry and Stalker");
    sessions.push(both.expect("combined runs"));
    check_saved_results(&sessions);
    for session in sessions {
        check_archive(&session);
        check_saved_capture(session);
    }
}

fn check_saved_results(sessions: &[Session]) {
    // S3: how much of a run its sensors cover, and what they read on average, must not depend on
    // whether the record was saved in between.
    let mut changed = Vec::new();
    for session in sessions {
        let saved = reopened(session, storage::save_new);
        for timing in [Timing::Present, Timing::Display] {
            let (before, after) = (summary(session, timing), summary(&saved, timing));
            let mut places = differences(&before, &after, 1e-4);
            // The empty samples may be counted. That no frame was dropped may be forgotten.
            places.remove("/runs/*/sensors/*/missing");
            places.retain(|place, change| {
                !(place == "/runs/*/dropped_frames" && change == "0 became null")
            });
            if !places.is_empty() {
                changed.push((session.title.clone(), timing, places));
            }
        }
    }
    assert!(changed.is_empty(), "{changed:#?}");
}

#[test]
fn a_saved_record_never_claims_that_no_frame_was_dropped() {
    // Current PresentMon logs do not tell. A record that says "false" for every frame makes a
    // report state that none was dropped.
    let session = import(&live_csv(LIVE_COLUMNS, &[0.0, 10.0, 20.0].map(row)));
    let mut record = Vec::new();
    session_json::write(&mut record, &session).expect("written record");
    let read = session_json::read(record.as_slice()).expect("read record");
    for session in [session, read] {
        let frames = &only_run(&session).frames;
        let dropped: Vec<_> = frames.iter().map(|frame| frame.dropped).collect();
        assert_eq!(dropped, [None; 3]);
    }
}

#[test]
fn saving_never_replaces_a_file() {
    // C4: a second record of the same name replaced the first one.
    let folder = temporary_folder();
    let path = folder.path().join("record.json");
    let first = session_of("First", vec![steady(7, 10.0, 10)]);
    let second = session_of("Second", vec![steady(7, 20.0, 10)]);
    storage::save_new(&path, &first).expect("first save");
    let bytes = fs::read(&path).expect("first record");
    assert!(
        storage::save_new(&path, &second).is_err(),
        "the name is taken"
    );
    assert!(fs::read(&path).expect("first record") == bytes, "it stays");
    assert_eq!(open(&path).title, "First");
    assert_eq!(
        files(folder.path()),
        [path],
        "a refused save leaves nothing behind"
    );
}

#[test]
fn records_saved_at_the_same_moment_all_survive() {
    // C4: file names carried whole seconds, so two records of one second shared a name.
    const SAVES: usize = 8;
    let folder = temporary_folder();
    let directory = folder.path();
    let start = Barrier::new(SAVES);
    let save = |i: usize| {
        let mut session = session_of("Game", vec![steady(7, 10.0, 10)]);
        session.comment = format!("save {i}");
        start.wait();
        storage::save_unique(directory, &session).expect("saved record")
    };
    let paths: Vec<PathBuf> = thread::scope(|scope| {
        let saves: Vec<_> = (0..SAVES).map(|i| scope.spawn(move || save(i))).collect();
        let paths = saves
            .into_iter()
            .map(|save| save.join().expect("saving thread"));
        paths.collect()
    });

    let distinct: BTreeSet<_> = paths.iter().collect();
    assert_eq!(distinct.len(), SAVES, "{paths:?}");
    assert_eq!(
        files(directory).len(),
        SAVES,
        "no other files are left behind"
    );
    for (i, path) in paths.iter().enumerate() {
        let comment = open(path).comment;
        assert_eq!(comment, format!("save {i}"), "{}", path.display());
    }
}

#[test]
fn a_title_never_steers_a_save_out_of_its_folder() {
    // D2: file names were made of text from the record, which may come from someone else.
    let outside = temporary_folder();
    let folder = outside.path().join("records");
    fs::create_dir(&folder).expect("record folder");
    let long = "x".repeat(400);
    let titles = [
        "..\\..\\escape",
        "../../escape",
        "C:\\escape",
        "a/b\\c:d*e?f\"g<h>i|j\nk\u{0}",
        "NUL",
        "con.txt",
        " . ",
        "",
        "录制 🎮",
        long.as_str(),
    ];
    for title in titles {
        let session = session_of(title, vec![steady(7, 10.0, 10)]);
        let path = match storage::save_unique(&folder, &session) {
            Ok(path) => path,
            Err(error) => panic!("{title:?}: {error:#}"),
        };
        let parent = path.parent().expect("folder of the record");
        let parent = fs::canonicalize(parent).expect("folder of the record");
        assert_eq!(
            parent,
            fs::canonicalize(&folder).expect("record folder"),
            "{title:?}"
        );
        assert_eq!(open(&path).title, title);
    }
    assert_eq!(files(&folder).len(), titles.len());
    assert_eq!(
        files(outside.path()),
        [folder],
        "nothing beside the record folder"
    );
}

#[test]
fn damaged_files_are_no_records() {
    let folder = temporary_folder();
    let write = |name: &str, bytes: &[u8]| {
        let path = folder.path().join(name);
        fs::write(&path, bytes).expect("test file");
        path
    };
    let whole = folder.path().join("whole.json");
    storage::save_new(&whole, &session_of("Whole", vec![steady(7, 10.0, 10)])).expect("record");
    let whole = fs::read(whole).expect("record");
    let half = write("half.json", &whole[..whole.len() / 2]);
    assert!(storage::open(&half).is_err(), "half a record");
    assert!(
        storage::open(&folder.path().join("missing.json")).is_err(),
        "no file"
    );

    let header = format!("{LIVE_COLUMNS}\n");
    for path in [
        write("empty.json", b""),
        write("empty.csv", b""),
        write("other.json", b"{\"name\": \"value\"}"),
        write("other.csv", b"Name,Value\nfirst,1\nsecond,2\n"),
        write("text.csv", b"This is not a capture.\n"),
        write("header.csv", header.as_bytes()),
    ] {
        // An error is the better answer, frames would be invented.
        if let Ok(session) = storage::open(&path) {
            let frames: usize = session.runs.iter().map(|run| run.frames.len()).sum();
            assert_eq!(frames, 0, "{}", path.display());
        }
    }
}

#[test]
fn a_file_may_have_a_byte_order_mark_or_an_extension_in_capitals() {
    // PowerShell and spreadsheets add the mark. D3: the old record list missed other spellings.
    let folder = temporary_folder();
    let csv = live_csv(LIVE_COLUMNS, &[row(0.0), row(10.0)]);
    let path = folder.path().join("CAPTURE.CSV");
    fs::write(&path, format!("\u{feff}{csv}")).expect("test file");
    let session = open(&path);
    let run = only_run(&session);
    assert_eq!(
        (run.id.application.as_str(), run.frames.len()),
        ("Game.exe", 2)
    );

    let saved = folder.path().join("saved.json");
    let renamed = folder.path().join("RECORD.JSON");
    storage::save_new(&saved, &session).expect("saved record");
    fs::rename(&saved, &renamed).expect("renamed record");
    assert_eq!(only_run(&open(&renamed)).frames.len(), 2);
}

// ---------------------------------------------------------------------------------------------
// Records of the original application
// ---------------------------------------------------------------------------------------------

/// Opens a record as CapFrameX 1.9 writes it: UTF-8 with a byte order mark, one array per channel,
/// "NaN" as text for a missing number and no process ID. `more` replaces fields of its run.
#[track_caller]
fn open_original(more: &[(&str, Value)]) -> Session {
    let times: Vec<f64> = (0..=100).map(|i| f64::from(i) / 100.0).collect();
    let count = times.len();
    // The second frame never reached the screen.
    let mut display = vec![10.0; count];
    display[1] = 0.0;
    display[2] = 20.0;
    let mut dropped = vec![false; count];
    dropped[1] = true;
    let mut latency = vec![json!(12.0); count];
    latency[1] = json!("NaN");
    let frames = json!({
        "TimeInSeconds": times,
        "MsBetweenPresents": vec![10.0; count],
        "MsInPresentAPI": vec![0.5; count],
        "MsBetweenDisplayChange": display,
        "MsUntilRenderComplete": vec![0.0; count],
        "MsUntilDisplayed": vec![15.0; count],
        "QPCTime": vec![0.0; count],
        "PresentMode": vec![3; count],
        "AllowsTearing": vec![1; count],
        "SyncInterval": vec![0; count],
        "Dropped": dropped,
        "FrameType": vec!["Application"; count],
        "PcLatency": latency,
        "AnimationError": vec!["NaN"; count],
        "GpuActive": vec![6.0; count],
        "CpuActive": vec![3.0; count],
        "LayerIndex": [],
    });
    // The first measurement may lie before the first frame and lack values.
    let sensors = json!({
        "MeasureTime": {
            "Name": "MeasureTime",
            "Type": "Time",
            "StableIdentifier": null,
            "Values": [-0.031, 0.219, 0.469, 0.719, 0.969],
        },
        "BetweenMeasureTime": {
            "Name": "BetweenMeasureTime",
            "Type": "Time",
            "StableIdentifier": null,
            "Values": [-0.031, 0.25, 0.25, 0.25, 0.25],
        },
        "/gpu-nvidia/0/power/0": {
            "Name": "GPU Power",
            "Type": "Power",
            "StableIdentifier": "gpu-nvidia/power/gpu power",
            "Values": ["NaN", 300.0, "NaN", "NaN", 100.0],
        },
    });
    let mut run = json!({
        "Hash": "91",
        "PresentMonRuntime": "DXGI",
        "CaptureData": frames,
        "SensorData": null,
        "SensorData2": sensors,
        "RTSSFrameTimes": null,
        "PmdGpuPower": null,
        "PmdCpuPower": null,
        "PmdSystemPower": null,
        "SampleTime": 100,
    });
    for (field, value) in more {
        run[*field] = value.clone();
    }
    let info = json!({
        "AppVersion": "1.9.3.3",
        "Id": "8f9f8c95-f1c1-4a38-90b4-61c74a40df35",
        "Processor": "AMD Ryzen 7 9800X3D",
        "GameName": "Example Game",
        "ProcessName": "Game.exe",
        "CreationDate": "2026-07-18T12:00:00Z",
        "DeviceName": MACHINE,
        "Motherboard": null,
        "OS": "Microsoft Windows 11 Pro",
        "GPU": "NVIDIA GeForce RTX 4090",
        "Comment": NOTE,
        "ApiInfo": "D3D12",
    });
    let record = json!({ "Hash": "5F0C", "Info": info, "Runs": [run] });
    let folder = temporary_folder();
    let path = folder
        .path()
        .join("CapFrameX-Game.exe-2026-07-18T140000.json");
    fs::write(&path, format!("\u{feff}{record}")).expect("test file");
    open(&path)
}

#[test]
fn records_of_the_original_app_open_with_their_gaps() {
    let session = open_original(&[]);
    assert_eq!(session.cpu, "AMD Ryzen 7 9800X3D");
    assert_eq!(session.gpu, "NVIDIA GeForce RTX 4090");
    assert_eq!(session.comment, NOTE);
    let run = only_run(&session);
    // The format has no process ID, which the model writes as 0.
    assert_eq!((run.id.application.as_str(), run.id.pid), ("Game.exe", 0));
    assert_eq!(run.runtime, "DXGI");

    assert_eq!(run.frames.len(), 101);
    assert_close(
        metrics(run, Timing::Present, None).avg_fps,
        100.0,
        1e-9,
        "presented",
    );
    let displayed = metrics(run, Timing::Display, None);
    assert_eq!(displayed.valid, 100);
    assert_close(displayed.avg_fps, 100_000.0 / 1010.0, 1e-9, "displayed");
    let latency: Vec<_> = run.frames[..3]
        .iter()
        .map(|frame| frame.latency_ms)
        .collect();
    assert_eq!(latency, [Some(12.0), None, Some(12.0)]);
    assert_eq!(run.frames[1].dropped, Some(true));
    assert!(
        run.frames.iter().all(|frame| frame.animation_ms.is_none()),
        "\"NaN\" is no value"
    );

    // S3: filled gaps turned a mean of 200 W into 260 W.
    let (times, watts) = readings(run, "GPU Power");
    assert_values(&times, &[0.219, 0.969], "times of the power");
    assert_values(&watts, &[300.0, 100.0], "power");
}

#[test]
fn power_meter_samples_keep_their_own_clock() {
    // C9: a record stores the samples of an external meter without times, `SampleTime` ms apart
    // from the first frame on. Three samples 250 ms apart were drawn within 0.2 s.
    let watts = [200.0, 210.0, 220.0];
    let session = open_original(&[("PmdGpuPower", json!(watts)), ("SampleTime", json!(250))]);
    let run = only_run(&session);
    let meter = run.sensors.iter().find(|track| values(track) == watts);
    let meter = meter.expect("the samples of the power meter");
    let start = run.frames[0].time_s;
    let times: Vec<_> = meter
        .samples
        .iter()
        .map(|sample| sample.time_s - start)
        .collect();
    assert_values(&times, &[0.0, 0.25, 0.5], "times of the samples");
}

// ---------------------------------------------------------------------------------------------
// Sharing
// ---------------------------------------------------------------------------------------------

#[track_caller]
fn assert_not_exported(session: &Session, private: &str) {
    let summary = export::summary_json(session, Timing::Present).expect("JSON summary");
    let summary = String::from_utf8(summary).expect("UTF-8");
    assert!(
        !summary.contains(private),
        "the summary of {:?} holds {private}",
        session.title
    );
    let html = export::html(session, Timing::Present).expect("HTML report");
    assert!(
        !html.contains(private),
        "the report of {:?} holds {private}",
        session.title
    );
}

#[test]
fn exports_leave_out_who_recorded_the_capture_and_where() {
    // P2: the uploaded record named the PC.
    let original = open_original(&[]);
    let mut other = session_of("Game", vec![steady(7, 10.0, 100)]);
    let path = format!("C:\\Users\\{USER}\\Documents\\capture.json");
    other.metadata.insert("DeviceName".into(), json!(MACHINE));
    other
        .metadata
        .insert("Source".into(), json!({ "path": path, "host": MACHINE }));
    other.runs[0].extras.insert("Source".into(), json!(path));
    let combined = edit::combine(&[&original, &other], "Both").expect("combined runs");
    for session in [&original, &other, &combined] {
        assert_not_exported(session, MACHINE);
        assert_not_exported(session, USER);
    }
}

#[test]
fn exports_leave_out_the_comment() {
    // P2: the uploaded record held the comment, without showing it to the user first.
    let mut session = session_of("Game", vec![steady(7, 10.0, 100)]);
    session.comment = NOTE.into();
    assert_not_exported(&session, NOTE);
}

#[test]
fn text_from_a_record_never_becomes_markup() {
    let markup = "</title></script><script>alert('cfx')</script><img src=x onerror=alert(1)>";
    let mut session = session_of(markup, vec![steady(7, 10.0, 100)]);
    session.cpu = markup.into();
    session.gpu = markup.into();
    session.created = markup.into();
    session.comment = markup.into();
    session.warnings = vec![markup.into()];
    let run = &mut session.runs[0];
    run.id.application = markup.into();
    run.id.swap_chain = markup.into();
    run.runtime = markup.into();
    run.sensors = vec![track(markup, [(0.0, Some(1.0)), (0.5, Some(2.0))])];
    let html = export::html(&session, Timing::Present).expect("HTML report");
    for tag in ["</title></script>", "<script>alert", "<img src=x"] {
        assert!(!html.contains(tag), "{tag} is markup in the report");
    }
}

#[test]
fn a_report_loads_nothing_from_the_network() {
    let session = session_of("Game", vec![steady(7, 10.0, 100)]);
    let html = export::html(&session, Timing::Present).expect("HTML report");
    let html = html.to_ascii_lowercase();
    for source in [
        "<script src",
        "rel=\"stylesheet",
        "<iframe",
        "src=\"http",
        "url(http",
        "@import",
    ] {
        assert!(!html.contains(source), "{source} in the report");
    }
}

// ---------------------------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------------------------

/// Header of the PresentMon build that CapFrameX 1.9.3.3 records with.
const LIVE_COLUMNS: &str = "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,\
    PresentFlags,VidPnSourceId,LayerIndex,AllowsTearing,PresentMode,FrameType,TimeInSeconds,\
    MsBetweenSimulationStart,MsBetweenPresents,MsBetweenDisplayChange,MsInPresentAPI,\
    MsRenderPresentLatency,MsUntilDisplayed,MsPCLatency,CPUStartQPCTimeInMs,MsBetweenAppStart,\
    MsCPUBusy,MsCPUWait,MsGPULatency,MsGPUTime,MsGPUBusy,MsGPUWait,MsAnimationError,AnimationTime,\
    MsFlipDelay,MsInstrumentedLatency,PresentId";

/// A row of such a log. Its two time columns agree, whichever an importer prefers.
#[derive(Clone, Copy)]
struct Row {
    at_ms: f64,
    interval_ms: f64,
    pid: u32,
    chain: &'static str,
    gpu_busy: &'static str,
    frame_type: &'static str,
    layer: Option<u32>,
}

/// An application frame of process 7 that took 10 ms.
fn row(after_ms: f64) -> Row {
    Row {
        at_ms: 10_000.0 + after_ms,
        interval_ms: 10.0,
        pid: 7,
        chain: "0xA1",
        gpu_busy: "6",
        frame_type: "Application",
        layer: None,
    }
}

fn live_csv(columns: &str, rows: &[Row]) -> String {
    let mut csv = columns.to_owned();
    for row in rows {
        let field = |column: &str| match column {
            "Application" => "Game.exe".to_owned(),
            "ProcessID" => row.pid.to_string(),
            "SwapChainAddress" => row.chain.to_owned(),
            "PresentRuntime" => "DXGI".to_owned(),
            "PresentMode" => "Composed: Flip".to_owned(),
            "FrameType" => row.frame_type.to_owned(),
            "TimeInSeconds" => (row.at_ms / 1000.0).to_string(),
            "CPUStartQPCTimeInMs" => row.at_ms.to_string(),
            "MsBetweenPresents" | "MsBetweenDisplayChange" => row.interval_ms.to_string(),
            "MsInPresentAPI" => "0.5".to_owned(),
            "MsRenderPresentLatency" => "8".to_owned(),
            "MsUntilDisplayed" => "15".to_owned(),
            "MsPCLatency" => "12".to_owned(),
            "MsCPUBusy" => "3".to_owned(),
            "MsGPUBusy" => row.gpu_busy.to_owned(),
            "MsAnimationError" => "-0.25".to_owned(),
            "LayerIndex" => row.layer.unwrap_or(0).to_string(),
            "PresentId" => u32::from(row.layer.is_some()).to_string(),
            _ => "0".to_owned(),
        };
        let fields: Vec<String> = columns.split(',').map(field).collect();
        csv.push('\n');
        csv.push_str(&fields.join(","));
    }
    csv.push('\n');
    csv
}

/// Frames at these times (s) with these intervals between presents (ms).
fn run_of(presents: &[(f64, f64)]) -> Run {
    let frame = |&(time_s, interval_ms): &(f64, f64)| Frame {
        time_s,
        present_ms: Some(interval_ms),
        ..Default::default()
    };
    Run {
        id: StreamId {
            application: "Game.exe".into(),
            pid: 7,
            swap_chain: "0xA1".into(),
        },
        frames: presents.iter().map(frame).collect(),
        ..Default::default()
    }
}

fn steady(pid: u32, interval_ms: f64, frames: u32) -> Run {
    let present = |i: u32| (f64::from(i) * interval_ms / 1000.0, interval_ms);
    let mut run = run_of(&(0..frames).map(present).collect::<Vec<_>>());
    run.id.pid = pid;
    run
}

fn session_of(title: &str, runs: Vec<Run>) -> Session {
    Session {
        title: title.into(),
        runs,
        ..Default::default()
    }
}

/// A power sensor with these readings (s, W).
fn track(name: &str, readings: impl IntoIterator<Item = (f64, Option<f64>)>) -> SensorTrack {
    let sample = |(time_s, value)| Sample { time_s, value };
    SensorTrack {
        key: name.into(),
        name: name.into(),
        kind: "Power".into(),
        unit: "W".into(),
        samples: readings.into_iter().map(sample).collect(),
    }
}

fn window(start_s: f64, end_s: f64) -> Option<Window> {
    Some(Window { start_s, end_s })
}

fn sample_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures/synthetic/recordings")
        .join(name)
}

fn sample(name: &str) -> Session {
    let session = open(&sample_path(name));
    assert!(
        only_run(&session).is_synthetic(),
        "{name} lost its synthetic marker"
    );
    session
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures/recordings")
        .join(name)
}

fn temporary_folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("temporary folder")
}

/// What a folder holds, by name.
fn files(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).expect("folder");
    let mut paths: Vec<_> = entries.map(|entry| entry.expect("entry").path()).collect();
    paths.sort();
    paths
}

// ---------------------------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------------------------

#[track_caller]
fn open(path: &Path) -> Session {
    match storage::open(path) {
        Ok(session) => session,
        Err(error) => panic!("{}: {error:#}", path.display()),
    }
}

#[track_caller]
fn import(csv: &str) -> Session {
    match csv_import::read(csv.as_bytes()) {
        Ok(session) => session,
        Err(error) => panic!("{error:#}"),
    }
}

#[track_caller]
fn only_run(session: &Session) -> &Run {
    let ids: Vec<_> = session.runs.iter().map(|run| &run.id).collect();
    assert_eq!(ids.len(), 1, "one process with one swap chain: {ids:?}");
    &session.runs[0]
}

/// The run of a process and swap chain. Only the last digits of the address count, as an importer
/// may write it differently.
#[track_caller]
fn stream<'a>(session: &'a Session, pid: u32, chain: &str) -> &'a Run {
    let is_stream =
        |id: &StreamId| id.pid == pid && id.swap_chain.to_ascii_uppercase().ends_with(chain);
    let runs: Vec<&Run> = session
        .runs
        .iter()
        .filter(|run| is_stream(&run.id))
        .collect();
    assert_eq!(runs.len(), 1, "runs of process {pid} on swap chain {chain}");
    runs[0]
}

#[track_caller]
fn metrics(run: &Run, timing: Timing, window: Option<Window>) -> Metrics {
    let Some(metrics) = analysis::analyze(run, timing, window) else {
        panic!("no {timing:?} intervals, window {window:?}");
    };
    assert_consistent(&metrics);
    metrics
}

#[track_caller]
fn summarize(intervals: &[f64]) -> Metrics {
    let metrics = analysis::summarize(intervals).expect("valid intervals");
    assert_consistent(&metrics);
    metrics
}

fn is_empty(metrics: Option<Metrics>) -> bool {
    metrics.is_none_or(|metrics| metrics.valid == 0)
}

/// Relations that hold for every series.
#[track_caller]
fn assert_consistent(m: &Metrics) {
    let ordered = |values: &[f64]| {
        values
            .windows(2)
            .all(|pair| pair[0] <= pair[1] * (1.0 + 1e-9))
    };
    assert!(ordered(&[m.min_ms, m.mean_ms, m.max_ms]), "mean: {m:?}");
    assert!(
        ordered(&[m.min_ms, m.p99_ms, m.p999_ms, m.max_ms]),
        "percentiles: {m:?}"
    );
    assert!(
        ordered(&[m.p01_fps, m.p1_fps]),
        "percentiles of the rates: {m:?}"
    );
    assert!(
        ordered(&[m.low01_fps, m.low1_fps, m.avg_fps]),
        "lows: {m:?}"
    );
    assert_close(m.mean_ms * m.avg_fps, 1000.0, 1e-6, "mean x average");
    // C12: the share and the time of the stutters come from the same frames.
    let elapsed_ms = m.mean_ms * m.valid as f64;
    assert_close(
        m.stutter_pct,
        100.0 * m.stutter_ms / elapsed_ms,
        1e-6,
        "stutter share",
    );
}

/// Times and values of a series. It may mark a gap, but not with a value.
fn points(run: &Run, timing: Timing, window: Option<Window>) -> (Vec<f64>, Vec<f64>) {
    let points = analysis::series(run, timing, window).into_iter();
    points.filter(|(_, value)| value.is_finite()).unzip()
}

/// Seconds between the frames, whatever instant the run counts from.
fn spacing(run: &Run) -> Vec<f64> {
    let step = |pair: &[Frame]| pair[1].time_s - pair[0].time_s;
    run.frames.windows(2).map(step).collect()
}

fn values(track: &SensorTrack) -> Vec<f64> {
    track
        .samples
        .iter()
        .filter_map(|sample| sample.value)
        .collect()
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// Seconds after the first frame and values of the readings a sensor has.
fn readings(run: &Run, name: &str) -> (Vec<f64>, Vec<f64>) {
    let start = run.frames[0].time_s;
    run.sensors
        .iter()
        .filter(|track| track.name == name)
        .flat_map(|track| &track.samples)
        .filter_map(|sample| Some((sample.time_s - start, sample.value?)))
        .unzip()
}

/// The places at which two JSON values differ, each with its first difference. An array is one
/// place for all its entries, and what only `after` has does not count.
fn differences(before: &Value, after: &Value, tolerance: f64) -> BTreeMap<String, String> {
    fn compare(
        before: &Value,
        after: &Value,
        tolerance: f64,
        place: &str,
        found: &mut BTreeMap<String, String>,
    ) {
        match (before, after) {
            _ if before == after => {}
            (Value::Object(before), Value::Object(after)) => {
                for (name, value) in before {
                    let other = after.get(name).unwrap_or(&Value::Null);
                    compare(value, other, tolerance, &format!("{place}/{name}"), found);
                }
            }
            (Value::Array(before), Value::Array(after)) if before.len() == after.len() => {
                let place = format!("{place}/*");
                for (value, other) in before.iter().zip(after) {
                    compare(value, other, tolerance, &place, found);
                }
            }
            (Value::Array(before), Value::Array(after)) => {
                let change = format!("{} entries became {}", before.len(), after.len());
                found.entry(place.to_owned()).or_insert(change);
            }
            _ => {
                let numbers = before.as_f64().zip(after.as_f64());
                let is_close = |(a, b): (f64, f64)| (a - b).abs() <= tolerance * a.abs().max(1.0);
                if !numbers.is_some_and(is_close) {
                    let change = format!("{before} became {after}");
                    found.entry(place.to_owned()).or_insert(change);
                }
            }
        }
    }
    let mut found = BTreeMap::new();
    compare(before, after, tolerance, "", &mut found);
    found
}

#[track_caller]
fn summary(session: &Session, timing: Timing) -> Value {
    let summary = export::summary_json(session, timing).expect("JSON summary");
    serde_json::from_slice(&summary).expect("valid JSON")
}

/// Every number of the JSON summary, whatever its fields are called.
#[track_caller]
fn summary_numbers(session: &Session, timing: Timing) -> Vec<f64> {
    fn collect(value: &Value, numbers: &mut Vec<f64>) {
        match value {
            Value::Number(number) => numbers.extend(number.as_f64()),
            Value::Array(items) => {
                for item in items {
                    collect(item, numbers);
                }
            }
            Value::Object(fields) => {
                for field in fields.values() {
                    collect(field, numbers);
                }
            }
            _ => {}
        }
    }
    let mut numbers = Vec::new();
    collect(&summary(session, timing), &mut numbers);
    numbers
}

/// Whether one of the numbers is this value, rounded to one decimal place at most.
fn mentions(numbers: &[f64], value: f64) -> bool {
    numbers.iter().any(|number| (number - value).abs() <= 0.051)
}

#[track_caller]
fn assert_close(actual: f64, expected: f64, tolerance: f64, what: &str) {
    let close = (actual - expected).abs() <= tolerance;
    assert!(close, "{what}: {actual} instead of {expected}");
}

#[track_caller]
fn assert_values(actual: &[f64], expected: &[f64], what: &str) {
    let close = |(a, b): (&f64, &f64)| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
    let equal = actual.len() == expected.len() && actual.iter().zip(expected).all(close);
    assert!(equal, "{what}: {actual:?} instead of {expected:?}");
}
