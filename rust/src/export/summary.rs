//! What a shareable export may contain.
//!
//! The report, the summary table and the JSON file are all made from one [`Summary`] and never see
//! the session itself. It is filled field by field: a new field of the model or a new entry of the
//! metadata does not reach a shared file by itself. Every text in it went through [`Labels`], and
//! the rest are numbers.

use super::labels::Labels;
use super::plot::{self, Point};
use super::{LABELS, LEFT_OUT};
use crate::analysis::PresentationPattern;
use crate::model::{Frame, Metadata, Metrics, Run, Sample, SensorTrack, Session, Timing, Window};
use crate::{analysis, edit, sensors};
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// Kinds of a label that are told apart. The rest are counted together.
const MAX_KINDS: usize = 8;

/// Parts of a run in the trend of a sensor. It is drawn about two pixels wide for each.
const TREND_PARTS: usize = 60;

/// Entries of the metadata that a report shows besides the processor and the graphics card, since a
/// result depends on them. They have several names in the supported files, here in lower case and
/// without separators, the preferred one first.
const SYSTEM: [(&str, &[&str]); 4] = [
    (
        "Graphics driver",
        &["gpudriverversion", "driverpackage", "basedriverversion"],
    ),
    ("Memory", &["systemram"]),
    ("Operating system", &["os"]),
    ("Resolution", &["resolutioninfo"]),
];

pub(super) struct Summary {
    /// Whether the texts of the record are in it, see [`Self::remove_labels`].
    pub has_labels: bool,
    pub title: String,
    /// The day of a combined record is that of its newest run, and its devices are those of all
    /// runs. Every run has its own.
    pub captured: Option<NaiveDate>,
    pub cpu: Option<String>,
    pub gpu: Option<String>,
    /// Further details of the PC with their headings.
    pub system: Vec<(&'static str, String)>,
    pub timing: Timing,
    /// How many notes the import left. They can quote a file or a name, so they are only counted.
    pub import_notes: usize,
    pub runs: Vec<RunSummary>,
}

pub(super) struct RunSummary {
    /// Original one-based run number and its one-based position in this export.
    pub number: usize,
    pub position: usize,
    /// Clock that actually provided the metrics, including any fallback.
    pub timing: Timing,
    pub application: Option<String>,
    /// Title of the record that a combined one took the run from.
    pub source: Option<String>,
    pub captured: Option<NaiveDate>,
    pub cpu: Option<String>,
    pub gpu: Option<String>,
    pub runtime: Option<String>,
    /// Whether the app made the run up as an example.
    pub synthetic: bool,
    /// How often a part of the run was cut out.
    pub edits: usize,
    pub frames: usize,
    /// Seconds from the first to the last frame.
    pub length_s: Option<f64>,
    /// `None` if no frame has a valid interval of the timing.
    pub metrics: Option<Metrics>,
    /// The intervals behind `metrics` in time order.
    pub intervals: Vec<Point>,
    /// Stretches without a valid frame: how many, and how many seconds together.
    pub gaps: (usize, f64),
    /// Frames with an earlier timestamp than the one before.
    pub out_of_order: usize,
    /// Frames marked as dropped, `None` without such marks. A 0 does not prove that all frames were
    /// shown: recent records of CapFrameX mark none, since PresentMon no longer tells it.
    pub dropped: Option<usize>,
    /// Presents per burst, if they come in bursts and the present timing shows that.
    pub burst: Option<f64>,
    /// Frames labelled as generated, `None` without any label. A 0 does not prove that the program
    /// rendered all of them: for DLSS, recorders report none.
    pub generated: Option<usize>,
    /// All signs of frame generation in the record. They are numbers and name nobody.
    pub pattern: PresentationPattern,
    /// Application timing was asked for, but no label tells generated frames from others.
    pub unlabelled: bool,
    pub present_modes: Vec<Kind>,
    pub frame_types: Vec<Kind>,
    pub fps_per_10w: Option<f64>,
    /// The place of the sensor whose power that is.
    pub power_sensor: Option<usize>,
    pub readings: Vec<Reading>,
    pub sensors: Vec<Sensor>,
}

/// How many frames carry a label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Kind {
    pub name: String,
    pub frames: usize,
}

