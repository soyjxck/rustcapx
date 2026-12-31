use super::*;
use crate::model::{Sample, SensorTrack};

fn capture(seconds: usize, cpu: f64, gpu: f64) -> Run {
    let mut run = Run::default();
    for second in 0..seconds {
        let fps = if second % 2 == 0 { 100 } else { 50 };
        let ms = 1000. / fps as f64;
        for i in 0..fps {
            run.frames.push(Frame {
                time_s: second as f64 + i as f64 / fps as f64,
                present_ms: Some(ms),
                cpu_busy_ms: Some(cpu * ms),
                gpu_busy_ms: Some(gpu * ms),
                ..Default::default()
            });
        }
    }
    run
}

#[test]
fn sustained_pressure_needs_two_matched_channels_and_time_coverage() {
    for (cpu, gpu, expected) in [
        (0.95, 0.4, "possible_cpu_limit"),
        (0.3, 0.97, "possible_gpu_limit"),
        (0.95, 0.97, "inconclusive"),
        (0.5, 0.5, "inconclusive"),
        (0., 0.95, "insufficient"),
        (1.7, 0.5, "inconclusive"),
    ] {
        let r = report(&capture(10, cpu, gpu));
        assert_eq!(r.limit.indication, expected);
        assert_eq!(
            r.recommendations.is_empty(),
            !expected.starts_with("possible")
        );
    }
    assert_eq!(
        report(&capture(4, 0.95, 0.3)).limit.indication,
        "insufficient"
    );
    let mut run = capture(10, 0.95, 0.3);
    for f in &mut run.frames {
        if f.time_s >= 7. {
            f.gpu_busy_ms = None;
        }
    }
    let r = report(&run);
    assert_eq!(r.limit.covered_windows, 7);
    assert_eq!(r.limit.indication, "insufficient");
    assert!(r.recommendations.is_empty());
}

#[test]
fn cap_generation_synthetic_and_bad_clocks_withhold_device_claims() {
    let mut run = capture(10, 0.4, 0.95);
    run.frames[0].sync_interval = Some(1);
    assert_eq!(report(&run).limit.indication, "withheld");
    run.frames[0].sync_interval = None;
    run.runtime = "Synthetic".into();
    assert_eq!(report(&run).limit.indication, "withheld");
    run.runtime.clear();
    run.frames[2].frame_type = Some("Generated".into());
    let r = report(&run);
    assert!(r.present_caution && r.correlations.is_empty());
    assert!(r.pacing.stutters.is_none());
    for f in &mut run.frames {
        f.display_ms = f.present_ms;
    }
    let r = report(&run);
    assert_eq!(r.pacing.timing, Timing::Display);
    assert_eq!(r.pacing.stutters, Some(0));
    assert_eq!(r.limit.indication, "withheld");
    run.frames[2].frame_type = None;
    run.frames[3].time_s = -1.;
    let r = report(&run);
    assert!(r.span_s.is_none() && r.correlations.is_empty());
    assert_eq!(r.limit.indication, "withheld");
}

#[test]
fn repeated_spikes_and_large_steps_have_separate_evidence() {
    let mut run = capture(6, 0.4, 0.5);
    assert!(report(&run).recommendations.is_empty());
    for index in [20, 120, 220] {
        run.frames[index].present_ms = Some(75.);
    }
    let r = report(&run);
    assert_eq!(r.pacing.stutters, Some(3));
    assert_eq!(r.pacing.worst.unwrap().time_s, 0.2);
    assert_eq!(r.recommendations.len(), 1);
    for (i, f) in run.frames.iter_mut().enumerate() {
        f.present_ms = Some(if i % 2 == 0 { 8. } else { 18. });
    }
    let r = report(&run);
    assert_eq!(r.pacing.stutters, Some(0));
    assert_eq!(r.pacing.large_steps, r.pacing.adjacent_pairs);
    assert_eq!(r.recommendations.len(), 1);
}

