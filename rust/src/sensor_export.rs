//! Spreadsheet exports retain missing samples, original timestamps and units.
//! IDs, application names, machine information and paths are deliberately omitted.
use crate::model::{Run, SensorTrack, Window};
use crate::sensors::{self, SensorSummary};
use anyhow::{Context, Result};
use csv::WriterBuilder;
use std::io::Write;

/// Tabular cells may be pasted into programs that interpret formulas. Keep a sensor's
/// label on one line and force ambiguous leading characters to text.
fn label(name: &str) -> String {
    let name = name.replace(['\n', '\r', '\t', '\0'], " ");
    if name
        .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .starts_with(['+', '-', '@', '=', '＝', '＋', '－', '＠'])
    {
        format!("'{name}")
    } else {
        name
    }
}

pub fn samples<W: Write>(
    writer: W,
    tracks: &[SensorTrack],
    range: Option<Window>,
    delimiter: u8,
) -> Result<()> {
    let mut out = WriterBuilder::new()
        .delimiter(delimiter)
        .from_writer(writer);
    // These keys distinguish two equally-named sensors without sharing device IDs.
    // Use the same long format accepted by the power log reader.
    out.write_record(["time_s", "key", "name", "unit", "value"])?;
    for (index, track) in tracks.iter().enumerate() {
        let key = format!("series-{}", index + 1);
        let name = if track.name.trim().is_empty() {
            key.clone()
        } else {
            label(&track.name)
        };
        let unit = if track.unit.trim().is_empty() {
            "unknown".to_owned()
        } else {
            label(&track.unit)
        };
        for sample in &track.samples {
            if sample.time_s.is_finite() && range.is_none_or(|w| w.contains(sample.time_s)) {
                let value = sample.value.filter(|x| x.is_finite());
                out.serialize((sample.time_s, &key, &name, &unit, value))?;
            }
        }
    }
    out.flush().context("Could not finish the sensor export")
}

/// Overview table for the desktop clipboard. A gap stays blank when no statistics are available.
pub fn summary_tsv(tracks: &[SensorTrack], data: &[Option<SensorSummary>]) -> Result<String> {
    anyhow::ensure!(
        tracks.len() == data.len(),
        "Sensor summaries must match the selected run"
    );
    let mut out = WriterBuilder::new()
        .delimiter(b'\t')
        .from_writer(Vec::new());
    out.write_record([
        "sensor",
        "unit",
        "mean",
        "min",
        "max",
        "p95",
        "valid",
        "missing",
        "coverage_pct",
        "longest_gap_s",
        "energy_j",
        "gpu_load_limit_pct",
    ])?;
    for (track, s) in tracks.iter().zip(data) {
        out.serialize((
            label(&track.name),
            label(&track.unit),
            s.map(|x| x.mean),
            s.map(|x| x.min),
            s.map(|x| x.max),
            s.map(|x| x.p95),
            s.map(|x| x.valid),
            s.map(|x| x.missing),
            s.map(|x| 100.0 * x.coverage),
            s.map(|x| x.longest_gap_s),
            s.and_then(|x| x.energy_j),
            s.and_then(|x| x.gpu_load_limit_pct),
        ))?;
    }
    Ok(String::from_utf8(out.into_inner()?)?)
}

/// When available, use the same interval for summary and capture coverage. Otherwise
/// a sensor with a short active period could claim 100% coverage of a long recording.
pub fn coverage_window(run: &Run, selected: Option<Window>) -> Option<Window> {
    selected.or_else(|| {
        let start_s = run.frames.first()?.time_s;
        let end_s = run.frames.last()?.time_s;
        (end_s > start_s && start_s.is_finite() && end_s.is_finite())
            .then_some(Window { start_s, end_s })
    })
}

pub fn summarize(run: &Run, selected: Option<Window>) -> Vec<Option<SensorSummary>> {
    let range = coverage_window(run, selected);
    run.sensors
        .iter()
        .map(|track| sensors::summarize(track, range))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, Sample};

    fn fixture() -> SensorTrack {
        SensorTrack {
            name: "\t=1+1\npower".into(),
            unit: "W".into(),
            samples: vec![
                Sample {
                    time_s: 0.,
                    value: Some(11.),
                },
                Sample {
                    time_s: 1.,
                    value: None,
                },
                Sample {
                    time_s: 2.,
                    value: Some(13.),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn exported_readings_obey_the_selection_and_have_no_formulas_or_filled_gaps() {
        let mut data = Vec::new();
        samples(
            &mut data,
            &[fixture()],
            Some(Window {
                start_s: 1.,
                end_s: 2.,
            }),
            b',',
        )
        .unwrap();
        let mut input = csv::Reader::from_reader(data.as_slice());
        let records = input.records().collect::<csv::Result<Vec<_>>>().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(&records[0][2], "' =1+1 power");
        assert!(records[0][4].is_empty());
        assert_eq!(records[1][4].parse::<f64>().unwrap(), 13.);
    }

    #[test]
    fn reimport_preserves_distinct_anonymous_series_and_gaps() {
        let mut first = fixture();
        first.name = "GPU power".into();
        first.key = "private/device/id".into();
        first.unit = "W".into();
        let mut second = first.clone();
        second.key = "private/another/id".into();
        let mut data = Vec::new();
        samples(&mut data, &[first.clone(), second], None, b',').unwrap();
        assert!(!String::from_utf8_lossy(&data).contains("private/"));
        let log = crate::power_log::read(&data[..]).unwrap();
        assert_eq!(log.len(), 2);
        assert_ne!(log[0].key, log[1].key);
        assert_eq!(log[0].samples, first.samples);
        assert_eq!(log[1].samples, first.samples);
    }

    #[test]
    fn summary_uses_the_run_span_and_handles_unknowns() {
        let run = Run {
            frames: vec![
                Frame::default(),
                Frame {
                    time_s: 20.,
                    ..Default::default()
                },
            ],
            sensors: vec![fixture(), SensorTrack::default()],
            ..Default::default()
        };
        let data = summarize(&run, None);
        assert!(data[0].unwrap().coverage < 0.5);
        let tsv = summary_tsv(&run.sensors, &data).unwrap();
        assert_eq!(tsv.lines().count(), 3);
        assert!(tsv.lines().all(|row| row.split('\t').count() == 12));
        assert!(summary_tsv(&run.sensors, &data[..1]).is_err());
    }
}
