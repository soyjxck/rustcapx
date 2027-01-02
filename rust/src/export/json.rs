//! The summary for other programs.
//!
//! Names end in their unit, and `null` stands for whatever the record does not tell. In a file
//! without labels it also stands for every label, and `labels_included` and `left_out` say so. The
//! file holds results alone: no frame, no sensor sample and nothing that says who recorded them
//! where.

use super::GENERATOR;
use super::summary::{Kind, RunSummary, Source, Stats, Summary};
use crate::analysis::PresentationPattern;
use crate::model::Metrics;
use anyhow::{Context, Result};
use serde::Serialize;

/// Rises when a field disappears or changes its meaning, not for a new one.
const VERSION: u32 = 1;

#[derive(Serialize)]
struct Document<'a> {
    format: &'static str,
    version: u32,
    generator: &'static str,
    labels_included: bool,
    left_out: Vec<&'static str>,
    title: &'a str,
    /// The date and the devices of the record as a whole. Those of a combined one are the date of
    /// its newest run and the names of all devices, so every run has its own.
    captured_on: Option<String>,
    cpu: Option<&'a str>,
    gpu: Option<&'a str>,
    import_notes: usize,
    timing: TimingPart,
    runs: Vec<RunPart<'a>>,
}

#[derive(Serialize)]
struct TimingPart {
    requested: &'static str,
    source: &'static str,
    interval: &'static str,
    meaning: &'static str,
}

#[derive(Serialize)]
struct RunPart<'a> {
    run: usize,
    timing: &'static str,
    application_fallback: bool,
    source_title: Option<&'a str>,
    captured_on: Option<String>,
    cpu: Option<&'a str>,
    gpu: Option<&'a str>,
    application: Option<&'a str>,
    runtime: Option<&'a str>,
    synthetic: bool,
    edits: usize,
    frames: usize,
    length_s: Option<f64>,
    metrics: Option<&'a Metrics>,
    fps_per_10w: Option<f64>,
    fps_per_10w_sensor: Option<&'a str>,
    gaps: usize,
    gaps_s: f64,
    out_of_order_frames: usize,
    frames_marked_dropped: Option<usize>,
    /// Signs of frame generation as in the results of `analyze`, `null` if there are none.
    presentation_pattern: Option<PresentationPattern>,
    frame_types: &'a [Kind],
    present_modes: &'a [Kind],
    readings_ms: Vec<ReadingPart>,
    sensors: Vec<SensorPart<'a>>,
}

#[derive(Serialize)]
struct ReadingPart {
    key: &'static str,
    name: &'static str,
    #[serde(flatten)]
    stats: Stats,
}

#[derive(Serialize)]
struct SensorPart<'a> {
    name: &'a str,
    kind: &'a str,
    unit: &'a str,
    #[serde(flatten)]
    stats: Stats,
    coverage: Option<f64>,
}

impl<'a> RunPart<'a> {
    fn new(run: &'a RunSummary) -> Self {
        Self {
            run: run.number,
            timing: Source::of(run.timing).key,
            application_fallback: run.unlabelled,
            source_title: run.source.as_deref(),
            captured_on: run.captured.map(|day| day.to_string()),
            cpu: run.cpu.as_deref(),
            gpu: run.gpu.as_deref(),
            application: run.application.as_deref(),
            runtime: run.runtime.as_deref(),
            synthetic: run.synthetic,
            edits: run.edits,
            frames: run.frames,
            length_s: run.length_s,
            metrics: run.metrics.as_ref(),
            fps_per_10w: run.fps_per_10w,
            fps_per_10w_sensor: run.power_sensor(),
            gaps: run.gaps.0,
            gaps_s: run.gaps.1,
            out_of_order_frames: run.out_of_order,
            frames_marked_dropped: run.dropped,
            presentation_pattern: run.pattern.caution().then_some(run.pattern),
            frame_types: &run.frame_types,
            present_modes: &run.present_modes,
            readings_ms: run
                .readings
                .iter()
                .map(|reading| ReadingPart {
                    key: reading.key,
                    name: reading.name,
                    stats: reading.stats,
                })
                .collect(),
            sensors: run
                .sensors
                .iter()
                .map(|sensor| SensorPart {
                    name: &sensor.name,
                    kind: &sensor.kind,
                    unit: &sensor.unit,
                    stats: sensor.stats,
                    coverage: sensor.coverage,
                })
                .collect(),
        }
    }
}

pub(super) fn write(summary: &Summary) -> Result<Vec<u8>> {
    let source = summary.source();
    let document = Document {
        format: "capframex-summary",
        version: VERSION,
        generator: GENERATOR,
        labels_included: summary.has_labels,
        left_out: summary.left_out().collect(),
        title: &summary.title,
        captured_on: summary.captured.map(|day| day.to_string()),
        cpu: summary.cpu.as_deref(),
        gpu: summary.gpu.as_deref(),
        import_notes: summary.import_notes,
        timing: TimingPart {
            requested: Source::of(summary.timing).key,
            source: source.key,
            interval: source.interval,
            meaning: source.meaning,
        },
        runs: summary.runs.iter().map(RunPart::new).collect(),
    };
    let mut bytes = serde_json::to_vec_pretty(&document).context("Could not write the summary")?;
    bytes.push(b'\n');
    Ok(bytes)
}
