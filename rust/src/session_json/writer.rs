//! From a session to a record.
//!
//! What Newtonsoft.Json does with the text decides its details. A `null` in an array of numbers, a
//! fraction in one of integers or a version that is none make CapFrameX refuse the whole record,
//! and a missing `Runs` or `AppVersion` breaks it now or when CapFrameX saves it the next time.

use super::{
    Gaps, INFO, NATIVE, PMD, PRESENT_MODES, Places, ROOT, RTSS_FRAME_TIMES, RecordDetails,
    RunDetails, TICKS_PER_MS, unit,
};
use crate::model::{Frame, Metadata, Run, SensorTrack, Session};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, NaiveDateTime};
use serde::Serialize;
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io::Write;

type Reading = fn(&Frame) -> Option<f64>;

/// Arrays in which CapFrameX stores a missing value as 0.
const INTERVALS: [(&str, Reading); 5] = [
    ("MsBetweenPresents", |frame| frame.present_ms),
    ("MsInPresentAPI", |frame| frame.in_present_ms),
    ("MsBetweenDisplayChange", |frame| frame.display_ms),
    ("MsUntilRenderComplete", |frame| frame.render_complete_ms),
    ("MsUntilDisplayed", |frame| frame.until_displayed_ms),
];

/// Arrays whose gaps are NaN, and what CapFrameX leaves in every frame of a session that never
/// measured the value.
///
/// They always have a value per frame, because `SessionCaptureData.LineWise` reads them together.
/// But busy times of nothing but NaN would count as measured, and the charts then fail to find the
/// smallest one.
const CHANNELS: [(&str, Reading, Option<f64>); 4] = [
    ("PcLatency", |frame| frame.latency_ms, Some(0.0)),
    ("AnimationError", |frame| frame.animation_ms, None),
    ("GpuActive", |frame| frame.gpu_busy_ms, Some(0.0)),
    ("CpuActive", |frame| frame.cpu_busy_ms, Some(0.0)),
];

/// Names that have a meaning in their object, so that no unknown member may use them. Those of
/// [`INFO`] belong here too.
const RECORD_NAMES: [&str; 5] = ["Hash", "Info", "Runs", NATIVE, super::STREAMS];
const INFO_NAMES: [&str; 10] = [
    "AppVersion",
    "Id",
    "Processor",
    "GPU",
    "GameName",
    "ProcessName",
    "Comment",
    "CreationDate",
    // These two are in the metadata, but belong to the record.
    "Hash",
    ROOT,
];
const RUN_NAMES: [&str; 4] = ["Hash", "PresentMonRuntime", "SampleTime", NATIVE];
/// Members of a run whose unknown parts the reader kept below the same names.
const KEPT_NAMES: [&str; 7] = [
    "CaptureData",
    "SensorData",
    "SensorData2",
    RTSS_FRAME_TIMES,
    "PmdGpuPower",
    "PmdCpuPower",
    "PmdSystemPower",
];
const CAPTURE_NAMES: [&str; 18] = [
    "TimeInSeconds",
    "MsBetweenPresents",
    "MsInPresentAPI",
    "MsBetweenDisplayChange",
    "MsUntilRenderComplete",
    "MsUntilDisplayed",
    "QPCTime",
    "PresentMode",
    "AllowsTearing",
    "SyncInterval",
    "Dropped",
    "FrameType",
    "PcLatency",
    "AnimationError",
    "GpuActive",
    "CpuActive",
    "LayerIndex",
    // A constructor argument in CapFrameX, which Newtonsoft.Json takes from the record as well.
    "numberOfCapturePoints",
];
const SENSOR_NAMES: [&str; 3] = ["Name", "Type", "Values"];

/// The most values the sensors of a run may need. Tracks with times of their own multiply them.
const MAX_SENSOR_VALUES: usize = 50_000_000;

