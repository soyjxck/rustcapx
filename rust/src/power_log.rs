//! Reads sensor logs of external power meters and adds them to a captured run.
//!
//! # Supported logs
//!
//! UTF-8 CSV with a header, commas between the columns and decimal points. The wide form has one
//! row per time and one column per sensor:
//!
//! ```text
//! time_s,GPU Power [W],CPU Power [W],System Power [W]
//! 0.0,312.5,88.0,497.0
//! 0.1,,88.5,499.5
//! ```
//!
//! The long form has one row per reading, so every sensor can have times of its own:
//!
//! ```text
//! time_s,key,name,unit,value
//! 0.00,GPU_P,GPU Power,W,312.5
//! 0.02,CPU_P,CPU Power,W,88.0
//! ```
//!
//! - **Time** is in seconds (`time_s`) or milliseconds (`time_ms`) from any start. For one sensor
//!   it may repeat, as with a coarse clock, but not go back. Dates and times of day are not read.
//! - **Units** are required. mW, kW, mV and mA become W, V and A. W, V, A, °C (or C), RPM and MHz
//!   also decide the kind of the track, named as in native captures. Any other unit is kept as it
//!   is, without a kind: `%` alone could be a load, a fan duty or a humidity.
//! - **Labels** are those of the log. In the wide form a whole header is the key and its part
//!   before the unit the name. A key stands for one sensor, so two devices need two keys.
//! - **Missing** readings stay in the track as samples without a value: empty cells, `-`, `NA`,
//!   `N/A`, `null`, `NaN`, infinities and the lowest double, which older BENCHLAB services send for
//!   an unavailable input. Any other text is an error, and so is a row that lacks cells.
//!
//! # Limits
//!
//! No vendor's own export is claimed to work. CapFrameX itself reads BENCHLAB over a named pipe and
//! Powenetics over a serial port, so its sources describe no log file of either. An export has to
//! be brought into one of the forms above. The rails of a meter are not added up.
//!
//! A log is shifted, never stretched. Times counted from a nominal sample rate drift against the
//! run: a Powenetics unit measured for CapFrameX sends 979 packets per second instead of 1000,
//! which makes 12 s over a capture of 600 s.

use crate::model::{Run, Sample, SensorTrack, Window};
use anyhow::{Context, Result, bail, ensure};
use csv::{Reader, StringRecord};
use std::collections::HashMap;
use std::io::Read;

const MAX_TRACKS: usize = 512;
const MAX_SAMPLES: usize = 5_000_000;
const MAX_BYTES: u64 = 128 * 1024 * 1024;

#[cfg(test)]
mod tests;

/// Read a bounded local file and attach its measurements. Keep the alignment with
/// the derived run so the edit can be audited without disclosing a source path.
pub fn attach_file(run: &mut Run, path: &std::path::Path, offset_s: f64) -> Result<Vec<String>> {
    ensure!(offset_s.is_finite(), "The log offset must be finite");
    ensure!(path.is_file(), "Choose a sensor log file");
    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= MAX_BYTES,
        "Choose a sensor log file no larger than 128 MiB"
    );
    let mut reader = std::io::BufReader::new(file).take(MAX_BYTES + 1);
    let log = read(&mut reader)?;
    ensure!(
        reader.limit() != 0,
        "The sensor log grew past 128 MiB while reading"
    );
    let notes = warnings(run, &log, offset_s);
    let count = attach(run, &log, offset_s)?;
    let records = run
        .extras
        .entry("sensor_log_imports".to_owned())
        .or_insert_with(|| serde_json::json!([]));
    if let Some(records) = records.as_array_mut() {
        records.push(serde_json::json!({"offset_s": offset_s, "tracks": count}));
    }
    Ok(notes)
}

