use super::*;

fn frame(time_s: f64, present_ms: f64) -> Frame {
    Frame {
        time_s,
        present_ms: Some(present_ms),
        ..Frame::default()
    }
}

fn run(frames: Vec<Frame>) -> Run {
    Run {
        frames,
        ..Run::default()
    }
}

/// Frames with these present intervals, each stamped at its present.
fn presents(intervals: &[f64]) -> Vec<Frame> {
    let mut time_s = 0.0;
    intervals
        .iter()
        .map(|&ms| {
            time_s += ms / 1000.0;
            frame(time_s, ms)
        })
        .collect()
}

/// 40 pairs on an even display. Both frames of a pair carry one timestamp, and only the
/// application frame carries GPU work.
fn frame_generation(generated: &str) -> Vec<Frame> {
    (0..40)
        .flat_map(|pair| {
            let half = |present_ms, gpu_busy_ms, name: &str| Frame {
                display_ms: Some(5.0),
                gpu_busy_ms: Some(gpu_busy_ms),
                frame_type: Some(name.to_owned()),
                ..frame(f64::from(pair) * 0.01, present_ms)
            };
            [half(9.9, 0.0, generated), half(0.1, 9.0, "Application")]
        })
        .collect()
}

#[track_caller]
fn assert_close(actual: Option<f64>, expected: f64) {
    match actual {
        Some(value) if (value - expected).abs() < 1e-9 => {}
        _ => panic!("{actual:?} instead of {expected}"),
    }
}

#[test]
fn an_empty_selection_only_says_so() {
    let report = inspect(&Run::default(), None, 100.0);

    assert_eq!(
        report,
        Diagnostics {
            target_fps: Some(100.0),
            period_ms: Some(10.0),
            ..Diagnostics::default()
        }
    );
    assert_eq!(report.insights(), ["No frames in this selection."]);
}

#[test]
fn frame_types_tell_who_made_a_frame() {
    let typed = |name: &str| Frame {
        frame_type: Some(name.to_owned()),
        ..Frame::default()
    };

    assert_eq!(FrameKind::of(&typed("Application")), FrameKind::Application);
    for name in ["AMD FSR-FG", "AMD AFMF", "Intel XeSS-FG", "AMD FSR FG"] {
        assert_eq!(FrameKind::of(&typed(name)), FrameKind::Generated, "{name}");
    }
    assert_eq!(FrameKind::of(&typed("Repeated")), FrameKind::Repeated);
    for name in [
        "Unknown",
        "NotSet",
        "Unspecified",
        "NA",
        " ",
        "new vendor token",
    ] {
        assert_eq!(FrameKind::of(&typed(name)), FrameKind::Unknown, "{name}");
    }

    let frames = vec![
        typed("Application"),
        typed("AMD FSR-FG"),
        typed(" AMD FSR-FG "),
        typed("NA"),
        Frame::default(),
    ];
    let report = inspect(&run(frames), None, 60.0);

    assert_eq!(
        (report.application, report.generated, report.unknown),
        (1, 2, 2)
    );
    assert_eq!(report.rows, 5);
    let count = |name: &str, kind, rows| FrameTypeCount {
        name: name.to_owned(),
        kind,
        rows,
    };
    assert_eq!(
        report.frame_types,
        [
            count("AMD FSR-FG", FrameKind::Generated, 2),
            count("Application", FrameKind::Application, 1),
        ]
    );
}

#[test]
fn timestamps_out_of_order_are_counted_between_neighbours() {
    let times = [0.0, 0.01, 0.01, 0.03, 0.02, f64::NAN, 0.04];
    let frames: Vec<_> = times
        .iter()
        .zip(10..)
        .map(|(&time_s, ms)| frame(time_s, f64::from(ms)))
        .collect();
    let run = run(frames);
    let report = inspect(&run, None, 60.0);

    assert_eq!(report.rows, 7);
    assert_eq!(report.repeated_timestamps, 1);
    assert_eq!(report.reversed_timestamps, 1);
    assert_eq!(report.invalid_timestamps, 1);
    assert_eq!(report.duplicate_rows, 0);
    assert_close(report.span_s, 0.04);
    assert_eq!(report.timeline_gap_ms, None);
    assert_eq!(
        report.insights()[..2],
        [
            "1 frame has an earlier timestamp than the frame before: check the source before using ranges or time charts.",
            "1 frame has no usable timestamp; a selected range leaves such frames out.",
        ]
    );

    let all = Window {
        start_s: 0.0,
        end_s: 1.0,
    };
    assert_eq!(inspect(&run, Some(all), 60.0).rows, 6);
}