pub(super) fn session(output: &mut impl Write, session: &Session) -> Result<()> {
    ensure!(
        session.runs.iter().any(|run| !run.frames.is_empty()),
        "The session has no frames, so CapFrameX could not open it"
    );
    // CapFrameX joins the arrays of all its runs. So these decide together which columns look
    // measured, and each starts where the one before ends. Every other stream stands alone.
    let legacy = super::legacy_runs(session);
    let is_split = legacy.len() < session.runs.len();
    let joined = legacy.iter().map(|index| &session.runs[*index]);
    let joined = measured(joined.flat_map(|run| &run.frames));

    let mut runs = Json::default();
    runs.0.push(b'[');
    let mut streams = Json(vec![b'[']);
    let mut places = legacy.iter().copied().peekable();
    let mut identity: Vec<u8> = Vec::new();
    let mut start_s = 0.0;
    for (index, run) in session.runs.iter().enumerate() {
        let hash = if places.next_if_eq(&index).is_some() {
            let hash = write_run(&mut runs, run, start_s, joined);
            start_s += duration(&run.frames);
            hash
        } else {
            write_run(&mut streams, run, 0.0, measured(run.frames.iter()))
        };
        let hash = hash.with_context(|| format!("Run {} cannot be written", index + 1))?;
        identity.extend(hash.to_be_bytes());
    }
    runs.0.push(b']');
    streams.0.push(b']');

    let mut info = Json::default();
    info.0.push(b'{');
    let metadata = write_info(&mut info, session, &legacy)?;
    identity.extend(&info.0);
    let identity = digest(&identity);
    info.member("Id", &guid(identity))?;
    info.0.push(b'}');

    let mut rest = Json::default();
    if let Some(Value::Object(root)) = session.metadata.get(ROOT) {
        rest.unknown(root, &RECORD_NAMES)?;
    }
    let primary_stream = is_split.then(|| match legacy.as_slice() {
        [place] => Places::One(*place),
        places => Places::Several(places.to_vec()),
    });
    let native = RecordDetails {
        primary_stream,
        created: session.created.clone(),
        warnings: session.warnings.clone(),
        metadata,
    };
    rest.member(NATIVE, &native)?;

    write!(output, "{{\"Hash\":\"{identity:032X}\",\"Info\":")?;
    output.write_all(&info.0)?;
    output.write_all(b",\"Runs\":")?;
    output.write_all(&runs.0)?;
    if is_split {
        write!(output, ",\"{}\":", super::STREAMS)?;
        output.write_all(&streams.0)?;
    }
    output.write_all(b",")?;
    output.write_all(&rest.0)?;
    output.write_all(b"}")?;
    output.flush()?;
    Ok(())
}

/// Which of the [`CHANNELS`] have a value in any of these frames.
fn measured<'a>(frames: impl Iterator<Item = &'a Frame> + Clone) -> [bool; 4] {
    CHANNELS.map(|(_, reading, _)| {
        let mut frames = frames.clone();
        frames.any(|frame| finite(reading(frame)).is_some())
    })
}

/// Writes the members of `Info` except the ID and returns the metadata that found no place there.
/// `legacy` are the runs that CapFrameX gets.
fn write_info(json: &mut Json, session: &Session, legacy: &[usize]) -> Result<Metadata> {
    let version = session.metadata.get("AppVersion").and_then(Value::as_str);
    let version = version.filter(|text| is_version(text)).unwrap_or("0.0");
    json.member("AppVersion", version)?;
    json.member("Processor", &session.cpu)?;
    json.member("GPU", &session.gpu)?;
    json.member("GameName", &session.title)?;
    let runs = legacy.iter().map(|index| &session.runs[*index]);
    let mut applications = runs.map(|run| run.id.application.as_str());
    let application = applications.find(|name| !name.is_empty());
    json.member("ProcessName", application.unwrap_or_default())?;
    json.member("Comment", &session.comment)?;
    if let Some(date) = creation_date(&session.created) {
        json.member("CreationDate", &date)?;
    }

    let mut others = Vec::new();
    for (name, value) in &session.metadata {
        let is_text = value.as_str().is_some_and(|text| !text.is_empty());
        if is_text && INFO.contains(&name.as_str()) {
            json.member(name, value)?;
        } else {
            others.push((name, value));
        }
    }
    let mut rest = json.unknown(others, &[&INFO[..], &INFO_NAMES[..]].concat())?;
    // The unknown members of the record are written there.
    if rest.get(ROOT).is_some_and(Value::is_object) {
        rest.remove(ROOT);
    }
    Ok(rest)
}