/// Reads a log in one of the two forms the module describes. The tracks keep the order of the
/// columns or, in the long form, of their first rows, and the times are those of the log.
pub fn read<R: Read>(input: R) -> Result<Vec<SensorTrack>> {
    let mut log = Reader::from_reader(input);
    let header = log.headers()?.clone();
    ensure!(header.len() <= MAX_TRACKS + 1, "Too many sensor columns");
    ensure!(
        header.iter().all(|field| field.len() <= 4096),
        "Sensor column name too long"
    );
    let columns: Vec<&str> = header.iter().map(str::trim).collect();
    for (i, column) in columns.iter().enumerate() {
        ensure!(
            !columns[..i]
                .iter()
                .any(|name| name.eq_ignore_ascii_case(column)),
            "The log has two columns named '{column}'"
        );
    }

    let find = |name: &str| {
        columns
            .iter()
            .position(|column| column.eq_ignore_ascii_case(name))
    };
    let time = match (find("time_s"), find("time_ms")) {
        (Some(cell), None) => (cell, 1.0),
        (None, Some(cell)) => (cell, 1e3),
        _ => bail!("The log needs one time column, time_s or time_ms, and commas between columns"),
    };
    let tracks = match [find("key"), find("name"), find("unit"), find("value")] {
        [None, None, None, None] => read_wide(log, &columns, time)?,
        [Some(key), Some(name), Some(unit), Some(value)] if columns.len() == 5 => {
            read_long(log, [key, name, unit, value], time)?
        }
        _ => bail!(
            "A log with one reading per row needs time_s or time_ms plus the key, name, unit and value columns and no others"
        ),
    };
    ensure!(
        tracks
            .iter()
            .flat_map(|track| &track.samples)
            .any(|sample| sample.value.is_some()),
        "The log has no readings"
    );
    Ok(tracks)
}

/// Adds the tracks of a log to a run and returns how many it added, which is at least one.
///
/// `offset_s` is when the log's time 0 was, in seconds after the run's first frame: -5 for a log
/// that was started 5 s before the capture. A larger offset moves the log later.
///
/// The samples keep the spacing of the log, nothing is resampled. Those before the first frame and
/// after the last one are left out, as in CapFrameX's own captures, so that the mean of a track is
/// the mean over the run. To try another offset, attach to the run as it was before.
///
/// What the run already holds stays as it is, also after an error. A track is not added again when
/// the run holds it with the same key, unit and samples. If its key or its name belongs to another
/// track, it is called `GPU Power (external)` instead.
///
/// # Errors
///
/// Fails when the run has no frames, no reading lies within it or it holds all of them already. A
/// partial overlap is no error, but worth telling: see [`warnings`].
pub fn attach(run: &mut Run, tracks: &[SensorTrack], offset_s: f64) -> Result<usize> {
    ensure!(
        offset_s.is_finite(),
        "The offset has to be a number of seconds"
    );
    let window = span(run.frames.iter().map(|frame| frame.time_s))
        .context("The run has no frames to align the log with")?;

    let before = run.sensors.len();
    let mut overlaps = false;
    for track in tracks {
        let samples = within(window, track, offset_s);
        if samples.iter().all(|sample| sample.value.is_none()) {
            continue;
        }
        overlaps = true;

        let sensors = &run.sensors;
        let same = |other: &SensorTrack| other.unit == track.unit && other.samples == samples;
        let key = free_label(&track.key, |key| {
            sensors.iter().any(|other| other.key == key && !same(other))
        });
        if sensors.iter().any(|other| other.key == key) {
            continue;
        }
        // One name may cover several quantities, such as the voltage and the current of a rail.
        let name = free_label(&track.name, |name| {
            sensors
                .iter()
                .any(|other| other.name == name && other.unit == track.unit)
        });
        run.sensors.push(SensorTrack {
            key,
            name,
            kind: track.kind.clone(),
            unit: track.unit.clone(),
            samples,
        });
    }

    if !overlaps {
        let samples = tracks.iter().flat_map(|track| &track.samples);
        let log = span(
            samples
                .filter(|sample| sample.value.is_some())
                .map(|sample| sample.time_s),
        )
        .context("The log has no readings")?;
        // Subtracted, since the negative of 0 would read "-0.000".
        let together = 0.0 - log.start_s;
        bail!(
            "No reading lies within the {:.3} s of the run: with an offset of {offset_s} s the log \
             reaches from {:.3} to {:.3} s. An offset of {together:.3} s lets both start together",
            window.end_s - window.start_s,
            log.start_s + offset_s,
            log.end_s + offset_s
        );
    }
    let added = run.sensors.len() - before;
    ensure!(added > 0, "The run already holds the readings of this log");
    Ok(added)
}

