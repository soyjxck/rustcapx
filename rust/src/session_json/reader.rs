//! From a record to a session.

use super::footprint::Footprint;
use super::{
    CAPFRAMEX_DEPTH, Gaps, IDENTITY, INFO, NATIVE, OwnClock, PMD, PRESENT_MODES, ROOT,
    RTSS_FRAME_TIMES, RecordDetails, RunDetails, TICKS_PER_MS, unit,
};
use crate::edit;
use crate::model::{Frame, Metadata, Run, Sample, SensorTrack, Session, StreamId};
use anyhow::{Context, Result, bail, ensure};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fmt;

/// Compact column arrays can expand into many owned frames or samples. Account
/// across all runs *before* expanding, including padding on a shared sensor clock.
/// What the text itself becomes before that, see [`Footprint`], has a limit of its own.
/// Both bound the large parts, not total process memory.
const MAX_EXPANDED: usize = 2 * 1024 * 1024 * 1024;

/// How much a text may become by itself. Few bytes can stand for a hundred times as much, and the
/// record of a long capture needs six times its size for the lists in its `Native` members.
fn most_kept(text: usize) -> usize {
    MAX_EXPANDED.max(8 * text)
}

/// The place of a run, of a sensor and of a fast clock while a record is read.
pub(super) const RUN_DATA: usize = size_of::<RunData>();
pub(super) const SENSOR_ENTRY: usize = size_of::<(String, SensorEntry)>();
pub(super) const OWN_CLOCK: usize = size_of::<OwnClock>();

struct Decode {
    remaining: usize,
    sensors_end: Option<f64>,
}

impl Decode {
    fn reserve<T>(&mut self, count: usize) -> Result<()> {
        self.remaining = count
            .checked_mul(size_of::<T>())
            .and_then(|bytes| self.remaining.checked_sub(bytes))
            .context("The expanded CapFrameX data is too large. Use a shorter recording or fewer sensor tracks")?;
        Ok(())
    }
}

/// The sensors that hold the time of every measurement and the time since the one before.
const MEASURE_TIME: &str = "MeasureTime";
const MEASURE_GAP: &str = "BetweenMeasureTime";

/// The arrays CapFrameX logged into `SensorData` until January 2021: their name, and the key, name
/// and type of the sensor it converts them to. It forgets `GpuTBPSim`.
const LEGACY_SENSORS: [[&str; 4]; 16] = [
    [MEASURE_TIME, MEASURE_TIME, MEASURE_TIME, "Time"],
    ["BetweenMeasureTimes", MEASURE_GAP, MEASURE_GAP, "Time"],
    ["CpuPower", "CpuPower", "CPU Package", "Power"],
    ["CpuTemp", "CpuTemp", "CPU Package", "Temperature"],
    ["CpuUsage", "CpuLoad", "CPU Total", "Load"],
    ["CpuMaxClock", "CpuMaxClock", "CPU Max", "Clock"],
    ["CpuMaxThreadUsage", "CpuMaxThreadLoad", "CPU Max", "Load"],
    ["GpuClock", "GpuClock", "GPU Core", "Clock"],
    ["GpuPower", "GpuPower", "GPU Power", "Power"],
    ["GpuTBPSim", "GpuTBPSim", "GPU TBP Sim", "Power"],
    ["GpuTemp", "GpuTemp", "GPU Core", "Temperature"],
    ["GpuUsage", "GpuUsage", "GPU Core", "Load"],
    ["RamUsage", "RamUsage", "Used Memory", "Data"],
    [
        "VRamUsage",
        "VRamUsage",
        "GPU Memory Dedicated",
        "SmallData",
    ],
    ["VRamUsageGB", "VRamUsageGB", "GPU Memory Dedicated", "Data"],
    [
        "GPUPowerLimit",
        "GPUPowerLimit",
        "GPU Power Limit",
        "Factor",
    ],
];

pub(super) fn session(bytes: &[u8]) -> Result<Session> {
    with_limits(bytes, most_kept(bytes.len()), MAX_EXPANDED)
}

fn with_limits(bytes: &[u8], kept: usize, expanded: usize) -> Result<Session> {
    // CapFrameX writes a byte order mark, and an editor may have saved the file as UTF-16.
    let (text, _, _) = encoding_rs::UTF_8.decode(bytes);
    let footprint: Footprint =
        serde_json::from_str(&text).context("This JSON record cannot be read")?;
    // The frames and samples of an archive are objects, which its shape already counts.
    let (kind, most) = if footprint.is_archive {
        ("RustCapX archive", expanded)
    } else {
        ("CapFrameX data", kept)
    };
    ensure!(
        footprint.bytes <= most,
        "The expanded {kind} is too large. Use a shorter recording or fewer sensor tracks"
    );
    let mut session = if footprint.is_archive {
        serde_json::from_str(&text).context("This session cannot be read")?
    } else {
        record(&text, expanded)?
    };
    edit::shorten_sources(&mut session);
    Ok(session)
}

/// Whether a saved session could be read again, see [`check`](super::check).
pub(super) fn check(text: &[u8], session: &Session, for_capframex: bool) -> Result<()> {
    let kept = if for_capframex {
        most_kept(text.len())
    } else {
        MAX_EXPANDED
    };
    check_within(text, session, for_capframex, [kept, MAX_EXPANDED])
}