/// Writes one run that starts at `start_s` on the one timeline CapFrameX has for all runs, and
/// returns its hash.
fn write_run(json: &mut Json, run: &Run, start_s: f64, measured: [bool; 4]) -> Result<u128> {
    let mut frames = run.frames.iter();
    if let Some(index) = frames.position(|frame| !frame.time_s.is_finite()) {
        bail!("Frame {} has no time", index + 1);
    }
    let mut native = RunDetails {
        id: run.id.clone(),
        origin_s: start_s - first_frame_s(run),
        ..RunDetails::default()
    };
    let pmd = pmd(run);

    json.separate();
    let from = json.0.len();
    json.0.push(b'{');
    let runtime = match run.runtime.as_str() {
        "" => "unknown",
        runtime => runtime,
    };
    json.member("PresentMonRuntime", runtime)?;
    json.open("CaptureData")?;
    write_frames(json, run, measured, &mut native)?;
    json.0.push(b'}');
    json.member("SensorData", kept(run, "SensorData"))?;
    // Charts of CapFrameX fail if a run of several lacks this block.
    json.open("SensorData2")?;
    write_sensors(json, run, &pmd, &mut native)?;
    json.0.push(b'}');
    json.member(RTSS_FRAME_TIMES, kept(run, RTSS_FRAME_TIMES))?;
    for ((_, _, member), track) in PMD.into_iter().zip(pmd.tracks) {
        match track {
            Some(track) => {
                let power = track.samples.iter().map(|sample| number(sample.value));
                json.array(member, power)?;
            }
            None => json.member(member, kept(run, member))?,
        }
    }
    json.member("SampleTime", &pmd.step_ms)?;
    native.pmd_start_s = pmd.start_s;

    let others = run.extras.iter();
    let others = others.filter(|(name, _)| !KEPT_NAMES.contains(&name.as_str()));
    let taken = [&RUN_NAMES[..], &KEPT_NAMES[..]].concat();
    native.extras = json.unknown(others, &taken)?;
    json.member(NATIVE, &native)?;

    let hash = digest(&json.0[from..]);
    json.member("Hash", &format!("{hash:032X}"))?;
    json.0.push(b'}');
    Ok(hash)
}

fn first_frame_s(run: &Run) -> f64 {
    run.frames.first().map_or(0.0, |frame| frame.time_s)
}

/// From the first frame of a run to the end of its last one, where the next run starts.
fn duration(frames: &[Frame]) -> f64 {
    let (Some(first), Some(last)) = (frames.first(), frames.last()) else {
        return 0.0;
    };
    let latest = frames
        .iter()
        .fold(first.time_s, |time, frame| time.max(frame.time_s));
    let interval = finite(last.present_ms).filter(|ms| *ms > 0.0);
    latest - first.time_s + interval.unwrap_or(0.0) / 1000.0
}

/// What the reader kept of a run below one of [`KEPT_NAMES`].
fn kept<'a>(run: &'a Run, name: &str) -> &'a Value {
    run.extras.get(name).unwrap_or(&Value::Null)
}

