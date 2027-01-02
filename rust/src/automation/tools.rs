//! The tools: what a client may ask about the loaded captures.
//!
//! Arguments are numbers and words from fixed lists, so no call can name a file. Every table ends
//! at a number of rows. Results repeat no text of a capture but sensor names that
//! [`labels`](super::labels) allows; new fields have to keep to that.

use super::labels::{self, KINDS, UNITS, listed};
use crate::model::{Metrics, Run, SensorTrack, Session, Timing, Window};
use crate::{analysis, edit, sensors};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::ops::Range;

mod events;
mod reports;

/// Rows of frame times. The default is what a model reads without trouble.
const FRAME_ROWS: Limit = Limit {
    default: 200,
    most: 2000,
};

/// Rows of the other tables. Calls with an offset return the rest.
const PAGE_ROWS: Limit = Limit {
    default: 100,
    most: 500,
};

const MAX_COMPARED: usize = 16;

type Arguments = Map<String, Value>;

/// A tool as clients see it, and the function that answers it.
pub struct Tool {
    pub name: &'static str,
    title: &'static str,
    description: &'static str,
    /// The arguments as the properties of a JSON Schema object. Others are refused.
    properties: fn() -> Value,
    required: &'static [&'static str],
    answer: fn(&[Session], &Arguments) -> Result<Value, String>,
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "rustcapx_list_sessions",
        title: "List the loaded captures",
        description: "Lists the runs of all loaded captures. A row holds the numbers of the \
            session and the run, which the other tools take, the count of frames, the times of \
            the first and the last frame in seconds, the count of sensors, how many problems \
            the import of the file reported, and whether the run is synthetic: an example or a \
            simulation instead of a measurement. Ranges in other tools refer to the same times. \
            Pass next_offset as offset to get the rows that follow; it is null at the end.",
        properties: || page_properties(json!({})),
        required: &[],
        answer: list_sessions,
    },
    Tool {
        name: "rustcapx_analyze_run",
        title: "Analyze a run",
        description: "Frame rate and frame time statistics of a run or a part of it. valid and \
            missing count the frames with and without a usable time. avg_fps, p1_fps and p01_fps \
            are the average, the 1% and the 0.1% percentile of the frame rate; low1_fps and \
            low01_fps are the averages of the slowest 1% and 0.1% of the frames. mean_ms, p99_ms, \
            p999_ms, min_ms, max_ms and stddev_ms describe the frame times. stutter_count is the \
            number of frames far above the moving average up to and including them, stutter_ms \
            the time they took and stutter_pct its share of the whole time.",
        properties: || run_properties(json!({ "timing": timing_property() })),
        required: &["session"],
        answer: analyze_run,
    },
    Tool {
        name: "rustcapx_frame_samples",
        title: "Read frame times",
        description: "The frame times of a run or a part of it in the order of time. If all \
            frames fit into max_rows, a row is one frame. Otherwise a row sums up frames_per_row \
            frames in succession: the time of the first, their count, and their shortest, mean \
            and longest frame time. So a single slow frame always shows in max_ms; call again \
            with a shorter range around it to see each frame.",
        properties: || {
            run_properties(json!({
                "timing": timing_property(),
                "max_rows": FRAME_ROWS.property(),
            }))
        },
        required: &["session"],
        answer: frame_samples,
    },
    Tool {
        name: "rustcapx_compare_runs",
        title: "Compare runs",
        description: "The statistics of rustcapx_analyze_run for several runs and the same range. \
            The first run is the baseline, and change_pct is how far each statistic of another \
            run lies above or below it in percent, or null where that says nothing: if the \
            baseline is 0, and for stutter_ms, which adds up over the length of a run. \
            same_application, same_cpu and same_gpu tell whether the runs agree on these, or null \
            if a capture does not say. Runs of different applications are not comparable, nor are \
            runs measured by different timings. The timing application can lead to that, since it \
            falls back to present for captures that do not tell generated frames apart. Then \
            same_timing is false, and the whole change_pct is null for each run with another \
            timing than the baseline. Compare such runs by present or display.",
        properties: comparison_properties,
        required: &["runs"],
        answer: compare_runs,
    },
    Tool {
        name: "rustcapx_sensor_summary",
        title: "Summarize the sensors",
        description: "What the sensors read during a run or a part of it. Readings from before \
            the first frame and after the last one only count if a range reaches there. A row \
            holds the number of the sensor in its run, its name, kind and unit, the counts of \
            valid and missing samples, the lowest reading, the average over time, the reading not \
            exceeded for 95% of the time and the highest one. coverage is the part of that time for \
            which readings hold, from 0 to 1, and longest_gap_s the longest time without one in \
            seconds: a sensor can stop early although none of its samples is missing. A name, kind \
            or unit is null if the capture has none or if it holds more than common hardware terms, \
            which could identify the PC. Pass next_offset as offset to get the rows that follow; it \
            is null at the end.",
        properties: || {
            let kinds: Vec<&str> = KINDS.split_whitespace().collect();
            page_properties(run_properties(json!({
                "kind": {
                    "type": "string",
                    "enum": kinds,
                    "description": "Only sensors of this kind",
                },
            })))
        },
        required: &["session"],
        answer: sensor_summary,
    },
    Tool {
        name: "rustcapx_stutters",
        title: "Locate stutters",
        description: "Lists intervals longer than factor times their moving baseline in the selected \
            range. The default matches rustcapx_analyze_run. Each row gives the frame timestamp, \
            duration and moving limit. Use display timing for generated frames. Totals cover all \
            matches. Pass next_offset as offset for the next page.",
        properties: || {
            page_properties(run_properties(json!({
                "timing": timing_property(),
                "factor": events::FACTOR.property("Multiplier of the moving frame time baseline"),
            })))
        },
        required: &["session"],
        answer: events::stutters,
    },
    Tool {
        name: "rustcapx_freezes",
        title: "Locate possible freezes",
        description: "Lists individual frame intervals at least threshold_ms long, in recorded \
            order. A long interval is evidence of a pause in this timing channel. Missing \
            samples alone never count as freezes. Pass next_offset as offset for the next page.",
        properties: || {
            page_properties(run_properties(json!({
                "timing": timing_property(),
                "threshold_ms": events::FREEZE.property("Minimum frame duration in milliseconds"),
            })))
        },
        required: &["session"],
        answer: events::freezes,
    },
    Tool {
        name: "rustcapx_low_fps_windows",
        title: "Find stretches below a target frame rate",
        description: "Groups consecutive intervals slower than target_fps with a one-microsecond \
            tolerance. Missing present or application intervals break a stretch. Each row gives \
            the first and last frame timestamps, frame count, summed duration, average FPS and \
            longest frame. Set min_duration_ms to exclude short dips. Pass next_offset as offset \
            for the next page.",
        properties: || {
            page_properties(run_properties(json!({
                "timing": timing_property(),
                "target_fps": target_property(),
                "min_duration_ms": events::DURATION.property("Minimum total duration in milliseconds"),
            })))
        },
        required: &["session"],
        answer: events::low_fps_windows,
    },
    Tool {
        name: "rustcapx_run_consistency",
        title: "Measure frame pacing against a target",
        description: "Measures spacing within one run. Reports frame and time shares over the \
            target period and 10% above it, excess time, longest late stretches, changes between \
            adjacent intervals and counts by step size. The smooth, slow and stutter classes use \
            their own fixed defaults, independent of target_fps.",
        properties: || {
            run_properties(json!({
                "timing": timing_property(),
                "target_fps": target_property(),
            }))
        },
        required: &["session"],
        answer: reports::run_consistency,
    },
    Tool {
        name: "rustcapx_regressions",
        title: "Check for regressions against a baseline",
        description: "Compares each later run with the first. Flags drops in average, P1 and 1% \
            low FPS and increases in P99 and P99.9 frame times of at least threshold_pct. A null \
            regressions list means the timing, known applications or synthetic status differ. \
            Check unknown applications, hardware and sample warnings before drawing conclusions. \
            This threshold check does not establish statistical significance.",
        properties: || {
            let mut properties = comparison_properties();
            properties["threshold_pct"] = REGRESSION.property("Minimum adverse change in percent");
            properties
        },
        required: &["runs"],
        answer: regressions,
    },
    Tool {
        name: "rustcapx_sensor_timeline",
        title: "Read a sensor timeline",
        description: "Reads one sensor by number from rustcapx_sensor_summary. Rows are timestamps \
            and recorded values in time order. Missing readings stay null. The default span \
            matches the summary. Pass next_offset as offset for the next page.",
        properties: || {
            page_properties(run_properties(json!({
                "sensor": { "type": "integer", "minimum": 1, "description": "Sensor number from 1" },
            })))
        },
        required: &["session", "sensor"],
        answer: reports::sensor_timeline,
    },
    Tool {
        name: "rustcapx_frame_delivery",
        title: "Compare present and display cadence",
        description: "Compares measured present and display intervals and their changes. Reports \
            coverage, recorded frame origins and drop status separately. Missing display timing \
            alone cannot establish a drop. Bursts alone cannot identify generated frames.",
        properties: || run_properties(json!({})),
        required: &["session"],
        answer: reports::frame_delivery,
    },
    Tool {
        name: "rustcapx_latency_coverage",
        title: "Check recorded PC latency coverage",
        description: "Counts positive finite PC latency measurements and reports their mean only \
            at 40% coverage or more. These measurements exclude mouse and monitor delay. Times \
            until display and render completion are counted separately and never substituted.",
        properties: || run_properties(json!({})),
        required: &["session"],
        answer: reports::latency_coverage,
    },
    Tool {
        name: "rustcapx_diagnostics",
        title: "Inspect capture quality and frame budgets",
        description: "Checks timestamp order, duplicates, gaps, coverage, target budgets and CPU \
            and GPU busy time. Includes the ten longest present intervals with nearby evidence \
            from the same row. Their index is zero-based in the full run. Import warnings are \
            counted without repeating their text.",
        properties: || run_properties(json!({ "target_fps": target_property() })),
        required: &["session"],
        answer: reports::diagnostics,
    },
    Tool {
        name: "rustcapx_insights",
        title: "Explain pacing, workload and sensor evidence",
        description: "Checks one run for pacing problems, possible CPU or GPU limits and sensor \
            correlations. Read caveats before interpreting the findings. Compare rows with \
            total_rows to see whether only the beginning was analyzed. A correlation's track_index \
            counts from zero. Add one to use it as sensor in rustcapx_sensor_timeline.",
        properties: run_number_properties,
        required: &["session"],
        answer: reports::insights,
    },
];