#[test]
fn intervals_are_grouped_by_how_far_they_miss_the_target() {
    let report = inspect(
        &run(presents(&[8.0, 10.0, 10.5, 11.0, 15.0, 25.0])),
        None,
        100.0,
    );

    assert_eq!(report.valid_intervals, 6);
    assert_eq!(report.over_budget, 4);
    assert_close(report.over_budget_pct, 400.0 / 6.0);
    assert_close(report.interval_error_ms, 23.5 / 6.0);
    assert_close(report.present.mean_ms, 79.5 / 6.0);
    assert_close(report.present.step_ms, 17.0 / 5.0);
    assert_eq!(
        report.present.budget,
        Some(Budget {
            within: 2,
            slightly_over: 2,
            over: 1,
            far_over: 1,
            excess_ms: 21.5
        })
    );
    assert_eq!(
        report.insights(),
        [
            "4 of 6 present intervals (66.7%) are longer than the 10.00 ms target (100 FPS): 2 by at most 10%, 1 by up to 100%, 1 by more than 100%.",
            "The longest present interval took 25.00 ms at 0.08 s, 15.00 ms over the target.",
            "Not recorded: display intervals, GPU busy time, CPU busy time, latency, frame types, dropped flags.",
        ]
    );
}

#[test]
fn without_a_usable_target_nothing_is_over_budget() {
    let run = run(presents(&[8.0, 25.0]));

    for target in [0.0, -60.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let report = inspect(&run, None, target);

        assert_eq!(
            (report.target_fps, report.period_ms),
            (None, None),
            "{target}"
        );
        assert_eq!(
            (report.valid_intervals, report.over_budget),
            (2, 0),
            "{target}"
        );
        assert_eq!(
            (report.over_budget_pct, report.interval_error_ms),
            (None, None),
            "{target}"
        );
        assert_eq!(report.present.budget, None, "{target}");
        assert_eq!(report.slowest[0].over_ms, None, "{target}");
        assert_eq!(
            report.insights()[0],
            "The longest present interval took 25.00 ms at 0.03 s.",
            "{target}"
        );
    }
}

#[test]
fn missing_readings_are_no_zeros() {
    let frames = vec![
        Frame {
            display_ms: Some(0.0),
            gpu_busy_ms: Some(4.0),
            latency_ms: Some(0.0),
            ..frame(0.0, 10.0)
        },
        Frame {
            display_ms: Some(12.0),
            gpu_busy_ms: Some(0.0),
            latency_ms: Some(30.0),
            ..frame(0.01, f64::NAN)
        },
        Frame {
            gpu_busy_ms: Some(f64::INFINITY),
            present_ms: None,
            ..frame(0.02, 0.0)
        },
        Frame {
            display_ms: Some(-3.0),
            gpu_busy_ms: Some(-2.0),
            latency_ms: Some(f64::NAN),
            ..frame(0.03, -1.0)
        },
    ];
    let report = inspect(&run(frames), None, 60.0);

    assert_eq!(
        report.coverage,
        Coverage {
            present: 1,
            display: 1,
            gpu_busy: 2,
            cpu_busy: 0,
            latency: 1,
            dropped: 0
        }
    );
    assert_eq!(report.valid_intervals, 1);
    assert_close(report.gpu_busy_ms, 2.0);
    assert_eq!(report.cpu_busy_ms, None);
    assert_close(report.latency_ms, 30.0);
}

