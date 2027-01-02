//! Readings made up for the tests. Nothing here reads a sensor, a file or the clock.

use super::*;

type Samples = Vec<(f64, Option<f64>)>;

/// Key, name, kind and unit of the board power of an NVIDIA card in a native capture.
const GPU_POWER: [&str; 4] = ["/gpu-nvidia/0/power/0", "GPU Power", "Power", "W"];

#[test]
fn gpu_busy_and_windows_engine_load_are_distinct_from_bus_and_vram_counters() {
    let valid = |name: &str, key: &str| {
        is_gpu_load(&SensorTrack {
            name: name.into(),
            key: key.into(),
            unit: "%".into(),
            kind: "Load".into(),
            ..Default::default()
        })
    };
    for (name, key) in [
        ("GPU Busy", "gpu_busy"),
        ("GPU 3D Engine", "/gpu-windows/luid_0x0_0x1_phys_0/load/0"),
        ("GPU Core Load", "/gpu-nvidia/0000:01:00.0/load/0"),
    ] {
        assert!(valid(name, key), "{name}");
    }
    for (name, key) in [
        ("GPU Bus Load", "gpu"),
        ("GPU load", "gpuBusLoad"),
        ("GPU Memory Busy", "gpu"),
        ("GPU Video Busy", "gpu"),
        ("GPU Compute Usage", "gpu"),
        ("GPU Copy Load", "gpu"),
        ("GPU 3D Controller", "gpu"),
        ("GPU Fan Usage", "gpu"),
    ] {
        assert!(!valid(name, key), "{name}");
    }
}
const GPU_TEMPERATURE: [&str; 4] = [
    "/gpu-nvidia/0/temperature/0",
    "GPU Core",
    "Temperature",
    "°C",
];

/// The slots of the review (S3): the readings average 200 W, filling the gaps made that 260 W.
const GAPPED: [Option<f64>; 5] = [None, Some(300.0), None, None, Some(100.0)];

fn track([key, name, kind, unit]: [&str; 4], samples: Samples) -> SensorTrack {
    SensorTrack {
        key: key.into(),
        name: name.into(),
        kind: kind.into(),
        unit: unit.into(),
        samples: samples
            .into_iter()
            .map(|(time_s, value)| Sample { time_s, value })
            .collect(),
    }
}

fn power(samples: Samples) -> SensorTrack {
    track(GPU_POWER, samples)
}

fn every(step_s: f64, values: &[Option<f64>]) -> Samples {
    values
        .iter()
        .enumerate()
        .map(|(index, value)| (index as f64 * step_s, *value))
        .collect()
}

fn read(samples: &[(f64, f64)]) -> Samples {
    samples
        .iter()
        .map(|&(time_s, value)| (time_s, Some(value)))
        .collect()
}

fn run(sensors: Vec<SensorTrack>) -> Run {
    Run {
        sensors,
        ..Default::default()
    }
}

fn range(start_s: f64, end_s: f64) -> Option<Window> {
    Some(Window { start_s, end_s })
}

fn values(samples: &[Sample]) -> Vec<Option<f64>> {
    samples.iter().map(|sample| sample.value).collect()
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} instead of {expected}"
    );
}

/// Tracks with uneven intervals, repeated times, failed reads and pauses, the same ones every time.
fn irregular_tracks() -> Vec<SensorTrack> {
    let mut state = 271_828_u32;
    let mut random = move |below: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % below
    };
    (0..60)
        .map(|_| {
            let mut time_s = f64::from(random(100));
            let samples = (0..50)
                .map(|_| {
                    time_s += match random(12) {
                        0 => 0.0,
                        1 => 9.0,
                        2 => 0.5,
                        _ => 0.2 + f64::from(random(100)) / 1000.0,
                    };
                    let watts = f64::from(random(450));
                    (time_s, (random(5) > 0).then_some(watts))
                })
                .collect();
            power(samples)
        })
        .collect()
}

#[test]
fn failed_reads_are_counted_and_do_not_move_the_average() {
    for step_s in [0.1, 0.25, 1.0 / 3.0, 2.0] {
        let run = run(vec![power(every(step_s, &GAPPED))]);
        let whole = range(0.0, 4.0 * step_s);
        for range in [None, whole, range(f64::NEG_INFINITY, f64::INFINITY)] {
            let watts = summarize(&run.sensors[0], range).unwrap();
            assert_eq!((watts.valid, watts.missing), (2, 3));
            assert_eq!((watts.min, watts.mean, watts.max), (100.0, 200.0, 300.0));
            assert_eq!(fps_per_10w(&run, range, 100.0), Some(5.0));
        }
    }
}

#[test]
fn a_number_that_is_none_is_a_failed_read_and_zero_is_a_reading() {
    let readings = [Some(f64::NAN), Some(0.0), Some(f64::INFINITY), Some(4.0)];
    let idle = power(every(1.0, &readings));
    let watts = summarize(&idle, None).unwrap();
    assert_eq!((watts.valid, watts.missing), (2, 2));
    assert_eq!((watts.min, watts.mean, watts.max), (0.0, 2.0, 4.0));

    // Nobody knows where on the timeline this one belongs.
    let mut unplaced = idle.clone();
    unplaced.samples.push(Sample {
        time_s: f64::NAN,
        value: Some(900.0),
    });
    let whole = summarize(&unplaced, None).unwrap();
    assert_eq!((whole.valid, whole.missing, whole.max), (2, 3, 4.0));
    assert_eq!(summarize(&unplaced, range(0.0, 3.0)), Some(watts));
}