/// Statistics in the unit of what was measured. The values are `None` without a valid sample.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub(super) struct Stats {
    pub valid: usize,
    pub missing: usize,
    pub min: Option<f64>,
    pub mean: Option<f64>,
    pub p95: Option<f64>,
    pub max: Option<f64>,
}

/// A measurement in milliseconds that comes with every frame, next to its interval.
pub(super) struct Reading {
    pub key: &'static str,
    pub name: &'static str,
    pub stats: Stats,
}

pub(super) struct Sensor {
    pub name: String,
    pub kind: String,
    pub unit: String,
    pub stats: Stats,
    /// The part of the run that the readings stand for, 0 to 1.
    pub coverage: Option<f64>,
    /// Averages over equal parts of the run. A part in which no reading holds has no value.
    pub trend: Vec<Sample>,
}

/// How a timing is described.
pub(super) struct Source {
    pub key: &'static str,
    pub name: &'static str,
    /// What one sample measures.
    pub interval: &'static str,
    pub meaning: &'static str,
}

impl Source {
    pub fn of(timing: Timing) -> Self {
        match timing {
            Timing::Present => Self {
                key: "present",
                name: "Present",
                interval: "time between presents",
                meaning: "Every frame the program handed over counts, generated frames included.",
            },
            Timing::Display => Self {
                key: "display",
                name: "Display",
                interval: "time between display changes",
                meaning: "Only frames that reached the screen count. The interval of a displayed \
                          frame includes the dropped ones before it.",
            },
            Timing::Application => Self {
                key: "application",
                name: "Application",
                interval: "time between application frames",
                meaning: "Only frames the program rendered itself count. In a record that does not \
                          label generated frames this is the same as present timing.",
            },
        }
    }
}

impl Summary {
    /// Free-form labels can identify a recording even after paths are removed.
    /// Restrict the remaining text to fixed labels, counters and common units.
    pub fn remove_labels(&mut self) {
        self.has_labels = false;
        self.title = "Frame analysis".into();
        self.cpu = None;
        self.gpu = None;
        self.captured = None;
        self.system.clear();
        for run in &mut self.runs {
            run.application = None;
            run.source = None;
            run.captured = None;
            run.cpu = None;
            run.gpu = None;
            run.runtime = None;
            run.present_modes.clear();
            run.frame_types.clear();
            for (index, track) in run.sensors.iter_mut().enumerate() {
                track.name = format!("Sensor {}", index + 1);
                track.kind.clear();
                if !matches!(
                    track.unit.as_str(),
                    "%" | "°C"
                        | "°F"
                        | "MHz"
                        | "GHz"
                        | "Hz"
                        | "ms"
                        | "s"
                        | "µs"
                        | "W"
                        | "mW"
                        | "kW"
                        | "J"
                        | "V"
                        | "mV"
                        | "A"
                        | "mA"
                        | "rpm"
                        | "RPM"
                        | "MB"
                        | "GB"
                        | "MiB"
                        | "GiB"
                        | "MB/s"
                        | "GB/s"
                        | "FPS"
                        | "fps"
                ) {
                    track.unit.clear();
                }
            }
        }
    }

