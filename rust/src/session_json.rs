//! The JSON records of CapFrameX, read and written.
//!
//! A record is one object: `Hash`, `Info` about the game and the PC, and `Runs`. A run holds one
//! array per frame value (`CaptureData`), its sensors (`SensorData2`, until January 2021
//! `SensorData`) and two series with a rate of their own: the power a PMD measured and the frame
//! times RTSS counted. The C# app reads this with Newtonsoft.Json, which ignores the casing of
//! names and skips the ones it does not know. The web API of CapFrameX writes most names in camel
//! case.
//!
//! # Reading
//!
//! - **Timeline.** Every run starts at 0 with its first frame. CapFrameX chains the runs of an
//!   aggregate, and the sensors by their own intervals, which moves them against the frames at
//!   every seam. [`read`] undoes both.
//! - **Missing values.** The format has no mask. `"NaN"` is a missing value, and so is a 0 where
//!   none can be measured: present and display intervals, the time until a frame is rendered or
//!   displayed, PC latency. An array of nothing but zeros is a column nobody recorded. Any other 0
//!   stays a reading. CapFrameX also stores an unavailable GPU or CPU busy time as 0, which a
//!   warning points out.
//! - **Not in the format.** Process ID and swap chain are 0 and empty. `Dropped` is `false` in
//!   every recent record, since PresentMon no longer reports it.
//! - **`QPCTime`** has no unit. It becomes `qpc_ms` if its steps match the present intervals as
//!   ticks of 10 MHz, milliseconds or seconds.
//! - **PMD power** becomes tracks ([`PMD_GPU_POWER`] and the others), sampled from the first frame
//!   on. The RTSS frame times have no timestamps, start about a second before the capture and
//!   belong to no frame. They stay in [`Run::extras`](crate::model::Run::extras) as
//!   [`RTSS_FRAME_TIMES`].
//!
//! - **Limits.** A few bytes can stand for a run, a sensor or an object, each of which takes a
//!   hundred times as much. So the shape of a file is read first, and one that would take more than
//!   2 GiB is refused before any of it is built.
//!
//! What the model has no place for keeps its name and its place: `Session::metadata` mirrors `Info`
//! (with `Hash`, and unknown members of the record below `Root`), `Run::extras` mirrors the run.
//! Only the list of sources of a merge of many merges gets shorter, see [`SOURCES`].
//!
//! # Writing
//!
//! [`write`] makes a record the C# app opens. Its arrays hold what that app would have stored. All
//! they cannot say goes into a member `Native` of the record and of each run, which the app skips:
//! which values are missing, the stream and the clock of a run, units, the times of sensors that
//! were not read together, the import notes. With it [`read`] restores the session as it was,
//! except that
//!
//! - times are rounded to a nanosecond, unless they belong to a first run that starts at 0 or to a
//!   sensor with a clock of its own,
//! - a number that is not finite becomes a missing one, and a sample without a time is left out,
//! - PMD tracks come last, and of two sensors with one key the second gets a `+`.
//!
//! The C# app sees less, and drops `Native` when it saves the record again:
//!
//! - **Identity.** `Hash` and `Id` come from the content. CapFrameX lists only one of several
//!   records with the same hash and compares only one with the same ID, so an edited session must
//!   not keep those of its source.
//! - **Streams.** The app takes all runs for repetitions of one benchmark and pools their frames.
//!   Of streams that were recorded side by side it therefore gets only the one with the most
//!   frames, with all parts that a cut left of it, and of a merge one from every source
//!   ([`legacy_runs`]). The others are in `NativeStreams`, which it skips and drops as well.
//! - **Missing values.** An interval is 0 and a flag `false`. A gap in the latency, the animation
//!   error or the GPU or CPU busy time is `"NaN"`. The charts skip it, and the report shows `NaN`
//!   for the GPU busy time, where a 0 would lower the mean unnoticed. What nobody measured in the
//!   whole session looks like a column that PresentMon did not have.
//! - **Sensors** share one time axis per run. It has every time of any track, with `"NaN"` where
//!   another one was read. CapFrameX fills such gaps with the reading before them, so its averages
//!   weigh readings differently. A track that is so much faster than the others that its times would
//!   multiply the record, such as the log of a power meter, is not on that axis. There CapFrameX gets
//!   the mean of its readings since the time before. `NativeTracks`, which it skips, has all of them.
//! - **PMD power** starts with the first frame. Tracks that are not evenly spaced by whole
//!   milliseconds are ordinary sensors.
//! - **Text.** A creation date has to be in ISO 8601, a version two to four numbers and a present
//!   mode one of PresentMon's.
//! - **Depth.** Its reader takes JSON up to a depth of [`CAPFRAMEX_DEPTH`].
//!
//! [`SOURCES`]: crate::edit::SOURCES