#[test]
fn a_range_includes_the_samples_on_its_ends() {
    let watts = summarize(&power(every(0.25, &GAPPED)), range(0.25, 0.75)).unwrap();
    assert_eq!((watts.valid, watts.missing, watts.mean), (1, 2, 300.0));
}

#[test]
fn a_range_without_a_reading_has_no_result() {
    let track = power(every(0.25, &GAPPED));
    for (start_s, end_s) in [
        (0.5, 0.75),
        (0.3, 0.4),
        (-2.0, -1.0),
        (1.5, 60.0),
        (1.0, 0.0),
        (f64::NAN, 1.0),
        (0.0, f64::NAN),
    ] {
        let range = range(start_s, end_s);
        assert_eq!(summarize(&track, range), None, "{start_s} to {end_s}");
        assert_eq!(efficiency(&track, range, 100.0), None);
    }
    for samples in [vec![], vec![(0.0, None), (1.0, None)]] {
        assert_eq!(summarize(&power(samples), None), None);
    }
}

/// The review found 300 W at 42 s in a run that had recorded no power at all.
#[test]
fn a_run_without_power_borrows_none_from_the_next() {
    let without = run(vec![track(GPU_TEMPERATURE, vec![(42.0, Some(60.0))])]);
    let with = run(vec![power(every(0.25, &GAPPED))]);
    for empty in [&without, &Run::default()] {
        assert_eq!(gpu_power(empty), None);
        assert_eq!(fps_per_10w(empty, None, 100.0), None);
    }
    assert_eq!(fps_per_10w(&with, range(41.5, 42.5), 100.0), None);
    assert_eq!(fps_per_10w(&with, None, 100.0), Some(5.0));
}

#[test]
fn constant_power_stays_constant_whatever_the_sampling() {
    let times = [0.0, 0.21, 0.5, 0.77, 4.0, 4.3, 4.3, 5.0];
    let mut samples = read(&times.map(|time_s| (time_s, 250.0)));
    samples[2].1 = None;
    let run = run(vec![power(samples)]);
    for range in [None, range(0.0, 0.6), range(0.2, 4.3)] {
        let watts = summarize(&run.sensors[0], range).unwrap();
        assert_eq!((watts.min, watts.mean, watts.max), (250.0, 250.0, 250.0));
        assert_eq!(watts.p95, 250.0);
        near(watts.energy_j.unwrap(), 250.0 * watts.covered_s);
        assert_eq!(fps_per_10w(&run, range, 100.0), Some(4.0));
    }
}

/// A log with one row per frame: 10 s of 200 W at 200 FPS, then 10 s of 400 W at 50 FPS. The mean of
/// its rows is 240 W.
#[test]
fn readings_count_for_their_time_and_not_for_their_number() {
    let fast = (0..2000).map(|frame| (f64::from(frame) * 0.005, Some(200.0)));
    let slow = (0..500).map(|frame| (10.0 + f64::from(frame) * 0.02, Some(400.0)));
    let run = run(vec![power(fast.chain(slow).collect())]);

    let watts = summarize(&run.sensors[0], None).unwrap();
    assert!((watts.mean - 300.0).abs() < 0.1, "{}", watts.mean);
    assert_eq!(watts.p95, 400.0);
    assert_eq!((watts.valid, watts.missing), (2500, 0));
    near(watts.coverage, 1.0);
    let efficiency = fps_per_10w(&run, None, 125.0).unwrap();
    near(efficiency, 1250.0 / watts.mean);
}

#[test]
fn p95_is_the_percentile_of_the_frame_times() {
    let p95 = |values: &[Option<f64>]| {
        let watts = summarize(&power(every(0.25, values)), None).unwrap();
        watts.p95
    };
    let ramp = |count: u32| -> Vec<Option<f64>> {
        (1..=count)
            .rev()
            .map(|value| Some(f64::from(value)))
            .collect()
    };
    // R-8 takes the value at rank (n + 1/3) * 0.95 + 1/3.
    near(p95(&ramp(20)), 19.65);
    near(p95(&ramp(100)), 95.65);
    assert_eq!(p95(&[Some(7.0)]), 7.0);
    assert_eq!(p95(&[Some(7.0), None, Some(9.0)]), 9.0);
}

#[test]
fn a_pause_in_the_log_is_an_outage() {
    // 4 Hz, with nothing from 2 to 12 s.
    let before = (0..9).map(|index| (f64::from(index) * 0.25, Some(100.0)));
    let after = (0..9).map(|index| (12.0 + f64::from(index) * 0.25, Some(400.0)));
    let watts = summarize(&power(before.chain(after).collect()), None).unwrap();
    assert_eq!(watts.missing, 0);
    // The readings beside the pause do not stand for it.
    near(watts.mean, 250.0);
    near(watts.covered_s, 4.25);
    near(watts.coverage, 4.25 / 14.0);
    near(watts.longest_gap_s, 9.75);
    near(watts.energy_j.unwrap(), 2.125 * 100.0 + 2.125 * 400.0);
}