#[test]
fn matched_seconds_handle_ties_outages_and_low_variation() {
    let mut run = capture(24, 0.4, 0.5);
    let samples = (0..24)
        .map(|i| Sample {
            time_s: i as f64 + 0.5,
            value: Some(if i % 2 == 0 { 90. } else { 50. }),
        })
        .collect();
    run.sensors.push(SensorTrack {
        samples,
        ..Default::default()
    });
    let r = report(&run);
    assert_eq!(r.correlations[0].spearman_rho, Some(1.));
    let c = &r.correlations[3];
    assert_eq!(c.track_index, Some(0));
    assert_eq!(c.paired_seconds, 24);
    assert_eq!(c.spearman_rho, Some(-1.));
    for s in &mut run.sensors[0].samples {
        s.value = Some(4.);
    }
    run.sensors[0].samples[0].value = Some(99.);
    assert_eq!(report(&run).correlations[3].status, "little_variation");
    for s in &mut run.sensors[0].samples[5..] {
        s.value = None;
    }
    let c = &report(&run).correlations[3];
    assert_eq!(c.paired_seconds, 5);
    assert_eq!(c.status, "insufficient_overlap");
    assert!(c.spearman_rho.is_none());
}

#[test]
fn missing_values_are_never_actionable_and_text_never_crosses_the_boundary() {
    let empty = analyze(&Run::default());
    assert!(empty["recommendations"].as_array().unwrap().is_empty());
    assert!(empty["pacing"]["stutters"].is_null());
    let mut run = capture(25, 0.4, 0.5);
    let marker = "PRIVATE_INSTRUCTION";
    run.id.application = marker.into();
    run.runtime = marker.into();
    run.frames[0].frame_type = Some(marker.into());
    run.frames[0].present_mode = Some(marker.into());
    run.extras.insert(marker.into(), marker.into());
    run.sensors.push(SensorTrack {
        key: marker.into(),
        name: marker.into(),
        kind: marker.into(),
        unit: marker.into(),
        samples: vec![Sample {
            time_s: 0.,
            value: Some(f64::NAN),
        }],
    });
    let json = analyze(&run);
    assert!(!json.to_string().contains(marker));
    assert_eq!(json["correlations"][3]["track_index"], 0);
    run.frames[3].time_s = f64::NAN;
    assert!(
        analyze(&run)["recommendations"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn sparse_hours_and_track_counts_are_bounded() {
    let mut run = capture(8, 0.4, 0.5);
    run.frames.push(Frame {
        time_s: f64::MAX,
        ..Default::default()
    });
    run.sensors.resize(100, SensorTrack::default());
    let r = report(&run);
    assert_eq!(r.rows + 1, r.total_rows);
    assert_eq!(r.correlations.len(), 15);
    assert_eq!(r.limit.windows, 8);
}

#[test]
fn isolated_busy_outliers_cannot_decide_a_window() {
    let mut run = capture(10, 0.4, 0.5);
    for frame in &mut run.frames {
        if frame.time_s.fract() == 0. {
            // The aggregate ratio is 95%, entirely because of one reading.
            frame.gpu_busy_ms = frame.gpu_busy_ms.map(|ms| ms + 450.);
        }
    }
    let r = report(&run);
    assert_eq!(r.limit.gpu_busy_pct, Some(95.));
    assert_eq!(r.limit.gpu_windows, 0);
    assert_eq!(r.limit.indication, "inconclusive");
    assert!(r.recommendations.is_empty());
}

#[test]
fn burst_and_multiplier_evidence_block_present_based_advice() {
    let mut run = capture(6, 0.4, 0.95);
    run.sensors.push(SensorTrack {
        key: "FrameGenMultiplier".into(),
        unit: "x".into(),
        samples: vec![Sample {
            time_s: 2.,
            value: Some(2.),
        }],
        ..Default::default()
    });
    assert!(report(&run).present_caution);
    run.sensors.clear();
    for (i, frame) in run.frames.iter_mut().enumerate() {
        frame.present_ms = Some(if i % 2 == 0 { 25.9 } else { 0.1 });
    }
    let r = report(&run);
    assert!(r.present_caution);
    assert!(r.recommendations.is_empty());
    assert!(!r.pacing.sufficient);
    assert!(r.correlations.is_empty());
}
