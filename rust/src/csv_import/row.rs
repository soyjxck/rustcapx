//! The rows of a table, decoded by the names in its header.

use super::sensors;
use crate::model::{Frame, SensorTrack, StreamId};
use anyhow::{Context, Result, bail, ensure};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use csv::StringRecord;
use std::borrow::Cow;
use std::iter;
use std::str::FromStr;
use std::sync::OnceLock;

/// The time columns with their ticks per second, the preferred ones first.
///
/// The start of the CPU work leads, as in the original CapFrameX. It has to win over
/// `TimeInSeconds`: the 31 and 32 columns that CapFrameX records call a column of milliseconds so.
const CLOCKS: [(&str, f64); 9] = [
    ("CPUStartQPCTimeInMs", 1e3),
    ("CPUStartQPCTime", 1e3),
    ("CPUStartTimeInMs", 1e3),
    ("CPUStartTime", 1e3),
    ("TimeInMs", 1e3),
    ("TimeInSeconds", 1.0),
    ("AppRenderStart", 1.0),
    ("elapsed_ms", 1e3),
    ("elapsed", 1e9),
];

/// The clocks that PresentMon writes with `--qpc_time` and `--date_time`, the preferred ones first:
/// ticks of a counter whose frequency the table does not say, here with that of current systems, and
/// dates. They only count if their steps agree with the durations in the table.
const RAW_CLOCKS: [(&str, f64); 4] = [
    ("CPUStartQPC", TICKS_PER_S),
    ("CPUStartDateTime", 1.0),
    ("TimeInQPC", TICKS_PER_S),
    ("TimeInDateTime", 1.0),
];
pub(super) const TICKS_PER_S: f64 = 1e7;

/// The time columns of PresentMon that a table without a better one may have to do without: the
/// [`RAW_CLOCKS`], and the seconds of the first Intel PresentMon app.
const UNSUPPORTED_CLOCKS: [&str; 5] = [
    "CPUStartQPC",
    "CPUStartDateTime",
    "TimeInQPC",
    "TimeInDateTime",
    "Time",
];

/// The time of the call of the present. The older name is in use for seconds and for milliseconds.
const PRESENTED: [&str; 2] = ["TimeInMs", "TimeInSeconds"];
/// The same beside one of the [`RAW_CLOCKS`].
const RAW_PRESENTED: [&str; 2] = ["TimeInQPC", "TimeInDateTime"];

/// No clock reaches this time, about 30 million years. Sums with a larger one could leave the range
/// of a number.
const END_OF_TIME_S: f64 = 1e15;

/// The system details that a table can have in columns, by the names CapFrameX uses above its own
/// tables. OCAT has them behind the frame data, FrameView the `GPU` and `CPU` in front.
pub(super) const DETAILS: [&str; 13] = [
    "Motherboard",
    "OS",
    "Processor",
    "CPU",
    "System RAM",
    "Base Driver Version",
    "Driver Package",
    "GPU #",
    "GPU",
    "GPU Core Clock (MHz)",
    "GPU Memory Clock (MHz)",
    "GPU Memory (MB)",
    "Comment",
];

/// A column of the raw frames that this app exports. A 1 says that the 0 in `Dropped` is no answer.
/// The original CapFrameX takes an empty cell there for a dropped frame, so the export has none.
pub(crate) const DROPPED_UNKNOWN: &str = "DroppedUnknown";

/// The programs whose tables differ in more than the choice of columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    PresentMon,
    Ocat,
    FrameView,
    MangoHud,
    SilkHz,
}