    /// What the record can have and a file made from this does not.
    pub fn left_out(&self) -> impl Iterator<Item = &'static str> {
        let labels: &[&str] = if self.has_labels { &[] } else { &LABELS };
        labels.iter().chain(&LEFT_OUT).copied()
    }

    pub fn new(session: &Session, timing: Timing) -> Self {
        let labels = Labels::new(session);
        let runs: Vec<RunSummary> = session
            .runs
            .iter()
            .zip(edit::origins(session))
            .enumerate()
            .map(|(index, (run, origin))| RunSummary {
                number: index + 1,
                position: index + 1,
                source: edit::source_title(session.metadata.get(edit::SOURCES), index as u64)
                    .and_then(|title| labels.clean(title)),
                captured: day(&origin.created, &Local),
                cpu: labels.clean(&origin.cpu),
                gpu: labels.clean(&origin.gpu),
                ..RunSummary::new(run, timing, &labels)
            })
            .collect();
        let title = labels
            .clean(&session.title)
            .or_else(|| runs.iter().find_map(|run| run.application.clone()))
            .unwrap_or_else(|| "Untitled capture".to_owned());
        Self {
            has_labels: true,
            title,
            captured: day(&session.created, &Local),
            cpu: labels.clean(&session.cpu),
            gpu: labels.clean(&session.gpu),
            system: system(&session.metadata, &labels),
            timing,
            import_notes: session.warnings.len(),
            runs,
        }
    }

    pub fn mixed(&self) -> bool {
        self.runs
            .windows(2)
            .any(|pair| pair[0].timing != pair[1].timing)
    }

    pub fn source(&self) -> Source {
        if self.mixed() {
            Source {
                key: "mixed",
                name: "Mixed",
                interval: "clock shown for each run",
                meaning: "Some runs lack the labels needed for application timing. They use present intervals. Compare only runs measured on the same clock.",
            }
        } else {
            Source::of(self.runs.first().map_or(self.timing, |run| run.timing))
        }
    }

    pub fn is_synthetic(&self) -> bool {
        self.runs.iter().any(|run| run.synthetic)
    }
}

impl RunSummary {
    fn new(run: &Run, timing: Timing, labels: &Labels) -> Self {
        let span = span(run);
        let metrics = analysis::analyze(run, timing, None);
        let intervals = plot::in_order(&analysis::series(run, timing, None));
        let is_known = run.frames.iter().any(|frame| frame.dropped.is_some());
        let dropped = run
            .frames
            .iter()
            .filter(|frame| frame.dropped == Some(true));
        let out_of_order = run.frames.windows(2);
        let out_of_order = out_of_order.filter(|pair| pair[1].time_s < pair[0].time_s);
        let effective = analysis::effective_timing(run, timing);
        let pattern = analysis::presentation_pattern(run, None);
        let frame_types = kinds(run, labels, |frame| frame.frame_type.as_deref());
        Self {
            number: 1,
            position: 1,
            timing: effective,
            application: labels.clean(&run.id.application),
            source: None,
            captured: None,
            cpu: None,
            gpu: None,
            runtime: labels.clean(&run.runtime),
            synthetic: run.is_synthetic(),
            edits: edit::history(run).len(),
            frames: run.frames.len(),
            length_s: span.map(|span| span.end_s - span.start_s),
            fps_per_10w: metrics
                .as_ref()
                .and_then(|metrics| sensors::fps_per_10w(run, span, metrics.avg_fps)),
            power_sensor: sensors::gpu_power(run).and_then(|power| {
                run.sensors
                    .iter()
                    .position(|track| std::ptr::eq(track, power))
            }),
            metrics,
            gaps: plot::gaps(&intervals),
            burst: match effective {
                Timing::Present => pattern.estimated_presents_per_burst,
                Timing::Display | Timing::Application => None,
            },
            generated: (!frame_types.is_empty()).then_some(pattern.generated_labels),
            pattern,
            intervals,
            out_of_order: out_of_order.count(),
            dropped: is_known.then(|| dropped.count()),
            unlabelled: effective != timing,
            present_modes: kinds(run, labels, |frame| frame.present_mode.as_deref()),
            frame_types,
            readings: CHANNELS
                .iter()
                .filter_map(|channel| channel.read(run))
                .collect(),
            sensors: run
                .sensors
                .iter()
                .map(|track| Sensor::new(track, span, labels))
                .collect(),
        }
    }