fn check_within(
    text: &[u8],
    session: &Session,
    for_capframex: bool,
    [kept, most]: [usize; 2],
) -> Result<()> {
    const DEEP: &str = "The details of this recording are nested too deeply";
    let footprint: Footprint = match serde_json::from_slice(text) {
        Ok(footprint) => footprint,
        // The only error that a text from our own writer can have.
        Err(error) => bail!("{DEEP} to open it again: {error}"),
    };
    ensure!(
        footprint.depth <= CAPFRAMEX_DEPTH || !for_capframex,
        "{DEEP} for CapFrameX. Save a RustCapX archive instead."
    );
    let expanded = session.runs.iter().map(expanded);
    ensure!(
        footprint.bytes <= kept && expanded.sum::<usize>() <= most,
        "The saved recording would take too much memory to reopen. Save individual runs or a \
         shorter selection."
    );
    Ok(())
}

/// What the reader has to [reserve](Decode::reserve) for a run.
fn expanded(run: &Run) -> usize {
    let samples: usize = run.sensors.iter().map(|track| track.samples.len()).sum();
    let modes = run
        .frames
        .iter()
        .filter_map(|frame| frame.present_mode.as_deref());
    let named = modes.filter(|mode| !PRESENT_MODES.contains(mode));
    run.frames.len() * size_of::<Frame>()
        + samples * size_of::<Sample>()
        + named.map(str::len).sum::<usize>()
}

fn record(text: &str, remaining: usize) -> Result<Session> {
    let record: Record =
        serde_json::from_str(text).context("This CapFrameX record cannot be read")?;
    let Record {
        hash,
        info,
        runs,
        streams,
        native,
        unknown,
    } = record;
    let runs = runs.context("This is not a CapFrameX record, it has no runs")?;

    let mut session = Session::default();
    let application = read_info(info.unwrap_or_default(), &mut session);
    keep(&mut session.metadata, "Hash", hash);
    keep(&mut session.metadata, ROOT, unknown.into_iter().collect());

    let native: Option<RecordDetails> = serde_json::from_value(native).ok();
    let places = native
        .as_ref()
        .and_then(|data| data.primary_stream.as_ref());
    let runs = match (places, streams) {
        (Some(places), Some(streams)) => rejoin(runs, streams, places.as_slice()),
        (None, None) => Some(runs),
        _ => None,
    };
    let runs = runs.context("The parallel stream index and data do not match")?;
    let is_own = native.is_some();
    if let Some(native) = native {
        session.created = native.created;
        session.warnings = native.warnings;
        for name in IDENTITY {
            session.metadata.remove(name);
        }
        session.metadata.extend(native.metadata);
    }

    let several = runs.len() > 1;
    let mut decode = Decode {
        remaining,
        sensors_end: None,
    };
    for (index, data) in runs.into_iter().enumerate() {
        let mut notes = Vec::new();
        let run = read_run(data, &application, &mut decode, &mut notes)
            .with_context(|| format!("Could not read run {}", index + 1))?;
        session.runs.push(run);
        // A record of this program has the notes from when its session was imported.
        if !is_own {
            session.warnings.extend(notes.into_iter().map(|note| {
                if several {
                    format!("Run {}: {note}", index + 1)
                } else {
                    note
                }
            }));
        }
    }
    Ok(session)
}

/// All runs in the order of the session, in which `runs` had these places and `streams` the others.
/// `None` unless there is exactly one place for each run.
fn rejoin(runs: Vec<RunData>, streams: Vec<RunData>, places: &[usize]) -> Option<Vec<RunData>> {
    if places.len() != runs.len() {
        return None;
    }
    let count = runs.len() + streams.len();
    let (mut runs, mut streams) = (runs.into_iter(), streams.into_iter());
    let mut places = places.iter().copied().peekable();
    // A place that is taken, out of order or too high is never met, and then a stream is missing.
    let next = |index: usize| match places.next_if_eq(&index) {
        Some(_) => runs.next(),
        None => streams.next(),
    };
    (0..count).map(next).collect()
}

/// Fills the session from `Info` and returns the name of the process.
fn read_info(info: Metadata, session: &mut Session) -> String {
    let mut application = String::new();
    for (name, value) in info {
        let field = match name.to_ascii_lowercase().as_str() {
            "gamename" => &mut session.title,
            "comment" => &mut session.comment,
            "creationdate" => &mut session.created,
            "processor" => &mut session.cpu,
            "gpu" => &mut session.gpu,
            "processname" => &mut application,
            // The version of a record that has none.
            "appversion" if plain(&value) == "0.0" => continue,
            _ => {
                let mut known = INFO.iter().chain(&IDENTITY);
                match known.find(|known| known.eq_ignore_ascii_case(&name)) {
                    Some(known) => keep(&mut session.metadata, known, value),
                    None => {
                        session.metadata.insert(name, value);
                    }
                }
                continue;
            }
        };
        *field = plain(&value);
    }
    // The date of a record that never got one.
    if session.created.starts_with("0001-01-01") {
        session.created.clear();
    }
    application
}