fn write_frames(
    json: &mut Json,
    run: &Run,
    measured: [bool; 4],
    native: &mut RunDetails,
) -> Result<()> {
    let frames = run.frames.as_slice();
    let kept = kept(run, "CaptureData").as_object();

    let origin_s = native.origin_s;
    let times = frames.iter().map(|frame| origin_s + frame.time_s);
    json.array("TimeInSeconds", times)?;
    for (name, reading) in INTERVALS {
        let values = frames.iter().map(|frame| finite(reading(frame)));
        json.array(name, values.map(|ms| ms.unwrap_or(0.0)))?;
        note_gaps(native, name, frames, |frame| {
            finite(reading(frame)).is_some()
        });
    }

    // Times in a unit the reader did not know go back as they came.
    let is_untimed = frames.iter().all(|frame| finite(frame.qpc_ms).is_none());
    let kept_times = kept.and_then(|kept| kept.get("QPCTime"));
    match kept_times.and_then(Value::as_array) {
        Some(times) if is_untimed && times.len() == frames.len() => {
            json.member("QPCTime", times)?;
        }
        _ => {
            let times = frames.iter().map(|frame| finite(frame.qpc_ms));
            json.array("QPCTime", times.map(|ms| ms.map_or(0.0, ticks)))?;
        }
    }
    note_gaps(native, "QPCTime", frames, |frame| {
        finite(frame.qpc_ms).is_some()
    });

    let mut modes = Vec::with_capacity(frames.len());
    for frame in frames {
        modes.push(match frame.present_mode.as_deref() {
            Some(name) => mode_number(name, &mut native.present_modes),
            None => 0,
        });
    }
    json.array("PresentMode", modes.into_iter())?;

    let tearing = frames.iter().map(|frame| frame.tearing == Some(true));
    json.array("AllowsTearing", tearing.map(u8::from))?;
    note_gaps(native, "AllowsTearing", frames, |frame| {
        frame.tearing.is_some()
    });
    let sync_intervals = frames.iter().map(|frame| frame.sync_interval);
    json.array(
        "SyncInterval",
        sync_intervals.map(Option::unwrap_or_default),
    )?;
    note_gaps(native, "SyncInterval", frames, |frame| {
        frame.sync_interval.is_some()
    });
    let dropped = frames.iter().map(|frame| frame.dropped);
    json.array("Dropped", dropped.map(Option::unwrap_or_default))?;
    note_gaps(native, "Dropped", frames, |frame| frame.dropped.is_some());

    for ((name, reading, absent), measured) in CHANNELS.into_iter().zip(measured) {
        if measured {
            json.array(name, frames.iter().map(|frame| number(reading(frame))))?;
        } else {
            json.array(name, frames.iter().map(|_| number(absent)))?;
            native.missing.insert(name.to_owned(), Gaps::All(true));
        }
    }

    // CapFrameX expects that these two can be empty.
    let is_typed = frames.iter().any(|frame| frame.frame_type.is_some());
    let types = frames.iter().filter(|_| is_typed);
    json.array("FrameType", types.map(|frame| frame.frame_type.as_deref()))?;
    let is_layered = frames.iter().any(|frame| frame.layer.is_some());
    let layers = frames.iter().filter(|_| is_layered);
    json.array("LayerIndex", layers.map(|frame| frame.layer.unwrap_or(-1)))?;

    json.unknown(kept.into_iter().flatten(), &CAPTURE_NAMES)?;
    Ok(())
}

/// Notes in which frames the value of an array is not one that was read.
fn note_gaps(
    native: &mut RunDetails,
    array: &str,
    frames: &[Frame],
    is_read: impl Fn(&Frame) -> bool,
) {
    let gaps: Vec<usize> = (0..frames.len())
        .filter(|index| !is_read(&frames[*index]))
        .collect();
    if gaps.is_empty() {
        return;
    }
    let gaps = if gaps.len() == frames.len() {
        Gaps::All(true)
    } else {
        Gaps::Frames(gaps)
    };
    native.missing.insert(array.to_owned(), gaps);
}