#[test]
fn a_lost_and_a_failed_read_leave_the_same_gap() {
    let covered = |samples: Samples| {
        let watts = summarize(&power(samples), None).unwrap();
        (watts.coverage, watts.longest_gap_s)
    };
    let logged = |times: &[f64]| -> Samples {
        let samples = times.iter().map(|&time_s| (time_s, Some(100.0)));
        samples.collect()
    };
    assert_eq!(covered(logged(&[0.0, 1.0, 3.0, 4.0])), (0.75, 1.0));
    let mut failed = logged(&[0.0, 1.0, 2.0, 3.0, 4.0]);
    failed[2].1 = None;
    assert_eq!(covered(failed), (0.75, 1.0));

    // Jitter is none, and neither is a hitch of the game in a log with one row per frame.
    assert_eq!(covered(logged(&[0.0, 1.0, 2.5, 3.5])), (1.0, 0.0));
    let (coverage, longest_gap_s) = covered(logged(&[0.0, 0.01, 0.02, 0.22, 0.23]));
    near(coverage, 1.0);
    assert_eq!(longest_gap_s, 0.0);
}

/// The original CapFrameX saves all tracks of a run on one time axis, also those that were read at
/// times of their own. The empty samples a track gets that way are no failed reads and must not
/// change what it says, not even where a read did fail or came late.
#[test]
fn the_slots_of_other_tracks_change_nothing() {
    let reads = (0..41).map(|index: u32| {
        let late_s = if index == 30 { 0.2 } else { 0.0 };
        let watts = 200.0 + f64::from(index % 7) * 20.0;
        let time_s = f64::from(index) * 0.25 + late_s;
        (time_s, (index != 20).then_some(watts))
    });
    let alone = power(reads.collect());
    let mut shared = alone.clone();
    shared.samples.extend((0..500).map(|index| Sample {
        time_s: 0.003 + f64::from(index) * 0.02,
        value: None,
    }));

    let range = range(0.0, 10.0);
    let expected = summarize(&alone, range).unwrap();
    assert_eq!((expected.valid, expected.missing), (40, 1));
    // Open are 0.25 s of the failed read and 0.2 s of the late one.
    near(expected.covered_s, 9.55);
    let actual = summarize(&shared, range).unwrap();
    assert_eq!((actual.valid, actual.missing), (40, 501));
    let same_slots = SensorSummary {
        missing: expected.missing,
        ..actual
    };
    assert_eq!(same_slots, expected);
    assert_eq!(series(&shared), series(&alone));
    assert_eq!(moving_average(&shared, 2.0), moving_average(&alone, 2.0));
    assert_eq!(resample(&shared, range, 50), resample(&alone, range, 50));
    assert_eq!(reading_at(&shared, 5.2), reading_at(&alone, 5.2));
}

#[test]
fn a_range_beyond_the_track_shows_what_was_not_logged() {
    let track = power(every(1.0, &[Some(100.0); 11]));
    let watts = summarize(&track, range(-5.0, 20.0)).unwrap();
    assert_eq!((watts.valid, watts.missing), (11, 0));
    near(watts.coverage, 11.0 / 25.0);
    near(watts.longest_gap_s, 9.5);
}

#[test]
fn energy_is_power_times_time() {
    let step = |second: usize| Some(if second < 5 { 100.0 } else { 200.0 });
    let track = power(every(1.0, &std::array::from_fn::<_, 11, _>(step)));
    let energy = |range| summarize(&track, range).unwrap().energy_j.unwrap();
    near(energy(None), 4.5 * 100.0 + 5.5 * 200.0);
    near(energy(range(0.0, 4.0)), 400.0);
    // A range cuts the time of the readings on its ends.
    near(energy(range(1.75, 3.25)), 150.0);
    let halves = energy(range(0.0, 4.5)) + energy(range(4.5, 10.0));
    near(halves, energy(None));
}

#[test]
fn only_power_over_some_time_has_energy() {
    let samples = read(&[(0.0, 50.0), (1.0, 50.0), (2.0, 50.0)]);
    for (unit, watts) in [("W", 50.0), ("mW", 0.05), ("kW", 50_000.0), ("", 50.0)] {
        let track = track(["GPU_P", "GPU Power", "Power", unit], samples.clone());
        let summary = summarize(&track, None).unwrap();
        near(summary.energy_j.unwrap(), 2.0 * watts);
        near(efficiency(&track, None, 100.0).unwrap(), 1000.0 / watts);
    }
    let load = ["/gpu-nvidia/0/load/40", "GPU Power", "Load", "%"];
    let factor = ["/gpu-nvidia/0/factor/0", "GPU Power Limit", "Factor", ""];
    for other in [GPU_TEMPERATURE, load, factor] {
        let track = track(other, samples.clone());
        assert_eq!(summarize(&track, None).unwrap().energy_j, None);
        assert_eq!(efficiency(&track, None, 100.0), None);
    }
    let single = summarize(&power(vec![(3.0, Some(50.0))]), None).unwrap();
    assert_eq!((single.mean, single.p95), (50.0, 50.0));
    assert_eq!((single.covered_s, single.energy_j), (0.0, None));
}

