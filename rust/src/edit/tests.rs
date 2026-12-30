//! Times are fractions that binary numbers hold exactly, so the moved times are exact as well.

use super::*;
use crate::model::{Frame, StreamId, Timing};
use crate::{analysis, session_json};
use serde_json::json;

const OPEN: Window = Window {
    start_s: f64::NEG_INFINITY,
    end_s: f64::INFINITY,
};

fn range(start_s: f64, end_s: f64) -> Window {
    Window { start_s, end_s }
}

/// A run with a frame at each time. A frame carries its number as `qpc_ms`, which no edit changes.
fn run(times: &[f64]) -> Run {
    Run {
        id: StreamId {
            application: "game.exe".into(),
            pid: 7,
            swap_chain: "0x1".into(),
        },
        runtime: "DXGI".into(),
        frames: times
            .iter()
            .zip(0..)
            .map(|(&time_s, number)| Frame {
                time_s,
                qpc_ms: Some(f64::from(number)),
                ..Frame::default()
            })
            .collect(),
        ..Run::default()
    }
}

fn track(key: &str, readings: &[(f64, Option<f64>)]) -> SensorTrack {
    SensorTrack {
        key: key.into(),
        samples: readings
            .iter()
            .map(|&(time_s, value)| Sample { time_s, value })
            .collect(),
        ..SensorTrack::default()
    }
}

fn numbers(run: &Run) -> Vec<f64> {
    run.frames.iter().filter_map(|frame| frame.qpc_ms).collect()
}

fn times(run: &Run) -> Vec<f64> {
    run.frames.iter().map(|frame| frame.time_s).collect()
}

fn readings(track: &SensorTrack) -> Vec<(f64, Option<f64>)> {
    let samples = track.samples.iter();
    samples
        .map(|sample| (sample.time_s, sample.value))
        .collect()
}

#[test]
fn a_cut_starts_at_zero_and_keeps_the_recorded_spacing() {
    let mut source = run(&[0.0, 0.25, 0.75, 1.0, 3.5, 3.75]);
    // Intervals that contradict the timestamps, which a rebuilt time axis would follow.
    for frame in &mut source.frames {
        frame.present_ms = frame.qpc_ms.map(|number| 10.0 * number);
    }

    let part = cut(&source, range(0.5, 3.625)).unwrap();

    assert_eq!(times(&part), [0.0, 0.25, 2.75]);
    let intervals: Vec<_> = part.frames.iter().map(|frame| frame.present_ms).collect();
    assert_eq!(intervals, [Some(20.0), Some(30.0), Some(40.0)]);
    assert_eq!(numbers(&part), [2.0, 3.0, 4.0]);
    assert_eq!((&part.id, &part.runtime), (&source.id, &source.runtime));
}

#[test]
fn a_cut_measures_what_the_range_measured() {
    // A generated and a rendered frame by turns. Every tenth one never reached the display.
    let mut source = run(&(0..200).map(|i| f64::from(i) / 64.0).collect::<Vec<_>>());
    for (frame, index) in source.frames.iter_mut().zip(0..) {
        let ms = 15.0 + f64::from(index % 7);
        frame.present_ms = Some(ms);
        frame.display_ms = (index % 10 != 0).then_some(ms / 2.0);
        let label = if index % 2 == 0 {
            "AMD AFMF"
        } else {
            "Application"
        };
        frame.frame_type = Some(label.into());
    }
    let window = range(0.5, 1.5);

    let part = cut(&source, window).unwrap();

    for timing in [Timing::Present, Timing::Display] {
        let selected = analysis::analyze(&source, timing, Some(window));
        assert!(selected.is_some());
        assert_eq!(
            analysis::analyze(&part, timing, None),
            selected,
            "{timing:?}"
        );
    }
    // The first of 32 application frames has lost the one before it.
    let timing = Timing::Application;
    let selected = analysis::analyze(&source, timing, Some(window)).unwrap();
    let kept = analysis::analyze(&part, timing, None).unwrap();
    assert_eq!((selected.valid, kept.valid), (32, 31));
}

