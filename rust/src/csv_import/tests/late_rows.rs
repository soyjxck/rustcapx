//! Tables of a game whose presents PresentMon did not complete in their order.

use super::*;
use crate::capture::stream::Stream as LiveStream;
use crate::model::Timing;
use crate::{analysis, export};
use std::ops::Range;

/// The columns of the PresentMon build that CapFrameX bundles.
const COLUMNS: &str = "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,\
                       PresentFlags,VidPnSourceId,LayerIndex,AllowsTearing,PresentMode,FrameType,\
                       TimeInMs,MsBetweenSimulationStart,MsBetweenPresents,MsBetweenDisplayChange,\
                       MsInPresentAPI,MsRenderPresentLatency,MsUntilDisplayed,MsPCLatency,\
                       CPUStartQPCTimeInMs,MsBetweenAppStart,MsCPUBusy,MsCPUWait,MsGPULatency,\
                       MsGPUTime,MsGPUBusy,MsGPUWait,MsAnimationError,AnimationTime,MsFlipDelay,\
                       MsInstrumentedLatency,PresentId";

/// The performance counter when PresentMon began, in ms.
const BEGAN_MS: f64 = 9_000_000.0;
const IN_PRESENT_MS: f64 = 0.1;

/// A present of a made-up game, in ms since PresentMon began.
#[derive(Debug, Clone, Copy)]
struct Present {
    called: f64,
    /// `None` if it never got to the display.
    shown: Option<f64>,
    is_composed: bool,
    is_generated: bool,
}

/// 60 FPS in the decimals PresentMon has. The game leaves composition at the present `flips_from`.
fn at_60_fps(count: i32, flips_from: i32) -> Vec<Present> {
    let present = |index: i32| {
        let called = f64::from(index * 166_667) / 1e4;
        Present {
            called,
            shown: Some(called + 40.0),
            is_composed: index < flips_from,
            is_generated: false,
        }
    };
    (0..count).map(present).collect()
}

/// The order in which PresentMon completes so many presents, some of them backwards.
fn backwards(count: usize, turned: Range<usize>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    order[turned].reverse();
    order
}

/// The table PresentMon writes if it completes the presents in this order. It counts a row from the
/// one before, whatever that is, and has a 0 for less than nothing. The first present only gives
/// the others something to count from.
fn table_of(presents: &[Present], order: &[usize]) -> String {
    let since = |from: f64, to: f64| format!("{:.4}", (to - from).max(0.0));
    let mut table = COLUMNS.to_owned();
    let mut before = presents[order[0]];
    let mut last_shown = before.shown.unwrap_or_default();
    for present in order[1..].iter().map(|index| presents[*index]) {
        let called = present.called;
        let mode = if present.is_composed {
            "Composed: Flip"
        } else {
            "Hardware: Independent Flip"
        };
        // The CPU starts with a frame when the present before has returned.
        let started = before.called + IN_PRESENT_MS;
        let (kind, busy) = if present.is_generated {
            ("Intel XeSS-FG", "0.0000".to_owned())
        } else {
            ("Application", since(started, called))
        };
        let (display, until) = match present.shown {
            Some(shown) => (since(last_shown, shown), since(called, shown)),
            None => ("NA".to_owned(), "NA".to_owned()),
        };
        let between = since(before.called, called);
        let started = BEGAN_MS + started;
        table += &format!(
            "\nGame.exe,4242,0x1F2E3D4C,DXGI,0,512,0,0,1,{mode},{kind},{called:.4},NA,{between},\
             {display},{IN_PRESENT_MS:.4},4.0000,{until},NA,{started:.4},NA,{busy},0.1000,1.0000,\
             5.0000,5.0000,0.1000,0.0500,0.0000,NA,NA,0"
        );
        last_shown = present.shown.unwrap_or(last_shown);
        before = present;
    }
    table + "\n"
}

/// The table with another name for the time of the presents, and other texts in this column.
fn with_times(table: &str, name: &str, change: impl Fn(&str) -> String) -> String {
    let mut changed = String::new();
    for (index, line) in table.lines().enumerate() {
        let mut cells: Vec<String> = line.split(',').map(str::to_owned).collect();
        cells[11] = match index {
            0 => name.to_owned(),
            _ => change(&cells[11]),
        };
        changed += &(cells.join(",") + "\n");
    }
    changed
}