/// The tool that a call names, if there is one.
///
/// Old clients can still call the read-only tools they knew by name. Keep aliases explicit:
/// discovery, future tools and optional access grants use only the current names.
pub fn named(name: &str) -> Option<&'static Tool> {
    let name = match name {
        "cfx_list_sessions" | "rustcap_list_sessions" => "rustcapx_list_sessions",
        "cfx_analyze_run" | "rustcap_analyze_run" => "rustcapx_analyze_run",
        "cfx_frame_samples" | "rustcap_frame_samples" => "rustcapx_frame_samples",
        "cfx_compare_runs" | "rustcap_compare_runs" => "rustcapx_compare_runs",
        "cfx_sensor_summary" | "rustcap_sensor_summary" => "rustcapx_sensor_summary",
        "rustcap_stutters" => "rustcapx_stutters",
        "rustcap_freezes" => "rustcapx_freezes",
        "rustcap_low_fps_windows" => "rustcapx_low_fps_windows",
        "rustcap_run_consistency" => "rustcapx_run_consistency",
        "rustcap_regressions" => "rustcapx_regressions",
        "rustcap_sensor_timeline" => "rustcapx_sensor_timeline",
        "rustcap_frame_delivery" => "rustcapx_frame_delivery",
        "rustcap_latency_coverage" => "rustcapx_latency_coverage",
        "rustcap_diagnostics" => "rustcapx_diagnostics",
        "rustcap_insights" => "rustcapx_insights",
        name => name,
    };
    TOOLS.iter().find(|tool| tool.name == name)
}