use crate::model::{Metadata, Session, StreamId};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};

mod footprint;
mod reader;
mod streams;
#[cfg(test)]
mod tests;
mod writer;

pub use streams::{PARALLEL_GROUP, PARALLEL_STREAMS};
pub use streams::{legacy_runs, parallel_groups, parallel_primary};

/// Both save paths explain which parallel tracks an older reader will use.
/// Keep this bounded even for a very large series of cuts.
pub(crate) fn compatibility_note(session: &Session) -> Option<String> {
    let kept = legacy_runs(session);
    if kept.len() == session.runs.len() {
        return None;
    }
    let mut run_numbers = kept
        .iter()
        .take(12)
        .map(|&i| (i + 1).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if kept.len() > 12 {
        run_numbers.push_str(&format!(" and {} more", kept.len() - 12));
    }
    let noun = if kept.len() == 1 { "run" } else { "runs" };
    Some(format!(
        "Legacy CapFrameX reads only {noun} {run_numbers} to avoid pooling simultaneous streams. RustCapX reopens all {} runs.",
        session.runs.len()
    ))
}

/// Key of the track with the GPU power a PMD measured. Tracks with these three keys are written to
/// the PMD arrays of a record, all others to its sensors.
pub const PMD_GPU_POWER: &str = "pmd/gpu";
/// Key of the track with the CPU power a PMD measured.
pub const PMD_CPU_POWER: &str = "pmd/cpu";
/// Key of the track with the power of the whole system a PMD measured.
pub const PMD_SYSTEM_POWER: &str = "pmd/system";
/// The entry of [`Run::extras`](crate::model::Run::extras) with the frame times RTSS counted, in
/// ms.
pub const RTSS_FRAME_TIMES: &str = "RTSSFrameTimes";

/// Key, name and array of the PMD tracks.
const PMD: [(&str, &str, &str); 3] = [
    (PMD_GPU_POWER, "PMD GPU power", "PmdGpuPower"),
    (PMD_CPU_POWER, "PMD CPU power", "PmdCpuPower"),
    (PMD_SYSTEM_POWER, "PMD system power", "PmdSystemPower"),
];

/// The texts of `Info` that have no field in the model, as CapFrameX spells them.
const INFO: [&str; 17] = [
    "DeviceName",
    "Motherboard",
    "OS",
    "SystemRam",
    "BaseDriverVersion",
    "GPUDriverVersion",
    "DriverPackage",
    "GPUCount",
    "GpuCoreClock",
    "GpuMemoryClock",
    "ApiInfo",
    "ResizableBar",
    "WinGameMode",
    "HAGS",
    "PresentationMode",
    "DisplayLayer",
    "ResolutionInfo",
];
/// What identifies a record. Every record gets its own, and `Session::metadata` has those of the
/// record a session came from.
const IDENTITY: [&str; 3] = ["AppVersion", "Id", "Hash"];

/// The arrays of a record with a number for every frame. Booleans count as numbers.
const CAPTURE_NUMBERS: [&str; 16] = [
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
    "PcLatency",
    "AnimationError",
    "GpuActive",
    "CpuActive",
    "LayerIndex",
];

/// The present modes 1 to 9 of a record, as PresentMon spells them. 0 is an unknown one.
const PRESENT_MODES: [&str; 9] = [
    "Hardware: Legacy Flip",
    "Hardware: Legacy Copy to front buffer",
    "Hardware: Independent Flip",
    "Composed: Flip",
    "Composed: Copy with GPU GDI",
    "Composed: Copy with CPU GDI",
    "Composed: Composition Atlas",
    "Hardware Composed: Independent Flip",
    "Other",
];

/// The entry of `Session::metadata` with unknown members of the record itself.
const ROOT: &str = "Root";

/// `QPCTime` counts ticks of 10 MHz, as PresentMon 1.x reported them.
const TICKS_PER_MS: f64 = 10_000.0;

/// The member with what CapFrameX has no place for: [`RecordDetails`] and [`RunDetails`]. All their
/// fields have to be there. Otherwise the member is not from [`write`], and the record counts as
/// one of CapFrameX.
const NATIVE: &str = "Native";
/// The member with the runs that are not in `Runs`, in their order. See [`legacy_runs`].
const STREAMS: &str = "NativeStreams";
/// The member of a run with the sensors that are too fast for the time axis of a record: a list of
/// [`OwnClock`].
const TRACKS: &str = "NativeTracks";

/// How deep arrays and objects may lie inside each other for CapFrameX. That is the limit of
/// Newtonsoft.Json, which counts the members it skips as well.
const CAPFRAMEX_DEPTH: usize = 64;

/// What a record cannot say about a session.
#[derive(Serialize, Deserialize)]
struct RecordDetails {
    /// Which runs of the session are in `Runs`, if some are in [`STREAMS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    primary_stream: Option<Places>,
    created: String,
    warnings: Vec<String>,
    /// Entries of the metadata that CapFrameX would take for something else.
    metadata: Metadata,
}

/// The indices of some runs of a session, in ascending order.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Places {
    /// The first version that wrote [`STREAMS`] had only this.
    One(usize),
    Several(Vec<usize>),
}