/// Reads one run. The decoder retains the previous sensor end and the remaining space.
fn read_run(
    data: RunData,
    application: &str,
    decode: &mut Decode,
    notes: &mut Vec<String>,
) -> Result<Run> {
    let RunData {
        hash,
        runtime,
        capture,
        sensors,
        sensors2,
        own_clocks,
        rtss,
        pmd_gpu,
        pmd_cpu,
        pmd_system,
        sample_time,
        native,
        unknown: mut extras,
    } = data;
    let native: Option<RunDetails> = serde_json::from_value(native).ok();
    let native = native.as_ref();

    if capture.is_none() {
        notes.push("The run has no capture data".to_owned());
    }
    let mut capture = capture.unwrap_or_default();
    let first_frame = capture.time.0.first().copied();
    let first_frame = first_frame.filter(|time| time.is_finite()).unwrap_or(0.0);
    let origin_s = native.map_or(first_frame, |native| native.origin_s);
    let frames = read_frames(&mut capture, origin_s, native, notes, decode)?;
    keep(
        &mut extras,
        "CaptureData",
        capture.unknown.into_iter().collect(),
    );

    let sensors = SensorBlocks {
        current: sensors2,
        old: sensors,
        own_clocks,
    };
    let mut tracks = read_sensors(sensors, origin_s, native, decode, &mut extras, notes)?;
    for values in [&pmd_gpu, &pmd_cpu, &pmd_system] {
        decode.reserve::<Sample>(values.0.len())?;
    }
    tracks.extend(read_pmd(
        [pmd_gpu, pmd_cpu, pmd_system],
        sample_time,
        native.map_or(0.0, |native| native.pmd_start_s),
        &mut extras,
        notes,
    ));

    keep(&mut extras, RTSS_FRAME_TIMES, rtss);
    if extras.contains_key(RTSS_FRAME_TIMES) {
        notes.push(
            "The RTSS frame times have no timestamps. They are kept apart from the frames"
                .to_owned(),
        );
    }

    let id = match native {
        Some(native) => {
            extras.extend(native.extras.clone());
            native.id.clone()
        }
        None => {
            keep(&mut extras, "Hash", hash);
            decode.reserve::<u8>(application.len())?;
            StreamId {
                application: application.to_owned(),
                ..StreamId::default()
            }
        }
    };
    Ok(Run {
        id,
        runtime: runtime
            .filter(|name| !name.eq_ignore_ascii_case("unknown"))
            .unwrap_or_default(),
        frames,
        sensors: tracks,
        extras,
    })
}

/// Reads the frames. What is not in the model stays in `data.unknown`.
fn read_frames(
    data: &mut CaptureData,
    origin_s: f64,
    native: Option<&RunDetails>,
    notes: &mut Vec<String>,
    decode: &mut Decode,
) -> Result<Vec<Frame>> {
    let count = if data.time.0.is_empty() {
        data.present.0.len()
    } else {
        data.time.0.len()
    };
    decode.reserve::<Frame>(count)?;
    let times = frame_times(&data.time.0, &data.present.0, origin_s, notes);

    let units_per_ms = match native.map(|native| native.missing.get("QPCTime")) {
        Some(Some(Gaps::All(true))) => None,
        Some(_) => Some(TICKS_PER_MS),
        None => qpc_units_per_ms(&data.qpc.0, &data.present.0),
    };
    if units_per_ms.is_none() && data.qpc.0.iter().any(|time| *time != 0.0) {
        notes.push("QPCTime is in an unknown unit. Its values are kept as they are".to_owned());
        data.unknown.insert("QPCTime".to_owned(), raw(&data.qpc.0));
    }

    // PresentMon reports these three together. If all are 0, nobody recorded them.
    let presentation = [&data.present_mode, &data.sync_interval, &data.tearing];
    let recorded = |array: &Numbers| array.0.iter().any(|value| *value != 0.0);
    let presentation = if presentation.into_iter().any(recorded) {
        Zero::Reading
    } else {
        Zero::Missing
    };

    let mut arrays = Arrays {
        frames: times.len(),
        missing: native.map(|native| &native.missing),
        uneven: Vec::new(),
    };
    let present = arrays.take("MsBetweenPresents", &mut data.present, Zero::Missing);
    let in_present = arrays.take("MsInPresentAPI", &mut data.in_present, Zero::Unclear);
    let display = arrays.take("MsBetweenDisplayChange", &mut data.display, Zero::Missing);
    let rendered = arrays.take("MsUntilRenderComplete", &mut data.rendered, Zero::Missing);
    let displayed = arrays.take("MsUntilDisplayed", &mut data.displayed, Zero::Missing);
    let qpc = arrays.take("QPCTime", &mut data.qpc, Zero::Missing);
    let mode = arrays.take("PresentMode", &mut data.present_mode, presentation);
    let tearing = arrays.take("AllowsTearing", &mut data.tearing, presentation);
    let sync_interval = arrays.take("SyncInterval", &mut data.sync_interval, presentation);
    let dropped = arrays.take("Dropped", &mut data.dropped, Zero::Reading);
    let latency = arrays.take("PcLatency", &mut data.latency, Zero::Missing);
    let animation = arrays.take("AnimationError", &mut data.animation, Zero::Unclear);
    let gpu_busy = arrays.take("GpuActive", &mut data.gpu_busy, Zero::Unclear);
    let cpu_busy = arrays.take("CpuActive", &mut data.cpu_busy, Zero::Unclear);
    let layer = arrays.take("LayerIndex", &mut data.layer, Zero::Reading);
    let mut frame_types = data.frame_types.take().unwrap_or_default();
    arrays.check("FrameType", frame_types.len());

    if !arrays.uneven.is_empty() {
        notes.push(format!(
            "The run has {} frames, but arrays of other lengths: {}. Missing values stay empty, \
             surplus ones are left out",
            times.len(),
            arrays.uneven.join(", ")
        ));
    }
    for (name, busy) in [("GPU", &gpu_busy), ("CPU", &cpu_busy)] {
        let zeros = busy.zeros();
        if zeros > 0 {
            notes.push(format!(
                "{zeros} of {} frames have a {name} busy time of 0. CapFrameX also stores a missing \
                 one as 0",
                times.len()
            ));
        }
    }

    let mode_names: &[String] = match native {
        Some(native) => &native.present_modes,
        None => &[],
    };
    // A native extension stores custom mode names once, while each frame owns
    // a copy. Include their actual sizes before cloning any of them.
    if !mode_names.is_empty() {
        for &value in mode.values.iter().take(count) {
            if let Some(index) = (value as usize).checked_sub(PRESENT_MODES.len() + 1)
                && let Some(name) = mode_names.get(index)
            {
                decode.reserve::<u8>(name.len())?;
            }
        }
    }
    Ok(times
        .into_iter()
        .enumerate()
        .map(|(frame, time_s)| Frame {
            time_s,
            present_ms: present.get(frame),
            display_ms: display.get(frame),
            gpu_busy_ms: gpu_busy.get(frame),
            cpu_busy_ms: cpu_busy.get(frame),
            latency_ms: latency.get(frame),
            animation_ms: animation.get(frame),
            in_present_ms: in_present.get(frame),
            until_displayed_ms: displayed.get(frame),
            render_complete_ms: rendered.get(frame),
            qpc_ms: qpc
                .get(frame)
                .zip(units_per_ms)
                .map(|(time, units)| time / units),
            dropped: dropped.get(frame).map(|value| value != 0.0),
            frame_type: frame_types
                .get_mut(frame)
                .and_then(Option::take)
                .filter(|name| !name.is_empty()),
            present_mode: mode.get(frame).and_then(|mode| mode_name(mode, mode_names)),
            sync_interval: sync_interval.get(frame).map(|value| value as i32),
            tearing: tearing.get(frame).map(|value| value != 0.0),
            layer: layer
                .get(frame)
                .filter(|index| *index >= 0.0)
                .map(|index| index as i32),
        })
        .collect())
}