/// What to tell the user about [`attach`] with the same arguments: the tracks it leaves out because
/// they have no reading within the run, and the longest part of the run the others have none for.
///
/// Gaps of up to a second, or of up to three times the spacing of slower readings, are not told.
pub fn warnings(run: &Run, tracks: &[SensorTrack], offset_s: f64) -> Vec<String> {
    let Some(window) = span(run.frames.iter().map(|frame| frame.time_s)) else {
        return Vec::new();
    };
    tracks
        .iter()
        .filter_map(|track| warning(window, track, offset_s))
        .collect()
}

fn warning(window: Window, track: &SensorTrack, offset_s: f64) -> Option<String> {
    let label = format!("{} [{}]", track.name, track.unit);
    // The times of the readings between both ends of the run.
    let mut times = vec![window.start_s];
    let samples = within(window, track, offset_s);
    times.extend(
        samples
            .iter()
            .filter(|sample| sample.value.is_some())
            .map(|sample| sample.time_s),
    );
    let readings = times.len() - 1;
    times.push(window.end_s);
    if readings == 0 {
        return Some(format!(
            "{label} has no reading within the run and is left out"
        ));
    }

    // NaN for a single reading, which leaves the limit at one second.
    let spacing = (times[readings] - times[1]) / (readings - 1) as f64;
    let gap = times
        .windows(2)
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))?;
    (gap[1] - gap[0] > (3.0 * spacing).max(1.0)).then(|| {
        format!(
            "{label} has no reading from {:.1} to {:.1} s of the run",
            gap[0] - window.start_s,
            gap[1] - window.start_s
        )
    })
}

/// Reads one row per time, with a column per sensor.
fn read_wide<R: Read>(
    log: Reader<R>,
    columns: &[&str],
    time: (usize, f64),
) -> Result<Vec<SensorTrack>> {
    let mut sensors = Vec::new();
    for (cell, column) in columns
        .iter()
        .enumerate()
        .filter(|(cell, _)| *cell != time.0)
    {
        let (name, unit) = name_and_unit(column).with_context(|| {
            format!(
                "Column {} '{column}' needs a unit in brackets, as in 'GPU Power [W]'",
                cell + 1
            )
        })?;
        let (kind, unit, divisor) = quantity(unit);
        sensors.push((cell, divisor, new_track(column, name, kind, unit)));
    }
    for_each_row(log, time, |time_s, cells| {
        ensure!(
            sensors
                .first()
                .is_none_or(|(_, _, t)| t.samples.len() < MAX_SAMPLES / sensors.len()),
            "Too many sensor samples"
        );
        for (cell, divisor, track) in &mut sensors {
            let value = reading(cells[*cell].trim()).with_context(|| track.key.clone())?;
            push(track, time_s, value.map(|value| value / *divisor))?;
        }
        Ok(())
    })?;
    Ok(sensors.into_iter().map(|(_, _, track)| track).collect())
}

/// Reads one reading per row. `columns` are the cells of its key, name, unit and value.
fn read_long<R: Read>(
    log: Reader<R>,
    columns: [usize; 4],
    time: (usize, f64),
) -> Result<Vec<SensorTrack>> {
    let mut tracks: Vec<SensorTrack> = Vec::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    for_each_row(log, time, |time_s, cells| {
        let [key, name, unit, value] = columns.map(|cell| cells[cell].trim());
        ensure!(
            !key.is_empty() && !name.is_empty() && !unit.is_empty(),
            "A reading needs its key, name and unit"
        );
        let (kind, unit, divisor) = quantity(unit);
        let index = match by_key.get(key) {
            Some(&index) => index,
            None => {
                ensure!(tracks.len() < MAX_TRACKS, "Too many sensor tracks");
                by_key.insert(key.to_owned(), tracks.len());
                tracks.push(new_track(key, name, kind, unit));
                tracks.len() - 1
            }
        };
        let track = &mut tracks[index];
        ensure!(
            track.name == name && track.unit == unit,
            "The key '{key}' stands for '{} [{}]' and cannot be '{name} [{unit}]' as well",
            track.name,
            track.unit
        );
        let value = reading(value).with_context(|| key.to_owned())?;
        push(track, time_s, value.map(|value| value / divisor))
    })?;
    Ok(tracks)
}