#[test]
fn both_ends_belong_to_the_range() {
    let source = run(&[0.0, 1.0, 2.0, 3.0, 4.0]);

    assert_eq!(
        numbers(&cut(&source, range(1.0, 3.0)).unwrap()),
        [1.0, 2.0, 3.0]
    );
    assert_eq!(numbers(&cut(&source, range(2.0, 2.0)).unwrap()), [2.0]);
    let rest = exclude(&source, range(1.0, 3.0)).unwrap();
    let rest: Vec<_> = rest.iter().map(numbers).collect();
    assert_eq!(rest, [[0.0], [4.0]]);
}

#[test]
fn a_cut_and_the_rest_hold_every_frame_once() {
    let source = run(&[0.0, 1.0, 2.0, 3.0, 4.0]);
    for window in [
        range(0.5, 2.5),
        range(1.0, 3.0),
        range(-5.0, 0.0),
        range(4.0, 9.0),
        range(2.25, 2.75),
        range(8.0, 9.0),
        range(f64::NEG_INFINITY, 1.0),
        OPEN,
    ] {
        let mut found: Vec<f64> = cut(&source, window).iter().flat_map(numbers).collect();
        found.extend(exclude(&source, window).unwrap().iter().flat_map(numbers));
        found.sort_by(f64::total_cmp);
        assert_eq!(found, [0.0, 1.0, 2.0, 3.0, 4.0], "{window:?}");
    }
}

#[test]
fn sensors_stay_on_their_own_grid_beside_the_frames() {
    let mut source = run(&[0.0, 0.5, 1.0, 1.5, 2.0]);
    let power = [
        (0.0, Some(100.0)),
        (0.625, Some(110.0)),
        (1.0, None),
        (1.375, Some(130.0)),
        (1.5625, Some(140.0)),
        (2.0, Some(150.0)),
    ];
    source.sensors = vec![
        track("power", &power),
        track("temperature", &[(0.25, Some(60.0)), (1.25, Some(61.0))]),
    ];

    let part = cut(&source, range(0.5, 1.5625)).unwrap();

    assert_eq!(times(&part), [0.0, 0.5, 1.0]);
    let expected = [
        (0.125, Some(110.0)),
        (0.5, None),
        (0.875, Some(130.0)),
        (1.0625, Some(140.0)),
    ];
    assert_eq!(readings(&part.sensors[0]), expected);
    assert_eq!(readings(&part.sensors[1]), [(0.75, Some(61.0))]);
}

#[test]
fn a_reading_before_the_first_kept_frame_stays_before_it() {
    let mut source = run(&[0.0, 1.0, 2.0]);
    source.sensors = vec![track("power", &[(0.75, Some(5.0)), (1.0, Some(6.0))])];

    let part = cut(&source, range(0.5, 2.0)).unwrap();

    assert_eq!(times(&part), [0.0, 1.0]);
    let expected = [(-0.25, Some(5.0)), (0.0, Some(6.0))];
    assert_eq!(readings(&part.sensors[0]), expected);
}

#[test]
fn a_part_holds_only_the_power_drawn_in_it() {
    // 20 frames, 100 W during the first 15 and 400 W during the last five, at twice the rate.
    let mut source = run(&(0..20).map(|i| f64::from(i) / 8.0).collect::<Vec<_>>());
    let power: Vec<_> = (0..40)
        .map(|i| {
            (
                f64::from(i) / 16.0,
                Some(if i < 30 { 100.0 } else { 400.0 }),
            )
        })
        .collect();
    source.sensors = vec![track("power", &power), track("idle", &[(0.0, Some(1.0))])];

    let part = cut(&source, range(15.0 / 8.0, f64::INFINITY)).unwrap();

    assert_eq!(part.frames.len(), 5);
    let watts: Vec<_> = part.sensors[0].samples.iter().map(|s| s.value).collect();
    assert_eq!(watts, [Some(400.0); 10]);
    // Nothing was read in this part, which is different from a sensor that does not exist.
    assert_eq!(part.sensors[1], track("idle", &[]));
}