/// The frames that a live capture makes of these rows, and how many of them were late.
fn live(table: &str) -> (Vec<Frame>, usize) {
    let mut lines = table
        .lines()
        .map(|line| line.split(',').collect::<StringRecord>());
    let header = lines.next().unwrap();
    let presented = header
        .iter()
        .position(|name| name == "TimeInMs" || name == "TimeInSeconds");
    let mut reader = RowReader::new(&header).unwrap();
    let mut late = 0;
    let mut stream: Option<LiveStream> = None;
    for row in lines {
        let (id, _, frame) = reader.parse(&row).unwrap();
        let presented_ms = presented.and_then(|column| row[column].parse().ok());
        let stream = stream.get_or_insert_with(|| LiveStream::new(id, frame.time_s));
        late += usize::from(stream.push(frame, presented_ms));
    }
    let LiveStream { run, first_s, .. } = stream.unwrap();
    let mut frames = run.frames;
    frames.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    for frame in &mut frames {
        frame.time_s = elapsed_s(first_s, frame.time_s);
    }
    (frames, late)
}

fn display_intervals(run: &Run) -> Vec<Option<f64>> {
    run.frames.iter().map(|frame| frame.display_ms).collect()
}

/// The animation error compares a frame with others, so it is gone around a late one.
fn without_animation(run: &Run) -> Vec<Frame> {
    let frames = run.frames.iter().cloned();
    let without = |frame: Frame| Frame {
        animation_ms: None,
        ..frame
    };
    frames.map(without).collect()
}

#[test]
fn a_game_that_leaves_composition_does_not_stutter() {
    // The last two composed frames change places. All frames are 16.6667 ms apart.
    let presents = at_60_fps(8, 5);
    let table = table_of(&presents, &[0, 1, 2, 4, 3, 5, 6, 7]);
    let in_order = import(&table_of(&presents, &[0, 1, 2, 3, 4, 5, 6, 7]));
    for (name, unit) in [
        ("TimeInMs", 1.0),
        // Builds up to November 2026 had this name for the same milliseconds.
        ("TimeInSeconds", 1.0),
        ("TimeInSeconds", 1e3),
    ] {
        let seconds = |ms: &str| format!("{:.7}", ms.parse::<f64>().unwrap() / unit);
        let session = import(&with_times(&table, name, seconds));
        let run = only_run(&session);
        assert_eq!(intervals(run), [Some(16.6667); 7], "{name}");
        assert_eq!(display_intervals(run), [Some(16.6667); 7], "{name}");
        let modes = run.frames.iter().map(|frame| frame.present_mode.as_deref());
        let composed = modes.take_while(|mode| *mode == Some("Composed: Flip"));
        assert_eq!(composed.count(), 4);
        // It is the recording that PresentMon would have written in the right order.
        assert_eq!(
            without_animation(run),
            without_animation(only_run(&in_order))
        );
        let known: Vec<_> = run
            .frames
            .iter()
            .map(|f| f.animation_ms.is_some())
            .collect();
        assert_eq!(known, [true, true, false, false, false, true, true]);
        let expected = [
            "order of time: 1. The frames were sorted by their presents and the intervals around",
            "only 7",
        ];
        assert_warnings(&session, &expected);
    }
}

#[test]
fn the_stutters_of_a_switch_are_gone_from_the_results() {
    // Ten seconds at 60 FPS. The last six composed frames were written backwards.
    let table = table_of(&at_60_fps(600, 303), &backwards(600, 297..303));
    let results = |table: &str| {
        let session = import(table);
        let metrics = analysis::analyze(only_run(&session), Timing::Present, None).unwrap();
        (
            metrics.valid,
            metrics.stutter_count,
            metrics.max_ms,
            session.warnings,
        )
    };
    let (valid, stutters, max_ms, notes) = results(&table);
    assert_eq!((valid, stutters, max_ms), (599, 0, 16.6667));
    assert!(notes[0].starts_with("Rows that were not in the order of time: 5."));

    // Nobody can tell without the times of the presents. The note says that something is wrong.
    let (valid, stutters, max_ms, notes) = results(&with_times(&table, "Unknown", str::to_owned));
    assert_eq!((valid, stutters, max_ms), (594, 2, 100.0002));
    assert!(notes[0].ends_with("but the intervals around the late ones may be wrong."));
}

