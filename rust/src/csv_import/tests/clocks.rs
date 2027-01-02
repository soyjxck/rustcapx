//! Times without a unit of their own: what PresentMon writes with `--qpc_time` and `--date_time`, and
//! the microseconds of MangoHud.

use super::*;

/// The performance counter when PresentMon began, in ticks of 0.1 µs.
const BEGAN: u64 = 90_000_000_000;
/// How long a present call takes.
const IN_PRESENT: u64 = 2_000;

/// How PresentMon writes the time of a present and the start of the CPU work.
#[derive(Debug, Clone, Copy)]
enum Unit {
    /// `--qpc_time_ms`, which is read by its name.
    Ms,
    /// `--qpc_time`
    Ticks,
    /// `--date_time`
    Date,
}

impl Unit {
    fn names(self) -> [&'static str; 2] {
        match self {
            Self::Ms => ["TimeInMs", "CPUStartQPCTimeInMs"],
            Self::Ticks => ["TimeInQPC", "CPUStartQPC"],
            Self::Date => ["TimeInDateTime", "CPUStartDateTime"],
        }
    }

    fn write(self, ticks: u64) -> String {
        match self {
            Self::Ms => ms(ticks),
            Self::Ticks => ticks.to_string(),
            Self::Date => date(ticks),
        }
    }
}

/// Ticks in milliseconds with the four decimals of PresentMon.
fn ms(ticks: u64) -> String {
    format!("{:.4}", ticks as f64 / 1e4)
}

/// The local time at these ticks. PresentMon began on a July evening, a moment before midnight.
fn date(ticks: u64) -> String {
    let ticks = ticks - BEGAN + (24 * 3600 - 1) * 10_000_000;
    let (seconds, rest) = (ticks / 10_000_000, ticks % 10_000_000);
    let (day, hour) = (3 + seconds / 86_400, seconds / 3600 % 24);
    let (minute, second) = (seconds / 60 % 60, seconds % 60);
    format!(
        "2024-7-{day} {hour}:{minute:02}:{second:02}.{:09}",
        rest * 100
    )
}

/// The table of PresentMon 2.3.1 and later for presents at these ticks since it began. It counts
/// each row from the one before, with a 0 for less than nothing.
fn presents(unit: Unit, ticks: &[u64]) -> String {
    let [time, start] = unit.names();
    let mut table = format!(
        "Application,ProcessID,SwapChainAddress,{time},MsBetweenPresents,{start},MsCPUBusy"
    );
    for pair in ticks.windows(2) {
        let (called, started) = (BEGAN + pair[1], BEGAN + pair[0] + IN_PRESENT);
        table += &format!(
            "\nGame.exe,7,0xA1,{},{},{},{}",
            unit.write(called),
            ms(pair[1].saturating_sub(pair[0])),
            unit.write(started),
            ms(called.saturating_sub(started))
        );
    }
    table + "\n"
}

/// Presents of a game with frame times that differ by far more than the in-step check allows.
fn uneven(count: u64) -> Vec<u64> {
    let mut at = 0;
    let steps = [166_667_u64, 90_001, 213_334, 140_005, 181_119];
    let next = |index: u64| {
        at += steps[index as usize % steps.len()];
        at
    };
    (0..count).map(next).collect()
}

fn without_counter(run: &Run) -> Vec<Frame> {
    let frames = run.frames.iter().cloned();
    let without = |frame| Frame {
        qpc_ms: None,
        ..frame
    };
    frames.map(without).collect()
}

#[test]
fn ticks_and_dates_place_the_frames_like_milliseconds() {
    // Three seconds across midnight, in order, with two late rows, and with a pause that PresentMon
    // does not count.
    let in_order = uneven(200);
    let mut late = in_order.clone();
    late.swap(50, 51);
    late.swap(120, 121);
    for ticks in [in_order, late] {
        let expected = import(&presents(Unit::Ms, &ticks));
        let expected_run = only_run(&expected);
        assert_eq!(expected_run.frames.len(), 199);
        for unit in [Unit::Ticks, Unit::Date] {
            let session = import(&presents(unit, &ticks));
            assert_eq!(session.warnings, expected.warnings, "{unit:?}");
            let run = only_run(&session);
            assert!(run.extras.contains_key("time_origin_s"));
            let fields = &session.metadata["csv"]["fields"];
            assert_eq!(fields["time_s"], unit.names()[1]);
            if matches!(unit, Unit::Ticks) {
                assert_eq!(run.frames, expected_run.frames);
                assert_eq!(fields["qpc_ms"], "CPUStartQPC");
            } else {
                assert_eq!(run.frames, without_counter(expected_run));
                assert!(fields.get("qpc_ms").is_none());
            }
        }
    }
}