/// The time of every frame on the clock of the run.
fn frame_times(
    stored: &[f64],
    present: &[f64],
    origin_s: f64,
    notes: &mut Vec<String>,
) -> Vec<f64> {
    let times: Vec<f64> = stored.iter().map(|time| since(origin_s, *time)).collect();
    if !times.is_empty() && times.iter().all(|time| time.is_finite()) {
        let early = stored.windows(2).filter(|pair| pair[1] < pair[0]).count();
        if early > 0 {
            notes.push(format!(
                "Frames that are older than the one before: {early}"
            ));
        }
        return times;
    }

    let count = if stored.is_empty() {
        present.len()
    } else {
        stored.len()
    };
    if count > 0 {
        notes.push(
            "The run has no usable frame times. They are summed up from the present intervals"
                .to_owned(),
        );
    }
    let mut time_s = 0.0;
    (0..count)
        .map(|frame| {
            // An interval reaches back to the frame before, so that of the first one does not
            // count.
            let interval = present.get(frame).filter(|_| frame > 0);
            time_s += interval
                .filter(|ms| ms.is_finite() && **ms > 0.0)
                .map_or(0.0, |ms| ms / 1000.0);
            time_s
        })
        .collect()
}

/// The time since `origin_s`. The clocks behind it have steps of 100 ns, so rounding to a
/// nanosecond takes away what adding and subtracting the origin did to a time.
fn since(origin_s: f64, time_s: f64) -> f64 {
    if origin_s == 0.0 {
        time_s
    } else {
        ((time_s - origin_s) * 1e9).round() / 1e9
    }
}

/// How many units of `QPCTime` a millisecond has.
///
/// PresentMon 1.x reported ticks of the performance counter and CapFrameX did not store their
/// frequency, which is 10 MHz on current systems. Imported logs may hold seconds. The steps between
/// the frames tell: in the right unit most of them are the present intervals.
fn qpc_units_per_ms(qpc: &[f64], present: &[f64]) -> Option<f64> {
    let intervals = present.get(1..).unwrap_or_default();
    [TICKS_PER_MS, 1.0, 1e-3].into_iter().find(|units| {
        let (mut fitting, mut all) = (0, 0);
        for (pair, interval) in qpc.windows(2).zip(intervals) {
            if *interval > 0.0 {
                all += 1;
                let step = (pair[1] - pair[0]) / units;
                if (step - interval).abs() <= 0.01 * interval {
                    fitting += 1;
                }
            }
        }
        fitting * 2 > all
    })
}

/// The name of a present mode, None for 0. `names` are those of the modes from 10 on.
fn mode_name(mode: f64, names: &[String]) -> Option<String> {
    let index = (mode as usize).checked_sub(1)?;
    if let Some(name) = PRESENT_MODES.get(index) {
        return Some((*name).to_owned());
    }
    let name = names.get(index - PRESENT_MODES.len()).cloned();
    Some(name.unwrap_or_else(|| mode.to_string()))
}

/// The members of a run that have its sensors.
struct SensorBlocks {
    current: Option<Sensors>,
    old: Option<Metadata>,
    own_clocks: Vec<OwnClock>,
}