impl Layout {
    pub fn name(self) -> &'static str {
        match self {
            Self::PresentMon => "PresentMon",
            Self::Ocat => "OCAT",
            Self::FrameView => "FrameView",
            Self::MangoHud => "MangoHud",
            Self::SilkHz => "SilkHz",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Clock {
    column: usize,
    per_second: f64,
    /// Whether it is the start of the CPU work on a frame.
    is_cpu_start: bool,
    /// Whether it is the performance counter in milliseconds.
    is_qpc: bool,
    /// Whether it is one of the [`RAW_CLOCKS`].
    is_raw: bool,
}

/// What a table says about the time between two frames.
#[derive(Debug, Clone, Copy)]
enum Intervals {
    /// This column has the present intervals.
    Presents(usize),
    /// The `FrameTime` of PresentMon 2.1 to 2.3 or its newer CPU-start equivalents.
    /// The present intervals follow from it, see [`presents`](super::presents).
    FrameTime(usize),
    /// The `CPUWait` of PresentMon 2.0, which only has the two parts of a frame time. `CPUBusy` is
    /// the other one.
    CpuWait(usize),
}

/// A decoded row.
pub(super) struct Row {
    pub id: StreamId,
    pub runtime: String,
    pub frame: Frame,
    /// `QPCTime`, whose unit the table does not say.
    pub counter: Option<f64>,
    /// The time from the start of the CPU work on this frame to that on the next one, in a table
    /// without present intervals.
    pub cpu_frame_ms: Option<f64>,
    /// The present interval is 0 and not missing. PresentMon has that for a present which is not
    /// later than the one in the row before.
    pub is_not_later: bool,
    /// The row has a duration below zero, which was left out.
    pub negative: bool,
}

/// Turns the rows of a table into frames, by the names in its header.
///
/// Names are compared without regard to case. That covers the 31 and 32 columns of the current
/// CapFrameX, all it recorded before, and the tables of PresentMon 1.x and 2.x, OCAT and FrameView.
#[derive(Debug, Clone)]
pub struct RowParser {
    layout: Layout,
    /// The columns that every row has to have.
    width: usize,
    clock: Option<Clock>,
    /// The performance counter in milliseconds, in the frames that CapFrameX exports.
    qpc: Option<usize>,
    /// The performance counter in a unit that the table does not say.
    counter: Option<usize>,
    /// The time of the present, if every present interval lies between two of them.
    presented: Option<usize>,
    application: Option<usize>,
    process_id: Option<usize>,
    swap_chain: Option<usize>,
    runtime: Option<usize>,
    intervals: Intervals,
    display: Option<usize>,
    gpu_busy: Option<usize>,
    cpu_busy: Option<usize>,
    pc_latency: Option<usize>,
    /// Other measured times, each with its own track and endpoints.
    pub(super) timings: Vec<TimingColumn>,
    animation_error: Option<usize>,
    in_present: Option<usize>,
    until_displayed: Option<usize>,
    display_latency: Option<usize>,
    render_complete: Option<usize>,
    dropped: Option<usize>,
    dropped_unknown: Option<usize>,
    frame_type: Option<usize>,
    present_mode: Option<usize>,
    sync_interval: Option<usize>,
    tearing: Option<usize>,
    layer: Option<usize>,
    present_id: Option<usize>,
    names: Vec<String>,
    /// The first day in a column of dates. All of them count from its midnight, since a number with
    /// the seconds of a century has no room for their last digits.
    day: OnceLock<NaiveDate>,
}

/// Per-frame measurements that have no slot in `Frame`. Keep the column's
/// own name as the track key (lowercase as for FrameView). Two spellings in
/// the same file can then never overwrite or fill gaps in one another.
#[derive(Debug, Clone)]
pub(super) struct TimingColumn {
    pub column: usize,
    pub key: String,
    name: &'static str,
    kind: &'static str,
}

impl TimingColumn {
    pub fn track(&self) -> SensorTrack {
        SensorTrack {
            key: self.key.clone(),
            name: self.name.into(),
            kind: self.kind.into(),
            unit: "ms".into(),
            samples: Vec::new(),
        }
    }
}

// PresentMon's --v2_metrics omits the Ms prefix. msSinceInput ends at
// Present(), and InstrumentedLatency starts at the instrumented frame start.
// Only MsPCLatency belongs in Frame::latency_ms, including in FrameView.
// https://github.com/GameTechDev/PresentMon/blob/main/PresentMon/CsvOutput.cpp
// https://github.com/GameTechDev/PresentMon/blob/v1.9.2/README.md#csv-columns
// https://github.com/GameTechDev/PresentMon/blob/main/IntelPresentMon/metrics.csv
const TIMINGS: &[(&str, &str, &str)] = &[
    (
        "MsAllInputToPhotonLatency",
        "All input to photon",
        "Latency",
    ),
    ("AllInputToPhotonLatency", "All input to photon", "Latency"),
    ("MsClickToPhotonLatency", "Click to photon", "Latency"),
    ("ClickToPhotonLatency", "Click to photon", "Latency"),
    (
        "MsInstrumentedLatency",
        "Instrumented frame start to display",
        "Latency",
    ),
    (
        "InstrumentedLatency",
        "Instrumented frame start to display",
        "Latency",
    ),
    ("msSinceInput", "Input to present", "Latency"),
    ("DisplayLatency", "CPU start to display", "Latency"),
    (
        "MsBetweenSimulationStart",
        "Simulation start interval",
        "Timing",
    ),
    ("MsBetweenAppStart", "CPU start interval", "Timing"),
    ("FrameTimeApp", "CPU start interval", "Timing"),
];

impl RowParser {
    /// Reads the header of a live PresentMon stream.
    ///
    /// Fails unless it has the columns that tell streams apart (`Application`, `ProcessID` and
    /// `SwapChainAddress`), a time and a present interval, or if one that counts is there twice.
    pub fn new(header: &StringRecord) -> Result<Self> {
        let parser = Self::from_header(header)?;
        for (name, column) in [
            ("Application", parser.application),
            ("ProcessID", parser.process_id),
            ("SwapChainAddress", parser.swap_chain),
            ("time", parser.clock.map(|clock| clock.column)),
        ] {
            ensure!(column.is_some(), "The header has no {name} column");
        }
        Ok(parser)
    }

    /// Decodes a row into its stream, its runtime (such as DXGI, D3D9 or Other) and its frame.
    ///
    /// The time of the frame is the recorded one in seconds and does not start at 0: with
    /// `CPUStartQPCTimeInMs` it is the performance counter. A value the row does not have is
    /// `None`. That goes for the present interval of PresentMon 2.0 to 2.3, which follows from two
    /// rows: [`RowReader`](super::RowReader) finds it. Requires all data columns. The optional
    /// trailing raw-export notice and extra empty cells may be omitted. Application names can
    /// contain commas.
    pub fn parse(&self, row: &StringRecord) -> Result<(StreamId, String, Frame)> {
        let row = self.decode(&self.aligned(row))?;
        Ok((row.id, row.runtime, row.frame))
    }

    /// Like [`Self::new`], but also for a recording without a clock or a process.
    pub(super) fn from_header(header: &StringRecord) -> Result<Self> {
        let mut names: Vec<String> = header.iter().map(|name| name.trim().to_owned()).collect();
        // A spreadsheet can leave empty columns behind.
        while names.last().is_some_and(String::is_empty) {
            names.pop();
        }
        // The first of these names that the header has.
        let find = |aliases: &[&str]| -> Result<Option<usize>> {
            for alias in aliases {
                let mut columns =
                    (0..names.len()).filter(|&column| names[column].eq_ignore_ascii_case(alias));
                if let Some(column) = columns.next() {
                    ensure!(
                        columns.next().is_none(),
                        "The header has two columns named '{alias}'"
                    );
                    return Ok(Some(column));
                }
            }
            Ok(None)
        };

        let application = find(&["Application"])?;
        let has_cpu_start = names
            .iter()
            .any(|name| name.to_ascii_lowercase().starts_with("cpustart"));
        // OCAT fills in the system details once, so its other rows end before them.
        let details = names.iter().position(|name| {
            is_detail(name)
                && !name.eq_ignore_ascii_case("GPU")
                && !name.eq_ignore_ascii_case("CPU")
        });
        let layout = if application.is_some() {
            if details.is_some() {
                Layout::Ocat
            } else if sensors::columns(&names).is_empty() {
                Layout::PresentMon
            } else {
                Layout::FrameView
            }
        } else if find(&["frametime_ms"])?.is_some() && find(&["elapsed_ms"])?.is_some() {
            Layout::SilkHz
        } else if has_cpu_start && find(&["MsBetweenAppStart", "FrameTimeApp"])?.is_some() {
            Layout::PresentMon
        } else if find(&["frametime"])?.is_some() {
            // Without the first columns, the FrameTime of PresentMon still has its clock.
            if has_cpu_start {
                Layout::PresentMon
            } else {
                Layout::MangoHud
            }
        } else {
            let start: String = names.join(",").chars().take(60).collect();
            bail!("This is not a table of frames. Its header starts with '{start}'");
        };

        let mut clock = None;
        for (name, per_second) in CLOCKS {
            if let Some(column) = find(&[name])? {
                clock = Some(Clock {
                    column,
                    per_second,
                    is_cpu_start: name.starts_with("CPUStart"),
                    is_qpc: name.starts_with("CPUStartQPCTime"),
                    is_raw: false,
                });
                break;
            }
        }
        let interval = find(&[
            "MsBetweenPresents",
            "MsBetweenAppPresents",
            "FrameTime",
            "frametime_ms",
        ])?;
        let cpu_busy = find(&["MsCPUBusy", "CPUBusy"])?;
        // The clock tells whose FrameTime it is. Beside any other than the start of the CPU work it
        // is that of another program, which means the time since the frame before.
        let is_cpu_work = match clock {
            Some(clock) => clock.is_cpu_start,
            None => has_cpu_start || cpu_busy.is_some(),
        };
        let cpu_interval = if is_cpu_work && interval.is_none() {
            find(&["MsBetweenAppStart", "FrameTimeApp"])?
        } else {
            None
        };
        let intervals = match (interval, cpu_interval) {
            (Some(column), _)
                if !is_cpu_work || !names[column].eq_ignore_ascii_case("FrameTime") =>
            {
                Intervals::Presents(column)
            }
            (Some(column), _) | (None, Some(column)) => Intervals::FrameTime(column),
            (None, None) => {
                let wait = if is_cpu_work && cpu_busy.is_some() {
                    find(&["CPUWait", "MsCPUWait"])?
                } else {
                    None
                };
                wait.map(Intervals::CpuWait)
                    .context("The header has no present interval, such as MsBetweenPresents")?
            }
        };

        let process_id = find(&["ProcessID"])?;
        let swap_chain = find(&["SwapChainAddress"])?;
        let qpc = find(&["QPCTimeInMs"])?;

        // Only the first row of a Rust frame export has a notice. Readers
        // that trim trailing empty cells may remove it from all later rows.
        let notice = usize::from(
            names
                .last()
                .is_some_and(|name| name.eq_ignore_ascii_case("RawExportNotice")),
        );
        let mut timings = Vec::new();
        if matches!(
            layout,
            Layout::PresentMon | Layout::FrameView | Layout::Ocat
        ) {
            if let Intervals::FrameTime(column) = intervals
                && names[column].eq_ignore_ascii_case("FrameTime")
            {
                timings.push(TimingColumn {
                    column,
                    key: "frametime".to_owned(),
                    name: "CPU start interval",
                    kind: "Timing",
                });
            }
            for &(header, name, kind) in TIMINGS {
                if let Some(column) = find(&[header])? {
                    timings.push(TimingColumn {
                        column,
                        key: names[column].to_ascii_lowercase(),
                        name,
                        kind,
                    });
                }
            }
        }
        let mut parser = Self {
            layout,
            width: details.unwrap_or(names.len() - notice),
            clock,
            qpc,
            counter: find(&["QPCTime"])?,
            presented: None,
            application,
            process_id,
            swap_chain,
            runtime: find(&["PresentRuntime", "Runtime"])?,
            intervals,
            display: find(&["MsBetweenDisplayChange", "DisplayedTime"])?,
            gpu_busy: find(&["MsGPUBusy", "GPUBusy", "MsGPUActive"])?,
            cpu_busy,
            pc_latency: find(&["MsPCLatency"])?,
            timings,
            animation_error: find(&["MsAnimationError", "AnimationError"])?,
            in_present: find(&["MsInPresentAPI"])?,
            until_displayed: find(&["MsUntilDisplayed"])?,
            display_latency: find(&["DisplayLatency"])?,
            render_complete: find(&["MsUntilRenderComplete", "MsRenderPresentLatency"])?,
            dropped: find(&["Dropped", "AppMissed"])?,
            dropped_unknown: find(&[DROPPED_UNKNOWN])?,
            frame_type: find(&["FrameType"])?,
            present_mode: find(&["PresentMode"])?,
            sync_interval: find(&["SyncInterval"])?,
            tearing: find(&["AllowsTearing"])?,
            layer: find(&["LayerIndex"])?,
            present_id: find(&["PresentId"])?,
            names,
            day: OnceLock::new(),
        };
        parser.presented = parser.time_of_presents(&PRESENTED);
        Ok(parser)
    }

    /// The column with the time of the present, if every present interval lies between two of them.
    ///
    /// A run can mix several swap chains if the table does not tell them apart, and no interval
    /// lies between two of them. The raw frames that this app exports have a time by the same name,
    /// which can be the start of the CPU work as well.
    fn time_of_presents(&self, names: &[&str]) -> Option<usize> {
        let has_streams =
            self.application.is_some() && self.process_id.is_some() && self.swap_chain.is_some();
        let column = names.iter().find_map(|name| self.position(name));
        column.filter(|_| has_streams && self.has_presents() && self.qpc.is_none())
    }

    /// The same table with its times taken from one of the [`RAW_CLOCKS`]. `None` without one, or
    /// if there is a better clock.
    pub(super) fn with_raw_clock(&self) -> Option<Self> {
        if self.clock.is_some() {
            return None;
        }
        let (column, name, per_second) = RAW_CLOCKS
            .iter()
            .find_map(|&(name, per_second)| Some((self.position(name)?, name, per_second)))?;
        let clock = Clock {
            column,
            per_second,
            is_cpu_start: name.starts_with("CPUStart"),
            is_qpc: false,
            is_raw: true,
        };
        let ticks = (per_second == TICKS_PER_S).then_some(column);
        Some(Self {
            clock: Some(clock),
            presented: self.time_of_presents(&RAW_PRESENTED),
            counter: self.counter.or(ticks),
            ..self.clone()
        })
    }

    pub(super) fn layout(&self) -> Layout {
        self.layout
    }

    /// The columns of the header, without the spaces around them.
    pub(super) fn names(&self) -> &[String] {
        &self.names
    }

    /// The number of columns that every row has to have.
    pub(super) fn width(&self) -> usize {
        self.width
    }

    /// The name of the time column.
    pub(super) fn clock(&self) -> Option<&str> {
        self.clock.map(|clock| self.names[clock.column].as_str())
    }

    /// Whether the time column is one of the [`RAW_CLOCKS`].
    pub(super) fn has_raw_clock(&self) -> bool {
        self.clock.is_some_and(|clock| clock.is_raw)
    }

    /// Whether it has ticks, whose frequency the table does not say.
    pub(super) fn has_tick_clock(&self) -> bool {
        let clock = self.clock.filter(|clock| clock.is_raw);
        clock.is_some_and(|clock| clock.per_second == TICKS_PER_S)
    }

    /// The name of a time column that was not read, for a table without a better one.
    pub(super) fn unsupported_clock(&self) -> Option<&str> {
        let mut columns = UNSUPPORTED_CLOCKS
            .iter()
            .filter_map(|name| self.position(name));
        let column = columns.next().filter(|_| self.clock.is_none())?;
        Some(&self.names[column])
    }

    /// Whether the table has the intervals between presents. Otherwise it has the times of the CPU
    /// work, from which they can follow.
    pub(super) fn has_presents(&self) -> bool {
        matches!(self.intervals, Intervals::Presents(_))
    }

    /// When the CPU work on the frame started, as it is written. Only for a table without present
    /// intervals.
    pub(super) fn cpu_start<'row>(&self, row: &'row StringRecord) -> Option<&'row str> {
        let clock = self.clock.filter(|_| !self.has_presents())?;
        cell(row, clock.column)
    }