/// Captures without GPU tracking store 0 for every frame.
#[test]
fn a_busy_time_of_zero_only_counts_where_the_run_tracks_it() {
    let with_gpu = |time_s, gpu_busy_ms| Frame {
        gpu_busy_ms: Some(gpu_busy_ms),
        ..frame(time_s, 10.0)
    };
    let untracked = inspect(
        &run(vec![with_gpu(0.0, 0.0), with_gpu(1.0, 0.0)]),
        None,
        60.0,
    );

    assert_eq!(untracked.gpu_busy_ms, None);
    assert_eq!(untracked.coverage.gpu_busy, 0);
    assert_eq!(untracked.gpu, BusyTime::default());
    assert_eq!(untracked.slowest[0].gpu_busy_ms, None);

    let frames = vec![with_gpu(0.0, 0.0), with_gpu(1.0, 0.0), with_gpu(2.0, 5.0)];
    let idle = inspect(
        &run(frames),
        Some(Window {
            start_s: 0.0,
            end_s: 1.0,
        }),
        60.0,
    );

    assert_close(idle.gpu_busy_ms, 0.0);
    assert_eq!(idle.coverage.gpu_busy, 2);
    assert_close(idle.gpu.share_pct, 0.0);
}

#[test]
fn a_share_only_uses_rows_with_both_readings() {
    let with_gpu = |present_ms, gpu_busy_ms| Frame {
        present_ms,
        gpu_busy_ms,
        ..Frame::default()
    };
    let frames = vec![
        with_gpu(Some(10.0), Some(8.0)),
        with_gpu(None, Some(100.0)),
        with_gpu(Some(10.0), None),
        with_gpu(Some(20.0), Some(19.0)),
    ];
    let report = inspect(&run(frames), None, 100.0);

    assert_eq!(report.gpu.rows, 2);
    assert_close(report.gpu.share_pct, 90.0);
    assert_close(report.gpu_busy_ms, 127.0 / 3.0);
    assert_close(report.gpu.budget_pct, 1270.0 / 3.0);
    let insights = report.insights();
    let share = "Share of the time between presents: GPU busy time 90.0% (on 2 of 4 frames).";
    assert!(insights.iter().any(|line| line == share), "{insights:#?}");
}

/// A row without a present interval separates its neighbours. A row without a display interval does
/// not: the next display interval reaches back over it to the last display change.
#[test]
fn only_successive_intervals_make_a_step() {
    let rows = [
        (Some(10.0), 10.0),
        (None, 0.0),
        (Some(20.0), 20.0),
        (Some(20.0), 20.0),
    ];
    let frames = rows
        .into_iter()
        .map(|(present_ms, display_ms)| Frame {
            present_ms,
            display_ms: Some(display_ms),
            ..Frame::default()
        })
        .collect();
    let report = inspect(&run(frames), None, 60.0);

    assert_close(report.present.step_ms, 0.0);
    assert_close(report.display.step_ms, 5.0);
}

#[test]
fn the_slowest_frames_are_listed_from_the_longest_interval_down() {
    let mut frames = presents(&[
        5.0, 30.0, 7.0, 30.0, 9.0, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 10.0,
    ]);
    frames[1].dropped = Some(true);
    frames[1].cpu_busy_ms = Some(28.0);
    frames.push(frame(f64::NAN, 99.0));
    let report = inspect(&run(frames.clone()), None, 100.0);

    let indices: Vec<_> = report.slowest.iter().map(|slow| slow.index).collect();
    assert_eq!(indices, [1, 3, 11, 4, 10, 2, 9, 0, 8, 7]);
    let first = &report.slowest[0];
    assert_eq!((first.time_s, first.present_ms), (frames[1].time_s, 30.0));
    assert_eq!((first.over_ms, first.cpu_busy_ms), (Some(20.0), Some(28.0)));
    assert_eq!(
        (first.kind, first.dropped),
        (FrameKind::Unknown, Some(true))
    );
    assert_eq!(
        report.slowest[2].over_ms, None,
        "10 ms are within the target"
    );
}