/// Reads the sensors, converted from the old block if the record has no newer one.
fn read_sensors(
    sensors: SensorBlocks,
    origin_s: f64,
    native: Option<&RunDetails>,
    decode: &mut Decode,
    extras: &mut Metadata,
    notes: &mut Vec<String>,
) -> Result<Vec<SensorTrack>> {
    let mut old = sensors.old.unwrap_or_default();
    let converted = take_legacy(&mut old);
    keep(extras, "SensorData", old.into_iter().collect());
    let mut entries = sensors.current.map_or(converted, |sensors| sensors.0);
    // The axis only has the means of these.
    let mut own: HashMap<String, (usize, Vec<f64>)> = HashMap::new();
    let mut own_times = Vec::new();
    for OwnClock { times, values } in sensors.own_clocks {
        let clock = own_times.len();
        own_times.push(times.0);
        own.extend(
            values
                .into_iter()
                .map(|(key, values)| (key, (clock, values.0))),
        );
    }

    let times = take_values(&mut entries, MEASURE_TIME);
    let gaps = take_values(&mut entries, MEASURE_GAP);
    // CapFrameX chains the sensors of an aggregate by their own intervals. The last measurement of
    // the run before is then the start of this one. All other measure times count like the frame
    // times.
    let start_s = match (decode.sensors_end, times.first(), gaps.first()) {
        (Some(end), Some(time), Some(gap))
            if native.is_none() && (time - gap - end).abs() < 1e-6 =>
        {
            end
        }
        _ => origin_s,
    };
    let last = times.iter().copied().rfind(|time| time.is_finite());
    decode.sensors_end = last.or(decode.sensors_end);
    // Nobody can place a reading without a time, and an archive could not hold it.
    let sample = |time_s: f64, value: Option<f64>| {
        let value = value.filter(|value| value.is_finite());
        Some(Sample { time_s, value }).filter(|sample| sample.time_s.is_finite())
    };
    let timeless = times.iter().filter(|time| !time.is_finite()).count();
    if timeless > 0 {
        notes.push(format!(
            "Sensor readings without a time: {timeless}. They are left out"
        ));
    }

    let mut tracks = Vec::new();
    let mut rest = Metadata::new();
    let (mut uneven, mut untimed) = (0, 0);
    for (key, entry) in entries {
        let SensorEntry {
            name,
            kind,
            values: Numbers(values),
            mut unknown,
        } = entry;
        let (name, kind) = (name.unwrap_or_default(), kind.unwrap_or_default());
        unknown.retain(|_, value| !value.is_null());
        let own = own.remove(&key);
        if own.is_none() && times.is_empty() && !values.is_empty() {
            untimed += 1;
            unknown.insert("Name".to_owned(), name.into());
            unknown.insert("Type".to_owned(), kind.into());
            unknown.insert("Values".to_owned(), raw(&values));
        } else {
            let at_slot = |slot: usize| {
                let time_s = since(start_s, *times.get(slot)?);
                sample(time_s, values.get(slot).copied())
            };
            let slots = native.and_then(|native| native.slots.get(&key));
            let samples = match (own, slots) {
                (Some((clock, values)), _) => {
                    decode.reserve::<Sample>(values.len())?;
                    let readings = own_times[clock].iter().zip(values);
                    readings
                        .filter_map(|(time_s, value)| sample(*time_s, Some(value)))
                        .collect()
                }
                (None, Some(slots)) => {
                    decode.reserve::<Sample>(slots.len())?;
                    slots.iter().filter_map(|slot| at_slot(*slot)).collect()
                }
                (None, None) => {
                    uneven += usize::from(!values.is_empty() && values.len() != times.len());
                    decode.reserve::<Sample>(times.len())?;
                    (0..times.len()).filter_map(at_slot).collect()
                }
            };
            let own_unit = native.and_then(|native| native.units.get(&key));
            tracks.push(SensorTrack {
                unit: own_unit.map_or_else(|| unit(&kind, &key).to_owned(), String::clone),
                key: key.clone(),
                name,
                kind,
                samples,
            });
        }
        keep(&mut rest, &key, unknown.into_iter().collect());
    }
    keep(extras, "SensorData2", rest.into_iter().collect());

    if untimed > 0 {
        notes.push(format!(
            "Sensors without measure times: {untimed}. Their values are kept as they are"
        ));
    }
    if uneven > 0 {
        notes.push(format!(
            "Sensors without a value for each of the {} measure times: {uneven}. Missing ones stay \
             empty",
            times.len()
        ));
    }
    Ok(tracks)
}

/// Takes the known arrays out of an old sensor block.
fn take_legacy(block: &mut Metadata) -> Vec<(String, SensorEntry)> {
    let mut entries = Vec::new();
    for [member, key, name, kind] in LEGACY_SENSORS {
        // One of 2020 was called GpuPowerLimit and held booleans.
        let stored = block.keys().find(|key| key.eq_ignore_ascii_case(member));
        let Some(stored) = stored.cloned() else {
            continue;
        };
        let values = block.remove(&stored).unwrap_or_default();
        let values: Numbers = serde_json::from_value(values).unwrap_or_default();
        if !values.0.is_empty() {
            let entry = SensorEntry {
                name: Some(name.to_owned()),
                kind: Some(kind.to_owned()),
                values,
                ..SensorEntry::default()
            };
            entries.push((key.to_owned(), entry));
        }
    }
    entries
}

fn take_values(entries: &mut Vec<(String, SensorEntry)>, key: &str) -> Vec<f64> {
    match entries.iter().position(|(name, _)| name == key) {
        Some(index) => entries.remove(index).1.values.0,
        None => Vec::new(),
    }
}

/// Reads the power of a PMD: value i was measured i sample times after `start_s`.
fn read_pmd(
    arrays: [Numbers; 3],
    sample_time: Option<f64>,
    start_s: f64,
    extras: &mut Metadata,
    notes: &mut Vec<String>,
) -> Vec<SensorTrack> {
    let step_ms = sample_time.filter(|ms| *ms > 0.0);
    let mut tracks = Vec::new();
    for ((key, name, member), Numbers(values)) in PMD.into_iter().zip(arrays) {
        if values.is_empty() {
            continue;
        }
        let Some(step_ms) = step_ms else {
            notes.push(format!(
                "{member} has no sample time. Its values are kept as they are"
            ));
            extras.insert(member.to_owned(), raw(&values));
            continue;
        };
        let samples = values.iter().enumerate().map(|(index, value)| Sample {
            time_s: since(-start_s, index as f64 * step_ms / 1000.0),
            value: Some(*value).filter(|value| value.is_finite()),
        });
        tracks.push(SensorTrack {
            key: key.to_owned(),
            name: name.to_owned(),
            kind: "Power".to_owned(),
            unit: "W".to_owned(),
            samples: samples.filter(|sample| sample.time_s.is_finite()).collect(),
        });
    }
    tracks
}