#[test]
fn a_frame_of_the_driver_does_not_take_the_time_of_its_present_twice() {
    // AFMF shows two frames for every present, and PresentMon writes a row for each.
    let doubled = |unit| {
        let table = presents(unit, &uneven(100));
        let mut lines = table.lines();
        let header = format!("{},FrameType\n", lines.next().unwrap());
        let rows = lines.map(|row| format!("{row},AMD_AFMF\n{row},Application\n"));
        header + &rows.collect::<String>()
    };
    let expected = import(&doubled(Unit::Ms));
    let length_s = |session: &Session| only_run(session).frames.last().unwrap().time_s;
    assert!((1.5..1.7).contains(&length_s(&expected)));
    for unit in [Unit::Ticks, Unit::Date] {
        let session = import(&doubled(unit));
        assert_eq!(only_run(&session).frames.len(), 198);
        assert_eq!(length_s(&session), length_s(&expected), "{unit:?}");
    }
}

#[test]
fn a_short_table_counts_the_present_once_on_both_displays() {
    // Only one step. Neither raw clock has enough evidence for the usual clock check.
    for unit in [Unit::Ticks, Unit::Date] {
        for name in unit.names() {
            let first = unit.write(BEGAN);
            let next = unit.write(BEGAN + 100_000);
            let table = format!(
                "Application,ProcessID,SwapChainAddress,{name},MsBetweenPresents,FrameType,MsClickToPhotonLatency\n\
                 Game.exe,7,0xA1,{first},10,AMD_AFMF,11\n\
                 Game.exe,7,0xA1,{first},10,Application,12\n\
                 Game.exe,7,0xA1,{next},10,Application,13\n\
                 Game.exe,7,0xA1,{next},10,AMD_AFMF,14\n"
            );
            let session = import(&table);
            let run = only_run(&session);
            assert!(!run.extras.contains_key("time_origin_s"), "{name}");
            assert_eq!(times(run), [0.0, 0.0, 0.01, 0.01], "{name}");
            assert_eq!(intervals(run), [Some(10.0); 4]);
            let samples = &run.sensors[0].samples;
            assert!(samples.iter().map(|s| s.time_s).eq(times(run)));
            assert_eq!(samples[3].value, Some(14.0));

            // A repeated time alone says nothing about the number of presents.
            let regular = import(&table.replace("AMD_AFMF", "Application"));
            assert_eq!(times(only_run(&regular)), [0.0, 0.01, 0.02, 0.03]);
            let missing = import(&table.replace(&first, "NA").replace(&next, "NA"));
            assert_eq!(times(only_run(&missing)), [0.0, 0.01, 0.02, 0.03]);
        }
    }
}

#[test]
fn a_repeated_clock_does_not_join_two_pairs_or_different_intervals() {
    let session = import(
        "Application,ProcessID,SwapChainAddress,TimeInQPC,MsBetweenPresents,FrameType\n\
         Game.exe,7,0xA1,100000,10,AMD_AFMF\n\
         Game.exe,7,0xA1,100000,10,Application\n\
         Game.exe,7,0xA1,100000,10,AMD_AFMF\n\
         Game.exe,7,0xA1,100000,10,Application\n\
         Game.exe,7,0xA1,100000,20,AMD_AFMF\n\
         Game.exe,7,0xA1,100000,10,Application\n",
    );
    assert_eq!(
        times(only_run(&session)),
        [0.0, 0.0, 0.01, 0.01, 0.03, 0.04]
    );
}

