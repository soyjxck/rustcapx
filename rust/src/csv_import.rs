//! Reads recordings that are CSV tables with one row per frame.
//!
//! # Supported tables
//!
//! The names in the header decide, not the order of the columns or their number.
//!
//! - **CapFrameX**: the 32 columns it records with PC latency, the 31 without, and all it recorded
//!   before, with or without the `//key=value` lines above the table. Also the raw frames that this
//!   app exports.
//! - **PresentMon** 1.x and 2.x, in UTF-8 or in the UTF-16 it writes itself. Also the tables of the
//!   Intel PresentMon app.
//! - **OCAT**, with the system details in the first row.
//! - **FrameView**, with the sensor readings in every row.
//! - **MangoHud**, including its hardware readings and optional system header.
//! - **SilkHz**, the frame pacer that became ButterCap. Its intervals lie between two releases of
//!   the pacing wait, and the wait itself is a track of the run.
//!
//! # Rules
//!
//! - **Input and frame timing** measurements listed in `row::TIMINGS` become
//!   separate millisecond tracks on the recorded row clock. Only `MsPCLatency`
//!   supplies PC latency. A generation multiplier never supplies frame labels.
//!   `csv.tracks` maps track keys to source headers, including columns where
//!   all readings are missing and no track is emitted.
//! - **One run per stream.** Rows belong together if application, process and swap chain are the
//!   same. The run with the most frames comes first.
//! - **Time** starts at 0 with the first frame of a run, for its frames and its readings alike. The
//!   extra `time_origin_s` is the recorded time of that frame, which lines up the runs of a file.
//!   The unit is that in the name of the column, unless the durations in the table contradict it.
//! - **Missing** values are `None`: empty cells, `NA` and the like, and a 0 where nothing can take
//!   no time, as a present interval, the time until a frame is rendered or displayed and the PC
//!   latency. A display interval of 0 is only missing for a dropped frame, since two frames can
//!   come on screen together. Any other 0 is a measurement, unless `DroppedUnknown` takes back the
//!   one in `Dropped`, as in the raw frames that this app exports.
//! - **Present intervals** are those of the table. PresentMon 2.0 to 2.3 has none: its `FrameTime`
//!   lasts from one start of the CPU work to the next. There they follow from two rows, if the time
//!   column confirms that these belong together, and are missing otherwise. The time of a frame
//!   stays the recorded start of its CPU work.
//! - **Late rows** are those that PresentMon wrote after the row of a later present. They go where
//!   their frames were presented, and the intervals around them are counted again, just as in a
//!   [live capture](crate::capture). That takes the time, the process and the swap chain of every
//!   present. Without them the rows are sorted by their time, and the intervals stay as they were
//!   written.
//! - **`QPCTime`** has no unit. As in [`session_json`](crate::session_json) it becomes `qpc_ms` if
//!   its steps are the present intervals in ticks of 10 MHz, milliseconds or seconds.
//! - **Errors** name the line. A value that is no number, a row that does not fit the header and
//!   time that jumps back end the import. The one exception is a last line that breaks off. Empty
//!   cells behind the last named column are the padding of a spreadsheet and fit every header.
//! - **Warnings** in the session tell what else a reader of the numbers has to know. One about a
//!   single run of several starts with its number, by which [`edit`](crate::edit) finds it, and
//!   none names a stream. That goes for all that the rows of a run have wrong with them, so a run
//!   that is kept or shared alone says nothing about the programs beside it. The metadata has the
//!   system details by the names of a JSON record, and in `csv` the column behind every field and
//!   the columns that were left out.

mod order;
mod presents;
mod row;
mod sensors;
#[cfg(test)]
mod tests;

pub use presents::RowReader;
pub(crate) use row::DROPPED_UNKNOWN;
pub use row::RowParser;

use crate::model::{Run, Sample, Session, StreamId};
use anyhow::{Context, Error, Result, anyhow, ensure};
use chrono::NaiveDateTime;
use csv::{Reader, ReaderBuilder, StringRecord};
use encoding_rs::{UTF_8, WINDOWS_1252};
use presents::{Precision, Presents};
use row::{Layout, cell};
use sensors::{Readings, SensorColumn};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;

/// How far a row may lie behind an earlier one. PresentMon writes a frame when it is complete, at
/// most about two seconds after its present. Longer steps back are the start of another recording.
const LATEST_ROW_S: f64 = 5.0;

/// Fewer frames say little about percentiles. The original CapFrameX calls such a file invalid.
const FEW_FRAMES: usize = 20;
const MAX_FRAMES: usize = 3_000_000;
const MAX_STREAMS: usize = 4096;
const MAX_SENSOR_CELLS: usize = 8_000_000;
const MAX_COLUMNS: usize = 4096;

/// The system details, by the names CapFrameX uses above its tables.
type Details = BTreeMap<String, String>;

