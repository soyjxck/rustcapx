//! Evidence about presentation cadence. Never derive a display interval, a
//! render rate or an individual frame type by dividing by a multiplier.
use super::{is_interval, pacing::burst_stats, separates_application};
use crate::model::{Frame, FrameKind, Run, Timing, Window};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq)]
pub struct PresentationPattern {
    pub generated_labels: usize,
    pub peak_reported_multiplier: Option<f64>,
    pub estimated_presents_per_burst: Option<f64>,
    pub display_intervals: usize,
}

impl PresentationPattern {
    pub fn caution(self) -> bool {
        self.generated_labels > 0
            || self.peak_reported_multiplier.is_some()
            || self.estimated_presents_per_burst.is_some()
    }
    pub fn reason(self) -> String {
        if let Some(x) = self.peak_reported_multiplier {
            format!("The log reports up to {x:.1}× frame generation.")
        } else if self.generated_labels > 0 {
            format!(
                "{} frames are labelled as generated.",
                self.generated_labels
            )
        } else {
            "Presents arrive in bursts. Several causes are possible, including frame generation."
                .into()
        }
    }
}

/// The source of intervals that would actually be measured using this request.
pub fn effective_timing(run: &Run, timing: Timing) -> Timing {
    if timing == Timing::Application && !separates_application(run) {
        Timing::Present
    } else {
        timing
    }
}

/// Only warn on a repeated pattern. One long frame in a very small selection
/// is not useful evidence for groups of nearly simultaneous presents.
pub fn burst_hint(ms: &[f64]) -> Option<f64> {
    if ms.iter().filter(|v| is_interval(**v)).take(8).count() < 8 {
        return None;
    }
    let (mean, transitions) = burst_stats(ms)?;
    (mean >= 1.5 && transitions >= 2).then_some(mean)
}

pub fn presentation_pattern(run: &Run, range: Option<Window>) -> PresentationPattern {
    detect(run, &run.frames, range)
}

/// A pacing experiment considers a bounded slice of the frame table. A
/// multiplier reported anywhere in the recording warrants a caution, even
/// if the next sensor poll is just outside the selected rows.
pub(crate) fn row_pattern(run: &Run, rows: &[Frame]) -> PresentationPattern {
    detect(run, rows, None)
}

fn detect(run: &Run, rows: &[Frame], range: Option<Window>) -> PresentationPattern {
    let selected = |time_s| range.is_none_or(|r| r.contains(time_s));
    let mut pattern = PresentationPattern::default();
    let mut ms = Vec::new();
    for f in rows.iter().filter(|f| selected(f.time_s)) {
        pattern.generated_labels += usize::from(FrameKind::of(f) == FrameKind::Generated);
        pattern.display_intervals += usize::from(f.display_ms.is_some_and(is_interval));
        if let Some(value) = f.present_ms.filter(|v| is_interval(*v)) {
            ms.push(value);
        }
    }
    pattern.estimated_presents_per_burst = burst_hint(&ms);
    pattern.peak_reported_multiplier = run
        .sensors
        .iter()
        .filter(|t| {
            t.key.eq_ignore_ascii_case("framegenmultiplier") && t.unit.eq_ignore_ascii_case("x")
        })
        .flat_map(|t| &t.samples)
        .filter(|sample| selected(sample.time_s))
        .filter_map(|sample| sample.value)
        .filter(|v| v.is_finite() && *v > 1.0)
        .max_by(f64::total_cmp);
    pattern
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, Sample, SensorTrack};
    fn burst() -> Run {
        Run {
            frames: (0..40)
                .map(|index| Frame {
                    time_s: index as f64 / 100.,
                    present_ms: Some(if index % 2 == 0 { 19.9 } else { 0.1 }),
                    display_ms: Some(10.),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn bursts_are_a_hint_and_never_a_frame_label_or_switch() {
        let mut run = burst();
        let p = presentation_pattern(&run, None);
        assert!(p.caution());
        assert_eq!(p.estimated_presents_per_burst, Some(2.));
        assert_eq!(p.generated_labels, 0);
        assert_eq!(p.display_intervals, 40);
        assert_eq!(effective_timing(&run, Timing::Application), Timing::Present);
        assert_eq!(effective_timing(&run, Timing::Present), Timing::Present);
        assert!(p.reason().contains("possible"));
        run.frames[1].frame_type = Some("Generated".into());
        assert_eq!(
            effective_timing(&run, Timing::Application),
            Timing::Application
        );
        assert_eq!(presentation_pattern(&run, None).generated_labels, 1);
    }
    #[test]
    fn hint_obeys_the_selection_and_distinguishes_explicit_telemetry() {
        let mut run = burst();
        run.sensors.push(SensorTrack {
            key: "framegenmultiplier".into(),
            unit: "x".into(),
            samples: vec![
                Sample {
                    time_s: 0.,
                    value: Some(0.),
                },
                Sample {
                    time_s: 0.25,
                    value: Some(6.),
                },
            ],
            ..Default::default()
        });
        let p = presentation_pattern(
            &run,
            Some(Window {
                start_s: 0.,
                end_s: 0.04,
            }),
        );
        assert!(!p.caution());
        assert_eq!(p.display_intervals, 5);
        assert_eq!(
            presentation_pattern(&run, None).peak_reported_multiplier,
            Some(6.)
        );
        assert_eq!(burst_hint(&[10., 10., 10., 300.]), None);
        assert_eq!(burst_hint(&[10., 10., 10., 300., 10., 10., 10., 10.]), None);
        assert_eq!(burst_hint(&[15., 15., 15., 15., 1., 1., 1., 1.]), None);
        assert_eq!(burst_hint(&[6., 14.].repeat(40)), None);
    }
}