#[test]
fn an_unusable_denominator_or_frame_rate_has_no_efficiency() {
    for watts in [0.0, -20.0] {
        let run = run(vec![power(read(&[(0.0, watts), (1.0, watts)]))]);
        assert_eq!(fps_per_10w(&run, None, 100.0), None);
    }
    let run = run(vec![power(read(&[(0.0, 250.0), (1.0, 250.0)]))]);
    assert_eq!(fps_per_10w(&run, None, 100.0), Some(4.0));
    for fps in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(fps_per_10w(&run, None, fps), None);
    }
}

#[test]
fn the_order_of_the_samples_does_not_matter() {
    let sorted = power(every(0.25, &GAPPED));
    let mut mixed = sorted.clone();
    mixed.samples.swap(0, 4);
    mixed.samples.swap(1, 2);
    assert_eq!(summarize(&mixed, None), summarize(&sorted, None));
    assert_eq!(series(&mixed), series(&sorted));
    assert_eq!(resample(&mixed, None, 7), resample(&sorted, None, 7));
}

#[test]
fn readings_of_one_instant_have_an_average_but_no_duration() {
    let track = power(vec![(3.0, Some(50.0)), (3.0, Some(100.0)), (3.0, None)]);
    let watts = summarize(&track, None).unwrap();
    assert_eq!((watts.valid, watts.missing, watts.mean), (2, 1, 75.0));
    assert_eq!((watts.covered_s, watts.energy_j), (0.0, None));
    assert_eq!(
        values(&moving_average(&track, 1.0)),
        [Some(50.0), Some(100.0)]
    );
}

#[test]
fn every_statistic_of_an_irregular_track_is_consistent() {
    for track in irregular_tracks() {
        let watts = summarize(&track, None).unwrap();
        assert_eq!(watts.valid + watts.missing, track.samples.len());
        assert!(watts.min <= watts.mean && watts.mean <= watts.max);
        assert!(watts.min <= watts.p95 && watts.p95 <= watts.max);
        assert!((0.0..=1.0).contains(&watts.coverage));

        // The energy of the parts adds up to that of the whole, wherever it is divided.
        let start_s = track.samples[0].time_s;
        let end_s = track.samples[track.samples.len() - 1].time_s;
        let middle_s = start_s + 0.37 * (end_s - start_s);
        let timeline = Timeline::new(&track);
        let joules = |start_s, end_s| timeline.cover(range(start_s, end_s)).unwrap().integral;
        let parts = joules(start_s, middle_s) + joules(middle_s, end_s);
        near(parts, watts.energy_j.unwrap());
    }
}

#[test]
fn a_chart_line_breaks_in_an_outage_and_nowhere_else() {
    let mut samples = every(
        0.25,
        &[1.0, 2.0, 3.0, 4.0, f64::NAN, f64::NAN, 5.0].map(Some),
    );
    // The slot of another track and a pause.
    samples.insert(1, (0.1, None));
    samples.extend(read(&[(1.75, 6.0), (9.0, 7.0)]));
    let line = series(&power(samples));
    let breaks: Vec<_> = values(&line)
        .split(Option::is_none)
        .map(<[_]>::len)
        .collect();
    assert_eq!(breaks, [4, 2, 1]);
    assert!(line.is_sorted_by(|a, b| a.time_s < b.time_s));
    assert!(series(&power(vec![(0.0, None)])).is_empty());
}

/// From the review (C9): summing up watts until they reach the window in milliseconds gave 400 W.
#[test]
fn a_moving_average_covers_time_whatever_the_rate() {
    for per_second in [10, 20, 100] {
        let samples = (0..2 * per_second).map(|index| {
            let time_s = f64::from(index) / f64::from(per_second);
            (time_s, if time_s < 1.5 { 100.0 } else { 400.0 })
        });
        let track = power(read(&samples.collect::<Vec<_>>()));
        let averages = moving_average(&track, 2.0);
        near(averages[0].value.unwrap(), 100.0);
        near(averages[averages.len() - 1].value.unwrap(), 175.0);
    }
}

#[test]
fn a_moving_average_follows_a_step_within_its_window() {
    let step = [0.0, 0.0, 0.0, 90.0, 90.0, 90.0, 90.0, 90.0].map(Some);
    let averages = moving_average(&power(every(1.0, &step)), 3.0);
    let expected = [0.0, 0.0, 0.0, 30.0, 60.0, 90.0, 90.0, 90.0];
    assert_eq!(averages.len(), expected.len());
    for (average, expected) in averages.iter().zip(expected) {
        near(average.value.unwrap(), expected);
    }
}