/// The details that have another name in the JSON records of CapFrameX.
const RECORD_NAMES: [(&str, &str); 7] = [
    ("Base Driver Version", "BaseDriverVersion"),
    ("Device Name", "DeviceName"),
    ("Driver Package", "DriverPackage"),
    ("GPU #", "GPUCount"),
    ("GPU Core Clock (MHz)", "GpuCoreClock"),
    ("GPU Memory Clock (MHz)", "GpuMemoryClock"),
    ("System RAM", "SystemRam"),
];

/// Reads a recording.
///
/// The title is the name of the game or else the application. `created` stays empty if the file
/// does not say it, since only the caller can know the date of the file.
pub fn read<R: Read>(mut input: R) -> Result<Session> {
    let mut bytes = Vec::new();
    (&mut input)
        .take(crate::storage::MAX_RECORDING_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= crate::storage::MAX_RECORDING_BYTES,
        "CSV exceeds the 512 MiB recording limit"
    );
    let mut warnings = Vec::new();
    let text = decode(&bytes, &mut warnings);
    ensure!(
        !text.contains('\0'),
        "The file contains NUL characters, so it is damaged or not a text file"
    );

    let (mut details, table) = details_above(&text);
    let mut rows = Rows::new(&text, table);
    ensure!(rows.advance()?, "The file has no table");
    read_mangohud_details(&mut rows, &mut details)?;
    ensure!(
        rows.record.len() <= MAX_COLUMNS,
        "The frame log has more than {MAX_COLUMNS} columns"
    );
    let parser = RowParser::from_header(&rows.record)?;
    let columns = if parser.layout() == Layout::MangoHud {
        sensors::mango_columns(parser.names())
    } else {
        sensors::columns(parser.names())
    };
    let (mut streams, first, precision) = collect(&mut rows, &parser, &columns, &mut warnings)?;

    for name in row::DETAILS {
        if let Some(text) = parser
            .position(name)
            .and_then(|column| cell(&first, column))
        {
            // What stands above the table was edited in CapFrameX.
            details
                .entry(name.to_owned())
                .or_insert_with(|| text.to_owned());
        }
    }

    let scale = clock_scale(&parser, &streams, &mut warnings);
    if parser.counter().is_some() {
        convert_counter(&mut streams);
    }
    let present_unit_ms = present_unit_ms(&streams);
    for stream in &mut streams {
        stream.settle(scale, precision, present_unit_ms)?;
    }
    streams.sort_by_key(|stream| Reverse(stream.run.frames.len()));
    if parser.layout() == Layout::SilkHz {
        streams[0].read_pacing(&parser, &first, &mut warnings)?;
    }
    describe(&parser, &streams, &mut warnings);

    let loads = sensors::gpu_loads(&columns, streams.iter().map(|stream| &stream.readings));
    // The busiest card rendered the game. The first one wins a tie.
    let primary = loads
        .iter()
        .rev()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(&gpu, _)| gpu);
    let mut runs: Vec<Run> = streams
        .into_iter()
        .map(|stream| stream.finish(&columns, primary))
        .collect();
    if loads.len() > 1
        && runs
            .iter()
            .any(|run| run.sensors.iter().any(|t| t.key == "amdpwr(w)(api)"))
    {
        // FrameView reports one unnumbered power channel even on systems with two
        // AMD adapters. Keep its readings but exclude it from automatic GPU efficiency.
        for track in runs.iter_mut().flat_map(|run| &mut run.sensors) {
            if track.key == "amdpwr(w)(api)" {
                track.name = "AMD Power (unassigned)".into();
            }
        }
        warnings.push(
            "FrameView has one AMD power value for several graphics chips. It may describe the integrated adapter. Automatic GPU efficiency excludes this reading."
                .to_owned(),
        );
    }

    Ok(session(details, runs, &parser, &columns, warnings))
}

/// The text of a file. A byte order mark decides, as PresentMon writes one.
fn decode<'file>(bytes: &'file [u8], warnings: &mut Vec<String>) -> Cow<'file, str> {
    let is_utf8 = std::str::from_utf8(bytes).is_ok();
    let assumed = if is_utf8 { UTF_8 } else { WINDOWS_1252 };
    let (text, encoding, is_damaged) = assumed.decode(bytes);
    if encoding == WINDOWS_1252 {
        warnings.push(
            "The file is not in UTF-8 and was read as Windows-1252. Names may have wrong letters."
                .to_owned(),
        );
    }
    if is_damaged {
        warnings.push(format!(
            "Some characters of the file are not valid {} and were replaced.",
            encoding.name()
        ));
    }
    text
}

/// The `//key=value` lines above the table, and where the table begins.
fn details_above(text: &str) -> (Details, usize) {
    let mut details = Details::new();
    let mut table = 0;
    for line in text.split_inclusive('\n') {
        // A spreadsheet fills these lines up to the width of the table and quotes one with commas.
        let filled = line.trim().trim_end_matches(',');
        let content = match filled.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            Some(quoted) => Cow::Owned(quoted.replace("\"\"", "\"")),
            None => Cow::Borrowed(filled),
        };
        if let Some(entry) = content.strip_prefix("//") {
            if let Some((name, value)) = entry.split_once('=')
                && !value.trim().is_empty()
            {
                details.insert(name.trim().to_owned(), value.trim().to_owned());
            }
        } else if !filled.is_empty() {
            break;
        }
        table += line.len();
    }
    (details, table)
}