impl Tool {
    /// The entry of the tool list.
    pub fn definition(&self) -> Value {
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": {
                "type": "object",
                "properties": (self.properties)(),
                "required": self.required,
                "additionalProperties": false,
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false,
            },
        })
    }

    /// The result of a call, or a sentence about what is wrong with it.
    pub fn call(&self, sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
        let properties = (self.properties)();
        if let Some(unknown) = arguments
            .keys()
            .find(|name| properties.get(name.as_str()).is_none())
        {
            let known: Vec<&str> = properties
                .as_object()
                .into_iter()
                .flat_map(|properties| properties.keys())
                .map(String::as_str)
                .collect();
            return Err(format!(
                "{} takes {}, but not {unknown}",
                self.name,
                known.join(", ")
            ));
        }
        (self.answer)(sessions, arguments)
    }
}

/// How many rows a table has unless the client says otherwise, and the most it can ask for.
struct Limit {
    default: usize,
    most: usize,
}

impl Limit {
    fn property(&self) -> Value {
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": self.most,
            "default": self.default,
            "description": "The most rows to return",
        })
    }

    fn of(&self, arguments: &Arguments) -> Result<usize, String> {
        let rows = argument::<usize>(arguments, "max_rows")?.unwrap_or(self.default);
        if (1..=self.most).contains(&rows) {
            Ok(rows)
        } else {
            Err(format!("max_rows must be from 1 to {}", self.most))
        }
    }
}