impl Places {
    fn as_slice(&self) -> &[usize] {
        match self {
            Self::One(place) => std::slice::from_ref(place),
            Self::Several(places) => places,
        }
    }
}

/// What a record cannot say about a run.
#[derive(Default, Serialize, Deserialize)]
struct RunDetails {
    id: StreamId,
    /// The time in the record at which the clock of the run is 0.
    origin_s: f64,
    /// Frames without a value, by array. They have the one CapFrameX stores for a missing value.
    missing: BTreeMap<String, Gaps>,
    /// Names of the present modes from 10 on.
    present_modes: Vec<String>,
    /// The time of the first PMD value on the clock of the run.
    pmd_start_s: f64,
    /// Units that do not follow from the type of a sensor, by key.
    units: BTreeMap<String, String>,
    /// The measure times that belong to a sensor, by key, unless all do.
    slots: BTreeMap<String, Vec<usize>>,
    /// Entries of the extras that CapFrameX would take for something else.
    extras: Metadata,
}

/// Sensors that were read together, with every time and every reading. Their names and units are in
/// `SensorData2`, where they have the same keys.
#[derive(Default, Deserialize)]
#[serde(default)]
struct OwnClock {
    /// On the clock of the run.
    times: reader::Numbers,
    values: BTreeMap<String, reader::Numbers>,
}

/// All frames of an array (`true`) or the numbers of some.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Gaps {
    All(bool),
    Frames(Vec<usize>),
}

/// Reads a record of CapFrameX, or a [`Session`] that was serialized as it is.
///
/// Fails if the input is neither. A record with odd parts is read as far as possible, and
/// `Session::warnings` says what was odd.
pub fn read<R: Read>(mut input: R) -> Result<Session> {
    let mut bytes = Vec::new();
    input
        .read_to_end(&mut bytes)
        .context("The record could not be read")?;
    reader::session(&bytes)
}

/// Writes a session as a record that CapFrameX opens. See the [module](self) for its limits.
///
/// Nothing is written if the session has no frames, which CapFrameX could not open, or a frame has
/// no time. Whether the text fits into the limits of a reader is for [`check`] to say.
pub fn write<W: Write>(mut output: W, session: &Session) -> Result<()> {
    writer::session(&mut output, session)
}

/// Fails if [`read`] would refuse this text of a session, or CapFrameX if it is meant to open it.
/// It only looks at the shape of the text, since there may be no memory for the whole twice.
pub(crate) fn check(text: &[u8], session: &Session, for_capframex: bool) -> Result<()> {
    reader::check(text, session, for_capframex)
}

/// The unit of a sensor type. CapFrameX stores the type alone.
fn unit(kind: &str, key: &str) -> &'static str {
    match kind {
        "Voltage" => "V",
        "Current" => "A",
        "Power" => "W",
        "Clock" => "MHz",
        "Temperature" => "°C",
        "Load" | "Control" | "Level" | "Humidity" => "%",
        "Frequency" => "Hz",
        "Fan" => "RPM",
        "Flow" => "L/h",
        "Data" => "GB",
        "SmallData" => "MB",
        // Network adapters report bytes. CapFrameX converts all other rates before it logs them.
        "Throughput" if key.starts_with("/nic/") => "B/s",
        "Throughput" => "GB/s",
        "Time" | "TimeSpan" => "s",
        "Timing" => "ns",
        "Energy" => "mWh",
        "Noise" => "dBA",
        "Conductivity" => "µS/cm",
        "Latency" => "ms",
        "DataRate" => "MT/s",
        _ => "",
    }
}