#[test]
fn a_late_row_stays_as_it_was_written_if_a_clock_is_missing() {
    let table = table_of(&at_60_fps(8, 5), &[0, 1, 2, 4, 3, 5, 6, 7]);
    let (single, double) = (Some(16.6667), Some(33.3334));
    // Without its time the late row is not found, even if all others have one.
    let unknown = |time: &str| match time {
        "50.0001" => "NA".to_owned(),
        _ => time.to_owned(),
    };
    for table in [
        with_times(&table, "TimeInMs", unknown),
        with_times(&table, "TimeInMs", |_| "NA".to_owned()),
        // Ticks of a counter and dates are not read.
        with_times(&table, "TimeInQPC", |_| "90000500001".to_owned()),
        with_times(&table, "TimeInDateTime", |_| {
            "2026-12-30 05:00:00.05".to_owned()
        }),
    ] {
        let session = import(&table);
        let run = only_run(&session);
        // In the order of the CPU starts, which PresentMon took from the wrong rows.
        let written = [single, single, double, double, None, single, single];
        assert_eq!(intervals(run), written);
        assert!(run.frames.iter().all(|frame| frame.animation_ms.is_some()));
        assert_eq!(live(&table), (run.frames.clone(), 1));
        assert_warnings(&session, &["order of time: 1", "only 7"]);
        assert!(session.warnings[0].ends_with("the late ones may be wrong."));
    }

    // Without the start of the CPU work the time of the presents still puts them right.
    let session = import(&table.replacen("CPUStartQPCTimeInMs", "Unknown", 1));
    let run = only_run(&session);
    assert_eq!(intervals(run), [single; 7]);
    assert_eq!(times(run)[..3], [0.0, 0.0166667, 0.0333334]);
    // How long the CPU worked on the late frames cannot be told then.
    let busy: Vec<_> = run.frames.iter().map(|f| f.cpu_busy_ms.is_some()).collect();
    assert_eq!(busy, [true, true, false, false, false, true, true]);
}

#[test]
fn a_saved_table_has_the_frames_of_a_live_capture() {
    let uneven = |is_shown: fn(usize) -> bool, is_generated: fn(usize) -> bool| {
        let mut called = 0.0;
        let present = |index: usize| {
            called += [16.0, 9.25, 21.5, 14.0, 18.125][index % 5];
            Present {
                called,
                shown: is_shown(index).then_some(called + 25.0),
                is_composed: index < 7,
                is_generated: is_generated(index),
            }
        };
        (0..13).map(present).collect::<Vec<_>>()
    };
    let games = [
        uneven(|_| true, |_| false),
        uneven(|index| index % 3 != 0, |_| false),
        uneven(|index| !(3..=8).contains(&index), |_| false),
        uneven(|_| true, |index| index % 2 == 1),
    ];
    for (order, late_rows) in [
        (backwards(13, 0..1), 0),
        (backwards(13, 3..5), 1),
        (backwards(13, 3..9), 5),
        // One frame follows several later ones.
        (vec![0, 1, 2, 4, 5, 6, 3, 7, 8, 9, 10, 11, 12], 1),
        (vec![0, 1, 3, 2, 5, 4, 7, 6, 8, 9, 10, 11, 12], 3),
        (vec![0, 1, 2, 4, 6, 3, 5, 7, 8, 9, 10, 11, 12], 2),
        // The recording ends with a late row.
        (backwards(13, 11..13), 1),
    ] {
        for presents in &games {
            let table = table_of(presents, &order);
            for name in ["TimeInMs", "TimeInSeconds"] {
                let table = with_times(&table, name, str::to_owned);
                let session = import(&table);
                let (frames, late) = live(&table);
                assert_eq!(late, late_rows, "{order:?}");
                assert_eq!(only_run(&session).frames, frames, "{order:?}");
                let note = format!("order of time: {late}. The frames were sorted by their");
                let is_told = session.warnings.iter().any(|text| text.contains(&note));
                assert_eq!(is_told, late > 0, "{:?}", session.warnings);
            }
        }
    }
}

#[test]
fn a_late_row_of_presentmon_1_is_counted_again() {
    // The present is its only clock. Between two of these microseconds lies 1 µs more or less than
    // the interval has, which PresentMon took from the ticks.
    let rows = [
        ("0.016667", "16.667", "90000166667"),
        ("0.033333", "16.667", "90000333333"),
        ("0.066667", "33.333", "90000666667"),
        ("0.050000", "0.000", "90000500000"),
        ("0.083333", "33.333", "90000833333"),
        ("0.100000", "16.667", "90001000000"),
    ];
    let header = "Application,ProcessID,SwapChainAddress,Runtime,SyncInterval,PresentFlags,Dropped,\
                  TimeInSeconds,msInPresentAPI,msBetweenPresents,AllowsTearing,PresentMode,\
                  msUntilRenderComplete,msUntilDisplayed,msBetweenDisplayChange,QPCTime";
    let rows = rows.map(|(time_s, interval_ms, ticks)| {
        format!(
            "Game.exe,7,0xA1,DXGI,0,0,0,{time_s},0.100,{interval_ms},0,Composed: Flip,4.000,\
             40.000,{interval_ms},{ticks}"
        )
    });
    let session = import(&format!("{header}\n{}\n", rows.join("\n")));
    let run = only_run(&session);
    let expected = [16.667, 16.667, 16.667, 16.667, 16.666, 16.667].map(Some);
    assert_eq!(intervals(run), expected);
    assert_eq!(display_intervals(run), expected);
    assert_eq!(
        times(run),
        [0.0, 0.016666, 0.033333, 0.05, 0.066666, 0.083333]
    );
    let ticks = run.frames.iter().map(|frame| frame.qpc_ms);
    assert!(ticks.is_sorted_by(|a, b| a < b));
    assert_warnings(&session, &["sorted by their presents", "only 6"]);
}