#[test]
fn a_moving_average_starts_over_after_a_pause() {
    let mut samples = every(0.25, &[Some(100.0), Some(100.0), None, Some(400.0)]);
    samples.extend(read(&[(9.0, 300.0), (9.25, 300.0), (9.5, 300.0)]));
    let averages = values(&moving_average(&power(samples), 2.0));
    assert_eq!(averages[..3], [Some(100.0), Some(100.0), None]);
    near(averages[3].unwrap(), 200.0);
    let after = Some(300.0);
    assert_eq!(averages[4..], [None, after, after, after]);
    assert!(moving_average(&power(Vec::new()), 2.0).is_empty());
}

#[test]
fn an_absurd_reading_leaves_a_moving_average_with_the_window() {
    let mut samples = every(1.0, &[Some(100.0); 12]);
    samples[4].1 = Some(3.4e38);
    let averages = values(&moving_average(&power(samples), 3.0));
    assert!(averages[4] > Some(1e38) && averages[6] > Some(1e38));
    assert_eq!(averages[7..], [Some(100.0); 5]);
}

#[test]
fn a_moving_average_is_the_average_over_its_window() {
    for track in irregular_tracks() {
        let timeline = Timeline::new(&track);
        for window_s in [0.0, 0.7, 5.0, f64::INFINITY] {
            let averages = moving_average(&track, window_s);
            let averages = averages.iter().filter_map(|sample| sample.value);
            assert_eq!(averages.clone().count(), timeline.readings.len());
            for (index, average) in averages.enumerate() {
                let end_s = timeline.readings[index].time_s;
                let inside: Vec<Average> = timeline.readings[..=index]
                    .iter()
                    .enumerate()
                    .filter(|(other, held)| *other == index || held.time_s > end_s - window_s)
                    .map(|(_, held)| held.weighted())
                    .collect();
                if inside.iter().any(|reading| reading.weight > 0.0) {
                    near(average, mean(&inside).unwrap());
                }
            }
        }
        assert_eq!(moving_average(&track, f64::NAN), series(&track));
        assert_eq!(moving_average(&track, -1.0), series(&track));
    }
}

#[test]
fn an_even_grid_keeps_the_energy_and_the_gaps() {
    let gapped = [100.0, 100.0, f64::NAN, f64::NAN, 300.0, 300.0].map(Some);
    let slots = resample(&power(every(0.25, &gapped)), None, 5);
    let expected = [Some(100.0), Some(100.0), None, Some(300.0), Some(300.0)];
    assert_eq!(values(&slots), expected);
    assert_eq!(slots[2].time_s, 0.625);

    for track in irregular_tracks() {
        let watts = summarize(&track, None).unwrap();
        let timeline = Timeline::new(&track);
        for count in [1, 9, 400] {
            let slots = resample(&track, None, count);
            assert_eq!(slots.len(), count);
            let half_s = slots[0].time_s - track.samples[0].time_s;
            let joules: f64 = slots
                .iter()
                .filter_map(|slot| {
                    let part = range(slot.time_s - half_s, slot.time_s + half_s);
                    Some(slot.value? * timeline.cover(part)?.seconds)
                })
                .sum();
            let expected = watts.energy_j.unwrap();
            assert!((joules - expected).abs() < 1e-6, "{joules} of {expected}");
        }
    }
}

#[test]
fn a_grid_holds_the_nearest_reading_between_two_samples() {
    let coarse = power(read(&[(0.0, 100.0), (1.0, 300.0)]));
    assert_eq!(
        values(&resample(&coarse, None, 4)),
        [Some(100.0), Some(100.0), Some(300.0), Some(300.0)]
    );
    // The same range gives two tracks the same times, also where one of them has nothing.
    let late = track(GPU_TEMPERATURE, read(&[(5.0, 60.0), (6.0, 61.0)]));
    let whole = range(0.0, 6.0);
    let (coarse, late) = (resample(&coarse, whole, 6), resample(&late, whole, 6));
    let times = |slots: &[Sample]| -> Vec<f64> { slots.iter().map(|slot| slot.time_s).collect() };
    assert_eq!(times(&coarse), times(&late));
    assert_eq!(
        values(&late),
        [None, None, None, None, Some(60.0), Some(60.5)]
    );
}

#[test]
fn a_grid_without_length_or_slots_is_empty() {
    let track = power(read(&[(0.0, 100.0), (1.0, 300.0)]));
    assert!(resample(&track, None, 0).is_empty());
    for (start_s, end_s) in [(1.0, 1.0), (1.0, 0.0), (f64::NAN, 1.0), (0.0, f64::NAN)] {
        assert!(resample(&track, range(start_s, end_s), 4).is_empty());
    }
    assert!(resample(&power(Vec::new()), range(0.0, 1.0), 4).is_empty());
    assert!(resample(&power(vec![(1.0, Some(5.0))]), None, 4).is_empty());
}

