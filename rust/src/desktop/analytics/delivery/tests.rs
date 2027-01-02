use super::*;
use crate::{diagnostics::inspect, model::Frame};

#[test]
fn the_compact_legend_keeps_both_values_and_requires_adjacent_intervals() {
    let mut data = Cadence {
        mean_ms: Some(7.98),
        step_ms: Some(0.63),
        ..Default::default()
    };
    assert_eq!(
        compact_cadence(&data, Language::English).as_deref(),
        Some("7.98 ms mean  ·  0.63 ms change")
    );
    for lang in Language::ALL {
        let text = compact_cadence(&data, lang).unwrap();
        assert!(text.contains("7.98") && text.contains("0.63"));
        assert_ne!(text, cadence(&data, lang));
        if lang != Language::English {
            assert_ne!(text, compact_cadence(&data, Language::English).unwrap());
        }
    }
    data.step_ms = None;
    assert!(compact_cadence(&data, Language::English).is_none());
}

// Exercise exactly the same timing, fallback and coverage strings consumed by
// the native widgets without requiring a desktop or access to a real capture.
fn analysis_text(run: Run, range: Option<Window>, timing: Timing, _width: f32) -> String {
    let key = AnalysisKey {
        selection: Selection { record: 1, run: 0 },
        timing,
        range,
        target: 120.,
    };
    let a = Analysis::for_run(key, &run, None);
    let d = &a.diagnostics;
    let mut labels = vec![
        frame_labels(d, Language::English),
        drops(d, Language::English),
    ];
    for channel in channels(d, &run, Language::English) {
        labels.extend([channel.coverage, channel.reading]);
    }
    if a.metrics.is_none() {
        labels.push(NO_INTERVALS.into());
    } else {
        labels.push(budget_label(&a, Language::English));
    }
    if source(&a) != timing {
        labels.push(FALLBACK.into());
    }
    labels.join("\n")
}
#[test]
fn application_chart_keeps_both_observed_clocks_and_all_rows_in_the_selection() {
    let run = Run {
        frames: [
            ("Generated", Some(90.), Some(true), Some(75.)),
            ("Application", Some(10.), Some(false), Some(12.)),
            ("DLSS-FG", None, Some(true), None),
            ("Repeated", Some(10.), None, Some(16.)),
            ("new type", Some(10.), Some(false), None),
            ("Application", None, None, Some(0.)),
            ("Generated", Some(90.), Some(true), Some(75.)),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (label, display_ms, dropped, latency_ms))| Frame {
            time_s: i as f64 / 100.,
            frame_type: Some(label.into()),
            present_ms: Some(if i % 2 == 0 { 18. } else { 2. }),
            display_ms,
            dropped,
            latency_ms,
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    };
    let range = Some(Window {
        start_s: 0.01,
        end_s: 0.05,
    });
    let text = analysis_text(run, range, Timing::Application, 1150.);
    for expected in [
        "5/5 rows  ·  100%",
        "8.40 ms mean  ·  Mean frame-to-frame change 16.00 ms",
        "3/5 rows  ·  60.0%",
        "10.00 ms mean  ·  Mean frame-to-frame change 0.00 ms",
        "2/5 rows  ·  40.0%",
        "14.00 ms mean  ·  Sampled rows only",
        "1 generated (20.0% of rows)  ·  2 application  ·  1 repeated  ·  1 unclassified",
        "1 of 3 marked dropped  ·  2 without status",
    ] {
        assert!(text.contains(expected), "Missing {expected:?} in {text}");
    }
}

#[test]
fn present_only_bursts_leave_display_generation_drops_and_latency_unresolved() {
    let run = Run {
        frames: (0..16)
            .map(|i| Frame {
                time_s: i as f64 / 100.,
                present_ms: Some(if i % 2 == 0 { 0.1 } else { 19.9 }),
                until_displayed_ms: Some(30.),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    assert!(crate::analysis::presentation_pattern(&run, None).caution());
    let text = analysis_text(run, None, Timing::Display, 720.);
    assert!(text.contains("No usable intervals for this selection"));
    assert!(text.contains("10.00 ms mean  ·  Mean frame-to-frame change 19.80 ms"));
    assert_eq!(text.matches("0/16 rows  ·  0%").count(), 2);
    assert!(text.contains("16 unclassified  ·  None labelled as generated"));
    assert!(text.contains("Drop status unavailable"));
    assert!(text.contains("No instrumented samples"));
}

#[test]
fn sparse_pc_latency_cannot_be_replaced_by_other_timings_or_zeroes() {
    let run = Run {
        frames: [
            Some(24.),
            Some(0.),
            Some(-3.),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, latency_ms)| Frame {
            time_s: i as f64 * 0.004,
            latency_ms,
            present_ms: Some(4.),
            display_ms: Some(8.),
            until_displayed_ms: Some(12.),
            frame_type: Some("Application".into()),
            dropped: Some(false),
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    };
    let d = inspect(&run, None, 120.);
    assert_eq!(d.latency_ms, Some(24.));
    assert_eq!(
        latency(&d, Language::English),
        "Insufficient coverage (below 40%)"
    );
    assert!(frame_labels(&d, Language::English).contains("None labelled as generated"));
    assert_eq!(drops(&d, Language::English), "0 of 5 marked dropped");
    let text = analysis_text(run, None, Timing::Application, 1150.);
    assert!(text.contains("Showing present intervals."));
    assert!(text.contains("Present  ·  ") && text.contains("ms target"));
    assert!(text.contains("Insufficient coverage"));
    assert!(!text.contains("24.00 ms"));
}

#[test]
fn rounding_preserves_gaps_and_the_latency_cutoff() {
    assert_eq!(percent(0, 0), "—");
    assert_eq!(percent(1, 10_000), "<0.1%");
    assert_eq!(percent(3_999, 10_000), "<40%");
    assert_eq!(percent(9_999, 10_000), ">99.9%");
}