fn run_number_properties() -> Value {
    json!({
        "session": {
            "type": "integer",
            "minimum": 1,
            "description": "Number of the session, counted from 1",
        },
        "run": {
            "type": "integer",
            "minimum": 1,
            "default": 1,
            "description": "Number of the run within its session, counted from 1",
        },
    })
}

fn comparison_properties() -> Value {
    json!({
        "runs": {
            "type": "array",
            "minItems": 2,
            "maxItems": MAX_COMPARED,
            "items": {
                "type": "object",
                "properties": run_number_properties(),
                "required": ["session"],
                "additionalProperties": false,
            },
            "description": "The runs to compare, the baseline first",
        },
        "timing": timing_property(),
        "start_s": start_property(),
        "end_s": end_property(),
    })
}

/// The advertised bounds and the ones enforced on calls must agree.
struct Number {
    min: f64,
    max: f64,
    default: f64,
}

impl Number {
    fn property(&self, description: &str) -> Value {
        json!({
            "type": "number",
            "minimum": self.min,
            "maximum": self.max,
            "default": self.default,
            "description": description,
        })
    }

    fn of(&self, arguments: &Arguments, name: &str) -> Result<f64, String> {
        let value = argument::<f64>(arguments, name)?.unwrap_or(self.default);
        if (self.min..=self.max).contains(&value) {
            Ok(value)
        } else {
            Err(format!("{name} must be from {} to {}", self.min, self.max))
        }
    }
}

const TARGET: Number = Number {
    min: 1.,
    max: 1000.,
    default: 60.,
};
const REGRESSION: Number = Number {
    min: 0.01,
    max: 100.,
    default: 5.,
};

fn target_property() -> Value {
    TARGET.property("Reference frame rate in frames per second")
}

/// Adds the choice of a run and a part of it to the properties of a tool.
fn run_properties(mut properties: Value) -> Value {
    let numbers = run_number_properties();
    properties["session"] = numbers["session"].clone();
    properties["run"] = numbers["run"].clone();
    properties["start_s"] = start_property();
    properties["end_s"] = end_property();
    properties
}

/// Adds the choice of a page to the properties of a tool.
fn page_properties(mut properties: Value) -> Value {
    properties["offset"] = json!({
        "type": "integer",
        "minimum": 0,
        "default": 0,
        "description": "How many rows to skip",
    });
    properties["max_rows"] = PAGE_ROWS.property();
    properties
}

fn start_property() -> Value {
    json!({
        "type": "number",
        "description": "Start of the part in seconds, the first frame of the run if left out",
    })
}

fn end_property() -> Value {
    json!({
        "type": "number",
        "description": "End of the part in seconds, the last frame of the run if left out",
    })
}

fn timing_property() -> Value {
    json!({
        "type": "string",
        "enum": [Timing::Present, Timing::Display, Timing::Application],
        "default": Timing::default(),
        "description": "What counts as frame time: the time between the presents of the frames, \
            between the frames on the display, or between the frames the application rendered \
            itself. Use display if frames were generated, since their presents come in bursts \
            that look like stutters. A capture that does not tell generated frames apart is \
            measured by present instead of application; the timing in the answer says so.",
    })
}

/// An argument, or `None` if it was left out. Models also write null for that.
fn argument<T: DeserializeOwned>(arguments: &Arguments, name: &str) -> Result<Option<T>, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|error| format!("The argument {name} is wrong: {error}")),
    }
}

fn required<T: DeserializeOwned>(arguments: &Arguments, name: &str) -> Result<T, String> {
    argument(arguments, name)?.ok_or_else(|| format!("The argument {name} is missing"))
}

/// Names a run as people count, and as the desktop and the command line do: from 1.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunNumber {
    session: usize,
    #[serde(default = "first")]
    run: usize,
}

fn first() -> usize {
    1
}

/// The run a call asks about and the part of it, `None` for all of it.
struct Selection<'a> {
    number: RunNumber,
    session: &'a Session,
    run: &'a Run,
    /// The part in the times that replies give.
    range: Option<Window>,
    /// The recorded times that belong to it.
    window: Option<Window>,
}

impl<'a> Selection<'a> {
    fn of(sessions: &'a [Session], arguments: &Arguments) -> Result<Self, String> {
        let number = RunNumber {
            session: required(arguments, "session")?,
            run: argument::<usize>(arguments, "run")?.unwrap_or_else(first),
        };
        Self::new(sessions, number, arguments)
    }