    /// The name of the sensor behind `fps_per_10w`. None without that figure.
    pub fn power_sensor(&self) -> Option<&str> {
        self.fps_per_10w?;
        Some(&self.sensors[self.power_sensor?].name)
    }

    /// What tells the run from the others for a reader: the record it came from, else its program.
    pub fn name(&self) -> Option<&str> {
        self.source.as_deref().or(self.application.as_deref())
    }
}

impl Sensor {
    /// The statistics cover the time in which frames were recorded, as in the app.
    fn new(track: &SensorTrack, span: Option<Window>, labels: &Labels) -> Self {
        let summary = sensors::summarize(track, span);
        let in_span = |sample: &&Sample| span.is_none_or(|span| span.contains(sample.time_s));
        let stats = match &summary {
            Some(summary) => Stats {
                valid: summary.valid,
                missing: summary.missing,
                min: Some(summary.min),
                mean: Some(summary.mean),
                p95: Some(summary.p95),
                max: Some(summary.max),
            },
            None => Stats {
                missing: track.samples.iter().filter(in_span).count(),
                ..Stats::default()
            },
        };
        Self {
            name: labels
                .clean(&track.name)
                .unwrap_or_else(|| "Unnamed sensor".to_owned()),
            kind: labels.clean(&track.kind).unwrap_or_default(),
            unit: labels.clean(&track.unit).unwrap_or_default(),
            stats,
            coverage: summary.map(|summary| summary.coverage),
            trend: sensors::resample(track, span, TREND_PARTS),
        }
    }
}

/// What a 0 means in a measurement. Some recorders have no other way to say that there is none.
#[derive(Clone, Copy, PartialEq)]
enum Zero {
    /// A reading, unless the run has nothing else: then nobody measured it.
    Reading,
    /// No reading, since the real one is never 0.
    Missing,
}

struct Channel {
    key: &'static str,
    name: &'static str,
    of: fn(&Frame) -> Option<f64>,
    zero: Zero,
}

/// The measurements that a report lists for each run. The rules for a 0 are those of the
/// diagnostics in the app and of the reader for its records.
const CHANNELS: [Channel; 7] = [
    Channel {
        key: "gpu_busy",
        name: "GPU busy",
        of: |frame| frame.gpu_busy_ms,
        zero: Zero::Reading,
    },
    Channel {
        key: "cpu_busy",
        name: "CPU busy",
        of: |frame| frame.cpu_busy_ms,
        zero: Zero::Reading,
    },
    Channel {
        key: "pc_latency",
        name: "PC latency",
        of: |frame| frame.latency_ms,
        zero: Zero::Missing,
    },
    Channel {
        key: "animation_error",
        name: "Animation error, absolute",
        of: |frame| frame.animation_ms.map(f64::abs),
        zero: Zero::Reading,
    },
    Channel {
        key: "in_present_call",
        name: "Time in the present call",
        of: |frame| frame.in_present_ms,
        zero: Zero::Reading,
    },
    Channel {
        key: "until_render_complete",
        name: "Present to render complete",
        of: |frame| frame.render_complete_ms,
        zero: Zero::Missing,
    },
    Channel {
        key: "until_displayed",
        name: "Present to display",
        of: |frame| frame.until_displayed_ms,
        zero: Zero::Missing,
    },
];