/// A MangoHud log starts with a table of its own for the system. Moves on to the header below it.
fn read_mangohud_details(rows: &mut Rows, details: &mut Details) -> Result<()> {
    let has = |name: &str| rows.record.iter().any(|column| column.trim() == name);
    if !(has("kernel") && has("cpuscheduler")) {
        return Ok(());
    }
    let names = rows.record.clone();
    ensure!(
        rows.advance()?,
        "The MangoHud log ends before its system details"
    );
    for (name, value) in names.iter().zip(&rows.record) {
        // A spreadsheet fills both lines up to the width of the table.
        if name.trim().is_empty() && value.trim().is_empty() {
            continue;
        }
        let name = match name.trim() {
            "os" => "OS",
            "cpu" => "Processor",
            "gpu" => "GPU",
            "ram" => "System RAM",
            "driver" => "Base Driver Version",
            other => other,
        };
        let value = match value.trim().parse::<f64>() {
            Ok(kib) if name == "System RAM" => format!("{:.1} GB", kib / 1_048_576.0),
            _ => value.trim().to_owned(),
        };
        details.entry(name.to_owned()).or_insert(value);
    }
    ensure!(rows.advance()?, "The MangoHud log has no frames");
    Ok(())
}

/// The records of the table and where they stand in the file.
struct Rows<'file> {
    text: &'file str,
    /// Where the table begins.
    table: usize,
    reader: Reader<&'file [u8]>,
    record: StringRecord,
    /// The end of the last line that was looked for and its number. The next one is counted from
    /// there, so finding the lines of many rows reads the file once and not every time.
    counted: Cell<(usize, usize)>,
}

impl<'file> Rows<'file> {
    fn new(text: &'file str, table: usize) -> Self {
        let reader = ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(&text.as_bytes()[table..]);
        Self {
            text,
            table,
            reader,
            record: StringRecord::new(),
            counted: Cell::new((0, 1)),
        }
    }

    /// Reads the next record, which skips empty lines. False at the end of the file.
    fn advance(&mut self) -> Result<bool> {
        Ok(self.reader.read_record(&mut self.record)?)
    }

    /// The line of the record. The reader has no reliable one: it leaves the second half of a
    /// Windows line break to the next record.
    fn line(&self) -> usize {
        let read = self
            .record
            .position()
            .map_or(0, |position| position.byte() as usize);
        let start = self.table + read;
        let breaks = self.text.as_bytes()[start..]
            .iter()
            .take_while(|byte| matches!(**byte, b'\r' | b'\n'))
            .count();
        let end = start + breaks;
        let (counted, line) = self.counted.get();
        // The rows are read in their order, so none lies before the last one.
        let between = &self.text.as_bytes()[counted.min(end)..end];
        let line = line + between.iter().filter(|byte| **byte == b'\n').count();
        self.counted.set((end, line));
        line
    }

    /// Whether the file ends with the record and without a line break behind it.
    fn is_cut_off(&self) -> bool {
        let read = self.table + self.reader.position().byte() as usize;
        read == self.text.len() && !self.text.ends_with(['\r', '\n'])
    }

    fn error(&self, error: &Error) -> Error {
        anyhow!("Line {}: {error:#}", self.line())
    }
}

/// A stream of presents while its rows are read.
#[derive(Default)]
struct Stream {
    run: Run,
    readings: Readings,
    resolutions: Vec<String>,
    /// The time from each frame to the next one, in a table without present intervals.
    cpu_frames: Vec<Option<f64>>,
    /// When each frame was presented, as it is written. Empty if the table does not say it.
    presented: Vec<f64>,
    /// How many rows have a duration below 0, and the line of the first one.
    negative: Option<(usize, usize)>,
    /// The columns in which a reading is no number, and the line and the text of the first one.
    unreadable: BTreeSet<usize>,
    first_unreadable: Option<(usize, String)>,
    /// How many rows came after one with a later time.
    late: usize,
    /// These went where their frames were presented.
    is_restored: bool,
    /// How many of the present intervals that were worked out assume that no row is missing.
    unsure: usize,
}

