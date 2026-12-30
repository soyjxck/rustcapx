use super::*;
use crate::{
    desktop::Desktop,
    diagnostics::inspect,
    model::{Frame, Session, Timing, Window},
};
use egui::{CentralPanel, Context, Pos2, RawInput, Rect, Shape};

fn analysis_text(run: Run, range: Option<Window>, timing: Timing, width: f32) -> String {
    let mut app = Desktop::default();
    app.insert(
        Session {
            runs: vec![run],
            ..Default::default()
        },
        None,
        false,
        false,
    );
    app.range = range;
    app.prefs.timing = timing;
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 2000.))),
        ..Default::default()
    };
    let output = Context::default().run(input, |ctx| {
        CentralPanel::default().show(ctx, |ui| app.analysis_page(ui));
    });
    output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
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
        "8.40 ms mean  ·  16.00 ms change",
        "3/5 rows  ·  60.0%",
        "10.00 ms mean  ·  0.00 ms change",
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
    assert!(text.contains("10.00 ms mean  ·  19.80 ms change"));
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
    assert_eq!(latency(&d), "Insufficient coverage (below 40%)");
    assert!(frame_labels(&d).contains("None labelled as generated"));
    assert_eq!(drops(&d), "0 of 5 marked dropped");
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