impl Channel {
    /// `None` if the run does not have the measurement.
    fn read(&self, run: &Run) -> Option<Reading> {
        let mut values: Vec<f64> = run
            .frames
            .iter()
            .filter_map(self.of)
            .filter(|ms| match self.zero {
                Zero::Reading => ms.is_finite() && *ms >= 0.0,
                Zero::Missing => ms.is_finite() && *ms > 0.0,
            })
            .collect();
        values.sort_by(f64::total_cmp);
        let max = *values.last().filter(|ms| **ms > 0.0)?;
        Some(Reading {
            key: self.key,
            name: self.name,
            stats: Stats {
                valid: values.len(),
                missing: run.frames.len() - values.len(),
                min: Some(values[0]),
                mean: Some(values.iter().sum::<f64>() / values.len() as f64),
                p95: Some(percentile(&values, 0.95)),
                max: Some(max),
            },
        })
    }
}

/// The R-8 percentile of ascending values, as for frame times and sensors. There must be one.
fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let rank = (sorted.len() as f64 + 1.0 / 3.0) * fraction + 1.0 / 3.0;
    let below = (rank as usize).clamp(1, sorted.len());
    let above = (below + 1).min(sorted.len());
    let (low, high) = (sorted[below - 1], sorted[above - 1]);
    low + (rank - below as f64).clamp(0.0, 1.0) * (high - low)
}

/// The time in which a run has frames. `None` if that is no time at all.
fn span(run: &Run) -> Option<Window> {
    let times = || {
        let times = run.frames.iter().map(|frame| frame.time_s);
        times.filter(|time_s| time_s.is_finite())
    };
    let span = Window {
        start_s: times().reduce(f64::min)?,
        end_s: times().reduce(f64::max)?,
    };
    (span.end_s > span.start_s).then_some(span)
}

/// Counts the labels of the frames, the most frequent first. Recorders have several ways to write
/// that there is none.
fn kinds<'a>(
    run: &'a Run,
    labels: &Labels,
    label: impl Fn(&'a Frame) -> Option<&'a str>,
) -> Vec<Kind> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in run.frames.iter().filter_map(label).map(str::trim) {
        let is_none = ["", "NA", "N/A", "NotSet", "Unspecified"]
            .iter()
            .any(|none| name.eq_ignore_ascii_case(none));
        if !is_none {
            *counts.entry(name).or_default() += 1;
        }
    }
    let mut counts: Vec<(&str, usize)> = counts.into_iter().collect();
    counts.sort_by_key(|(_, frames)| Reverse(*frames));

    // A damaged file can have a name of its own for every frame.
    let rest: usize = counts
        .iter()
        .skip(MAX_KINDS)
        .map(|(_, frames)| frames)
        .sum();
    let mut kinds: Vec<Kind> = counts
        .iter()
        .take(MAX_KINDS)
        .filter_map(|&(name, frames)| {
            let name = labels.clean(name)?;
            Some(Kind { name, frames })
        })
        .collect();
    if rest > 0 {
        kinds.push(Kind {
            name: "All others".to_owned(),
            frames: rest,
        });
    }
    kinds
}

fn system(metadata: &Metadata, labels: &Labels) -> Vec<(&'static str, String)> {
    let plain = |entry: &str| -> String {
        entry
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|character| character.to_ascii_lowercase())
            .collect()
    };
    let find = |name: &str| {
        let mut entries = metadata.iter();
        entries.find_map(|(entry, value)| value.as_str().filter(|_| plain(entry) == name))
    };
    SYSTEM
        .iter()
        .filter_map(|(heading, names)| {
            let value = names.iter().find_map(|name| labels.clean(find(name)?))?;
            Some((*heading, value))
        })
        .collect()
}