/// Splits the rows by stream. Also returns the first row, which can have the system details, and
/// how exactly the starts of the CPU work are written, if the present intervals depend on them.
fn collect(
    rows: &mut Rows,
    parser: &RowParser,
    columns: &[SensorColumn],
    warnings: &mut Vec<String>,
) -> Result<(Vec<Stream>, StringRecord, Precision)> {
    let header = rows.record.clone();
    let resolution = parser.position("Resolution");
    let mut first = None;
    let mut streams: Vec<Stream> = Vec::new();
    let mut places: HashMap<StreamId, usize> = HashMap::new();
    let mut readings: Vec<Option<f64>> = Vec::with_capacity(columns.len());
    let mut precision = Precision::default();
    let mut count = 0usize;

    while rows.advance()? {
        let aligned = parser.aligned(&rows.record);
        let row: &StringRecord = &aligned;
        if row.len() < parser.width() && rows.is_cut_off() && !streams.is_empty() {
            warnings.push(format!(
                "The file breaks off in line {}. The frame of that line is missing.",
                rows.line()
            ));
            break;
        }
        ensure!(
            *row != header,
            "Line {} is a second header. The file contains more than one recording",
            rows.line()
        );
        count += 1;
        ensure!(
            count <= MAX_FRAMES,
            "More than {MAX_FRAMES} frames in one file. Split the recording before importing."
        );
        ensure!(
            count.saturating_mul(columns.len() + parser.timings.len()) <= MAX_SENSOR_CELLS,
            "More than {MAX_SENSOR_CELLS} sensor cells. Split the log before importing."
        );
        let decoded = parser.decode(row).map_err(|error| rows.error(&error))?;
        let mut frame = decoded.frame;
        frame.qpc_ms = frame.qpc_ms.or(decoded.counter);
        if let Some(time) = parser.cpu_start(row) {
            precision.read(time);
        }

        let place = match places.get(&decoded.id) {
            Some(place) => *place,
            None => {
                ensure!(
                    streams.len() < MAX_STREAMS,
                    "More than {MAX_STREAMS} presentation streams in one log"
                );
                places.insert(decoded.id.clone(), streams.len());
                streams.push(Stream {
                    run: Run {
                        id: decoded.id,
                        sensors: parser
                            .timings
                            .iter()
                            .map(row::TimingColumn::track)
                            .collect(),
                        ..Run::default()
                    },
                    ..Stream::default()
                });
                streams.len() - 1
            }
        };
        let stream = &mut streams[place];
        if stream.run.runtime.is_empty() {
            stream.run.runtime = decoded.runtime;
        }
        if parser.clock().is_none()
            && let Some(last) = stream.run.frames.last()
        {
            // A present interval reaches back to the frame before, a frame time on to the next one.
            let (interval_ms, lacks) = if parser.has_presents() {
                (frame.present_ms, "has no present interval")
            } else {
                let frame_ms = stream.cpu_frames.last().copied().flatten();
                (frame_ms, "follows a frame without a frame time")
            };
            let interval_ms = interval_ms.with_context(|| {
                format!(
                    "Line {} {lacks}. Without a time column it is needed to place the frame in \
                     time",
                    rows.line()
                )
            })?;
            frame.time_s = last.time_s + interval_ms / 1e3;
        }
        // These are event measurements. Preserve each row, even for two equal
        // latencies in a row or two frames with the same CPU start timestamp.
        let mut negative = decoded.negative;
        for (timing, track) in parser.timings.iter().zip(&mut stream.run.sensors) {
            let ms = if parser.is_cpu_frame(timing.column) {
                decoded.cpu_frame_ms
            } else {
                parser
                    .number(row, Some(timing.column))
                    .map_err(|error| rows.error(&error))?
            };
            negative |= ms.is_some_and(|value| value < 0.0);
            track.samples.push(Sample {
                time_s: frame.time_s,
                value: ms.filter(|value| *value > 0.0),
            });
        }
        if negative {
            stream.negative.get_or_insert_with(|| (0, rows.line())).0 += 1;
        }
        readings.clear();
        for column in columns {
            readings.push(column.read(row).unwrap_or_else(|text| {
                stream
                    .first_unreadable
                    .get_or_insert_with(|| (rows.line(), text.to_owned()));
                stream.unreadable.insert(column.column);
                None
            }));
        }
        if !readings.is_empty() {
            let polled = parser.layout() == Layout::FrameView;
            stream.readings.push(frame.time_s, &readings, polled);
        }
        if let Some(text) = resolution.and_then(|column| cell(row, column))
            && !stream.resolutions.iter().any(|known| known == text)
        {
            stream.resolutions.push(text.to_owned());
        }
        if !parser.has_presents() {
            stream.cpu_frames.push(decoded.cpu_frame_ms);
        }
        stream.presented.extend(parser.presented(row));
        stream.run.frames.push(frame);
        first.get_or_insert_with(|| row.clone());
    }

    let first = first.context("The table has no frames")?;
    Ok((streams, first, precision))
}