/// The counter of Windows has whole ticks. A time from another one can lie between two.
fn ticks(ms: f64) -> f64 {
    let ticks = ms * TICKS_PER_MS;
    let whole = ticks.round();
    if (ticks - whole).abs() < 1e-3 {
        whole
    } else {
        ticks
    }
}

/// The number of a present mode. Those that CapFrameX does not have follow behind its own and are
/// unknown ones to it.
fn mode_number(name: &str, others: &mut Vec<String>) -> usize {
    let known = PRESENT_MODES.iter().position(|mode| *mode == name);
    if let Some(index) = known {
        return index + 1;
    }
    let index = match others.iter().position(|mode| mode == name) {
        Some(index) => index,
        None => {
            others.push(name.to_owned());
            others.len() - 1
        }
    };
    PRESENT_MODES.len() + index + 1
}

/// The tracks that fit into the PMD arrays. These start together and have a value every so many
/// whole milliseconds. A track with other times is written like any other sensor.
struct Pmd<'a> {
    tracks: [Option<&'a SensorTrack>; 3],
    start_s: f64,
    /// 0 without a track.
    step_ms: u32,
}

fn pmd(run: &Run) -> Pmd<'_> {
    let mut pmd = Pmd {
        tracks: [None; 3],
        start_s: 0.0,
        step_ms: 0,
    };
    for (index, (key, name, _)) in PMD.into_iter().enumerate() {
        let mut tracks = run.sensors.iter();
        let track = tracks.find(|track| {
            track.key == key && track.name == name && track.kind == "Power" && track.unit == "W"
        });
        let Some((track, first)) = track.and_then(|track| Some((track, track.samples.first()?)))
        else {
            continue;
        };
        let (start_s, step_ms) = match pmd.step_ms {
            0 => (first.time_s, usual_step_ms(track)),
            step_ms => (pmd.start_s, step_ms),
        };
        let mut samples = track.samples.iter().enumerate();
        let is_even = samples.all(|(index, sample)| {
            let time_s = start_s + index as f64 * f64::from(step_ms) / 1000.0;
            (sample.time_s - time_s).abs() < 1e-6
        });
        if is_even {
            pmd.tracks[index] = Some(track);
            pmd.start_s = start_s;
            pmd.step_ms = step_ms;
        }
    }
    pmd
}

fn usual_step_ms(track: &SensorTrack) -> u32 {
    let pairs = track.samples.windows(2);
    let mut steps: Vec<f64> = pairs
        .map(|pair| pair[1].time_s - pair[0].time_s)
        .filter(|step_s| *step_s > 0.0)
        .collect();
    steps.sort_by(f64::total_cmp);
    let step_s = steps.get(steps.len() / 2).copied().unwrap_or_default();
    // The step is an Int32 in CapFrameX.
    (step_s * 1000.0).round().clamp(1.0, f64::from(i32::MAX)) as u32
}

/// A time at which a sensor was read, and how many earlier samples of the sensor have the same.
type Moment = (f64, usize);

fn by_time(a: &Moment, b: &Moment) -> Ordering {
    a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
}

fn moments(track: &SensorTrack) -> impl Iterator<Item = Moment> {
    let mut earlier: HashMap<u64, usize> = HashMap::new();
    track.samples.iter().map(move |sample| {
        let count = earlier.entry(sample.time_s.to_bits()).or_default();
        *count += 1;
        (sample.time_s, *count - 1)
    })
}

fn times(track: &SensorTrack) -> impl Iterator<Item = f64> {
    track.samples.iter().map(|sample| sample.time_s)
}