    /// When the frame was presented, as it is written, or in seconds beside a raw clock. NaN if the
    /// row does not say it, which a live capture passes over as well. `None` if the table never
    /// says it.
    pub(super) fn presented(&self, row: &StringRecord) -> Option<f64> {
        let column = self.presented?;
        let clock = self.clock.filter(|clock| clock.is_raw);
        let per_second = clock.map_or(1.0, |clock| clock.per_second);
        let time = cell(row, column).and_then(|text| match text.parse::<f64>() {
            Ok(ticks) => Some(ticks / per_second),
            Err(_) => self.date_s(text),
        });
        Some(time.filter(|time| time.is_finite()).unwrap_or(f64::NAN))
    }

    /// A raw timestamp for comparing displays when the clock cannot time the recording.
    /// Prefer the present itself to the start of the CPU work, which several presents may share.
    pub(super) fn display_stamp(&self, row: &StringRecord) -> Option<f64> {
        let clock = self.clock.filter(|clock| clock.is_raw)?;
        self.presented(row)
            .or_else(|| self.time_s(row, clock).ok())
            .filter(|time| time.is_finite())
    }

    /// Whether the column says how long the CPU took for a frame, in a table without present
    /// intervals.
    pub(super) fn is_cpu_frame(&self, column: usize) -> bool {
        match self.intervals {
            Intervals::Presents(_) => false,
            Intervals::FrameTime(own) | Intervals::CpuWait(own) => own == column,
        }
    }