/// By what to multiply the recorded times. None if there are none.
///
/// Usually 1. PresentMon has called a column of milliseconds `TimeInSeconds`, and the Intel
/// PresentMon app writes seconds where its console has milliseconds. Both show when the time
/// between frames is compared with their durations.
fn clock_scale(parser: &RowParser, streams: &[Stream], warnings: &mut Vec<String>) -> Option<f64> {
    let name = parser.clock()?;
    if matches!(parser.layout(), Layout::MangoHud | Layout::SilkHz) {
        return Some(1.0);
    }
    let stream = longest(streams)?;
    let frames = &stream.run.frames;
    let mut scales = [1.0_f64, 1e-3, 1e3].into_iter();
    let scale = scales
        .find(|scale| stream.is_in_step(|index| Some(frames[index].time_s * scale * 1e3)))
        .or_else(|| stream.outlasts_its_clock().then_some(1e3));
    if let Some(scale) = scale.filter(|scale| *scale != 1.0) {
        let durations = if parser.has_presents() {
            "present intervals"
        } else {
            "frame times"
        };
        warnings.push(format!(
            "The times in {name} are not in the unit of its name. They were multiplied by {scale}, \
             so that they agree with the {durations}."
        ));
    }
    Some(scale.unwrap_or(1.0))
}

/// Turns the values of `QPCTime` into milliseconds or drops them if their unit is unknown.
///
/// PresentMon 1 writes the ticks of the performance counter. Their frequency is 10 MHz on current
/// systems and is not in the table.
fn convert_counter(streams: &mut [Stream]) {
    let Some(stream) = longest(streams) else {
        return;
    };
    let frames = &stream.run.frames;
    let mut units = [1e4_f64, 1.0, 1e-3].into_iter();
    let per_ms =
        units.find(|per_ms| stream.is_in_step(|index| Some(frames[index].qpc_ms? / per_ms)));
    for stream in streams {
        for frame in &mut stream.run.frames {
            frame.qpc_ms = frame.qpc_ms.zip(per_ms).map(|(count, unit)| count / unit);
        }
    }
}

/// The unit of the times in [`Stream::presented`] in milliseconds. Their column does not tell it,
/// see [`clock_scale`]. If the frames do not either, it is that of a live capture. A wrong one does
/// no harm, since an interval is only counted again if it agrees with these times.
fn present_unit_ms(streams: &[Stream]) -> f64 {
    let Some(stream) = longest(streams) else {
        return 1.0;
    };
    let is_in_step = |unit_ms: &f64| {
        let times = &stream.presented;
        stream.is_in_step(|index| times.get(index).map(|time| time * unit_ms))
    };
    [1.0, 1e3].into_iter().find(is_in_step).unwrap_or(1.0)
}

/// The longest run, which says the most about the units of a file.
fn longest(streams: &[Stream]) -> Option<&Stream> {
    streams.iter().max_by_key(|stream| stream.run.frames.len())
}

/// The time since `from_s`, without the noise in the last digits of the difference of two large
/// numbers. The performance counter has steps of 0.1 µs, and no table has more digits that count.
/// Times that start at 0 stay as they are, so the frames CapFrameX exports are read back exactly.
fn elapsed_s(from_s: f64, to_s: f64) -> f64 {
    if from_s == 0.0 {
        to_s
    } else {
        ((to_s - from_s) * 1e7).round() / 1e7
    }
}

impl Stream {
    /// Whether a clock runs in milliseconds, judged by the durations in the table. `clock_ms` has
    /// its time for every frame.
    ///
    /// The frames vote on it one by one. Their sum would not do: the present intervals leave out
    /// long pauses, so a stream that rarely presents can take a thousand times as long as they do.
    fn is_in_step(&self, clock_ms: impl Fn(usize) -> Option<f64>) -> bool {
        let count = self.run.frames.len();
        let fits = |index: usize| -> Option<bool> {
            let step_ms = clock_ms(index)? - clock_ms(index - 1)?;
            Some((step_ms / self.lasted_ms(index)? - 1.0).abs() < 0.1)
        };
        // The two frames of a generated pair share their time, so only every other step can fit.
        let enough = (count / 3).max(2);
        (1..count)
            .filter(|&index| fits(index) == Some(true))
            .count()
            > enough
    }

    /// Whether the frames took so much longer than the time between them that this time must be in
    /// seconds and not in milliseconds.
    ///
    /// Here the sum of all durations may decide. It can leave out a pause or a frame that lacks
    /// one, but frames that follow each other never take longer than the time that has passed. That
    /// also judges a clock with steps of many frames: the Intel app writes four digits, which are
    /// steps of 0.1 s after 100 s, and of 1 s after 1000 s.
    fn outlasts_its_clock(&self) -> bool {
        let frames = &self.run.frames;
        let times = || frames.iter().map(|frame| frame.time_s * 1e3);
        let span_ms = times().fold(f64::MIN, f64::max) - times().fold(f64::MAX, f64::min);
        // The last frame may be presented long after the CPU work on it began, which is its time.
        let others = 1..frames.len() - 1;
        let lasted_ms: f64 = others.filter_map(|index| self.lasted_ms(index)).sum();
        // This is 1 at most in milliseconds and 1000 in seconds. Pauses make it less, and a coarse
        // clock up to twice as much, since a single step of it can stand for almost two.
        (30.0..=2000.0).contains(&(lasted_ms / span_ms))
    }