#[test]
fn opaque_fields_are_left_out_and_named() {
    let mut source = run(&[0.0, 1.0, 2.0]);
    source.extras = Metadata::from([
        ("PmdGpuPower".to_owned(), json!([1.0, 2.0, 3.0])),
        ("Hash".to_owned(), json!("of the whole recording")),
    ]);

    let part = cut(&source, range(1.0, f64::INFINITY)).unwrap();

    assert_eq!(part.extras.keys().collect::<Vec<_>>(), [HISTORY]);
    let step = Edit {
        kind: EditKind::Cut,
        start_s: Some(1.0),
        end_s: None,
        origin_s: 1.0,
        frames_before: 3,
        omitted: vec!["Hash".into(), "PmdGpuPower".into()],
    };
    assert_eq!(history(&part), [step]);
    assert_eq!(history(&source), []);
}

#[test]
fn a_part_keeps_its_place_beside_the_other_streams() {
    // A native capture counts from its start, which its first frame follows a little later.
    let mut source = run(&[0.25, 1.0, 2.0]);
    for (name, start_s) in [("capture_offset_s", 0.0), ("time_origin_s", 100.0)] {
        source.extras = Metadata::from([(name.to_owned(), json!(start_s))]);

        let parts = exclude(&source, range(0.5, 1.5)).unwrap();

        assert_eq!(parts.len(), 2);
        for (part, first_frame_s) in parts.iter().zip([0.25, 2.0]) {
            assert_eq!(part.extras[name], start_s + first_frame_s);
            assert!(history(part)[0].omitted.is_empty());
        }
    }
}