#[test]
fn a_shared_cpu_start_does_not_hide_a_distinct_present() {
    let session = import(
        "Application,ProcessID,SwapChainAddress,CPUStartQPC,TimeInQPC,MsBetweenPresents,FrameType\n\
         Game.exe,7,0xA1,100000,200000,10,AMD_AFMF\n\
         Game.exe,7,0xA1,100000,300000,10,Application\n\
         Game.exe,7,0xA1,100000,?,10,AMD_AFMF\n\
         Game.exe,7,0xA1,100000,?,10,Application\n",
    );
    assert_eq!(times(only_run(&session)), [0.0, 0.01, 0.02, 0.03]);
}

#[test]
fn the_cpu_work_in_ticks_tells_the_presents() {
    // PresentMon 2.0 to 2.3.
    let table = |unit: Unit| {
        let names = CPU_HEADER.replace("CPUStartTime", unit.names()[1]);
        let mut start = BEGAN;
        let rows = (0..60_u64).map(|index| {
            let (frame, busy) = (150_000 + 1_000 * (index % 7), 40_000 + 30_000 * (index % 3));
            let row = cpu_row(unit.write(start), frame as f64 / 1e4, busy as f64 / 1e4);
            start += frame;
            row
        });
        format!("{names}\n{}\n", rows.collect::<Vec<_>>().join("\n"))
    };
    let expected = import(&table(Unit::Ms));
    assert!(
        intervals(only_run(&expected))[1..]
            .iter()
            .all(Option::is_some)
    );
    for unit in [Unit::Ticks, Unit::Date] {
        let session = import(&table(unit));
        let (run, expected) = (only_run(&session), only_run(&expected));
        assert_eq!(without_counter(run), without_counter(expected), "{unit:?}");
        assert_warnings(&session, &["approximate"]);
    }
}

#[test]
fn the_frequency_of_an_older_counter_follows_from_the_intervals() {
    // The High Precision Event Timer.
    const HERTZ: f64 = 14_318_180.0;
    let ticks = uneven(300);
    let expected = import(&presents(Unit::Ms, &ticks));
    let table = presents(Unit::Ticks, &ticks);
    let mut slow = String::new();
    for (index, line) in table.lines().enumerate() {
        let mut cells: Vec<String> = line.split(',').map(str::to_owned).collect();
        for column in [3, 5].into_iter().filter(|_| index > 0) {
            let ticks: f64 = cells[column].parse().unwrap();
            cells[column] = format!("{:.0}", ticks / 1e7 * HERTZ);
        }
        slow += &(cells.join(",") + "\n");
    }
    let session = import(&slow);
    let note =
        "CPUStartQPC does not tell how fast it ticks. By the present intervals it is 14.318 MHz.";
    assert_eq!(session.warnings, [note]);
    let frames = only_run(&session).frames.iter();
    for (frame, expected) in frames.zip(&only_run(&expected).frames) {
        assert!((frame.time_s - expected.time_s).abs() < 1e-6);
        // Good enough for a time in the recording, but not for one since the start of Windows.
        assert_eq!(frame.qpc_ms, None);
    }

    // Numbers that have nothing to do with the intervals are no clock at all.
    let odd = table.replace(",TimeInQPC,", ",Unknown,");
    let odd: Vec<String> = odd
        .lines()
        .enumerate()
        .map(|(index, line)| match index {
            0 => line.to_owned(),
            _ => line.replace(",9000", &format!(",{}", index * index % 97)),
        })
        .collect();
    let session = import(&odd.join("\n"));
    assert!(!only_run(&session).extras.contains_key("time_origin_s"));
    assert_warnings(&session, &["only CPUStartQPC. The times are the sum"]);
}

#[test]
fn presentmon_1_has_dates_in_its_column_of_seconds() {
    let table = presents(Unit::Date, &uneven(60));
    let table = table.replacen("TimeInDateTime", "TimeInSeconds", 1);
    let table = table.replacen("CPUStartDateTime", "Unknown", 1);
    let session = import(&table);
    let run = only_run(&session);
    assert_eq!(run.extras["time_origin_s"], 86_399.0256668);
    assert_eq!(times(run)[..3], [0.0, 0.0213334, 0.0353339]);
    assert_warnings(&session, &[]);
}