    /// The time from the frame before this one until this one, by the durations in the table.
    fn lasted_ms(&self, index: usize) -> Option<f64> {
        if self.cpu_frames.is_empty() {
            self.run.frames[index].present_ms
        } else {
            self.cpu_frames[index - 1]
        }
    }

    /// Puts frames and readings in order on a clock that starts with the first frame, and works out
    /// the present intervals that the table does not have. Without a scale there is no recorded
    /// time to refer to. `present_unit_ms` is the unit of [`Self::presented`].
    fn settle(
        &mut self,
        scale: Option<f64>,
        precision: Precision,
        present_unit_ms: f64,
    ) -> Result<()> {
        let factor = scale.unwrap_or(1.0);
        let mut latest_s = f64::NEG_INFINITY;
        for (index, frame) in self.run.frames.iter_mut().enumerate() {
            frame.time_s *= factor;
            let behind_s = latest_s - frame.time_s;
            ensure!(
                behind_s < LATEST_ROW_S,
                "The time of {} jumps back by {behind_s:.1} s at its frame {}. The file seems to \
                 contain more than one recording",
                label(&self.run.id),
                index + 1
            );
            self.late += usize::from(behind_s > 0.0);
            latest_s = latest_s.max(frame.time_s);
        }
        if scale.is_some() {
            let mut presents = Presents::default();
            for (frame, cpu_frame_ms) in self.run.frames.iter_mut().zip(&self.cpu_frames) {
                // The number as it is written, which is in milliseconds unless there is a factor.
                let written = frame.time_s * 1e3 / factor;
                let step_ms = precision.step(written) * factor;
                frame.present_ms = presents.next(frame, *cpu_frame_ms, step_ms);
            }
            self.unsure = presents.unsure;
        }
        let restored = order::restore(&mut self.run.frames, &self.presented, present_unit_ms);
        if let Some(late) = restored {
            self.late = late;
            self.is_restored = true;
        }
        if self.late > 0 {
            let frames = &mut self.run.frames;
            frames.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        }

        let origin_s = self.run.frames[0].time_s;
        for frame in &mut self.run.frames {
            frame.time_s = elapsed_s(origin_s, frame.time_s);
        }
        self.readings.finish();
        for time_s in &mut self.readings.times {
            *time_s = elapsed_s(origin_s, *time_s * factor);
        }
        // As with the hardware readings, the source timestamps remain the
        // recorded ones even when late presents required a CPU start repair.
        self.run
            .sensors
            .retain(|track| track.samples.iter().any(|s| s.value.is_some()));
        for track in &mut self.run.sensors {
            for sample in &mut track.samples {
                sample.time_s = elapsed_s(origin_s, sample.time_s * factor);
            }
            track.samples.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        }
        let extras = &mut self.run.extras;
        if scale.is_some() {
            extras.insert("time_origin_s".to_owned(), Value::from(origin_s));
        }
        if !self.resolutions.is_empty() {
            let resolution = Value::from(self.resolutions.join(", "));
            extras.insert("resolution".to_owned(), resolution);
        }
        Ok(())
    }

    /// Checks an export of SilkHz and adds its settings.
    fn read_pacing(
        &mut self,
        parser: &RowParser,
        first: &StringRecord,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        // The time is the sum of all intervals up to this one. Both have whole microseconds.
        for (index, pair) in self.run.frames.windows(2).enumerate() {
            let step_ms = (pair[1].time_s - pair[0].time_s) * 1e3;
            let interval_ms = pair[1].present_ms.unwrap_or_default();
            ensure!(
                (step_ms - interval_ms).abs() < 0.0005,
                "Interval {} of the export does not follow the one before. Rows are missing",
                index + 2
            );
        }
        for name in ["requested_fps", "local_ceiling_fps", "dropped_intervals"] {
            let text = parser
                .position(name)
                .and_then(|column| cell(first, column))
                .with_context(|| format!("The export has no {name}"))?;
            let number: serde_json::Number = text
                .parse()
                .with_context(|| format!("{name} is '{text}', not a number"))?;
            self.run
                .extras
                .insert(name.to_owned(), Value::Number(number));
        }
        warnings.push(
            "These intervals lie between two releases of the pacing wait, not between presents. \
             Compare them with a present recording over time, not row by row."
                .to_owned(),
        );
        let dropped = &self.run.extras["dropped_intervals"];
        if dropped.as_f64() != Some(0.0) {
            warnings.push(format!(
                "The pacer lost {dropped} intervals. The time of the others does not include them."
            ));
        }
        Ok(())
    }

    /// The seconds from the first to the last frame, and the sum of the present intervals.
    fn durations(&self) -> (f64, f64) {
        let frames = &self.run.frames;
        let span_s = frames.last().map_or(0.0, |frame| frame.time_s);
        let intervals = frames.iter().skip(1).filter_map(|frame| frame.present_ms);
        (span_s, intervals.sum::<f64>() / 1e3)
    }