    fn new(
        sessions: &'a [Session],
        number: RunNumber,
        arguments: &Arguments,
    ) -> Result<Self, String> {
        let session = numbered(sessions, number.session).ok_or_else(|| {
            format!(
                "There is no session {}, they are numbered from 1 to {}",
                number.session,
                sessions.len()
            )
        })?;
        let run = numbered(&session.runs, number.run).ok_or_else(|| {
            format!(
                "Session {} has no run {}, they are numbered from 1 to {}",
                number.session,
                number.run,
                session.runs.len()
            )
        })?;
        let range = range(run, arguments)?;
        Ok(Self {
            number,
            session,
            run,
            range,
            window: range.map(recorded),
        })
    }

    /// The start of every answer: what it is about.
    fn describe(&self) -> Value {
        json!({
            "session": self.number.session,
            "run": self.number.run,
            "synthetic": self.run.is_synthetic(),
            "range": self.range,
        })
    }

    /// The timing this run is measured by. Without labels on its generated frames the analysis
    /// takes the presents for the application's frames, which an answer must not hide.
    fn timing(&self, arguments: &Arguments) -> Result<Timing, String> {
        let timing = argument::<Timing>(arguments, "timing")?.unwrap_or_default();
        Ok(analysis::effective_timing(self.run, timing))
    }

    fn describe_timing(&self, timing: Timing) -> Value {
        let mut answer = self.describe();
        answer["timing"] = json!(timing);
        let pattern = analysis::presentation_pattern(self.run, self.window);
        if pattern.caution() {
            answer["presentation_pattern"] = json!(pattern);
        }
        answer
    }

    /// The answer with the statistics of the run by a timing, and the metrics behind them.
    fn analyze(&self, timing: Timing) -> Result<(Value, Metrics), String> {
        let metrics = analysis::analyze(self.run, timing, self.window)
            .ok_or_else(|| self.unmeasured(timing))?;
        let mut answer = self.describe_timing(timing);
        answer["statistics"] = statistics(&metrics);
        Ok((answer, metrics))
    }