    /// The columns that say together when a frame was presented, in a table without present
    /// intervals.
    pub(super) fn present_time(&self) -> Option<String> {
        let clock = self.clock().filter(|_| !self.has_presents())?;
        let busy = &self.names[self.cpu_busy?];
        Some(format!("{clock} + {busy}"))
    }

    /// A warning for a table without present intervals, whether they are `known` in the end or not.
    pub(super) fn interval_note(&self, known: bool) -> Option<String> {
        let (frame, meaning) = match self.intervals {
            Intervals::Presents(_) => return None,
            Intervals::FrameTime(column) => (
                &self.names[column],
                format!(
                    " {} is the time between two starts of the CPU work.",
                    self.names[column]
                ),
            ),
            Intervals::CpuWait(column) => (&self.names[column], String::new()),
        };
        let note = match self.present_time().filter(|_| known) {
            Some(present) => format!(
                "The table has no present intervals. They were worked out from {present} and \
                 {frame} and are approximate."
            ),
            None => "The table has no present intervals, and its rows do not tell them.".to_owned(),
        };
        Some(note + &meaning)
    }

    /// The column with the performance counter in milliseconds.
    pub(super) fn qpc(&self) -> Option<usize> {
        let clock = self.clock.filter(|clock| clock.is_qpc);
        clock.map(|clock| clock.column).or(self.qpc)
    }