    fn finish(self, columns: &[SensorColumn], primary: Option<u32>) -> Run {
        let mut run = self.run;
        let timings = std::mem::take(&mut run.sensors);
        run.sensors = columns
            .iter()
            .enumerate()
            .filter_map(|(index, column)| column.track(self.readings.samples(index), primary))
            .chain(timings)
            .collect();
        run
    }
}

/// Warns about what the runs do not show by themselves.
///
/// A note that is only true for one of several runs starts with its number. It does not name the
/// stream: a run can be kept or shared without the others, and none of them may be told with it.
fn describe(parser: &RowParser, streams: &[Stream], warnings: &mut Vec<String>) {
    if !matches!(parser.layout(), Layout::MangoHud | Layout::SilkHz) {
        for name in ["ProcessID", "SwapChainAddress"] {
            if parser.position(name).is_none() {
                warnings.push(format!(
                    "The table has no {name} column, so a run may mix several streams of frames."
                ));
            }
        }
    }
    match parser.layout() {
        Layout::MangoHud => warnings.push(
            "MangoHud can log periodically. Statistics describe the rows recorded and may omit intervening frames."
                .to_owned(),
        ),
        _ if parser.clock().is_none() => warnings.push(describe_times(parser)),
        _ => {}
    }
    let mut frames = streams.iter().flat_map(|stream| &stream.run.frames);
    let has_intervals = frames.any(|frame| frame.present_ms.is_some());
    warnings.extend(parser.interval_note(has_intervals));

    // The first run is the longest one.
    let are_short = streams[0].run.frames.len() < FEW_FRAMES;
    for (index, stream) in streams.iter().enumerate() {
        let frames = &stream.run.frames;
        let mut notes = Vec::new();
        if index == 0 && streams.len() > 1 {
            notes.push(format!(
                "The recording had {} streams of frames, each a run of its own. This is the one \
                 with the most.",
                streams.len()
            ));
        }
        if let Some((count, line)) = stream.negative {
            notes.push(format!(
                "Rows with a duration below 0: {count}, the first in line {line}. It counts as \
                 missing."
            ));
        }
        if let Some((line, text)) = &stream.first_unreadable {
            let columns = names_of(parser, &stream.unreadable);
            notes.push(format!(
                "Readings are missing where the log has no number: {columns}. Line {line} has \
                 '{text}'."
            ));
        }
        if stream.late > 0 {
            let how = if stream.is_restored {
                " by their presents and the intervals around the late ones counted again, as far \
                 as the table tells them"
            } else {
                ", but the intervals around the late ones may be wrong"
            };
            notes.push(format!(
                "Rows that were not in the order of time: {}. The frames were sorted{how}.",
                stream.late
            ));
        }
        if are_short {
            notes.push(format!(
                "The number of frames is only {}, too low for percentiles and lows.",
                frames.len()
            ));
        }
        // The first frame has none in every recording. If that is true for all frames, the note
        // about the table says so.
        if has_intervals && !parser.has_presents() {
            let others = frames.iter().skip(1);
            let missing = others.filter(|frame| frame.present_ms.is_none()).count();
            if missing > 0 {
                notes.push(format!(
                    "Rows without a present interval: {missing}. They have no CPUBusy or do not \
                     follow the row before."
                ));
            }
        }
        if stream.unsure > 0 {
            notes.push(format!(
                "Present intervals that assume no missing row: {}. The time column is too coarse \
                 to show one.",
                stream.unsure
            ));
        }
        let (span_s, intervals_s) = stream.durations();
        let differ = (span_s - intervals_s).abs() > 0.1 * span_s.max(intervals_s);
        let can_differ = has_intervals || parser.has_presents();
        if differ && can_differ && frames.len() >= FEW_FRAMES {
            notes.push(format!(
                "Time and present intervals do not agree, as after a long pause or with missing \
                 rows: {span_s:.1} s with {intervals_s:.1} s of intervals."
            ));
        }
        warnings.extend(notes.into_iter().map(|note| {
            if streams.len() > 1 {
                format!("Run {}: {note}", index + 1)
            } else {
                note
            }
        }));
    }
}

/// The names of some columns, or of the first ones if there are many.
fn names_of(parser: &RowParser, columns: &BTreeSet<usize>) -> String {
    const SHOWN: usize = 4;
    let shown = columns.iter().take(SHOWN);
    let mut names: Vec<String> = shown
        .map(|&column| parser.names()[column].clone())
        .collect();
    if columns.len() > SHOWN {
        names.push(format!("{} more", columns.len() - SHOWN));
    }
    names.join(", ")
}

/// Where the times come from if the table has no time column that can be read.
fn describe_times(parser: &RowParser) -> String {
    let other = match parser.unsupported_clock() {
        Some(name) => format!(" in a supported format, only {name}"),
        None => String::new(),
    };
    let durations = if parser.has_presents() {
        "present intervals and lack the pauses that these leave out"
    } else {
        "frame times and lack those of missing rows"
    };
    format!("The table has no time column{other}. The times are the sum of the {durations}.")
}