/// From the review (S4): after 300 W and failed reads, 300 W were still published as current.
#[test]
fn an_old_reading_does_not_pass_for_a_current_one() {
    let on = Some(300.0);
    let track = power(every(0.25, &[on, on, on, None, None, Some(280.0)]));
    assert_eq!(reading_at(&track, -0.1), None);
    assert_eq!(reading_at(&track, f64::NAN), None);

    let state = |time_s| {
        let reading = reading_at(&track, time_s).unwrap();
        near(reading.age_s, time_s - reading.time_s);
        (reading.value, reading.time_s, reading.current)
    };
    assert_eq!(state(0.0), (300.0, 0.0, true));
    assert_eq!(state(0.7), (300.0, 0.5, true));
    // Two reads have failed.
    assert_eq!(state(1.0), (300.0, 0.5, false));
    assert_eq!(state(1.3), (280.0, 1.25, true));
    // The next sample never came.
    assert_eq!(state(5.0), (280.0, 1.25, false));
    assert_eq!(reading_at(&power(vec![(0.0, None)]), 1.0), None);
}

/// Key, name, unit and constant reading of a track.
type Constant<'a> = (&'a str, &'a str, &'a str, f64);

/// The position of the track that counts as the power of the graphics card.
fn chosen(tracks: &[Constant]) -> Option<usize> {
    let kind = |unit: &str| match unit {
        "W" => "Power",
        "%" => "Load",
        _ => "Factor",
    };
    let tracks = tracks.iter().map(|&(key, name, unit, reading)| {
        let samples = read(&[(0.0, reading), (0.25, reading)]);
        track([key, name, kind(unit), unit], samples)
    });
    let run = run(tracks.collect());
    let power = gpu_power(&run)?;
    run.sensors
        .iter()
        .position(|track| std::ptr::eq(track, power))
}

#[test]
fn the_power_of_the_card_is_found_in_records_of_every_kind() {
    let cases: [(&str, usize, &[Constant]); 9] = [
        (
            "NVIDIA, with its power in percent of the limit",
            2,
            &[
                ("/gpu-nvidia/0/load/40", "GPU Power", "%", 96.0),
                ("/gpu-nvidia/0/load/41", "GPU Board Power", "%", 97.0),
                ("/gpu-nvidia/0/power/0", "GPU Power", "W", 431.0),
                ("/intelcpu/0/power/0", "CPU Package", "W", 160.0),
            ],
        ),
        (
            "AMD, whose GPU power is not the whole board",
            1,
            &[
                ("/gpu-amd/0/power/0", "GPU Power", "W", 251.0),
                ("/gpu-amd/0/power/1", "GPU TBP", "W", 292.0),
            ],
        ),
        (
            "Intel Arc, with its connectors",
            3,
            &[
                ("/gpu-intel/0/power/0", "GPU TDP", "W", 150.0),
                ("/gpu-intel/0/power/4", "GPU 8-Pin", "W", 400.0),
                ("/gpu-intel/0/power/2", "GPU VRAM", "W", 20.0),
                ("/gpu-intel/0/power/1", "GPU TBP", "W", 190.0),
            ],
        ),
        (
            "Intel Arc without its board power",
            0,
            &[
                ("/gpu-intel/0/power/0", "GPU TDP", "W", 150.0),
                ("/gpu-intel/0/power/3", "GPU TBP Sim", "W", 190.0),
            ],
        ),
        (
            "AMD in CapFrameX 1.6",
            1,
            &[
                ("/atigpu/0/power/1", "GPU Core", "W", 180.0),
                ("/atigpu/0/power/0", "GPU Total", "W", 220.0),
                ("/atigpu/0/power/3", "GPU Socket", "W", 230.0),
                ("/atigpu/0/power/5", "GPU TBP Sim", "W", 270.0),
            ],
        ),
        (
            "CapFrameX until 2021",
            1,
            &[
                ("CpuPower", "CPU Package", "W", 90.0),
                ("GpuPower", "GPU Power", "W", 220.0),
                ("GpuTBPSim", "GPU TBP Sim", "W", 0.0),
                ("GPUPowerLimit", "GPU Power Limit", "", 1.0),
            ],
        ),
        (
            "FrameView, also with the graphics of the processor",
            2,
            &[
                ("gpuonlypwr(w)(api)", "GPU Chip Power", "W", 183.6),
                (
                    "nv-total-usbcpwr(w)(api)",
                    "GPU Board Power (excl. USB-C)",
                    "W",
                    296.0,
                ),
                ("nvpwr(w)(api)", "GPU Power", "W", 296.0),
                ("amdpwr(w)(api)", "GPU Power", "W", 41.0),
            ],
        ),
        (
            "FrameView with PCAT",
            0,
            &[
                ("pcatpowertotal(w)", "GPU Power (PCAT)", "W", 300.0),
                ("nvpwr(w)(api)", "GPU Power", "W", 305.0),
            ],
        ),
        (
            "The example of the desktop",
            1,
            &[
                ("gpu-load", "GPU Core", "%", 89.0),
                ("gpu-power", "GPU Power", "W", 270.0),
            ],
        ),
    ];
    for (record, expected, tracks) in cases {
        assert_eq!(chosen(tracks), Some(expected), "{record}");
    }
}