#[test]
fn a_late_row_of_one_swap_chain_leaves_the_others_alone() {
    let presents = at_60_fps(8, 5);
    let late = table_of(&presents, &[0, 1, 2, 4, 3, 5, 6, 7]);
    let other = table_of(&presents, &[0, 1, 2, 3, 4, 5, 6, 7]).replace("0x1F2E3D4C", "0x5A6B7C8D");
    let alone = import(&other);
    let rows = other.lines().zip(late.lines()).skip(1);
    let rows = rows.map(|(other, late)| format!("{other}\n{late}\n"));
    let session = import(&format!("{COLUMNS}\n{}", rows.collect::<String>()));
    let [first, second] = &session.runs[..] else {
        panic!("{:?}", session.runs);
    };
    // Its animation error is still there, too.
    assert_eq!(first, only_run(&alone));
    assert_eq!(intervals(second), [Some(16.6667); 7]);
    let expected = [
        "Run 1: The recording had 2 streams",
        "Run 1: The number of frames is only 7",
        "Run 2: Rows that were not in the order of time: 1.",
        "Run 2: The number of frames is only 7",
    ];
    assert_warnings(&session, &expected);
    assert!(session.warnings.iter().all(|note| !note.contains("0x")));
}

#[test]
fn presents_of_unknown_swap_chains_are_not_counted_from_each_other() {
    // Two swap chains with a present every 16.6667 ms. The rows of the second one come later.
    let first = table_of(&at_60_fps(30, 0), &backwards(30, 0..1));
    let second = first.replace("0x1F2E3D4C", "0x5A6B7C8D");
    let shifted = |time: &str| format!("{:.4}", time.parse::<f64>().unwrap() + 5.0);
    let second = with_times(&second, "TimeInMs", shifted);
    let rows: String = second
        .lines()
        .skip(1)
        .map(|row| row.to_owned() + "\n")
        .collect();
    let both = first + &rows;
    // Without the start of the CPU work the present is the clock, so the rows are not in order.
    let both = both.replacen("CPUStartQPCTimeInMs", "Unknown", 1);
    for name in ["ProcessID", "SwapChainAddress"] {
        // The address stays in the rows, where nobody knows what it is.
        let table = both
            .replacen(name, "Unknown", 1)
            .replace("0x5A6B7C8D", "0x1F2E3D4C");
        let session = import(&table);
        let run = only_run(&session);
        assert_eq!(run.frames.len(), 58);
        assert!(times(run).is_sorted());
        assert_eq!(intervals(run), [Some(16.6667); 58], "{name}");
        assert!(
            session
                .warnings
                .iter()
                .any(|note| note.ends_with("late ones may be wrong."))
        );
    }
    // With both columns every row belongs to its swap chain, and none is late.
    let session = import(&both);
    assert_eq!(session.runs.len(), 2);
    assert!(
        session
            .warnings
            .iter()
            .all(|note| !note.contains("order of time"))
    );
}

#[test]
fn the_raw_frames_of_this_app_are_only_sorted() {
    // What was put right is saved and read back as it is.
    let table = table_of(&at_60_fps(8, 5), &[0, 1, 2, 4, 3, 5, 6, 7]);
    let mut run = only_run(&import(&table)).clone();
    let read_back = |run: &Run| read(&export::frames_csv(run).unwrap()[..]).unwrap();
    assert_eq!(only_run(&read_back(&run)).frames, run.frames);

    // Their time is that of the CPU work here. A frame out of order is not late by its present, so
    // nothing of it is thrown away.
    let sorted = run.frames.clone();
    run.frames.swap(5, 6);
    let session = read_back(&run);
    assert_eq!(only_run(&session).frames, sorted);
    assert_warnings(&session, &["the late ones may be wrong", "only 7"]);
}