/// Hands every row to `take` with its time in seconds. Rows without any content are skipped.
fn for_each_row<R: Read>(
    mut log: Reader<R>,
    (time_cell, per_second): (usize, f64),
    mut take: impl FnMut(f64, &StringRecord) -> Result<()>,
) -> Result<()> {
    let mut cells = StringRecord::new();
    // Counted as in a spreadsheet, where the header is row 1.
    let mut row = 1;
    while log.read_record(&mut cells)? {
        row += 1;
        ensure!(row <= MAX_SAMPLES + 1, "Too many sensor rows");
        ensure!(
            cells.iter().all(|f| f.len() <= 4096),
            "Row {row} contains an oversized cell"
        );
        if cells.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let text = cells[time_cell].trim();
        let time = text
            .parse::<f64>()
            .ok()
            .filter(|time| time.is_finite())
            .with_context(|| format!("Row {row}: the time '{text}' is not a number"))?;
        take(time / per_second, &cells).with_context(|| format!("Row {row}"))?;
    }
    Ok(())
}

/// Splits a header such as `GPU Power [W]`.
fn name_and_unit(column: &str) -> Option<(&str, &str)> {
    let (name, unit) = column.strip_suffix(']')?.rsplit_once('[')?;
    let (name, unit) = (name.trim(), unit.trim());
    (!name.is_empty() && !unit.is_empty()).then_some((name, unit))
}

/// The kind and the unit of a track whose log uses `unit`, and what its values are divided by.
/// A kind always comes in the unit of native captures, so nobody reads milliwatts as watts.
fn quantity(unit: &str) -> (&'static str, &str, f64) {
    match unit {
        "W" => ("Power", "W", 1.0),
        "mW" => ("Power", "W", 1e3),
        "kW" => ("Power", "W", 1e-3),
        "V" => ("Voltage", "V", 1.0),
        "mV" => ("Voltage", "V", 1e3),
        "A" => ("Current", "A", 1.0),
        "mA" => ("Current", "A", 1e3),
        "°C" | "C" => ("Temperature", "°C", 1.0),
        "RPM" | "rpm" => ("Fan", "RPM", 1.0),
        "MHz" => ("Clock", "MHz", 1.0),
        _ => ("", unit, 1.0),
    }
}

/// The value of a cell, or none where the log says that it has no reading.
fn reading(cell: &str) -> Result<Option<f64>> {
    if ["", "-", "NA", "N/A", "null"]
        .iter()
        .any(|mark| cell.eq_ignore_ascii_case(mark))
    {
        return Ok(None);
    }
    let value = cell
        .parse::<f64>()
        .ok()
        .with_context(|| format!("'{cell}' is not a number with a decimal point"))?;
    // The lowest double is what older BENCHLAB services send for an unavailable input.
    Ok(Some(value).filter(|value| value.is_finite() && *value != f64::MIN))
}

fn new_track(key: &str, name: &str, kind: &str, unit: &str) -> SensorTrack {
    SensorTrack {
        key: key.to_owned(),
        name: name.to_owned(),
        kind: kind.to_owned(),
        unit: unit.to_owned(),
        samples: Vec::new(),
    }
}

fn push(track: &mut SensorTrack, time_s: f64, value: Option<f64>) -> Result<()> {
    if let Some(last) = track.samples.last() {
        // Sorting would mix two recordings in one file into each other.
        ensure!(
            time_s >= last.time_s,
            "The time goes back from {} to {time_s} s. A log holds one recording",
            last.time_s
        );
    }
    track.samples.push(Sample { time_s, value });
    Ok(())
}

/// The samples of a track that lie within the run, on the run's timeline.
fn within(window: Window, track: &SensorTrack, offset_s: f64) -> Vec<Sample> {
    track
        .samples
        .iter()
        .map(|sample| Sample {
            time_s: sample.time_s + offset_s + window.start_s,
            value: sample.value.filter(|value| value.is_finite()),
        })
        .filter(|sample| window.contains(sample.time_s))
        .collect()
}

/// The first and the last of some times.
fn span(times: impl Iterator<Item = f64>) -> Option<Window> {
    times
        .filter(|time| time.is_finite())
        .map(|time| Window {
            start_s: time,
            end_s: time,
        })
        .reduce(|span, time| Window {
            start_s: span.start_s.min(time.start_s),
            end_s: span.end_s.max(time.end_s),
        })
}

/// `wanted`, or the first free one of `wanted (external)`, `wanted (external 2)` and so on.
fn free_label(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut label = wanted.to_owned();
    let mut number = 1;
    while taken(&label) {
        label = match number {
            1 => format!("{wanted} (external)"),
            _ => format!("{wanted} (external {number})"),
        };
        number += 1;
    }
    label
}