/// The day of a timestamp like `2026-12-30T01:33:00+01:00`, as the calendar showed it where the
/// record was made.
///
/// CapFrameX stores the time in UTC, which ends in Z, and shows the local one. So that has the day
/// it is in `zone`.
///
/// The time of day and the time zone say more about a person than about a result. Text that is no
/// date could be anything. .NET stores a date that was never set as the year 1.
fn day(created: &str, zone: &impl TimeZone) -> Option<NaiveDate> {
    let created = created.trim();
    let date = NaiveDate::parse_from_str(created.get(..10)?, "%Y-%m-%d").ok()?;
    let is_complete = matches!(created[10..].chars().next(), None | Some('T' | 't' | ' '));
    if !is_complete || date.year() < 1970 {
        return None;
    }
    let moment = DateTime::parse_from_rfc3339(created).ok();
    let moment = moment.filter(|_| created.ends_with(['Z', 'z']));
    Some(moment.map_or(date, |moment| moment.with_timezone(zone).date_naive()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics;
    use chrono::{FixedOffset, Utc};
    use serde_json::json;

    fn frames(count: usize) -> Vec<Frame> {
        (0..count)
            .map(|index| Frame {
                time_s: index as f64 / 100.0,
                present_ms: Some(10.0),
                ..Frame::default()
            })
            .collect()
    }

    fn summarize(run: &Run, timing: Timing) -> RunSummary {
        RunSummary::new(run, timing, &Labels::new(&Session::default()))
    }

    #[test]
    fn a_date_keeps_neither_time_nor_zone() {
        for text in [
            "2026-12-30T01:33:00.1234567+01:00",
            "2026-12-30T01:33:00Z",
            " 2026-12-30 01:33:00 ",
            "2026-12-30",
        ] {
            let day = day(text, &Utc).unwrap();
            assert_eq!(day.to_string(), "2026-12-30", "{text}");
        }
        for text in [
            "",
            "yesterday",
            "30.12.2026 01:33",
            "2026-13-01",
            "2026-12-30x",
            "0001-01-01T00:00:00",
            "日本語日本語",
        ] {
            assert_eq!(day(text, &Utc), None, "{text}");
        }
    }

    #[test]
    fn a_time_in_utc_has_the_day_of_the_local_calendar() {
        let hours = |hours: i32| FixedOffset::east_opt(3600 * hours).unwrap();
        let (los_angeles, berlin) = (hours(-8), hours(1));
        let day = |text: &str, zone: &FixedOffset| day(text, zone).unwrap().to_string();
        // Six in the evening of the day before, and half past midnight of the next one.
        assert_eq!(day("2026-12-30T02:00:00Z", &los_angeles), "2026-12-29");
        assert_eq!(day("2026-12-29T23:30:00.1234567Z", &berlin), "2026-12-30");
        // These already say what the calendar showed, wherever the record is exported.
        for text in [
            "2026-12-30T02:00:00+01:00",
            "2026-12-30T02:00:00+00:00",
            "2026-12-30T02:00:00",
            "2026-12-30",
        ] {
            assert_eq!(day(text, &los_angeles), "2026-12-30", "{text}");
        }
    }

    #[test]
    fn percentiles_agree_with_the_analysis() {
        for count in [1, 2, 3, 19, 20, 21, 100, 1000] {
            let values: Vec<f64> = (1..=count).map(|value| f64::from(value).sqrt()).collect();
            for fraction in [0.0, 0.01, 0.5, 0.95, 0.999, 1.0] {
                let expected = analysis::percentiles_ms(&values, &[fraction]).unwrap()[0];
                let found = percentile(&values, fraction);
                assert!((found - expected).abs() < 1e-9, "{fraction} of {count}");
            }
        }
    }

    #[test]
    fn readings_agree_with_the_app_about_zeros() {
        let mut run = Run {
            frames: frames(4),
            ..Run::default()
        };
        let busy = [Some(6.0), Some(0.0), None, Some(3.0)];
        let latency = [Some(30.0), Some(0.0), Some(f64::NAN), Some(20.0)];
        for ((frame, busy), latency) in run.frames.iter_mut().zip(busy).zip(latency) {
            frame.gpu_busy_ms = busy;
            frame.cpu_busy_ms = Some(0.0);
            frame.latency_ms = latency;
            frame.animation_ms = busy.map(|ms| -ms);
        }

        let summary = summarize(&run, Timing::Present);
        let expected = diagnostics::inspect(&run, None, 60.0);
        let keys: Vec<&str> = summary.readings.iter().map(|reading| reading.key).collect();
        // Nothing but zeros is no measurement of the CPU.
        assert_eq!(keys, ["gpu_busy", "pc_latency", "animation_error"]);
        let [gpu, latency, animation] = &summary.readings[..] else {
            unreachable!()
        };
        assert_eq!((gpu.stats.valid, gpu.stats.missing), (3, 1));
        assert_eq!(gpu.stats.mean, Some(3.0));
        assert_eq!(gpu.stats.mean, expected.gpu_busy_ms);
        assert_eq!((latency.stats.valid, latency.stats.missing), (2, 2));
        assert_eq!(latency.stats.mean, expected.latency_ms);
        assert_eq!(
            (animation.stats.min, animation.stats.max),
            (Some(0.0), Some(6.0))
        );
    }

    #[test]
    fn labels_of_frames_are_counted() {
        let mut run = Run {
            frames: frames(40),
            ..Run::default()
        };
        for (index, frame) in run.frames.iter_mut().enumerate() {
            frame.frame_type = Some(
                if index % 4 == 0 {
                    "AMD AFMF"
                } else {
                    "Application"
                }
                .into(),
            );
            frame.present_mode = Some(format!("Mode {index}"));
            frame.dropped = Some(index == 7);
        }
        run.frames[0].frame_type = Some(" NA ".into());

        let summary = summarize(&run, Timing::Application);
        assert_eq!(
            summary.frame_types,
            [
                Kind {
                    name: "Application".into(),
                    frames: 30
                },
                Kind {
                    name: "AMD AFMF".into(),
                    frames: 9
                },
            ]
        );
        assert_eq!(summary.present_modes.len(), MAX_KINDS + 1);
        let modes = summary.present_modes.iter().map(|mode| mode.frames);
        assert_eq!(modes.sum::<usize>(), 40);
        assert_eq!(summary.dropped, Some(1));
        assert!(!summary.unlabelled);
    }

    #[test]
    fn what_a_record_does_not_say_stays_unknown() {
        let run = Run {
            frames: frames(3),
            ..Run::default()
        };
        let summary = summarize(&run, Timing::Application);
        assert_eq!(summary.dropped, None);
        assert!(summary.unlabelled);
        assert!(summary.readings.is_empty() && summary.frame_types.is_empty());
        assert_eq!(summary.length_s, Some(0.02));
        assert!(summarize(&run, Timing::Display).metrics.is_none());

        let empty = Run::default();
        let empty = summarize(&empty, Timing::Present);
        assert_eq!((empty.frames, empty.length_s), (0, None));
        assert!(empty.metrics.is_none() && empty.intervals.is_empty());
    }

    #[test]
    fn a_timeline_is_checked_for_gaps_and_order() {
        let mut run = Run {
            frames: frames(100),
            ..Run::default()
        };
        for frame in &mut run.frames[50..] {
            frame.time_s += 2.0;
        }
        run.frames.swap(10, 11);
        let summary = summarize(&run, Timing::Present);
        assert_eq!(summary.out_of_order, 1);
        assert_eq!(summary.gaps.0, 1);
        assert!((summary.gaps.1 - 2.01).abs() < 1e-9, "{:?}", summary.gaps);
        assert_eq!(summary.burst, None);
    }

    #[test]
    fn presents_in_bursts_are_noticed() {
        let mut run = Run {
            frames: frames(200),
            ..Run::default()
        };
        for (index, frame) in run.frames.iter_mut().enumerate() {
            frame.present_ms = Some(if index % 2 == 0 { 11.0 } else { 0.2 });
        }
        let presents = summarize(&run, Timing::Present).burst.unwrap();
        assert!((presents - 2.0).abs() < 1e-9, "{presents}");
        assert_eq!(summarize(&run, Timing::Display).burst, None);
    }

    #[test]
    fn sensors_are_measured_while_frames_were_recorded() {
        // Ten readings per second, except for two seconds in the middle, and one after the end.
        let power = (0..=41_u32).map(|index| Sample {
            time_s: f64::from(index) / 10.0,
            value: match index {
                0..=10 => Some(200.0),
                11..=29 => None,
                30..=40 => Some(300.0),
                _ => Some(10.0),
            },
        });
        let nothing = [(0.0, None), (1.0, Some(f64::NAN)), (9.0, None)];
        let run = Run {
            frames: frames(401),
            sensors: vec![
                SensorTrack {
                    name: "GPU Power".into(),
                    samples: power.collect(),
                    ..SensorTrack::default()
                },
                SensorTrack {
                    samples: nothing
                        .map(|(time_s, value)| Sample { time_s, value })
                        .into(),
                    ..SensorTrack::default()
                },
            ],
            ..Run::default()
        };
        let summary = summarize(&run, Timing::Present);
        let [power, unknown] = &summary.sensors[..] else {
            unreachable!()
        };
        assert_eq!((power.stats.valid, power.stats.missing), (22, 19));
        assert_eq!(
            (power.stats.min, power.stats.max),
            (Some(200.0), Some(300.0))
        );
        assert!(power.coverage.unwrap() < 0.9, "{:?}", power.coverage);
        assert_eq!(unknown.name, "Unnamed sensor");
        assert_eq!((unknown.stats.valid, unknown.stats.missing), (0, 2));
        assert_eq!((unknown.stats.mean, unknown.coverage), (None, None));

        // The two seconds stay open in the trend, too.
        assert_eq!(power.trend.len(), TREND_PARTS);
        assert!(power.trend[TREND_PARTS / 2].value.is_none());
        assert!(power.trend[0].value.is_some() && power.trend[TREND_PARTS - 1].value.is_some());
        assert!(unknown.trend.iter().all(|part| part.value.is_none()));
    }

    #[test]
    fn runs_of_a_combined_record_are_named_after_their_source() {
        let session = |title: &str, runs: usize| Session {
            title: title.into(),
            comment: "private words".into(),
            runs: vec![Run::default(); runs],
            ..Session::default()
        };
        let (stock, tuned) = (session("Stock", 1), session("Undervolted", 2));
        let pair = edit::combine(&[&stock, &tuned], "Pair").unwrap();
        let third = session("New driver", 1);
        let all = edit::combine(&[&third, &pair], "All").unwrap();

        let summary = Summary::new(&all, Timing::Present);
        let names: Vec<_> = summary.runs.iter().map(RunSummary::name).collect();
        let expected = ["New driver", "Stock", "Undervolted", "Undervolted"].map(Some);
        assert_eq!(names, expected);
        assert_eq!(summary.title, "All");
    }

    #[test]
    fn only_listed_details_of_the_system_are_shown() {
        let session = Session {
            title: r"C:\Users\Jane\run.json".into(),
            metadata: serde_json::from_value(json!({
                "DeviceName": "JANE-PC",
                "Motherboard": "Board",
                "Base Driver Version": "32.0.15.6636",
                "DriverPackage": "566.36",
                "SystemRam": "2x16 GB",
                "OS": "Windows 11 on JANE-PC",
                "ResolutionInfo": {"width": 3840}
            }))
            .unwrap(),
            ..Session::default()
        };
        let summary = Summary::new(&session, Timing::Present);
        assert_eq!(summary.title, "run.json");
        assert_eq!(
            summary.system,
            [
                ("Graphics driver", "566.36".to_owned()),
                ("Memory", "2x16 GB".to_owned()),
                ("Operating system", "Windows 11 on [private]".to_owned()),
            ]
        );
        assert_eq!(
            Summary::new(&Session::default(), Timing::Present).title,
            "Untitled capture"
        );
    }
}