#[test]
fn a_meter_at_the_card_comes_before_its_driver_if_it_is_connected() {
    let driver: Constant = ("/gpu-nvidia/0/power/0", "GPU Power", "W", 300.0);
    let system: Constant = ("pmd/system", "PMD system power", "W", 520.0);
    let pmd = |watts| -> Constant<'static> { ("pmd/gpu", "PMD GPU power", "W", watts) };
    assert_eq!(chosen(&[driver, system, pmd(296.0)]), Some(2));
    assert_eq!(chosen(&[driver, pmd(0.4)]), Some(0));

    // An attached log is renamed if the driver has the same name for its reading.
    let renamed: Constant = ("GPU_P", "GPU Power (log)", "W", 296.0);
    assert_eq!(chosen(&[driver, renamed]), Some(1));
    let board: Constant = ("/gpu-amd/0/power/1", "GPU TBP", "W", 292.0);
    let log: Constant = ("GPU Power [W]", "GPU Power", "W", 289.0);
    assert_eq!(chosen(&[board, log]), Some(1));
}

#[test]
fn of_two_cards_the_one_that_drew_the_most_counts() {
    let idle: Constant = ("/gpu-amd/1/power/1", "GPU TBP", "W", 18.0);
    let busy: Constant = ("/gpu-nvidia/0/power/0", "GPU Power", "W", 320.0);
    assert_eq!(chosen(&[idle, busy]), Some(1));
    // Of one card it is the better reading and not the higher one.
    let chip: Constant = ("/gpu-amd/0/power/0", "GPU Power", "W", 340.0);
    let board: Constant = ("/gpu-amd/0/power/1", "GPU TBP", "W", 335.0);
    assert_eq!(chosen(&[idle, chip, board]), Some(2));
}

/// An idle GeForce as NVML reads it, and the same card as HWiNFO does.
const IDLE_GEFORCE: [Constant; 2] = [
    ("/gpu-nvidia/0000:01:00.0/load/0", "GPU Core", "%", 1.0),
    ("/gpu-nvidia/0000:01:00.0/power/0", "GPU Power", "W", 11.5),
];
const IDLE_IN_HWINFO: [Constant; 2] = [
    ("/gpu-hwinfo/1/load/core", "GPU Core (HWiNFO)", "%", 1.0),
    ("/gpu-hwinfo/1/power/power", "GPU Power (HWiNFO)", "W", 11.5),
];
/// A Radeon that renders a game, in the counters of Windows and in HWiNFO.
const BUSY_RADEON: Constant = (
    "/gpu-windows/luid_0x00000000_0x0000d1a3_phys_0/load/0",
    "GPU1 3D Engine",
    "%",
    97.0,
);
const BUSY_IN_HWINFO: [Constant; 2] = [
    ("/gpu-hwinfo/0/load/core", "GPU1 Core (HWiNFO)", "%", 97.0),
    ("/gpu-hwinfo/0/power/tbp", "GPU1 TBP (HWiNFO)", "W", 290.0),
];

#[test]
fn an_idle_card_gives_way_to_the_one_that_rendered() {
    let of_both = [&IDLE_GEFORCE[..], &BUSY_IN_HWINFO].concat();
    assert_eq!(chosen(&of_both), Some(3));
    let of_all = [
        &IDLE_GEFORCE[..],
        &[BUSY_RADEON],
        &IDLE_IN_HWINFO,
        &BUSY_IN_HWINFO,
    ]
    .concat();
    assert_eq!(chosen(&of_all), Some(6));
    // The graphics of a processor can be the ones that render.
    let integrated: [Constant; 2] = [
        ("/gpu-hwinfo/i0/load/core", "GPU2 Core (HWiNFO)", "%", 95.0),
        (
            "/gpu-hwinfo/i0/power/power",
            "GPU2 Power (HWiNFO)",
            "W",
            28.0,
        ),
    ];
    assert_eq!(chosen(&[&IDLE_GEFORCE[..], &integrated].concat()), Some(3));
}

#[test]
fn a_run_has_no_efficiency_if_only_an_idle_card_tells_its_power() {
    assert_eq!(chosen(&IDLE_GEFORCE), None);
    assert_eq!(chosen(&[&IDLE_GEFORCE[..], &[BUSY_RADEON]].concat()), None);
    // A monitor or a video keeps the GeForce a bit busy.
    for (load, rendered) in [(8.0, false), (40.0, false), (60.0, true)] {
        let mut geforce = IDLE_GEFORCE;
        geforce[0].3 = load;
        let found = chosen(&[&geforce[..], &[BUSY_RADEON]].concat());
        assert_eq!(found.is_some(), rendered, "{load}");
    }
    // Logs of other programs only have the GPU in the names.
    let log: [Constant; 2] = [
        ("load", "GPU Core", "%", 1.0),
        ("power", "GPU Power", "W", 11.5),
    ];
    assert_eq!(chosen(&log), None);
    // Nobody knows what this card did.
    assert_eq!(chosen(&log[1..]), Some(0));
}