fn write_sensors(json: &mut Json, run: &Run, pmd: &Pmd<'_>, native: &mut RunDetails) -> Result<()> {
    let in_array = |track: &SensorTrack| {
        let mut others = pmd.tracks.iter().flatten();
        others.any(|other| std::ptr::eq(*other, track))
    };
    let tracks: Vec<&SensorTrack> = run
        .sensors
        .iter()
        .filter(|track| !in_array(track))
        .collect();

    // Sensors that were read together have the same times, and every slot is a sample of each.
    let shared = tracks.first().copied().filter(|first| {
        times(first).all(f64::is_finite) && tracks.iter().all(|track| times(track).eq(times(first)))
    });
    let slots: Vec<Moment> = match shared {
        Some(track) => times(track).map(|time| (time, 0)).collect(),
        None => {
            let all = tracks.iter().flat_map(|track| moments(track));
            let mut slots: Vec<Moment> = all.filter(|(time, _)| time.is_finite()).collect();
            slots.sort_by(by_time);
            slots.dedup_by(|a, b| by_time(a, b).is_eq());
            slots
        }
    };
    ensure!(
        slots.len().saturating_mul(tracks.len()) <= MAX_SENSOR_VALUES,
        "Its {} sensors were read at {} different times, too many for the time axis of a record",
        tracks.len(),
        slots.len()
    );

    let origin_s = native.origin_s;
    let measured = slots.iter().map(|(time, _)| number(Some(origin_s + time)));
    write_sensor(json, "MeasureTime", ["MeasureTime", "Time"], None, measured)?;
    // The time since the measurement before, for the first one since the first frame.
    let mut previous = first_frame_s(run);
    let gaps = slots.iter().map(|(time, _)| {
        let gap = time - previous;
        previous = *time;
        number(Some(gap))
    });
    let gap = "BetweenMeasureTime";
    write_sensor(json, gap, [gap, "Time"], None, gaps)?;

    let kept = kept(run, "SensorData2").as_object();
    let mut keys = HashSet::from(["MeasureTime".to_owned(), gap.to_owned()]);
    for track in &tracks {
        let mut key = track.key.clone();
        while !keys.insert(key.clone()) {
            key.push('+');
        }

        let mut values = vec![None; slots.len()];
        let mut own = Vec::with_capacity(track.samples.len());
        for (index, (sample, moment)) in track.samples.iter().zip(moments(track)).enumerate() {
            let slot = match shared {
                Some(_) => Ok(index),
                None => slots.binary_search_by(|slot| by_time(slot, &moment)),
            };
            if let Ok(slot) = slot {
                values[slot] = sample.value;
                own.push(slot);
            }
        }
        if !own.iter().copied().eq(0..slots.len()) {
            native.slots.insert(key.clone(), own);
        }
        if track.unit != unit(&track.kind, &key) {
            native.units.insert(key.clone(), track.unit.clone());
        }

        let rest = kept.and_then(|kept| kept.get(&track.key));
        let rest = rest.and_then(Value::as_object);
        let values = values.into_iter().map(number);
        write_sensor(json, &key, [&track.name, &track.kind], rest, values)?;
    }

    // Sensors without measure times are no tracks and go back as they came.
    for (key, sensor) in kept.into_iter().flatten() {
        if sensor.get("Values").is_some() && !keys.contains(key) {
            json.member(key, sensor)?;
        }
    }
    Ok(())
}

fn write_sensor(
    json: &mut Json,
    key: &str,
    [name, kind]: [&str; 2],
    rest: Option<&Map<String, Value>>,
    values: impl Iterator<Item = Number>,
) -> Result<()> {
    json.open(key)?;
    json.member("Name", name)?;
    json.member("Type", kind)?;
    json.unknown(rest.into_iter().flatten(), &SENSOR_NAMES)?;
    json.array("Values", values)?;
    json.0.push(b'}');
    Ok(())
}