#[test]
fn the_history_leads_back_to_the_recording() {
    let source = run(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let first = cut(&source, range(1.5, 9.0)).unwrap();
    let last = exclude(&first, range(1.0, 1.0)).unwrap().pop().unwrap();

    let saved = serde_json::to_string(&last).unwrap();
    let last: Run = serde_json::from_str(&saved).unwrap();

    let steps = history(&last);
    let kinds: Vec<_> = steps.iter().map(|step| step.kind).collect();
    assert_eq!(kinds, [EditKind::Cut, EditKind::Exclude]);
    let origin: f64 = steps.iter().map(|step| step.origin_s).sum();
    let recorded: Vec<_> = last.frames.iter().map(|f| f.time_s + origin).collect();
    assert_eq!(recorded, [4.0, 5.0, 6.0]);
    assert_eq!(numbers(&last), recorded);
    assert!(steps[1].omitted.is_empty());
}

#[test]
fn what_is_no_range_is_refused() {
    let source = run(&[0.0, 1.0, 2.0]);
    for window in [range(2.0, 1.0), range(f64::NAN, 1.0), range(1.0, f64::NAN)] {
        assert!(cut(&source, window).is_err(), "{window:?}");
        assert!(exclude(&source, window).is_err(), "{window:?}");
    }
}

#[test]
fn a_part_without_frames_is_no_run() {
    let source = run(&[0.0, 1.0, 2.0]);
    let error = cut(&source, range(10.0, 20.0)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "No frame lies between 10.000 s and 20.000 s"
    );
    assert!(cut(&Run::default(), OPEN).is_err());
    assert_eq!(exclude(&source, range(0.0, 2.0)).unwrap(), []);
    assert_eq!(exclude(&Run::default(), range(0.0, 2.0)).unwrap(), []);
}

#[test]
fn excluding_leaves_the_parts_that_have_frames() {
    let source = run(&[0.0, 1.0, 5.0, 6.0]);
    let rest = |start_s, end_s| -> Vec<Vec<f64>> {
        let parts = exclude(&source, range(start_s, end_s)).unwrap();
        assert!(parts.iter().all(|part| part.frames[0].time_s == 0.0));
        parts.iter().map(numbers).collect()
    };

    assert_eq!(rest(-1.0, 0.5), [[1.0, 2.0, 3.0]]);
    assert_eq!(rest(5.5, 9.0), [[0.0, 1.0, 2.0]]);
    assert_eq!(rest(8.0, 9.0), [[0.0, 1.0, 2.0, 3.0]]);
    // The range removes no frame here, but the time between the second and the third one.
    assert_eq!(rest(2.0, 4.0), [[0.0, 1.0], [2.0, 3.0]]);
}

#[test]
fn excluded_readings_are_in_no_part() {
    let mut source = run(&[0.0, 1.0, 2.0, 3.0]);
    let power: Vec<_> = (0..7)
        .map(|i| (f64::from(i) / 2.0, Some(f64::from(i))))
        .collect();
    source.sensors = vec![track("power", &power)];

    let parts = exclude(&source, range(1.0, 2.0)).unwrap();

    let found: Vec<_> = parts
        .iter()
        .map(|part| readings(&part.sensors[0]))
        .collect();
    let before = vec![(0.0, Some(0.0)), (0.5, Some(1.0))];
    let after = vec![(-0.5, Some(5.0)), (0.0, Some(6.0))];
    assert_eq!(found, [before, after]);
}

#[test]
fn generated_frames_stay_beside_their_partner() {
    let mut source = run(&[0.0, 0.25, 0.25, 0.5, 0.5, 0.75]);
    for frame in &mut source.frames {
        let generated = frame.qpc_ms.is_some_and(|number| number % 2.0 == 1.0);
        frame.frame_type = Some(if generated { "AMD AFMF" } else { "Application" }.into());
    }

    let part = cut(&source, range(0.25, 0.5)).unwrap();

    assert_eq!(times(&part), [0.0, 0.0, 0.25, 0.25]);
    let types = |frames: &[Frame]| -> Vec<_> {
        frames
            .iter()
            .map(|frame| frame.frame_type.clone())
            .collect()
    };
    assert_eq!(types(&part.frames), types(&source.frames[1..5]));
    let rest = exclude(&source, range(0.25, 0.25)).unwrap();
    assert_eq!(numbers(&rest[1]), [3.0, 4.0, 5.0]);
}

#[test]
fn frames_out_of_order_keep_their_order_and_start_at_zero() {
    let source = run(&[1.0, 1.5, 1.25, 2.0]);

    let part = cut(&source, range(1.25, 2.0)).unwrap();

    assert_eq!(numbers(&part), [1.0, 2.0, 3.0]);
    assert_eq!(times(&part), [0.25, 0.0, 0.75]);
}

#[test]
fn nothing_without_a_time_is_kept() {
    let mut source = run(&[f64::NAN, 0.0, f64::INFINITY, 1.0]);
    source.sensors = vec![track("power", &[(f64::NAN, Some(1.0)), (0.5, Some(2.0))])];

    let whole = cut(&source, OPEN).unwrap();
    let rest = exclude(&source, range(5.0, 6.0)).unwrap();

    for part in [&whole, &rest[0]] {
        assert_eq!(numbers(part), [1.0, 3.0]);
        assert_eq!(readings(&part.sensors[0]), [(0.5, Some(2.0))]);
    }
    assert_eq!(rest.len(), 1);
}

fn session(title: &str, runs: &[Run]) -> Session {
    Session {
        title: title.into(),
        cpu: "Ryzen 7 9800X3D".into(),
        gpu: "RTX 4090".into(),
        runs: runs.to_vec(),
        ..Session::default()
    }
}

#[test]
fn combining_copies_every_run_as_it_is() {
    let mut logged = run(&[0.0, 0.5, 1.0]);
    logged.sensors = vec![track("power", &[(0.25, Some(300.0)), (0.75, None)])];
    logged.extras = Metadata::from([("Hash".to_owned(), json!("still of this run"))]);
    let quality = session("Quality", &[logged, run(&[0.0, 2.0])]);
    let performance = session("Performance", &[run(&[0.0, 0.25])]);

    let both = combine(&[&quality, &performance], "Upscaling").unwrap();

    assert_eq!(both.runs, [quality.runs, performance.runs].concat());
    assert_eq!(both.title, "Upscaling");
    assert_eq!((both.cpu, both.gpu), (quality.cpu, quality.gpu));
    assert_eq!(both.warnings, Vec::<String>::new());
}

#[test]
fn selected_runs_keep_source_indices_and_matching_warnings() {
    let mut input = session("Game", &[run(&[0.]), run(&[0., 0.5])]);
    input.metadata = Metadata::from([
        ("Hash".into(), json!("old")),
        ("OS".into(), json!("Windows")),
    ]);
    input.warnings = vec![
        "Run 1: no frames".into(),
        "Run 2: sensor gap".into(),
        "extra channel".into(),
    ];
    input.comment = "scene 2".into();
    let result = combine_selected(&[(&input, 1)], "One").unwrap();
    assert_eq!(result.runs, input.runs[1..]);
    assert_eq!(result.comment, "scene 2");
    assert_eq!(
        result.warnings,
        ["Run 1: sensor gap", "Run 1: extra channel"]
    );
    assert_eq!(result.metadata[SOURCES][0]["source_first_run"], 1);
    assert_eq!(
        setup_metadata(&input),
        Metadata::from([("OS".into(), json!("Windows"))])
    );
    assert!(combine_selected(&[(&input, 2)], "Bad").is_err());
    assert!(combine_selected(&[], "Empty").is_err());
}

#[test]
fn a_combined_session_says_where_its_runs_come_from() {
    let mut quality = session("Quality", &[run(&[0.0]), run(&[0.0, 1.0])]);
    quality.comment = "DLSS 4".into();
    quality.warnings = vec!["2 rows were skipped".into()];
    quality.metadata = Metadata::from([("Hash".to_owned(), json!("a"))]);
    let mut performance = session("Performance", &[run(&[0.0, 2.0])]);
    performance.metadata = Metadata::from([("Hash".to_owned(), json!("b"))]);

    let both = combine(&[&quality, &performance], "Upscaling").unwrap();

    assert_eq!(
        both.comment,
        "Runs 1-2: Quality - DLSS 4\nRun 3: Performance"
    );
    assert_eq!(both.warnings, ["Runs 1-2: 2 rows were skipped"]);
    assert_eq!(both.metadata.keys().collect::<Vec<_>>(), [SOURCES]);
    let source = &both.metadata[SOURCES][1];
    assert_eq!(source["first_run"], 2);
    assert_eq!(source["run_count"], 1);
    assert_eq!(source["title"], "Performance");
    assert_eq!(source["metadata"]["Hash"], "b");
}

#[test]
fn a_warning_about_one_run_follows_it_to_its_new_number() {
    let single = session("A", &[run(&[0.0])]);
    let mut several = session("B", &[run(&[0.0, 1.0]), run(&[0.0, 2.0])]);
    several.warnings = vec![
        "Run 2: The run has no sensors".into(),
        "Run 9: is not one of them".into(),
        "Two columns are unknown".into(),
    ];

    let both = combine(&[&single, &several], "Both").unwrap();

    let expected = [
        "Run 3: The run has no sensors",
        "Runs 2-3: Run 9: is not one of them",
        "Runs 2-3: Two columns are unknown",
    ];
    assert_eq!(both.warnings, expected);
}

#[test]
fn a_combined_session_keeps_the_setup_its_sources_share() {
    let recorded = |driver: &str, time_s: f64| {
        let mut session = session("A", &[run(&[time_s])]);
        session.metadata = Metadata::from([
            ("GPUDriverVersion".to_owned(), json!(driver)),
            ("OS".to_owned(), json!("Windows 11")),
            // The same by chance. The combination does not last 60 seconds.
            ("Seconds".to_owned(), json!(60)),
        ]);
        session
    };

    let both = combine(&[&recorded("1.0", 0.0), &recorded("2.0", 1.0)], "Drivers").unwrap();

    assert_eq!(both.metadata.keys().collect::<Vec<_>>(), ["OS", SOURCES]);
    assert_eq!(both.metadata["OS"], "Windows 11");
    let driver = |source: usize| &both.metadata[SOURCES][source]["metadata"]["GPUDriverVersion"];
    assert_eq!((driver(0), driver(1)), (&json!("1.0"), &json!("2.0")));
}

#[test]
fn repeated_runs_of_one_scene_need_no_list_of_sources() {
    let mut first = session("Benchmark", &[run(&[0.0])]);
    first.comment = "1440p".into();
    let mut second = session("Benchmark", &[run(&[0.0, 1.0])]);
    second.comment = "1440p".into();

    let both = combine(&[&first, &second], "Benchmark").unwrap();

    assert_eq!(both.comment, "1440p");
}

#[test]
fn runs_that_differ_in_more_than_the_result_are_pointed_out() {
    let mut other = run(&[0.0, 1.0]);
    other.id.application = "GAME.exe".into();
    let a = session("A", &[run(&[0.0])]);
    let mut b = session("B", &[other]);
    b.gpu = "RX 9070 XT".into();

    let both = combine(&[&a, &b], "Cards").unwrap();

    assert_eq!(both.gpu, "RTX 4090 / RX 9070 XT");
    // Windows does not tell game.exe from GAME.exe.
    let expected = "The runs come from different GPUs: RTX 4090 / RX 9070 XT";
    assert_eq!(both.warnings, [expected]);

    b.gpu = a.gpu.clone();
    b.runs[0].id.application = "launcher.exe".into();
    let both = combine(&[&a, &b], "Programs").unwrap();
    let expected = "The runs come from different applications: game.exe / launcher.exe";
    assert_eq!(both.warnings, [expected]);
}

#[test]
fn a_recording_that_is_combined_twice_is_pointed_out() {
    let a = session("A", &[run(&[0.0, 1.0])]);
    let b = session("B", &[run(&[0.0, 2.0]), run(&[0.0, 1.0]), Run::default()]);

    let both = combine(&[&a, &b, &session("C", &[Run::default()])], "All").unwrap();

    let expected =
        "Run 3 is the same recording as run 1 and counts twice in a figure over all runs";
    assert!(both.warnings.iter().any(|text| text == expected));
    let repeated = both
        .warnings
        .iter()
        .filter(|text| text.contains("same recording"));
    assert_eq!(repeated.count(), 1);
}

#[test]
fn only_sessions_with_runs_can_be_combined() {
    let empty = session("Empty", &[]);
    assert!(combine(&[], "Nothing").is_err());
    assert!(combine(&[&empty], "Nothing").is_err());

    let both = combine(&[&empty, &session("A", &[run(&[0.0])])], "One").unwrap();

    assert_eq!(both.metadata[SOURCES].as_array().unwrap().len(), 1);
}

#[test]
fn a_combined_session_is_as_old_as_its_newest_source() {
    let dated = |created: &str, time_s: f64| {
        let mut session = session("A", &[run(&[time_s])]);
        session.created = created.into();
        session
    };
    // 09:00 in Greenwich is an hour later than 10:00 two time zones further east.
    let east = dated("2026-12-30T10:00:00+02:00", 0.0);
    let greenwich = dated("2026-12-30T09:00:00Z", 1.0);
    let unknown = dated("yesterday", 2.0);
    let all = combine(&[&greenwich, &east, &unknown], "All").unwrap();
    assert_eq!(all.created, greenwich.created);

    // CSV files do not name a time zone.
    let csv = dated("2026-12-30T09:30:00", 3.0);
    let all = combine(&[&csv, &greenwich], "All").unwrap();
    assert_eq!(all.created, csv.created);
}

#[test]
fn a_saved_record_still_tells_what_was_edited() {
    let mut source = run(&[0.0, 1.0, 2.0, 3.0]);
    source.sensors = vec![track("power", &[(0.75, Some(5.0)), (2.5, Some(6.0))])];
    let part = cut(&source, range(0.5, 2.5)).unwrap();
    let whole = run(&[0.0, 0.5]);
    let both = combine(&[&session("A", &[part]), &session("B", &[whole])], "Both").unwrap();

    let mut file = Vec::new();
    session_json::write(&mut file, &both).unwrap();
    let opened = session_json::read(file.as_slice()).unwrap();

    let part = &opened.runs[0];
    assert_eq!(times(part), [0.0, 1.0]);
    let expected = [(-0.25, Some(5.0)), (1.5, Some(6.0))];
    assert_eq!(readings(&part.sensors[0]), expected);
    assert_eq!(history(part), history(&both.runs[0]));
    assert_eq!(history(part)[0].origin_s, 1.0);
    assert_eq!(opened.metadata[SOURCES], both.metadata[SOURCES]);
}