/// The log of another program can have the keys of a recording. It does not tell what a percentage
/// is of, so such a track has no kind.
#[test]
fn an_attached_log_is_as_clear_about_its_gpus_as_a_recording() {
    let log = "time_s,key,name,unit,value\n\
               0,/gpu-nvidia/0000:01:00.0/load/0,GPU Core,%,1\n\
               0,/gpu-nvidia/0000:01:00.0/power/0,GPU Power,W,11.5\n";
    let both = format!(
        "{log}0,/gpu-hwinfo/0/load/core,GPU1 Core (HWiNFO),%,97\n\
         0,/gpu-hwinfo/0/power/tbp,GPU1 TBP (HWiNFO),W,290\n"
    );
    let attached = |log: &str| run(crate::power_log::read(log.as_bytes()).unwrap());
    assert_eq!(gpu_power(&attached(log)), None);
    assert_eq!(
        gpu_power(&attached(&both)).unwrap().name,
        "GPU1 TBP (HWiNFO)"
    );
}

#[test]
fn a_card_that_renders_keeps_its_power_beside_the_graphics_of_the_processor() {
    let integrated = |load| -> Constant<'static> {
        (
            "/gpu-windows/iluid_0x00000000_0x00003333_phys_0/load/0",
            "GPU1 3D Engine",
            "%",
            load,
        )
    };
    // These show the picture, which can take them longer than the card.
    for (card, processor, expected) in [
        (97.0, 20.0, Some(1)),
        (25.0, 45.0, Some(1)),
        (12.0, 100.0, Some(1)),
        (4.0, 15.0, Some(1)),
        (5.0, 95.0, None),
    ] {
        let mut geforce = IDLE_GEFORCE;
        geforce[0].3 = card;
        let tracks = [&geforce[..], &[integrated(processor)]].concat();
        assert_eq!(chosen(&tracks), expected, "{card} {processor}");
    }
}

#[test]
fn a_meter_at_the_card_counts_whatever_the_loads_say() {
    let meter: Constant = ("pmd/gpu", "PMD GPU power", "W", 296.0);
    let tracks = [&IDLE_GEFORCE[..], &[BUSY_RADEON, meter]].concat();
    assert_eq!(chosen(&tracks), Some(3));
}

#[test]
fn a_recording_says_when_only_another_gpu_has_a_power_reading() {
    let note = |tracks: &[&[Constant]]| {
        let tracks = tracks.concat().into_iter();
        let tracks = tracks.map(|(key, name, unit, reading)| {
            let kind = if unit == "W" { "Power" } else { "Load" };
            track([key, name, kind, unit], read(&[(0.0, reading)]))
        });
        power_note(&tracks.collect::<Vec<_>>())
    };
    let told = note(&[&IDLE_GEFORCE, &[BUSY_RADEON]]).unwrap();
    assert!(told.starts_with("FPS per 10 W is missing.") && told.ends_with('.'));
    // HWiNFO has the other one, nothing ran on any GPU, or there is no power at all.
    for tracks in [
        &[&IDLE_GEFORCE[..], &[BUSY_RADEON], &BUSY_IN_HWINFO][..],
        &[&IDLE_GEFORCE[..]],
        &[&[BUSY_RADEON][..]],
        &[],
    ] {
        assert_eq!(note(tracks), None);
    }
}

#[test]
fn a_part_of_the_pc_is_not_the_power_of_the_card() {
    for (key, name) in [
        ("/intelcpu/0/power/0", "CPU Package"),
        ("/intelcpu/0/power/2", "CPU Graphics"),
        ("pmd/cpu", "PMD CPU power"),
        ("pmd/system", "PMD system power"),
        ("/psu/corsair/0/power/3", "Total watts"),
        ("batterydrainrate(w)", "Discharge Rate"),
        ("/gpu-nvidia/0/power/2", "16-Pin Power"),
        ("/gpu-amd/0/power/2", "GPU SOC"),
        ("nvml/0/limit", "GPU power limit"),
    ] {
        assert_eq!(chosen(&[(key, name, "W", 200.0)]), None, "{name}");
    }
}

#[test]
fn a_card_whose_sensor_gave_nothing_keeps_its_track_without_a_result() {
    let silent = track(GPU_POWER, vec![(0.0, None), (0.25, None)]);
    let run = run(vec![track(GPU_TEMPERATURE, vec![]), silent.clone()]);
    assert_eq!(gpu_power(&run), Some(&silent));
    assert_eq!(fps_per_10w(&run, None, 100.0), None);
}
#[test]
fn load_limit_uses_valid_gpu_samples_only_and_matches_integer_rounding() {
    let mut gpu = track(
        ["/gpu-nvidia/0000:06:00.0/load/0", "GPU Core", "Load", "%"],
        every(
            1.0,
            &[Some(96.5), None, Some(96.75), Some(100.), Some(240.)],
        ),
    );
    assert_eq!(summarize(&gpu, None).unwrap().gpu_load_limit_pct, Some(67.));
    let interval = Window {
        start_s: 2.,
        end_s: 3.,
    };
    assert_eq!(
        summarize(&gpu, Some(interval)).unwrap().gpu_load_limit_pct,
        Some(100.)
    );
    for name in [
        "GPU power limit",
        "GPU Video Load",
        "GPU Memory Controller",
        "GPU Fan",
        "CPU Total",
    ] {
        gpu.name = name.to_owned();
        assert_eq!(summarize(&gpu, None).unwrap().gpu_load_limit_pct, None);
    }
}