/// A value as text, as Newtonsoft.Json reads one into a string.
fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Keeps a value unless it says nothing.
fn keep(map: &mut Metadata, name: &str, value: Value) {
    let is_empty = match &value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(values) => values.is_empty(),
        Value::Object(members) => members.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    };
    if !is_empty {
        map.insert(name.to_owned(), value);
    }
}

/// Numbers as the record had them.
fn raw(values: &[f64]) -> Value {
    let number = |value: &f64| {
        if value.is_finite() {
            Value::from(*value)
        } else {
            Value::from("NaN")
        }
    };
    Value::Array(values.iter().map(number).collect())
}

/// What a 0 means in an array of a CapFrameX record.
#[derive(Clone, Copy)]
enum Zero {
    /// A missing value, since the measured one is never 0.
    Missing,
    /// A reading, unless the array has nothing but zeros.
    Unclear,
    /// A reading.
    Reading,
}

/// The per-frame arrays of a run. They should have one value per frame.
struct Arrays<'a> {
    frames: usize,
    /// The gaps, if the record tells them.
    missing: Option<&'a BTreeMap<String, Gaps>>,
    uneven: Vec<String>,
}

impl Arrays<'_> {
    fn take(&mut self, name: &str, array: &mut Numbers, zero: Zero) -> Column {
        let mut values = std::mem::take(&mut array.0);
        self.check(name, values.len());
        let zero_is_missing = match (self.missing, zero) {
            (Some(missing), _) => {
                match missing.get(name) {
                    Some(Gaps::All(true)) => values.clear(),
                    Some(Gaps::Frames(frames)) => {
                        for frame in frames {
                            if let Some(value) = values.get_mut(*frame) {
                                *value = f64::NAN;
                            }
                        }
                    }
                    Some(Gaps::All(false)) | None => {}
                }
                false
            }
            (None, Zero::Missing) => true,
            (None, Zero::Unclear) => values.iter().all(|value| *value == 0.0),
            (None, Zero::Reading) => false,
        };
        Column {
            values,
            zero_is_missing,
        }
    }

    /// An empty array is no mismatch: older versions of CapFrameX did not have all of them.
    fn check(&mut self, name: &str, length: usize) {
        if length != 0 && length != self.frames {
            self.uneven.push(format!("{name} ({length})"));
        }
    }
}

struct Column {
    values: Vec<f64>,
    zero_is_missing: bool,
}

impl Column {
    fn get(&self, frame: usize) -> Option<f64> {
        let value = *self.values.get(frame)?;
        (value.is_finite() && !(self.zero_is_missing && value == 0.0)).then_some(value)
    }

    /// How many readings are 0.
    fn zeros(&self) -> usize {
        if self.zero_is_missing {
            return 0;
        }
        self.values.iter().filter(|value| **value == 0.0).count()
    }
}

/// An object of the record. Its members match in any casing, the last of several counts, and those
/// without a field are kept.
macro_rules! object {
    (struct $name:ident { $($member:expr => $field:ident: $kind:ty,)+ }) => {
        #[derive(Default)]
        struct $name {
            $($field: $kind,)+
            unknown: Metadata,
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Members;

                impl<'de> Visitor<'de> for Members {
                    type Value = $name;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str("an object")
                    }

                    fn visit_map<A: MapAccess<'de>>(
                        self,
                        mut map: A,
                    ) -> Result<$name, A::Error> {
                        let mut object = $name::default();
                        while let Some(name) = map.next_key::<String>()? {
                            $(if name.eq_ignore_ascii_case($member) {
                                object.$field = map.next_value()?;
                                continue;
                            })+
                            object.unknown.insert(name, map.next_value()?);
                        }
                        Ok(object)
                    }
                }

                deserializer.deserialize_map(Members)
            }
        }
    };
}

object! {
    struct Record {
        "Hash" => hash: Value,
        "Info" => info: Option<Metadata>,
        "Runs" => runs: Option<Vec<RunData>>,
        super::STREAMS => streams: Option<Vec<RunData>>,
        NATIVE => native: Value,
    }
}

object! {
    struct RunData {
        "Hash" => hash: Value,
        "PresentMonRuntime" => runtime: Option<String>,
        "CaptureData" => capture: Option<CaptureData>,
        "SensorData" => sensors: Option<Metadata>,
        "SensorData2" => sensors2: Option<Sensors>,
        super::TRACKS => own_clocks: Vec<OwnClock>,
        RTSS_FRAME_TIMES => rtss: Value,
        "PmdGpuPower" => pmd_gpu: Numbers,
        "PmdCpuPower" => pmd_cpu: Numbers,
        "PmdSystemPower" => pmd_system: Numbers,
        "SampleTime" => sample_time: Option<f64>,
        NATIVE => native: Value,
    }
}

object! {
    struct CaptureData {
        "TimeInSeconds" => time: Numbers,
        "MsBetweenPresents" => present: Numbers,
        "MsInPresentAPI" => in_present: Numbers,
        "MsBetweenDisplayChange" => display: Numbers,
        "MsUntilRenderComplete" => rendered: Numbers,
        "MsUntilDisplayed" => displayed: Numbers,
        "QPCTime" => qpc: Numbers,
        "PresentMode" => present_mode: Numbers,
        "AllowsTearing" => tearing: Numbers,
        "SyncInterval" => sync_interval: Numbers,
        "Dropped" => dropped: Numbers,
        "FrameType" => frame_types: Option<Vec<Option<String>>>,
        "PcLatency" => latency: Numbers,
        "AnimationError" => animation: Numbers,
        "GpuActive" => gpu_busy: Numbers,
        "CpuActive" => cpu_busy: Numbers,
        "LayerIndex" => layer: Numbers,
    }
}