#[test]
fn a_range_contains_both_ends_and_keeps_the_positions_of_the_run() {
    let run = run((0..4)
        .map(|second| frame(f64::from(second), 10.0))
        .collect());
    let report = inspect(
        &run,
        Some(Window {
            start_s: 1.0,
            end_s: 2.0,
        }),
        60.0,
    );

    assert_eq!(report.rows, 2);
    assert_eq!((report.slowest[0].index, report.slowest[1].index), (1, 2));
    assert_eq!(
        inspect(
            &run,
            Some(Window {
                start_s: 2.0,
                end_s: 1.0
            }),
            60.0
        )
        .rows,
        0
    );
}

#[test]
fn the_timeline_shows_missing_and_repeated_frames() {
    let complete = presents(&[10.0; 100]);
    assert_close(
        inspect(&run(complete.clone()), None, 60.0).timeline_gap_ms,
        0.0,
    );

    let mut hole = complete.clone();
    for frame in &mut hole[50..] {
        frame.time_s += 1.5;
    }
    let hole = inspect(&run(hole), None, 60.0);
    assert_close(hole.timeline_gap_ms, 1500.0);
    assert_eq!(
        hole.insights()[0],
        "No present interval covers 1.50 s of the timeline: frames or readings are missing there."
    );

    let twice = complete[..10]
        .iter()
        .flat_map(|frame| [frame.clone(), frame.clone()])
        .collect();
    let twice = inspect(&run(twice), None, 60.0);
    assert_eq!((twice.repeated_timestamps, twice.duplicate_rows), (10, 10));
    assert_close(twice.timeline_gap_ms, -100.0);
    assert_eq!(
        twice.insights()[..2],
        [
            "The present intervals add up to 100.00 ms more than the timeline spans, so the two do not fit together.",
            "The recording repeats 10 frames with identical readings; every repeat counts as a frame of its own.",
        ]
    );
}

/// 15 s at 100 FPS with a frame of 3 s. Stamped at the presents, or at the starts of the frames as
/// PresentMon 2 does it.
fn with_a_freeze(at_the_start: bool, freeze: usize) -> Vec<Frame> {
    let mut intervals = [10.0; 1500];
    intervals[freeze] = 3000.0;
    let mut frames = presents(&intervals);
    if at_the_start {
        for frame in &mut frames {
            frame.time_s -= frame.present_ms.unwrap_or_default() / 1000.0;
        }
    }
    frames
}

#[test]
fn a_recorded_freeze_does_not_hide_that_frames_are_missing() {
    for at_the_start in [false, true] {
        for freeze in [0, 700, 1499] {
            let frames = with_a_freeze(at_the_start, freeze);
            let complete = inspect(&run(frames.clone()), None, 60.0);
            let insights = complete.insights();
            assert!(!insights[0].contains("timeline"), "{freeze}: {insights:?}");
        }
        let mut frames = with_a_freeze(at_the_start, 700);
        for frame in &mut frames[1100..] {
            frame.time_s += 5.0;
        }
        assert_eq!(
            inspect(&run(frames), None, 60.0).insights()[0],
            "No present interval covers 5.00 s of the timeline: frames or readings are missing there."
        );
    }
}

/// The timestamps of a complete recording do not have to agree with its intervals to the last
/// digit.
#[test]
fn a_coarse_clock_and_shared_timestamps_are_no_timeline_gap() {
    // Two minutes at 60 FPS. The Intel PresentMon app writes four digits, 0.1 s from 100 s on.
    let mut coarse = presents(&[16.6667; 7197]);
    for frame in &mut coarse {
        let step_s = if frame.time_s < 100.0 { 0.01 } else { 0.1 };
        frame.time_s = (frame.time_s / step_s).round() * step_s;
    }
    // Half an hour at 144 FPS with intervals of three decimals.
    let mut rounded = presents(&vec![1000.0 / 144.0; 300_000]);
    for frame in &mut rounded {
        frame.present_ms = Some(6.944);
    }
    // The last frame generation pair took three seconds. Both of its frames have its start.
    let mut pairs = frame_generation("AMD FSR-FG");
    let last = pairs.len() - 2;
    pairs[last].present_ms = Some(3000.0);
    for frames in [coarse, rounded, pairs] {
        let report = inspect(&run(frames), None, 60.0);
        let gap_ms = report.timeline_gap_ms.expect("a timeline");
        assert!(gap_ms.abs() > 40.0, "{gap_ms}");
        let insights = report.insights();
        assert!(
            !insights.iter().any(|line| line.contains("timeline")),
            "{insights:?}"
        );
    }
}