/// A date as CapFrameX writes it. .NET counts in steps of 100 ns. A date without a time zone, as
/// CSV files have it, stays one.
fn creation_date(text: &str) -> Option<String> {
    let text = text.trim();
    let (date, zone) = match DateTime::parse_from_rfc3339(text) {
        Ok(date) => match date.offset().local_minus_utc() {
            0 => (date.naive_local(), "Z".to_owned()),
            _ => (date.naive_local(), date.offset().to_string()),
        },
        Err(_) => (text.parse::<NaiveDateTime>().ok()?, String::new()),
    };
    let fraction = format!(".{:07}", date.and_utc().timestamp_subsec_nanos() / 100);
    let fraction = fraction.trim_end_matches('0').trim_end_matches('.');
    let seconds = date.format("%Y-%m-%dT%H:%M:%S");
    Some(format!("{seconds}{fraction}{zone}"))
}

/// Whether .NET accepts the text as a version. CapFrameX does not open a record with another one.
fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    let is_number = |part: &&str| part.parse::<i32>().is_ok_and(|number| number >= 0);
    (2..=4).contains(&parts.len()) && parts.iter().all(is_number)
}

/// FNV-1a with 128 bits. It tells records apart and does not protect them.
fn digest(bytes: &[u8]) -> u128 {
    const START: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = (1 << 88) + 0x13b;
    bytes.iter().fold(START, |hash, byte| {
        (hash ^ u128::from(*byte)).wrapping_mul(PRIME)
    })
}

/// A UUID of version 8, which stands for bits of any origin.
fn guid(bits: u128) -> String {
    const VERSION: u128 = 0xf << 76;
    const VARIANT: u128 = 0x3 << 62;
    let bits = (bits & !VERSION & !VARIANT) | (0x8_u128 << 76) | (0x2_u128 << 62);
    let hex = format!("{bits:032x}");
    let parts = [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ];
    parts.join("-")
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite())
}

/// A number in an array that marks missing values. Newtonsoft.Json writes and reads them as text.
#[derive(Serialize)]
#[serde(untagged)]
enum Number {
    Known(f64),
    Missing(&'static str),
}

fn number(value: Option<f64>) -> Number {
    finite(value).map_or(Number::Missing("NaN"), Number::Known)
}

/// JSON text in the making. The numbers of a record go straight into it.
#[derive(Default)]
struct Json(Vec<u8>);

impl Json {
    /// The comma between two members or elements.
    fn separate(&mut self) {
        if !matches!(self.0.last(), None | Some(b'{' | b'[')) {
            self.0.push(b',');
        }
    }

    fn name(&mut self, name: &str) -> Result<()> {
        self.separate();
        serde_json::to_writer(&mut self.0, name)?;
        self.0.push(b':');
        Ok(())
    }

    /// Starts an object. The caller closes it.
    fn open(&mut self, name: &str) -> Result<()> {
        self.name(name)?;
        self.0.push(b'{');
        Ok(())
    }

    fn member<T: Serialize + ?Sized>(&mut self, name: &str, value: &T) -> Result<()> {
        self.name(name)?;
        serde_json::to_writer(&mut self.0, value)?;
        Ok(())
    }

    fn array<T: Serialize>(&mut self, name: &str, values: impl Iterator<Item = T>) -> Result<()> {
        self.name(name)?;
        self.0.push(b'[');
        for value in values {
            self.separate();
            serde_json::to_writer(&mut self.0, &value)?;
        }
        self.0.push(b']');
        Ok(())
    }

    /// Writes members CapFrameX does not know, and returns those whose name it does: it reads a
    /// name in any casing, and Newtonsoft.Json has uses of its own for one that starts with `$`.
    fn unknown<'a>(
        &mut self,
        members: impl IntoIterator<Item = (&'a String, &'a Value)>,
        taken: &[&str],
    ) -> Result<Metadata> {
        let mut rest = Metadata::new();
        for (name, value) in members {
            let is_taken = taken.iter().any(|taken| taken.eq_ignore_ascii_case(name));
            if is_taken || name.starts_with('$') {
                rest.insert(name.clone(), value.clone());
            } else {
                self.member(name, value)?;
            }
        }
        Ok(rest)
    }
}