#[test]
fn a_clock_that_contradicts_the_table_costs_no_recording() {
    // The night in which the clocks go back. The frames go on as before.
    let table = presents(Unit::Date, &uneven(200));
    let table = table.replace("2024-7-4 0:00:01", "2024-7-3 23:00:01");
    let session = import(&table);
    assert_eq!(only_run(&session).frames.len(), 199);
    assert_warnings(&session, &["only CPUStartDateTime. The times are the sum"]);
}

#[test]
fn a_late_row_without_a_readable_clock_costs_no_recording() {
    // Too few rows to tell the unit of the ticks.
    let session = import(
        "Application,ProcessID,SwapChainAddress,TimeInQPC,MsBetweenPresents\n\
         Game.exe,7,0xA1,100000,10\n\
         Game.exe,7,0xA1,300000,20\n\
         Game.exe,7,0xA1,200000,0\n\
         Game.exe,7,0xA1,400000,20\n",
    );
    let run = only_run(&session);
    assert_eq!(times(run), [0.0, 0.02, 0.02, 0.04]);
    assert_eq!(run.frames[2].present_ms, None);
    assert_warnings(
        &session,
        &[
            "only TimeInQPC. The times are",
            "only 4",
            "Rows with a present interval of 0: 1. Nothing tells their time",
        ],
    );
}

#[test]
fn a_time_that_no_clock_can_reach_names_its_line() {
    for time in ["1e302", "-1e16", "inf"] {
        let bad = format!("Game.exe,7,0xA1,DXGI,0,{time},10,10,20");
        let error = failure(&table([row(1.0), bad, row(1.02)]));
        let expected = format!("Line 3: TimeInSeconds is '{time}', not a time");
        assert_eq!(error, expected);
    }
}

/// What MangoHud writes for frames of this length, with the frame rate that it shows beside them.
fn mangohud(frames: &[(f64, f64)], unit_per_ms: f64) -> String {
    let mut text = "os,cpu,gpu,ram,kernel,driver,cpuscheduler\n\
                    Debian,CPU,GPU,32784344,6.1,4.6 Mesa,schedutil\n\
                    fps,frametime,cpu_load,gpu_load,elapsed\n"
        .to_owned();
    let mut elapsed_ms = 0.0;
    for (fps, frame_ms) in frames {
        elapsed_ms += frame_ms;
        let (frame, elapsed) = (frame_ms * unit_per_ms, elapsed_ms * 1e6);
        text += &format!("{fps},{frame},20,90,{elapsed:.0}\n");
    }
    text
}

#[test]
fn mangohud_0_6_wrote_microseconds() {
    // Up to 0.6.7 the rate is an average since its last update, and 0 in the first row after one.
    // A long frame is far from it.
    let frames: Vec<(f64, f64)> = (0..40)
        .map(|index| match index {
            10 | 20 | 30 => (0.0, 16.667),
            25 => (59.9, 812.5),
            _ => (60.1, 16.667),
        })
        .collect();
    let old = import(&mangohud(&frames, 1e3));
    let new = import(&mangohud(&frames, 1.0));
    assert_eq!(only_run(&old).frames, only_run(&new).frames);
    assert_eq!(only_run(&old).sensors, only_run(&new).sensors);
    assert_eq!(only_run(&old).frames[1].present_ms, Some(16.667));
    assert_warnings(
        &old,
        &[
            "in microseconds, as MangoHud 0.6.2 to 0.6.8",
            "periodically",
        ],
    );
    assert_warnings(&new, &["periodically"]);

    // Without the rate the clock tells it, and without the clock the rate.
    for name in ["fps", "elapsed"] {
        let [old, new] = [1e3, 1.0].map(|unit| {
            let text = mangohud(&frames, unit).replacen(name, "unknown", 1);
            only_run(&import(&text)).clone()
        });
        assert_eq!(old.frames.len(), 40);
        for (old, new) in old.frames.iter().zip(&new.frames) {
            assert_eq!(old.present_ms, new.present_ms, "{name}");
            assert!((old.time_s - new.time_s).abs() < 1e-9, "{name}");
        }
        assert_eq!(old.sensors.len(), new.sensors.len());
    }
}