/// PresentMon 2 stamps a frame at its start, so the timeline ends one interval earlier.
#[test]
fn a_frame_stamped_at_its_start_is_no_timeline_gap() {
    let frames = vec![
        frame(0.0, 10.0),
        frame(0.01, 30.0),
        frame(0.04, 10.0),
        frame(0.05, 20.0),
    ];
    let report = inspect(&run(frames), None, 20.0);

    assert_close(report.timeline_gap_ms, -10.0);
    assert!(!report.insights()[0].contains("timeline"));
}

#[test]
fn frame_generation_is_read_from_the_display_and_the_frame_types() {
    let report = inspect(&run(frame_generation("AMD FSR-FG")), None, 120.0);

    assert_eq!(
        (report.rows, report.generated, report.application),
        (80, 40, 40)
    );
    assert_eq!((report.repeated_timestamps, report.duplicate_rows), (40, 0));
    assert_close(report.over_budget_pct, 50.0);
    assert_close(report.present.step_ms, 9.8);
    assert_close(report.display.step_ms, 0.0);
    assert_eq!(
        report.display.budget.as_ref().map(Budget::over_budget),
        Some(0)
    );
    assert_close(report.gpu_busy_ms, 4.5);
    assert_close(report.gpu.application_ms, 9.0);
    assert_close(report.gpu.share_pct, 90.0);
    assert_eq!(
        report.insights(),
        [
            "Display intervals change by 0.00 ms from one to the next, present intervals by 9.80 ms: judge smoothness by the display times.",
            "40 of 80 present intervals (50.0%) are longer than the 8.33 ms target (120 FPS), by up to 100%.",
            "None of 80 display intervals is longer than the 8.33 ms target (120 FPS).",
            "40 of 80 frames are generated (typed \"AMD FSR-FG\"), 40 come from the application.",
            "The longest present interval took 9.90 ms at 0.00 s, 1.57 ms over the target.",
            "Share of the time between presents: GPU busy time 90.0%.",
            "GPU busy time averages 9.00 ms per application frame, 4.50 ms per presented frame.",
            "40 frames share the timestamp of the frame before, as the frames of a frame generation pair do.",
            "Not recorded: CPU busy time, latency, dropped flags.",
        ]
    );
}

#[test]
fn application_types_alone_do_not_rule_out_generated_frames() {
    let report = inspect(&run(frame_generation("Application")), None, 120.0);

    assert_eq!((report.application, report.generated), (80, 0));
    assert_eq!(
        report.insights()[3],
        "Every frame carries the application label. This capture alone cannot rule out frame generation."
    );
}

#[test]
fn a_display_less_even_than_the_presents_is_pointed_out() {
    let mut frames = presents(&[20.0; 40]);
    for (index, frame) in frames.iter_mut().enumerate() {
        frame.display_ms = Some(if index % 2 == 0 { 10.0 } else { 30.0 });
    }
    let insights = inspect(&run(frames.clone()), None, 50.0).insights();

    assert_eq!(
        insights[..3],
        [
            "Display intervals change by 20.00 ms from one to the next, present intervals by only 0.00 ms: the present times look smoother than the screen was.",
            "None of 40 present intervals is longer than the 20.00 ms target (50 FPS).",
            "20 of 40 display intervals (50.0%) are longer than the 20.00 ms target (50 FPS), by up to 100%.",
        ]
    );

    frames.truncate(29);
    let few = inspect(&run(frames), None, 50.0).insights();
    assert!(!few[0].starts_with("Display intervals change"), "{few:#?}");
}