    /// The column `QPCTime`, whose unit the table does not say, if there is no better one.
    pub(super) fn counter(&self) -> Option<usize> {
        self.counter.filter(|_| self.qpc().is_none())
    }

    pub(super) fn position(&self, name: &str) -> Option<usize> {
        self.names
            .iter()
            .position(|column| column.eq_ignore_ascii_case(name))
    }

    /// The fields of the model that the table has, each with its column.
    pub(super) fn sources(&self) -> Vec<(&'static str, usize)> {
        let present = match self.intervals {
            Intervals::Presents(column) => Some(column),
            Intervals::FrameTime(_) | Intervals::CpuWait(_) => None,
        };
        [
            ("application", self.application),
            ("pid", self.process_id),
            ("swap_chain", self.swap_chain),
            ("runtime", self.runtime),
            ("time_s", self.clock.map(|clock| clock.column)),
            ("present_ms", present),
            ("display_ms", self.display),
            ("gpu_busy_ms", self.gpu_busy),
            ("cpu_busy_ms", self.cpu_busy),
            ("latency_ms", self.pc_latency),
            ("animation_ms", self.animation_error),
            ("in_present_ms", self.in_present),
            ("until_displayed_ms", self.until_displayed),
            ("render_complete_ms", self.render_complete),
            ("dropped", self.dropped),
            ("frame_type", self.frame_type),
            ("present_mode", self.present_mode),
            ("sync_interval", self.sync_interval),
            ("tearing", self.tearing),
            ("layer", self.layer),
        ]
        .into_iter()
        .filter_map(|(field, column)| column.map(|column| (field, column)))
        .collect()
    }