/// Puts the record together. Details with a field of their own are not repeated in the metadata.
fn session(
    mut details: Details,
    runs: Vec<Run>,
    parser: &RowParser,
    columns: &[SensorColumn],
    mut warnings: Vec<String>,
) -> Session {
    let is_true = |name: &str| {
        let value = details.get(name);
        value.is_some_and(|value| value.eq_ignore_ascii_case("true"))
    };
    if is_true("Ignore") {
        warnings.push(
            "CapFrameX saved this file next to a .json record of the same capture, which also has \
             the sensors and the system details."
                .to_owned(),
        );
    }
    if is_true("IsAggregated") {
        warnings.push(
            "The file joins several runs on one timeline and does not say where each one starts."
                .to_owned(),
        );
    }

    let mut take = |name: &str| details.remove(name).unwrap_or_default();
    let title = take("GameName");
    let comment = take("Comment");
    let created = created(&take("CreationDate"), &take("CreationTime"));
    let gpu = take("GPU");
    // FrameView calls it CPU.
    let cpu = [take("Processor"), take("CPU")]
        .into_iter()
        .find(|name| !name.is_empty());

    let mut sources = parser.sources();
    let is_known = runs[0].frames.iter().any(|frame| frame.qpc_ms.is_some());
    let counter = parser.counter().filter(|_| is_known);
    sources.extend(parser.qpc().or(counter).map(|column| ("qpc_ms", column)));
    let timing_sources = parser.timings.iter().map(|t| (&t.key, t.column));
    let sensor_sources = columns.iter().map(|s| (&s.key, s.column));
    let tracks: Map<String, Value> = timing_sources
        .chain(sensor_sources)
        .map(|(key, column)| (key.clone(), Value::from(parser.names()[column].as_str())))
        .collect();
    let is_imported = |column: usize, name: &str| {
        sources.iter().any(|(_, source)| *source == column)
            || columns.iter().any(|sensor| sensor.column == column)
            || parser.timings.iter().any(|timing| timing.column == column)
            || parser.is_cpu_frame(column)
            || row::is_detail(name)
            || runs[0].extras.contains_key(name)
            || name.eq_ignore_ascii_case("Resolution")
            || name.eq_ignore_ascii_case("PresentId")
            || name.eq_ignore_ascii_case(DROPPED_UNKNOWN)
    };
    let left_out: Vec<&str> = parser
        .names()
        .iter()
        .enumerate()
        .filter(|(column, name)| !name.is_empty() && !is_imported(*column, name))
        .map(|(_, name)| name.as_str())
        .collect();
    let mut fields: Map<String, Value> = sources
        .iter()
        .map(|&(field, column)| (field.to_owned(), Value::from(&*parser.names()[column])))
        .collect();
    let mut frames = runs.iter().flat_map(|run| &run.frames);
    if let Some(source) = parser.derived_display_time()
        && frames
            .clone()
            .any(|frame| frame.until_displayed_ms.is_some())
    {
        fields.insert("until_displayed_ms".to_owned(), Value::from(source));
    }
    if let Some(present_time) = parser.present_time()
        && frames.any(|frame| frame.present_ms.is_some())
    {
        fields.insert("present_ms".to_owned(), Value::from(present_time));
    }
    let mut metadata: BTreeMap<String, Value> = details
        .into_iter()
        .map(|(name, value)| {
            let name = match RECORD_NAMES.iter().find(|(detail, _)| *detail == name) {
                Some((_, member)) => (*member).to_owned(),
                None => name,
            };
            (name, Value::from(value))
        })
        .collect();
    if let Some(resolution) = runs[0].extras.get("resolution") {
        metadata.insert("ResolutionInfo".to_owned(), resolution.clone());
    }
    metadata.insert(
        "csv".to_owned(),
        json!({
            "layout": parser.layout().name(),
            "fields": fields,
            "tracks": tracks,
            "left_out": left_out,
        }),
    );

    Session {
        title: if title.is_empty() {
            runs[0].id.application.clone()
        } else {
            title
        },
        comment,
        created,
        cpu: cpu.unwrap_or_default(),
        gpu,
        runs,
        metadata,
        warnings,
    }
}

/// The time of creation as in ISO 8601. The file does not know its time zone. A text in another
/// format than that of CapFrameX is kept.
fn created(date: &str, time: &str) -> String {
    let text = format!("{date} {time}");
    match NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M:%S") {
        Ok(created) => created.format("%Y-%m-%dT%H:%M:%S").to_string(),
        Err(_) => text.trim().to_owned(),
    }
}

fn label(id: &StreamId) -> String {
    let name = match id.application.as_str() {
        "" => "the recording",
        name => name,
    };
    if id.pid == 0 {
        name.to_owned()
    } else {
        format!("{name} (process {}, {})", id.pid, id.swap_chain)
    }
}