#[test]
fn a_complete_capture_within_its_target_needs_few_words() {
    let mut frames = presents(&[8.0; 40]);
    for frame in &mut frames {
        frame.display_ms = Some(8.0);
        frame.gpu_busy_ms = Some(6.0);
        frame.cpu_busy_ms = Some(2.0);
        frame.latency_ms = Some(20.0);
        frame.dropped = Some(false);
        frame.frame_type = Some("Application".to_owned());
    }
    let report = inspect(&run(frames), None, 100.0);

    assert_close(report.gpu.budget_pct, 60.0);
    assert_close(report.cpu.budget_pct, 20.0);
    assert_eq!(
        report.insights(),
        [
            "None of 40 present intervals is longer than the 10.00 ms target (100 FPS).",
            "Share of the time between presents: GPU busy time 75.0%, CPU busy time 25.0%.",
        ]
    );
}

#[test]
fn work_that_does_not_fit_the_target_comes_before_the_longest_interval() {
    let mut frames = presents(&[12.0; 40]);
    for frame in &mut frames {
        frame.gpu_busy_ms = Some(11.0);
        frame.cpu_busy_ms = Some(3.0);
    }

    assert_eq!(
        inspect(&run(frames), None, 100.0).insights()[..4],
        [
            "40 of 40 present intervals (100.0%) are longer than the 10.00 ms target (100 FPS), by up to 100%.",
            "GPU busy time averages 11.00 ms per presented frame, more than the 10.00 ms target (100 FPS).",
            "The longest present interval took 12.00 ms at 0.01 s, 2.00 ms over the target.",
            "Share of the time between presents: GPU busy time 91.7%, CPU busy time 25.0%.",
        ]
    );
}

#[test]
fn dropped_frames_and_frames_without_a_display_interval_are_told_apart() {
    let mut frames = presents(&[10.0; 10]);
    for (index, frame) in frames.iter_mut().enumerate() {
        frame.dropped = Some(index < 3);
        frame.display_ms = match index {
            0..3 => Some(0.0),
            3..5 => None,
            _ => Some(10.0),
        };
    }
    let report = inspect(&run(frames), None, 60.0);

    assert_eq!(
        (
            report.dropped,
            report.coverage.dropped,
            report.coverage.display
        ),
        (3, 10, 5)
    );
    let insights = report.insights();
    for expected in [
        "3 of 10 frames (30.0%) were dropped before reaching the display.",
        "2 of 10 frames have no display interval and are not flagged as dropped; they may not have been shown.",
    ] {
        assert!(
            insights.iter().any(|line| line == expected),
            "{insights:#?}"
        );
    }
}

#[test]
fn latency_is_never_derived_from_other_timings() {
    let mut frames = presents(&[10.0; 40]);
    for frame in &mut frames {
        frame.in_present_ms = Some(1.0);
        frame.until_displayed_ms = Some(25.0);
        frame.render_complete_ms = Some(9.0);
    }
    let without = inspect(&run(frames.clone()), None, 60.0);
    assert_eq!((without.latency_ms, without.coverage.latency), (None, 0));

    for frame in &mut frames[..10] {
        frame.latency_ms = Some(40.0);
    }
    let partial = inspect(&run(frames), None, 60.0);
    assert_close(partial.latency_ms, 40.0);
    let insights = partial.insights();
    let expected = "Latency was recorded for 10 of 40 frames; its mean describes only those.";
    assert!(
        insights.iter().any(|line| line == expected),
        "{insights:#?}"
    );
}

#[test]
fn a_rare_miss_is_not_rounded_away() {
    let mut intervals = [10.0; 2500];
    intervals[1000] = 40.0;

    assert_eq!(
        inspect(&run(presents(&intervals)), None, 100.0).insights()[0],
        "1 of 2,500 present intervals (<0.1%) is longer than the 10.00 ms target (100 FPS), by more than 100%."
    );
}

#[test]
fn missing_readings_serialize_as_null() {
    let frames = vec![Frame {
        frame_type: Some("AMD AFMF".to_owned()),
        ..frame(0.0, 12.0)
    }];
    let json = serde_json::to_value(inspect(&run(frames), None, 100.0)).expect("a JSON report");

    assert_eq!(json["rows"], 1);
    assert_eq!(json["over_budget_pct"], 100.0);
    assert_eq!(json["slowest"][0]["over_ms"], 2.0);
    assert_eq!(json["frame_types"][0]["kind"], "generated");
    assert!(json["latency_ms"].is_null());
    assert!(json["display"]["budget"].is_null());
}