object! {
    struct SensorEntry {
        "Name" => name: Option<String>,
        "Type" => kind: Option<String>,
        "Values" => values: Numbers,
    }
}

/// The sensors of a run in the order of the file. CapFrameX shows the first one that fits a name.
struct Sensors(Vec<(String, SensorEntry)>);

impl<'de> Deserialize<'de> for Sensors {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entries;

        impl<'de> Visitor<'de> for Entries {
            type Value = Sensors;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object with one member per sensor")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Sensors, A::Error> {
                let mut sensors = Vec::new();
                while let Some((key, entry)) = map.next_entry::<String, Option<SensorEntry>>()? {
                    sensors.push((key, entry.unwrap_or_default()));
                }
                Ok(Sensors(sensors))
            }
        }

        deserializer.deserialize_map(Entries)
    }
}

/// An array of numbers, empty for `null`.
#[derive(Default)]
pub(super) struct Numbers(Vec<f64>);

impl<'de> Deserialize<'de> for Numbers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let values = Option::<Vec<Number>>::deserialize(deserializer)?.unwrap_or_default();
        Ok(Self(values.into_iter().map(|number| number.0).collect()))
    }
}

/// A number, or one of the other ways the versions of CapFrameX wrote one: `"NaN"` and booleans.
struct Number(f64);

impl<'de> Deserialize<'de> for Number {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AnyNumber;

        impl Visitor<'_> for AnyNumber {
            type Value = Number;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number")
            }

            fn visit_f64<E>(self, value: f64) -> Result<Number, E> {
                Ok(Number(value))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Number, E> {
                Ok(Number(value as f64))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Number, E> {
                Ok(Number(value as f64))
            }

            fn visit_bool<E>(self, value: bool) -> Result<Number, E> {
                Ok(Number(f64::from(u8::from(value))))
            }

            fn visit_str<E>(self, value: &str) -> Result<Number, E> {
                Ok(Number(value.trim().parse().unwrap_or(f64::NAN)))
            }

            fn visit_unit<E>(self) -> Result<Number, E> {
                Ok(Number(f64::NAN))
            }
        }

        deserializer.deserialize_any(AnyNumber)
    }
}

#[cfg(test)]
mod limits {
    use super::super::footprint::VALUE;
    use super::*;
    use serde_json::json;

    fn with_limit(input: &[u8], limit: usize) -> Result<Session> {
        with_limits(input, limit, limit)
    }

    fn footprint(input: &[u8]) -> Footprint {
        serde_json::from_slice(input).unwrap()
    }

    /// So many copies of a text with commas between them.
    fn list(text: &str, count: usize) -> String {
        vec![text; count].join(",")
    }

