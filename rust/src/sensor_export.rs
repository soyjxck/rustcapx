//! Spreadsheet exports retain missing samples, original timestamps and units.
//! IDs, application names, machine information and paths are deliberately omitted.
use crate::export::cell_text;
use crate::model::{Run, SensorTrack, Window};
use crate::sensors::{self, SensorSummary};
use anyhow::{Context, Result};
use csv::WriterBuilder;
use std::borrow::Cow;
use std::io::Write;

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
        let name = match track.name.trim() {
            "" => Cow::Borrowed(key.as_str()),
            _ => cell_text(&track.name),
        };
        let unit = match track.unit.trim() {
            "" => Cow::Borrowed("unknown"),
            _ => cell_text(&track.unit),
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
            cell_text(&track.name),
            cell_text(&track.unit),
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
///
/// The same goes for a selection with an open end. One that lies beyond the frames is no
/// better: it counts time that nobody recorded as a gap. Both end with the frames instead.
pub fn coverage_window(run: &Run, selected: Option<Window>) -> Option<Window> {
    let times = || {
        let times = run.frames.iter().map(|frame| frame.time_s);
        times.filter(|time_s| time_s.is_finite())
    };
    let recorded = times().reduce(f64::min).zip(times().reduce(f64::max));
    let Some((start_s, end_s)) = recorded.filter(|(start_s, end_s)| end_s > start_s) else {
        return selected;
    };
    let selected = selected.unwrap_or(Window { start_s, end_s });
    let part = Window {
        start_s: selected.start_s.max(start_s),
        end_s: selected.end_s.min(end_s),
    };
    // A selection beside the frames has nothing in common with them.
    Some(if part.start_s < part.end_s {
        part
    } else {
        selected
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
    fn a_separator_in_a_label_starts_no_formula_either() {
        let mut track = fixture();
        track.name = "GPU;=3+4".into();
        track.unit = "W; @x".into();
        let mut data = Vec::new();
        samples(&mut data, std::slice::from_ref(&track), None, b',').unwrap();
        let summary = summary_tsv(&[track], &[None]).unwrap();
        for (table, delimiter) in [(&data[..], b';'), (summary.as_bytes(), b';')] {
            let mut input = csv::ReaderBuilder::new()
                .delimiter(delimiter)
                .flexible(true)
                .from_reader(table);
            for row in input.records() {
                for cell in &row.unwrap() {
                    let start = cell.trim_start();
                    assert!(!start.starts_with(['=', '@']), "{cell}");
                }
            }
        }
    }

    #[test]
    fn a_range_is_measured_as_far_as_there_are_frames() {
        let frame = |time_s| Frame {
            time_s,
            ..Frame::default()
        };
        // PresentMon can report a late frame after the next one.
        let mut run = Run {
            frames: [0.5, 60.0, 30.0].map(frame).into(),
            sensors: vec![fixture()],
            ..Run::default()
        };
        let range = |start_s, end_s| Window { start_s, end_s };
        let whole = range(0.5, 60.0);
        assert_eq!(coverage_window(&run, None), Some(whole));
        let (open, late) = (f64::INFINITY, f64::NEG_INFINITY);
        for (selected, expected) in [
            (range(10.0, open), range(10.0, 60.0)),
            (range(late, 50.0), range(0.5, 50.0)),
            (range(0.0, 120.0), whole),
            // A frame need not lie on an end.
            (range(10.25, 50.75), range(10.25, 50.75)),
            (range(70.0, 80.0), range(70.0, 80.0)),
        ] {
            assert_eq!(coverage_window(&run, Some(selected)), Some(expected));
        }
        // The readings of two seconds are as little of the run without an end as with it.
        let part = |end_s| summarize(&run, Some(range(1.0, end_s)))[0].unwrap();
        assert_eq!(part(open), part(60.0));
        assert!(part(open).coverage < 0.1 && part(open).longest_gap_s > 50.0);

        run.frames.truncate(1);
        assert_eq!(coverage_window(&run, None), None);
        let selected = Some(range(1.0, open));
        assert_eq!(coverage_window(&run, selected), selected);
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