    /// The processor or the graphics card of this run, as `name` "cpu" or "gpu" asks, and empty if
    /// the capture does not tell. A combined capture names those of all its sources in one text, by
    /// which all its runs would agree. So the source of the run decides, which can itself be one.
    fn device(&self, name: &str, of_session: &'a str) -> &'a str {
        let count = |source: &Value, name: &str| source[name].as_u64().unwrap_or(0);
        let mut device = of_session;
        let mut run = self.number.run as u64 - 1;
        let mut sources = self.session.metadata.get(edit::SOURCES);
        while let Some(rows) = sources.and_then(Value::as_array) {
            let source = rows.iter().find_map(|source| {
                let within = run.checked_sub(count(source, "first_run"))?;
                (within < count(source, "run_count")).then_some((source, within))
            });
            let Some((source, within)) = source else {
                break;
            };
            device = source[name].as_str().unwrap_or(device);
            run = count(source, "source_first_run").saturating_add(within);
            sources = source["metadata"].get(edit::SOURCES);
        }
        // A legacy writer can drop the source map. Its remaining aggregate
        // device name does not identify the individual run's device.
        if device.contains(" / ") { "" } else { device }
    }

    fn unmeasured(&self, timing: Timing) -> String {
        format!(
            "Session {} run {} has no {} times in this range",
            self.number.session,
            self.number.run,
            json!(timing)
        )
    }
}

fn numbered<T>(items: &[T], number: usize) -> Option<&T> {
    items.get(number.checked_sub(1)?)
}

/// The part of a run that `start_s` and `end_s` select. An end left out is that of the run as
/// rustcapx_list_sessions gives it. A sensor log can go on before the frames and after them, and
/// that only counts if a call names a time there.
fn range(run: &Run, arguments: &Arguments) -> Result<Option<Window>, String> {
    let start_s = argument::<f64>(arguments, "start_s")?;
    let end_s = argument::<f64>(arguments, "end_s")?;
    if start_s.is_none() && end_s.is_none() {
        return Ok(None);
    }
    let samples = run.sensors.iter().flat_map(|track| &track.samples);
    // Without frames there is nothing but the log.
    let (first, last) = extent(run.frames.iter().map(|frame| frame.time_s))
        .or_else(|| extent(samples.map(|sample| sample.time_s)))
        .map_or((0.0, 0.0), |(first, last)| (tenths(first), tenths(last)));
    let range = Window {
        start_s: start_s.unwrap_or(first),
        end_s: end_s.unwrap_or(last),
    };
    if range.start_s > range.end_s {
        return Err(format!(
            "The range from {} to {} s is empty, the run lasts from {first} to {last} s",
            range.start_s, range.end_s
        ));
    }
    Ok(Some(range))
}

/// The recorded times that belong to a range. A client takes its bounds from replies, which round
/// every time. So the frame behind a bound can lie half a step before or after it. The thousandth
/// of a millisecond on top makes up for the rounding of the numbers themselves.
fn recorded(range: Window) -> Window {
    const HALF_A_STEP_S: f64 = 0.000_051;
    Window {
        start_s: range.start_s - HALF_A_STEP_S,
        end_s: range.end_s + HALF_A_STEP_S,
    }
}

/// The first and the last of some times.
fn extent(times: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    times
        .filter(|time| time.is_finite())
        .map(|time| (time, time))
        .reduce(|(first, last), (time, _)| (first.min(time), last.max(time)))
}

/// The time in which a run has frames, `None` if that is no time at all.
fn frame_span(run: &Run) -> Option<Window> {
    let (start_s, end_s) = extent(run.frames.iter().map(|frame| frame.time_s))?;
    (end_s > start_s).then_some(Window { start_s, end_s })
}

/// The rows of a table that a call asks for, and the offset of those that follow.
fn page(arguments: &Arguments, rows: usize) -> Result<(Range<usize>, Option<usize>), String> {
    let most = PAGE_ROWS.of(arguments)?;
    let offset = argument::<usize>(arguments, "offset")?.unwrap_or(0);
    let start = offset.min(rows);
    let end = rows.min(start + most);
    Ok((start..end, (end < rows).then_some(end)))
}

fn list_sessions(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let runs: Vec<(usize, &Session, usize)> = sessions
        .iter()
        .enumerate()
        .flat_map(|(index, session)| (0..session.runs.len()).map(move |run| (index, session, run)))
        .collect();
    let (page, next_offset) = page(arguments, runs.len())?;
    let rows: Vec<Value> = runs[page]
        .iter()
        .map(|&(index, session, number)| {
            let run = &session.runs[number];
            let extent = extent(run.frames.iter().map(|frame| frame.time_s));
            json!([
                index + 1,
                number + 1,
                run.frames.len(),
                extent.map(|(first, _)| instant(first)),
                extent.map(|(_, last)| instant(last)),
                run.sensors.len(),
                session.warnings.len(),
                run.is_synthetic(),
            ])
        })
        .collect();
    // Clients may know the columns by their position, so a new one goes to the end.
    Ok(json!({
        "sessions": sessions.len(),
        "runs": runs.len(),
        "columns": [
            "session", "run", "frames", "start_s", "end_s", "sensors", "warnings", "synthetic"
        ],
        "rows": rows,
        "next_offset": next_offset,
    }))
}

fn analyze_run(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let (answer, _) = selection.analyze(selection.timing(arguments)?)?;
    Ok(answer)
}

fn frame_samples(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let timing = selection.timing(arguments)?;
    let max_rows = FRAME_ROWS.of(arguments)?;
    let frames = analysis::series(selection.run, timing, selection.window);
    if frames.is_empty() {
        return Err(selection.unmeasured(timing));
    }
    let frames_per_row = frames.len().div_ceil(max_rows);
    let (columns, rows): (Value, Vec<Value>) = if frames_per_row == 1 {
        let row = |&(time_s, ms): &(f64, f64)| json!([instant(time_s), reading(ms)]);
        (json!(["time_s", "ms"]), frames.iter().map(row).collect())
    } else {
        (
            json!(["start_s", "frames", "min_ms", "mean_ms", "max_ms"]),
            frames.chunks(frames_per_row).map(sum_up).collect(),
        )
    };
    let mut answer = selection.describe();
    answer["timing"] = json!(timing);
    answer["frames"] = json!(frames.len());
    answer["frames_per_row"] = json!(frames_per_row);
    answer["columns"] = columns;
    answer["rows"] = Value::Array(rows);
    Ok(answer)
}

/// One row for some frames in succession, of which there is at least one.
fn sum_up(frames: &[(f64, f64)]) -> Value {
    let (mut min, mut max, mut sum) = (f64::INFINITY, f64::NEG_INFINITY, 0.0);
    for &(_, ms) in frames {
        min = min.min(ms);
        max = max.max(ms);
        sum += ms;
    }
    json!([
        instant(frames[0].0),
        frames.len(),
        reading(min),
        reading(sum / frames.len() as f64),
        reading(max),
    ])
}

fn compare_runs(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    comparison(sessions, arguments, None)
}

fn regressions(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let threshold = REGRESSION.of(arguments, "threshold_pct")?;
    comparison(sessions, arguments, Some(threshold))
}

fn comparison(
    sessions: &[Session],
    arguments: &Arguments,
    threshold: Option<f64>,
) -> Result<Value, String> {
    let numbers = required::<Vec<RunNumber>>(arguments, "runs")?;
    if !(2..=MAX_COMPARED).contains(&numbers.len()) {
        return Err(format!("runs must name 2 to {MAX_COMPARED} runs"));
    }
    let mut selections = Vec::new();
    let mut runs = Vec::new();
    let mut baseline: Option<(Timing, Metrics, &Run)> = None;
    let mut same_timing = true;
    for number in numbers {
        let selection = Selection::new(sessions, number, arguments)?;
        let timing = selection.timing(arguments)?;
        let (mut run, metrics) = selection.analyze(timing)?;
        if threshold.is_some() {
            run["sample_warning"] = json!(metrics.sample_warning());
        }
        if let Some((common, baseline, first)) = &baseline {
            // Two timings already differ within a single run. A percentage across them would pass
            // that off as a difference between the runs.
            let mut comparable = timing == *common;
            same_timing &= comparable;
            if let Some(threshold) = threshold {
                let apps = [
                    first.id.application.as_str(),
                    selection.run.id.application.as_str(),
                ];
                let same_app = agree(apps.into_iter());
                run["same_application"] = json!(same_app);
                comparable &=
                    same_app != Some(false) && first.is_synthetic() == selection.run.is_synthetic();
                run["regressions"] = if comparable {
                    adverse_changes(baseline, &metrics, threshold)
                } else {
                    Value::Null
                };
            }
            run["change_pct"] = if comparable {
                change_pct(baseline, &metrics)
            } else {
                Value::Null
            };
        } else {
            baseline = Some((timing, metrics, selection.run));
        }
        selections.push(selection);
        runs.push(run);
    }
    let applications = selections.iter().map(|it| it.run.id.application.as_str());
    let cpus = selections
        .iter()
        .map(|it| it.device("cpu", &it.session.cpu));
    let gpus = selections
        .iter()
        .map(|it| it.device("gpu", &it.session.gpu));
    let mut answer = json!({
        "same_application": agree(applications),
        "same_cpu": agree(cpus),
        "same_gpu": agree(gpus),
        "same_timing": same_timing,
        "runs": runs,
    });
    if let Some(threshold) = threshold {
        answer["threshold_pct"] = json!(threshold);
    }
    Ok(answer)
}

/// Test the underlying measurements before rounding for the reply.
fn adverse_changes(base: &Metrics, current: &Metrics, threshold: f64) -> Value {
    let checks = [
        ("avg_fps", base.avg_fps, current.avg_fps, -1.),
        ("p1_fps", base.p1_fps, current.p1_fps, -1.),
        ("low1_fps", base.low1_fps, current.low1_fps, -1.),
        ("p99_ms", base.p99_ms, current.p99_ms, 1.),
        ("p999_ms", base.p999_ms, current.p999_ms, 1.),
    ];
    let flagged: Vec<_> = checks
        .into_iter()
        .filter_map(|(name, before, after, direction)| {
            (direction * (after - before) * 100. >= threshold * before).then_some(name)
        })
        .collect();
    json!(flagged)
}

/// Whether runs share something whose value stays withheld, `None` if a capture lacks it. Case does
/// not matter, as in the file names of Windows.
fn agree<'a>(values: impl Iterator<Item = &'a str>) -> Option<bool> {
    let values: Vec<String> = values.map(|value| value.trim().to_lowercase()).collect();
    let stated = values.iter().all(|value| !value.is_empty());
    stated.then(|| values.windows(2).all(|pair| pair[0] == pair[1]))
}