    /// A CPU-to-display measurement needs the CPU work subtracted to
    /// describe a present-to-display interval. Preserve both source names.
    pub(super) fn derived_display_time(&self) -> Option<String> {
        if self.until_displayed.is_some() {
            return None;
        }
        let latency = &self.names[self.display_latency?];
        let busy = &self.names[self.cpu_busy?];
        Some(format!("{latency} - {busy}"))
    }

    /// The row with the name of the application in one piece. PresentMon writes it first and does
    /// not quote it, so a comma in it moves all other columns.
    ///
    /// The process and the swap chain show how far. The number of cells does not: a spreadsheet
    /// adds empty ones behind the last column. A row that has both in their place was not moved, so
    /// what else is wrong with it stays an error, as with two rows on one line.
    pub(super) fn aligned<'row>(&self, row: &'row StringRecord) -> Cow<'row, StringRecord> {
        let surplus = row.len().saturating_sub(self.names.len());
        if surplus == 0 || self.application != Some(0) {
            return Cow::Borrowed(row);
        }
        let is_moved_by = |commas: &usize| {
            let moved = |column: Option<usize>| {
                let text = column.and_then(|column| row.get(column + commas));
                text.unwrap_or_default().trim()
            };
            moved(self.process_id).parse::<u32>().is_ok()
                && moved(self.swap_chain).starts_with("0x")
        };
        let commas = (0..=surplus).find(is_moved_by).unwrap_or_default();
        if commas == 0 {
            return Cow::Borrowed(row);
        }
        let name = row.iter().take(commas + 1).collect::<Vec<_>>().join(",");
        let others = row.iter().skip(commas + 1);
        Cow::Owned(iter::once(name.as_str()).chain(others).collect())
    }

    pub(super) fn decode(&self, row: &StringRecord) -> Result<Row> {
        ensure!(
            row.len() >= self.width,
            "the row has {} of {} columns",
            row.len(),
            self.names.len()
        );
        ensure!(
            row.iter()
                .skip(self.names.len())
                .all(|text| text.trim().is_empty()),
            "the row has {} columns and the header {}",
            row.len(),
            self.names.len()
        );

        let mut negative = false;
        let mut duration = |column: Option<usize>| -> Result<Option<f64>> {
            let ms = self.number(row, column)?;
            negative |= ms.is_some_and(|ms| ms < 0.0);
            Ok(ms.filter(|ms| *ms >= 0.0))
        };
        let display_ms = duration(self.display)?;
        let gpu_busy_ms = duration(self.gpu_busy)?;
        let cpu_busy_ms = duration(self.cpu_busy)?;
        let (present_ms, cpu_frame_ms) = match self.intervals {
            Intervals::Presents(column) => (duration(Some(column))?, None),
            Intervals::FrameTime(column) => (None, duration(Some(column))?),
            Intervals::CpuWait(column) => {
                let parts = cpu_busy_ms.zip(duration(Some(column))?);
                (None, parts.map(|(busy_ms, wait_ms)| busy_ms + wait_ms))
            }
        };
        let in_present_ms = duration(self.in_present)?;
        let latency_ms = duration(self.pc_latency)?;

        // None of these takes no time at all. With a 0 a table says that it does not know, for
        // example because the swap chain has no earlier present or the game no latency markers.
        let known = |ms: Option<f64>| ms.filter(|ms| *ms != 0.0);
        let mut frame = Frame {
            present_ms: known(present_ms),
            latency_ms: known(latency_ms),
            until_displayed_ms: known(self.until_displayed_ms(row, cpu_busy_ms)?),
            render_complete_ms: known(self.number(row, self.render_complete)?),
            display_ms,
            gpu_busy_ms,
            cpu_busy_ms,
            in_present_ms,
            animation_ms: self.number(row, self.animation_error)?,
            dropped: self.dropped_flag(row)?,
            frame_type: text(row, self.frame_type),
            present_mode: text(row, self.present_mode),
            qpc_ms: self.number(row, self.qpc())?,
            sync_interval: self.integer(row, self.sync_interval)?,
            tearing: self.flag(row, self.tearing)?,
            layer: self.display_layer(row)?,
            ..Frame::default()
        };
        if let Some(clock) = self.clock {
            frame.time_s = self.time_s(row, clock)?;
        }
        // A frame that never reached the screen has a 0 as well. For one that did, it is a
        // measurement: the frame came on screen together with the one before.
        if frame.dropped == Some(true) {
            frame.display_ms = known(frame.display_ms);
        }

        let pid: u32 = match self.process_id {
            Some(column) => self
                .integer(row, self.process_id)?
                .with_context(|| format!("{} is missing", self.names[column]))?,
            None => 0,
        };
        // Also a name such as "NA" is a name.
        let label = |column: Option<usize>| {
            let text = column.and_then(|column| row.get(column));
            text.unwrap_or_default().trim().to_owned()
        };
        Ok(Row {
            id: StreamId {
                application: label(self.application),
                pid,
                swap_chain: label(self.swap_chain),
            },
            runtime: text(row, self.runtime).unwrap_or_default(),
            frame,
            counter: self.number(row, self.counter())?,
            cpu_frame_ms,
            is_not_later: present_ms == Some(0.0),
            negative,
        })
    }

    /// The time of a frame in seconds.
    fn time_s(&self, row: &StringRecord, clock: Clock) -> Result<f64> {
        let name = &self.names[clock.column];
        let text = cell(row, clock.column).with_context(|| format!("{name} is missing"))?;
        let time_s = match text.parse::<f64>() {
            Ok(ticks) => ticks / clock.per_second,
            Err(_) => self
                .date_s(text)
                .with_context(|| format!("{name} is '{text}', not a number"))?,
        };
        ensure!(
            time_s.abs() < END_OF_TIME_S,
            "{name} is '{text}', not a time"
        );
        Ok(time_s)
    }

    /// The seconds from the midnight before the first date in the table until this one. PresentMon 1
    /// writes dates into `TimeInSeconds`, with single digits for the month, the day and the hour.
    fn date_s(&self, text: &str) -> Option<f64> {
        let date = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f").ok()?;
        let day = self.day.get_or_init(|| date.date());
        let elapsed = date.signed_duration_since(day.and_time(NaiveTime::MIN));
        Some(elapsed.num_nanoseconds()? as f64 / 1e9)
    }

    /// The time from the present call to the screen.
    ///
    /// PresentMon 2.0 to 2.3 has the time from the start of the CPU work instead, which is
    /// `CPUBusy` before the present call. A row without it, where the table has a 0, does not say
    /// when the frame was presented.
    fn until_displayed_ms(
        &self,
        row: &StringRecord,
        cpu_busy_ms: Option<f64>,
    ) -> Result<Option<f64>> {
        if self.until_displayed.is_some() {
            return self.number(row, self.until_displayed);
        }
        let latency_ms = self
            .number(row, self.display_latency)?
            .filter(|ms| *ms > 0.0);
        Ok(latency_ms
            .zip(cpu_busy_ms.filter(|ms| *ms > 0.0))
            .map(|(latency_ms, busy_ms)| latency_ms - busy_ms)
            .filter(|ms| *ms > 0.0))
    }

    /// Whether the frame was dropped. [`DROPPED_UNKNOWN`] only takes back a 0. A 1 stays what it is
    /// to every other reader of the table.
    fn dropped_flag(&self, row: &StringRecord) -> Result<Option<bool>> {
        let is_unknown = self.flag(row, self.dropped_unknown)? == Some(true);
        let dropped = self.flag(row, self.dropped)?;
        Ok(dropped.filter(|dropped| *dropped || !is_unknown))
    }

    /// The display layer. PresentMon fills it in together with a present ID and has 0 in both for a
    /// frame whose layer it does not know.
    fn display_layer(&self, row: &StringRecord) -> Result<Option<i32>> {
        let known = match self.present_id {
            Some(_) => self
                .integer::<u64>(row, self.present_id)?
                .is_some_and(|id| id != 0),
            None => true,
        };
        if known {
            self.integer(row, self.layer)
        } else {
            Ok(None)
        }
    }

    pub(super) fn number(&self, row: &StringRecord, column: Option<usize>) -> Result<Option<f64>> {
        let number: Option<f64> = self.value(row, column, "a number")?;
        if let (Some(column), Some(number)) = (column, number) {
            ensure!(number.is_finite(), "{} is not finite", self.names[column]);
        }
        Ok(number)
    }

    fn integer<T: FromStr>(&self, row: &StringRecord, column: Option<usize>) -> Result<Option<T>> {
        self.value(row, column, "a whole number in range")
    }

    fn flag(&self, row: &StringRecord, column: Option<usize>) -> Result<Option<bool>> {
        let flag: Option<i64> = self.integer(row, column)?;
        Ok(flag.map(|flag| flag != 0))
    }

    /// None if the table does not have the column or the row nothing in it.
    fn value<T: FromStr>(
        &self,
        row: &StringRecord,
        column: Option<usize>,
        expected: &str,
    ) -> Result<Option<T>> {
        let Some(column) = column else {
            return Ok(None);
        };
        let Some(text) = cell(row, column) else {
            return Ok(None);
        };
        match text.parse() {
            Ok(value) => Ok(Some(value)),
            Err(_) => bail!("{} is '{text}', not {expected}", self.names[column]),
        }
    }
}

/// The content of a cell. None for the ways in which the recorders write that there is none.
pub(super) fn cell(row: &StringRecord, column: usize) -> Option<&str> {
    let text = row.get(column)?.trim();
    // The last one is how Windows prints the result of 0 / 0.
    let missing = ["", "NA", "N/A", "-", "NaN", "-nan(ind)"];
    let is_missing = missing.iter().any(|none| text.eq_ignore_ascii_case(none));
    (!is_missing).then_some(text)
}

fn text(row: &StringRecord, column: Option<usize>) -> Option<String> {
    column
        .and_then(|column| cell(row, column))
        .map(str::to_owned)
}

pub(super) fn is_detail(name: &str) -> bool {
    DETAILS
        .iter()
        .any(|detail| detail.eq_ignore_ascii_case(name))
}