    #[test]
    fn a_shared_sensor_clock_counts_missing_values_across_all_runs() {
        let times = list("0", 1000);
        let input = format!(
            r#"{{"Runs":[
                {{"SensorData2":{{"MeasureTime":{{"Values":[{times}]}},"a":{{}},"b":{{"Values":[5]}}}}}},
                {{"SensorData2":{{"MeasureTime":{{"Values":[0,1]}},"c":{{}}}}}}
            ]}}"#
        );
        let need = 2002 * size_of::<Sample>();
        // What the text itself takes has a limit of its own.
        assert!(footprint(input.as_bytes()).bytes < need);
        let session = with_limit(input.as_bytes(), need).unwrap();
        assert_eq!(session.runs[0].sensors[1].samples.len(), 1000);
        let error = with_limit(input.as_bytes(), need - 1).unwrap_err();
        assert!(format!("{error:#}").contains("expanded CapFrameX"));
    }

    #[test]
    fn frame_vectors_and_repeated_mode_names_are_budgeted() {
        let intervals = list("10", 1000);
        let input =
            format!(r#"{{"Runs":[{{"CaptureData":{{"MsBetweenPresents":[{intervals}]}}}}]}}"#);
        let input = input.as_bytes();
        let need = 1000 * size_of::<Frame>();
        assert!(with_limit(input, need).is_ok());
        assert!(with_limit(input, need - 1).is_err());
        let mut data = with_limit(input, need).unwrap();
        for row in &mut data.runs[0].frames {
            row.present_mode = Some("custom".into());
        }
        let mut encoded = Vec::new();
        super::super::write(&mut encoded, &data).unwrap();
        assert!(footprint(&encoded).bytes < need);
        assert!(with_limit(&encoded, need + 1000 * 6).is_ok());
        assert!(with_limit(&encoded, need + 1000 * 6 - 1).is_err());
        // A save knows the same number before it offers the file.
        let fits = |limit| check_within(&encoded, &data, true, [limit; 2]).is_ok();
        assert!(fits(need + 1000 * 6) && !fits(need + 1000 * 6 - 1));
    }

    #[test]
    fn runs_are_budgeted_before_they_are_built() {
        for name in ["Runs", "runs", "NativeStreams"] {
            let input = format!("{{\"{name}\":[{}]}}", list("{}", 1000));
            let need = 1000 * (size_of::<Run>() + size_of::<RunData>());
            assert_eq!(footprint(input.as_bytes()).bytes, need);
            let error = with_limit(input.as_bytes(), need - 1).unwrap_err();
            assert!(format!("{error:#}").contains("expanded CapFrameX"));
        }
    }

    #[test]
    fn everything_that_is_kept_or_built_is_budgeted() {
        let zeros = list("0", 1000);
        let objects = list(r#"{"a":0}"#, 1000);
        let members = |value: &str| {
            let members = (0..1000).map(|index| format!("\"{index}\":{value}"));
            members.collect::<Vec<_>>().join(",")
        };
        let value = VALUE;
        for (least, input) in [
            // Members that nobody knows, at every place where they are kept.
            (1000 * value, format!(r#"{{"Runs":[],"a":[{zeros}]}}"#)),
            (
                1000 * value,
                format!(r#"{{"Runs":[],"Info":{{"a":[{zeros}]}}}}"#),
            ),
            (
                1000 * value,
                format!(r#"{{"Runs":[{{"Native":[{zeros}]}}]}}"#),
            ),
            (
                1000 * value,
                format!(r#"{{"Runs":[{{"CaptureData":{{"PresentFlags":[{zeros}]}}}}]}}"#),
            ),
            (
                1000 * value,
                format!(r#"{{"metadata":{{"a":[{zeros}]}},"runs":[]}}"#),
            ),
            (
                1000 * value,
                format!(r#"{{"metadata":{{}},"runs":[{{"extras":{{"a":[{zeros}]}}}}]}}"#),
            ),
            (
                1000 * 11 * value,
                format!(r#"{{"Runs":[],"a":[{objects}]}}"#),
            ),
            (1000 * value, format!(r#"{{"Runs":[],{}}}"#, members("0"))),
            // Sensors without a reading, and names of frame types.
            (
                1000 * (SENSOR_ENTRY + size_of::<SensorTrack>()),
                format!(r#"{{"Runs":[{{"SensorData2":{{{}}}}}]}}"#, members("{}")),
            ),
            (
                1000 * OWN_CLOCK,
                format!(r#"{{"Runs":[{{"NativeTracks":[{}]}}]}}"#, list("{}", 1000)),
            ),
            (
                1000 * size_of::<(String, Vec<f64>)>(),
                format!(
                    r#"{{"Runs":[{{"NativeTracks":[{{"times":[],"values":{{{}}}}}]}}]}}"#,
                    members("[]")
                ),
            ),
            (
                1000 * size_of::<Option<String>>(),
                format!(
                    r#"{{"Runs":[{{"CaptureData":{{"FrameType":[{}]}}}}]}}"#,
                    list("null", 1000)
                ),
            ),
            (
                1000 * size_of::<String>(),
                format!(
                    r#"{{"metadata":{{}},"runs":[],"warnings":[{}]}}"#,
                    list("\"\"", 1000)
                ),
            ),
        ] {
            let bytes = footprint(input.as_bytes()).bytes;
            assert!(
                (least..4 * least).contains(&bytes),
                "{bytes}: {}",
                &input[..60]
            );
            assert!(
                with_limit(input.as_bytes(), bytes).is_ok(),
                "{}",
                &input[..60]
            );
            assert!(with_limit(input.as_bytes(), least - 1).is_err());
            // No save may offer a file that would be refused.
            let fits = |limit| {
                let empty = Session::default();
                check_within(input.as_bytes(), &empty, true, [limit, 0]).is_ok()
            };
            assert!(fits(bytes) && !fits(least - 1));
        }
        // Numbers in the arrays of a record are not kept, and the frames count later on.
        let input = format!(r#"{{"Runs":[{{"CaptureData":{{"GpuActive":[{zeros}]}}}}]}}"#);
        assert!(footprint(input.as_bytes()).bytes < 1000 * value);
    }

    #[test]
    fn a_record_says_how_deep_it_is() {
        for (depth, input) in [
            (1, r#"{"a":0}"#.to_owned()),
            (2, r#"{"a":[]}"#.to_owned()),
            (4, r#"{"Info":{"a":[1,{"b":2}]}}"#.to_owned()),
            (
                6,
                r#"{"Runs":[{"SensorData2":{"a":{"Values":[1]}}}]}"#.to_owned(),
            ),
            (
                101,
                format!(r#"{{"a":{}{}}}"#, "[".repeat(100), "]".repeat(100)),
            ),
        ] {
            assert_eq!(footprint(input.as_bytes()).depth, depth, "{input}");
        }

        let deep = |levels: usize| {
            let mut inner = json!(1);
            for _ in 0..levels {
                inner = json!([inner]);
            }
            let text = json!({ "metadata": { "a": inner }, "runs": [] }).to_string();
            let check = |for_capframex| {
                let result = check(text.as_bytes(), &Session::default(), for_capframex);
                result.map_err(|error| error.to_string())
            };
            (check(true), check(false), session(text.as_bytes()).is_ok())
        };
        // Two levels are those of the file and its metadata.
        assert_eq!(deep(62), (Ok(()), Ok(()), true));
        let (record, archive, opens) = deep(63);
        assert!(
            record
                .unwrap_err()
                .contains("for CapFrameX. Save a RustCapX archive")
        );
        assert!(archive.is_ok() && opens);
        assert_eq!((deep(125).1, deep(125).2), (Ok(()), true));
        let (record, archive, opens) = deep(126);
        assert!(!opens && record.is_err() && archive.unwrap_err().contains("too deeply"));
    }

    #[test]
    fn native_archive_counts_frames_tracks_and_samples_before_expansion() {
        let input = br#"{"metadata":{},"runs":[
            {"frames":[{},{}],"sensors":[{"samples":[{"time_s":0,"value":2}]}]},
            {"frames":[{}]}
        ]}"#;
        let need = 2 * size_of::<Run>()
            + 3 * size_of::<Frame>()
            + size_of::<SensorTrack>()
            + size_of::<Sample>();
        assert_eq!(with_limit(input, need).unwrap().runs.len(), 2);
        assert!(
            with_limit(input, need - 1)
                .unwrap_err()
                .to_string()
                .contains("archive")
        );
    }
}