fn sensor_summary(sessions: &[Session], arguments: &Arguments) -> Result<Value, String> {
    let selection = Selection::of(sessions, arguments)?;
    let kind = match argument::<String>(arguments, "kind")? {
        None => None,
        Some(kind) => {
            let known = listed(&kind, KINDS);
            Some(known.ok_or_else(|| format!("kind must be one of these: {KINDS}"))?)
        }
    };
    let tracks: Vec<(usize, &SensorTrack)> = selection
        .run
        .sensors
        .iter()
        .enumerate()
        .filter(|(_, track)| kind.is_none() || listed(&track.kind, KINDS) == kind)
        .collect();
    let (page, next_offset) = page(arguments, tracks.len())?;
    // A log can begin before the frames and end after them. As in the app, the command line and the
    // exports, that part only counts if a range asks for it.
    let span = selection.window.or_else(|| frame_span(selection.run));
    let rows: Vec<Value> = tracks[page]
        .iter()
        .map(|&(index, track)| sensor_row(index + 1, track, span))
        .collect();
    let mut answer = selection.describe();
    answer["sensors"] = json!(tracks.len());
    answer["columns"] = json!(SENSOR_COLUMNS);
    answer["rows"] = Value::Array(rows);
    answer["next_offset"] = json!(next_offset);
    Ok(answer)
}

const SENSOR_COLUMNS: [&str; 12] = [
    "sensor",
    "name",
    "kind",
    "unit",
    "valid",
    "missing",
    "min",
    "mean",
    "p95",
    "max",
    "coverage",
    "longest_gap_s",
];

fn sensor_row(number: usize, track: &SensorTrack, window: Option<Window>) -> Value {
    let mut row = vec![
        json!(number),
        json!(labels::sensor_name(&track.name)),
        json!(listed(&track.kind, KINDS)),
        json!(listed(&track.unit, UNITS)),
    ];
    match sensors::summarize(track, window) {
        Some(summary) => {
            row.extend([json!(summary.valid), json!(summary.missing)]);
            row.extend([summary.min, summary.mean, summary.p95, summary.max].map(reading));
            row.extend([summary.coverage, summary.longest_gap_s].map(reading));
        }
        // Without a valid sample there is nothing to report, not even how many are missing.
        None => {
            row.push(json!(0));
            row.resize(SENSOR_COLUMNS.len(), Value::Null);
        }
    }
    Value::Array(row)
}

fn statistics(metrics: &Metrics) -> Value {
    let mut answer = json!({
        "valid": metrics.valid,
        "missing": metrics.missing,
        "stutter_count": metrics.stutter_count,
    });
    for (name, value) in measures(metrics) {
        answer[name] = reading(value);
    }
    answer
}

/// How far each measure lies from the baseline. Two have no answer, which is null:
///
/// - One whose baseline is 0 in the statistics. Behind that 0 can be a rounding error, such as the
///   spread of a steady run, and a percentage of it would have 15 digits.
/// - `stutter_ms`, which adds up over the length of a run. `stutter_pct` compares that.
fn change_pct(baseline: &Metrics, metrics: &Metrics) -> Value {
    let mut answer = json!({});
    for ((name, base), (_, value)) in measures(baseline).into_iter().zip(measures(metrics)) {
        answer[name] = if name == "stutter_ms" || reading(base) == 0.0 {
            Value::Null
        } else {
            reading((value - base) / base * 100.0)
        };
    }
    answer
}

/// The metrics that are no counts, under the names clients see.
fn measures(metrics: &Metrics) -> [(&'static str, f64); 13] {
    [
        ("avg_fps", metrics.avg_fps),
        ("p1_fps", metrics.p1_fps),
        ("p01_fps", metrics.p01_fps),
        ("low1_fps", metrics.low1_fps),
        ("low01_fps", metrics.low01_fps),
        ("mean_ms", metrics.mean_ms),
        ("p99_ms", metrics.p99_ms),
        ("p999_ms", metrics.p999_ms),
        ("min_ms", metrics.min_ms),
        ("max_ms", metrics.max_ms),
        ("stddev_ms", metrics.stddev_ms),
        ("stutter_ms", metrics.stutter_ms),
        ("stutter_pct", metrics.stutter_pct),
    ]
}

/// A measured value to a thousandth. What JSON cannot express, such as infinity, becomes null.
fn reading(value: f64) -> Value {
    json!(rounded(value, 1000.0))
}

/// Whether a duration is as long as a client asks for, which may have the number from a [`reading`].
fn reaches(ms: f64, least_ms: f64) -> bool {
    ms >= least_ms - 0.000_501
}

/// A time to a tenth of a millisecond, since generated frames follow each other that closely.
fn instant(time_s: f64) -> Value {
    json!(tenths(time_s))
}

/// Seconds to a tenth of a millisecond. [`recorded`] allows for how far that moves a time.
fn tenths(time_s: f64) -> f64 {
    rounded(time_s, 10_000.0)
}

/// Rounds to a fraction of one. Adding zero turns a negative zero into a plain one.
fn rounded(value: f64, fractions: f64) -> f64 {
    (value * fractions).round() / fractions + 0.0
}
