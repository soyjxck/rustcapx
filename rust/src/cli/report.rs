//! `rustcapx-cli analyze` and `rustcapx-cli compare`: results as tables for people and as JSON for programs.

use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Serialize, Serializer};

use super::args::{AnalyzeArgs, CompareArgs, Selection, Span, timing_name};
use super::table::{Align, Table, fixed, printable};
use super::{Extent, Source, ensure_frames, extent, note, print, print_json, same_name, show};
use crate::analysis;
use crate::edit::{self, Metric, Origin};
use crate::model::{Metrics, Run, Session, StreamId, Timing, Window};
use crate::sensor_export::coverage_window;
use crate::sensors::{self, SensorSummary};
use crate::session_json::parallel_groups;

/// The frame rates of the tables, in FPS.
const RATES: [(&str, Metric); 5] = [
    ("Avg FPS", Metric::AvgFps),
    ("P1", Metric::P1Fps),
    ("P0.1", Metric::P01Fps),
    ("1% low", Metric::Low1Fps),
    ("0.1% low", Metric::Low01Fps),
];

/// The frame times of the tables, in ms but for the last one.
const TIMES: [(&str, Metric); 7] = [
    ("Mean ms", Metric::MeanMs),
    ("Std dev", Metric::StddevMs),
    ("Min", Metric::MinMs),
    ("Max", Metric::MaxMs),
    ("P99", Metric::P99Ms),
    ("P99.9", Metric::P999Ms),
    ("Stutter %", Metric::StutterPct),
];

/// The name of a part of an [`Origin`], and the part.
type OriginPart = (&'static str, fn(&Origin) -> &str);

/// What the head of the tables says about a capture as a whole. The runs of a combined one can
/// differ in it, and then a table says it for each of them.
const ORIGIN: [OriginPart; 3] = [
    ("Recorded", |origin| &origin.created),
    ("CPU", |origin| &origin.cpu),
    ("GPU", |origin| &origin.gpu),
];

/// What `analyze` found in a capture.
///
/// It leaves out the comment, like the exports: that is text somebody wrote for themselves, and a
/// result is made to be passed on.
#[derive(Debug, Serialize)]
struct Report<'a> {
    file: String,
    title: &'a str,
    /// The date and the devices of the capture as a whole. A combined one has the date of its
    /// newest run here and the names of all devices, so every run also has its own.
    created: &'a str,
    cpu: &'a str,
    gpu: &'a str,
    timing: Timing,
    range: Option<Span>,
    runs: Vec<RunReport<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    aggregate: Option<Metrics>,
    warnings: &'a [String],
}

#[derive(Debug, Serialize)]
struct RunReport<'a> {
    run: usize,
    #[serde(flatten)]
    stream: &'a StreamId,
    runtime: &'a str,
    synthetic: bool,
    #[serde(flatten)]
    origin: Origin,
    #[serde(flatten)]
    extent: Extent,
    /// The timing it was measured by, see [`measured_by`].
    timing: Timing,
    /// None when no frame of the part has such a time.
    metrics: Option<Metrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pacing: Option<analysis::Consistency>,
    #[serde(skip_serializing_if = "Option::is_none")]
    presentation_pattern: Option<analysis::PresentationPattern>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sensors: Option<Vec<SensorReport<'a>>>,
}

#[derive(Debug, Serialize)]
struct SensorReport<'a> {
    key: &'a str,
    name: &'a str,
    kind: &'a str,
    unit: &'a str,
    #[serde(flatten)]
    summary: SensorSummary,
}

pub(super) fn analyze(args: &AnalyzeArgs) -> Result<()> {
    let selection = &args.selection;
    let source = Source::open(&args.file, &selection.runs.numbers)?;
    let window = window(&source, selection)?;
    let filter = args
        .sensors
        .as_ref()
        .map(|text| text.as_deref().unwrap_or_default().to_lowercase());

    let mut runs = Vec::new();
    for ((number, run), origin) in source.runs().zip(edit::origins(&source.session)) {
        let (timing, metrics, presentation_pattern) =
            measure(&source, number, run, selection.timing, window);
        // The sensors are summarized over the time that has frames, as in the app and the exports.
        let part = coverage_window(run, window);
        let sensors = filter
            .as_ref()
            .map(|filter| read_sensors(run, filter, part));
        let pacing = args
            .pacing
            .and_then(|fps| analysis::run_consistency(run, timing, window, fps));
        runs.push(RunReport {
            run: number,
            stream: &run.id,
            runtime: &run.runtime,
            synthetic: run.is_synthetic(),
            origin,
            extent: extent(run, window),
            timing,
            metrics,
            pacing,
            presentation_pattern,
            sensors,
        });
    }
    let aggregate = if args.aggregate {
        Some(pool(&source, selection, window)?)
    } else {
        None
    };
    if let Some(filter) = &filter
        && runs.iter().flat_map(|run| &run.sensors).all(Vec::is_empty)
    {
        if filter.is_empty() {
            note("there are no sensor readings in this part");
        } else {
            note(format_args!(
                "no sensor with '{filter}' in its name or type has readings in this part"
            ));
        }
    }

    let session = &source.session;
    let report = Report {
        file: show(&source.path),
        title: &session.title,
        created: &session.created,
        cpu: &session.cpu,
        gpu: &session.gpu,
        timing: selection.timing,
        range: selection.range,
        runs,
        aggregate,
        warnings: &source.notes,
    };
    if args.json {
        print_json(&report)
    } else {
        print(&report.text())
    }
}

/// The selected part of the runs, each of which has to have frames in it.
fn window(source: &Source, selection: &Selection) -> Result<Option<Window>> {
    let window = selection.range.map(Window::from);
    if let Some(window) = window {
        for (number, run) in source.runs() {
            ensure_frames(run, window).with_context(|| {
                format!(
                    "Could not evaluate run {number} of {}",
                    source.path.display()
                )
            })?;
        }
    }
    Ok(window)
}

/// The timing a run is really measured by. Without labels on its generated frames the analysis
/// takes every present for a frame of the application, which a result must not hide.
fn measured_by(run: &Run, timing: Timing) -> Timing {
    analysis::effective_timing(run, timing)
}

/// The results of one run and the timing they are of. Notes say what is not as requested and what
/// is easily misread.
fn measure(
    source: &Source,
    number: usize,
    run: &Run,
    requested: Timing,
    window: Option<Window>,
) -> (
    Timing,
    Option<Metrics>,
    Option<analysis::PresentationPattern>,
) {
    let timing = measured_by(run, requested);
    let metrics = analysis::analyze(run, timing, window);
    let pattern = analysis::presentation_pattern(run, window);
    let path = source.path.display();
    if timing != requested {
        note(format_args!(
            "the labels of run {number} of {path} do not tell generated frames apart, so it is \
             measured by its presents"
        ));
    }
    if metrics.is_none() {
        note(format_args!(
            "run {number} of {path} has no {} times",
            timing_name(timing)
        ));
    } else if timing == Timing::Present && pattern.caution() {
        let recommendation = if pattern.display_intervals > 0 {
            "Use --timing display to inspect the measured display cadence."
        } else {
            "Display timing was unavailable in this range."
        };
        note(format_args!(
            "run {number} of {path}. {} Present timing can overstate visible stutter. {recommendation}",
            pattern.reason()
        ));
    }
    (timing, metrics, pattern.caution().then_some(pattern))
}

/// One result over the frames of all selected runs.
fn pool(source: &Source, selection: &Selection, window: Option<Window>) -> Result<Metrics> {
    let named = !selection.runs.numbers.is_empty();
    let runs = &source.session.runs;
    let pooled = || -> Result<Metrics> {
        ensure_related(&source.session, &source.numbers, named)?;
        let timing = measured_by(&runs[0], selection.timing);
        ensure!(
            runs.iter()
                .all(|run| measured_by(run, selection.timing) == timing),
            "the labels of only some of them tell generated frames apart, so they have no \
             application timing in common"
        );
        analysis::analyze_runs(runs, timing, window)
            .with_context(|| format!("they have no {} times", timing_name(timing)))
    };
    pooled().with_context(|| format!("Could not pool the runs of {}", source.path.display()))
}

/// Pooled frames only mean something for repeated runs of one application. The streams of one
/// recording present at the same time, so their frames do not add up to a frame rate. A file from
/// another program does not tell those from runs made one after another. `named` says that the user
/// did.
fn ensure_related(session: &Session, numbers: &[usize], named: bool) -> Result<()> {
    let runs = &session.runs;
    ensure!(
        !runs.iter().any(Run::is_synthetic) || runs.iter().all(Run::is_synthetic),
        "Keep measurements and simulations separate when pooling frames"
    );
    let recordings = parallel_groups(session);
    let runs: Vec<(usize, &StreamId)> = numbers
        .iter()
        .copied()
        .zip(runs.iter().map(|run| &run.id))
        .collect();
    for (index, (number, stream)) in runs.iter().enumerate() {
        for ((other_number, other), recording) in runs[..index].iter().zip(&recordings) {
            ensure!(
                same_name(&other.application, &stream.application),
                "run {other_number} is of '{}' and run {number} of '{}'. Choose the runs of one \
                 application with --run",
                other.application,
                stream.application
            );
            // The parts that a cut leaves of one stream did follow each other.
            let is_same_time =
                recording.is_some() && *recording == recordings[index] && other != stream;
            ensure!(
                named || !is_same_time,
                "runs {other_number} and {number} were recorded at the same time, so their frames \
                 do not add up to a frame rate. Choose the runs to pool with --run"
            );
            ensure!(
                named || other.pid != stream.pid || other.swap_chain == stream.swap_chain,
                "runs {other_number} and {number} are two swap chains of one process, which may \
                 have presented at the same time. If they were recorded one after another, name \
                 the runs with --run"
            );
        }
    }
    Ok(())
}

/// The sensors with the filter in their name or type, but not those without a reading in the part.
fn read_sensors<'a>(run: &'a Run, filter: &str, window: Option<Window>) -> Vec<SensorReport<'a>> {
    run.sensors
        .iter()
        .filter(|track| {
            track.name.to_lowercase().contains(filter) || track.kind.to_lowercase().contains(filter)
        })
        .filter_map(|track| {
            Some(SensorReport {
                key: &track.key,
                name: &track.name,
                kind: &track.kind,
                unit: &track.unit,
                summary: sensors::summarize(track, window)?,
            })
        })
        .collect()
}

impl Report<'_> {
    fn text(&self) -> String {
        let requested = timing_name(self.timing);
        let others: Vec<String> = self
            .runs
            .iter()
            .filter(|run| run.timing != self.timing)
            .map(|run| format!("{} for run {}", timing_name(run.timing), run.run))
            .collect();
        let timing = if others.is_empty() {
            requested.to_owned()
        } else {
            format!("{requested}, but {}", others.join(", "))
        };
        let mut own = ORIGIN.to_vec();
        own.retain(|(_, of)| {
            let differ = |pair: &[RunReport]| of(&pair[0].origin) != of(&pair[1].origin);
            self.runs.windows(2).any(differ)
        });
        let common = |name: &str, text| {
            let is_own = own.iter().any(|(own, _)| *own == name);
            if is_own { "" } else { text }
        };
        let mut text = fields(&[
            ("File", self.file.as_str()),
            ("Title", self.title),
            ("Recorded", common("Recorded", self.created)),
            ("CPU", common("CPU", self.cpu)),
            ("GPU", common("GPU", self.gpu)),
            ("Timing", timing.as_str()),
            ("Range", range_text(self.range).as_str()),
        ]);
        if !own.is_empty() {
            let mut columns = vec![("Run", Align::Right)];
            columns.extend(own.iter().map(|(name, _)| (*name, Align::Left)));
            let mut origins = Table::new(columns);
            for run in &self.runs {
                let mut cells = vec![run.run.to_string()];
                cells.extend(own.iter().map(|(_, of)| match of(&run.origin) {
                    "" => "-".to_owned(),
                    text => text.to_owned(),
                }));
                origins.row(cells);
            }
            let _ = write!(text, "\n{origins}");
        }

        let mut columns = vec![
            ("Run", Align::Right),
            ("Application", Align::Left),
            ("PID", Align::Right),
            ("From s", Align::Right),
            ("To s", Align::Right),
            ("Frames", Align::Right),
        ];
        columns.extend(RATES.map(|(title, _)| (title, Align::Right)));
        let mut rates = Table::new(columns);
        let mut columns = vec![("Run", Align::Right)];
        columns.extend(TIMES.map(|(title, _)| (title, Align::Right)));
        columns.extend([("Stutters", Align::Right), ("Missing", Align::Right)]);
        let mut times = Table::new(columns);

        for run in &self.runs {
            let mut cells = vec![
                run.run.to_string(),
                if run.synthetic {
                    format!("{} [synthetic]", self.stream_text(run.stream))
                } else {
                    self.stream_text(run.stream)
                },
                run.stream.pid.to_string(),
                fixed(run.extent.start_s, 3),
                fixed(run.extent.end_s, 3),
                run.extent.frames.to_string(),
            ];
            cells.extend(figures(&RATES, run.metrics.as_ref(), 1));
            rates.row(cells);
            times.row(time_cells(run.run.to_string(), run.metrics.as_ref()));
        }
        if let Some(pooled) = &self.aggregate {
            let frames: usize = self.runs.iter().map(|run| run.extent.frames).sum();
            let mut cells = vec![String::new(); 5];
            cells[0] = "all".into();
            cells.push(frames.to_string());
            cells.extend(figures(&RATES, Some(pooled), 1));
            rates.row(cells);
            times.row(time_cells("all".into(), Some(pooled)));
        }
        let _ = write!(text, "\n{rates}\n{times}");

        for run in &self.runs {
            if let Some(note) = run.metrics.as_ref().and_then(Metrics::sample_warning) {
                let _ = writeln!(text, "\nRun {} · {note}", run.run);
            }
            if let Some(s) = &run.pacing {
                let step = |value: Option<f64>| {
                    value.map_or_else(|| "-".to_owned(), |number| fixed(number, 3))
                };
                let _ = writeln!(
                    text,
                    "\nPacing of run {} at {} FPS ({:.3} ms)",
                    run.run, s.target_fps, s.period_ms
                );
                let _ = writeln!(
                    text,
                    "Over budget  {} of {} frames ({:.2}%), {:.2}% of time, {:.3} ms total excess (1 µs allowance)",
                    s.over.frames, s.valid, s.over.frames_pct, s.over.time_pct, s.excess_ms
                );
                let _ = writeln!(
                    text,
                    "Late streaks  up to {} consecutive frames, longest duration {:.3} ms",
                    s.longest_over_frames, s.longest_over_ms
                );
                let _ = writeln!(
                    text,
                    "Frame time changes  mean {} ms, P99 {} ms, maximum {} ms",
                    step(s.mean_step_ms),
                    step(s.p99_step_ms),
                    step(s.max_step_ms)
                );
                let _ = writeln!(
                    text,
                    "Change counts  <2 ms {}, 2 to <4 ms {}, 4 to <8 ms {}, 8 to <12 ms {}, >=12 ms {}",
                    s.step_counts[0],
                    s.step_counts[1],
                    s.step_counts[2],
                    s.step_counts[3],
                    s.step_counts[4]
                );
            }
            if let Some(sensors) = &run.sensors
                && !sensors.is_empty()
            {
                let _ = write!(
                    text,
                    "\nSensors of run {}\n{}",
                    run.run,
                    sensor_table(sensors)
                );
            }
        }
        text
    }

    /// The application of a run. The swap chain is added where the process has several.
    fn stream_text(&self, stream: &StreamId) -> String {
        let several = self.runs.iter().any(|run| {
            let other = run.stream;
            other.pid == stream.pid && other.swap_chain != stream.swap_chain
        });
        if several {
            format!("{} {}", stream.application, stream.swap_chain)
        } else {
            stream.application.clone()
        }
    }
}

/// One cell for every figure, with a dash in each where a run has no metrics.
fn figures(figures: &[(&str, Metric)], metrics: Option<&Metrics>, decimals: usize) -> Vec<String> {
    let value = |metric: Metric| metrics.map_or(f64::NAN, |metrics| metric.of(metrics));
    figures
        .iter()
        .map(|(_, metric)| fixed(value(*metric), decimals))
        .collect()
}

fn time_cells(run: String, metrics: Option<&Metrics>) -> Vec<String> {
    let mut cells = vec![run];
    cells.extend(figures(&TIMES, metrics, 2));
    match metrics {
        Some(metrics) => cells.extend([
            metrics.stutter_count.to_string(),
            metrics.missing.to_string(),
        ]),
        None => cells.extend([String::from("-"), String::from("-")]),
    }
    cells
}

fn sensor_table(sensors: &[SensorReport]) -> Table {
    let mut table = Table::new(vec![
        ("Sensor", Align::Left),
        ("Type", Align::Left),
        ("Unit", Align::Left),
        ("Mean", Align::Right),
        ("Min", Align::Right),
        ("Max", Align::Right),
        ("P95", Align::Right),
        ("Readings", Align::Right),
        ("Missing", Align::Right),
        ("Coverage %", Align::Right),
    ]);
    for sensor in sensors {
        let summary = &sensor.summary;
        // Volts need more decimals than megahertz.
        let decimals = match summary.min.abs().max(summary.max.abs()) {
            largest if largest >= 1000.0 => 0,
            largest if largest >= 10.0 => 1,
            _ => 3,
        };
        table.row(vec![
            sensor.name.into(),
            sensor.kind.into(),
            sensor.unit.into(),
            fixed(summary.mean, decimals),
            fixed(summary.min, decimals),
            fixed(summary.max, decimals),
            fixed(summary.p95, decimals),
            summary.valid.to_string(),
            summary.missing.to_string(),
            fixed(100.0 * summary.coverage, 1),
        ]);
    }
    table
}

/// What `compare` found. The first row is the baseline.
#[derive(Debug, Serialize)]
struct Comparison {
    timing: Timing,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_timing: Option<Timing>,
    range: Option<Span>,
    rows: Vec<Row>,
}

/// A run, or the pooled runs of a capture.
#[derive(Debug, Serialize)]
struct Row {
    file: String,
    runs: Vec<usize>,
    application: String,
    synthetic: bool,
    /// The time from the first to the last frame, added up for pooled runs.
    length_s: f64,
    /// The timing it was measured by, see [`measured_by`].
    timing: Timing,
    metrics: Option<Metrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pacing: Option<analysis::Consistency>,
    /// How far each figure lies above or below that of the first row, in percent.
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "as_map")]
    change_pct: Vec<(Metric, f64)>,
}

fn as_map<S: Serializer>(changes: &[(Metric, f64)], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_map(changes.iter().copied())
}

pub(super) fn compare(args: &CompareArgs) -> Result<()> {
    let selection = &args.selection;
    let mut rows = Vec::new();
    for file in &args.files {
        let source = Source::open(file, &selection.runs.numbers)?;
        let window = window(&source, selection)?;
        let mut measured = Vec::new();
        for (number, run) in source.runs() {
            let (timing, metrics, _) = measure(&source, number, run, selection.timing, window);
            let pacing = args
                .pacing
                .and_then(|fps| analysis::run_consistency(run, timing, window, fps));
            measured.push(Row {
                file: show(file),
                runs: vec![number],
                application: run.id.application.clone(),
                synthetic: run.is_synthetic(),
                length_s: extent(run, window).length_s(),
                timing,
                metrics,
                pacing,
                change_pct: Vec::new(),
            });
        }
        if args.aggregate {
            let metrics = pool(&source, selection, window)?;
            measured = vec![Row {
                runs: source.numbers.clone(),
                length_s: measured.iter().map(|row| row.length_s).sum(),
                metrics: Some(metrics),
                ..measured.swap_remove(0)
            }];
        }
        rows.append(&mut measured);
    }
    let comparison = Comparison::new(selection.timing, selection.range, rows)?;
    if args.json {
        print_json(&comparison)
    } else {
        print(&comparison.text())
    }
}

impl Comparison {
    fn new(timing: Timing, range: Option<Span>, mut rows: Vec<Row>) -> Result<Self> {
        ensure!(
            rows.len() > 1,
            "A comparison needs a second run. Name another capture"
        );
        let effective = rows[0].timing;
        ensure!(
            rows.iter().all(|row| row.timing == effective),
            "The runs use different timing sources. Some lack separate application timing. Choose --timing present or --timing display for a common clock."
        );
        let baseline = rows[0].metrics.clone().with_context(|| {
            format!(
                "The first run is the baseline, but it has no {} times",
                timing_name(timing)
            )
        })?;
        for row in &mut rows[1..] {
            if let Some(metrics) = &row.metrics {
                row.change_pct = change_pct(&baseline, metrics);
            }
        }
        Ok(Self {
            timing: effective,
            requested_timing: (timing != effective).then_some(timing),
            range,
            rows,
        })
    }

    fn text(&self) -> String {
        let name = |file: &str| match Path::new(file).file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => file.to_owned(),
        };
        let rows = &self.rows;
        // The names of the files are enough unless two captures share one.
        let same = |a: &Row, b: &Row| a.file != b.file && same_name(&name(&a.file), &name(&b.file));
        let ambiguous = rows.iter().any(|a| rows.iter().any(|b| same(a, b)));
        // So is one line for the application unless there are several.
        let application = rows[0].application.as_str();
        let mixed = rows
            .iter()
            .any(|row| !same_name(&row.application, application));

        let mut columns = vec![("Capture", Align::Left), ("Run", Align::Right)];
        if mixed {
            columns.push(("Application", Align::Left));
        }
        columns.push(("Seconds", Align::Right));
        for (title, _) in RATES {
            columns.extend([(title, Align::Right), ("+/- %", Align::Right)]);
        }
        let mut table = Table::new(columns);
        for row in rows {
            let runs: Vec<String> = row.runs.iter().map(usize::to_string).collect();
            let file = if ambiguous {
                row.file.clone()
            } else {
                name(&row.file)
            };
            let mut cells = vec![
                if row.synthetic {
                    format!("{file} [synthetic]")
                } else {
                    file
                },
                runs.join("+"),
            ];
            if mixed {
                cells.push(row.application.clone());
            }
            cells.push(fixed(row.length_s, 2));
            let values = figures(&RATES, row.metrics.as_ref(), 1);
            for (value, (_, metric)) in values.into_iter().zip(RATES) {
                let change = row.change_pct.iter().find(|(of, _)| *of == metric);
                cells.push(value);
                cells.push(match change {
                    Some((_, percent)) => format!("{percent:+.1}"),
                    None => String::new(),
                });
            }
            table.row(cells);
        }
        let head = fields(&[
            ("Timing", timing_name(self.timing)),
            ("Range", range_text(self.range).as_str()),
            ("Application", if mixed { "" } else { application }),
        ]);
        let mut text = format!("{head}\n{table}\nChanges are relative to the first row.\n");
        for (index, row) in rows.iter().enumerate() {
            if let Some(note) = row.metrics.as_ref().and_then(Metrics::sample_warning) {
                let _ = writeln!(text, "Row {} · {note}", index + 1);
            }
        }
        if self.requested_timing.is_some() {
            text.push_str("Application timing was unavailable. All rows use present timing.\n");
        }
        if let Some(reference) = rows.iter().find_map(|row| row.pacing.as_ref()) {
            let mut pacing = Table::new(vec![
                ("Capture", Align::Left),
                ("Run", Align::Right),
                ("Mean step ms", Align::Right),
                ("P99 step ms", Align::Right),
                ("Mean error ms", Align::Right),
                ("Late %", Align::Right),
                ("Late time %", Align::Right),
                ("Streak", Align::Right),
            ]);
            for row in rows {
                let file = if ambiguous {
                    row.file.clone()
                } else {
                    name(&row.file)
                };
                let mut cells = vec![file, row.runs[0].to_string()];
                if let Some(s) = &row.pacing {
                    let step = |v: Option<f64>| v.map_or_else(|| "-".into(), |v| fixed(v, 3));
                    cells.extend([
                        step(s.mean_step_ms),
                        step(s.p99_step_ms),
                        fixed(s.mean_absolute_error_ms, 3),
                        fixed(s.over.frames_pct, 2),
                        fixed(s.over.time_pct, 2),
                        s.longest_over_frames.to_string(),
                    ]);
                } else {
                    cells.extend(std::iter::repeat_n("-".to_owned(), 6));
                }
                pacing.row(cells);
            }
            let _ = writeln!(
                text,
                "\nFrame pacing at {} FPS ({:.3} ms)\n{pacing}",
                reference.target_fps, reference.period_ms
            );
            text.push_str("Step measures the absolute change between adjacent frame times. Streak counts consecutive frames more than 1 µs late.\n");
        }
        text
    }
}

/// A baseline of 0 has no percentage.
fn change_pct(baseline: &Metrics, metrics: &Metrics) -> Vec<(Metric, f64)> {
    edit::deltas(baseline, metrics)
        .into_iter()
        .filter_map(|delta| Some((delta.metric, delta.change_pct?)))
        .collect()
}

/// One line for every field that says something.
fn fields(fields: &[(&str, &str)]) -> String {
    let mut text = String::new();
    for (label, value) in fields {
        if !value.trim().is_empty() {
            let _ = writeln!(text, "{label:<13}{}", printable(value));
        }
    }
    text
}

fn range_text(range: Option<Span>) -> String {
    match range.map(|range| (range.start_s, range.end_s)) {
        Some((Some(start), Some(end))) => format!("{start} to {end} s"),
        Some((Some(start), None)) => format!("from {start} s"),
        Some((None, Some(end))) => format!("up to {end} s"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::args::Runs;
    use super::*;
    use crate::model::{Frame, Sample, SensorTrack, Session};

    /// Frames of 10 ms, labelled as generated in turn when there are any.
    fn run(application: &str, pid: u32, swap_chain: &str, generated: bool) -> Run {
        let frame = |index: u32| Frame {
            time_s: f64::from(index) / 100.0,
            present_ms: Some(10.0),
            frame_type: (generated && index % 2 == 1).then(|| "AMD FSR-FG".to_owned()),
            ..Frame::default()
        };
        Run {
            id: StreamId {
                application: application.into(),
                pid,
                swap_chain: swap_chain.into(),
            },
            frames: (0..=100).map(frame).collect(),
            ..Run::default()
        }
    }

    fn source(runs: Vec<Run>) -> Source {
        Source {
            path: "run.json".into(),
            numbers: (1..=runs.len()).collect(),
            notes: Vec::new(),
            session: Session {
                runs,
                ..Session::default()
            },
        }
    }

    fn selection(timing: Timing, numbers: &[usize]) -> Selection {
        Selection {
            timing,
            range: None,
            runs: Runs {
                numbers: numbers.to_vec(),
            },
        }
    }

    fn evaluated(number: usize, run: &Run, metrics: Option<Metrics>) -> RunReport<'_> {
        RunReport {
            run: number,
            stream: &run.id,
            runtime: &run.runtime,
            synthetic: run.is_synthetic(),
            origin: Origin::default(),
            extent: extent(run, None),
            timing: Timing::Present,
            metrics,
            pacing: None,
            presentation_pattern: None,
            sensors: Some(read_sensors(run, "power", None)),
        }
    }

    fn row(file: &str, application: &str, fps: f64) -> Row {
        Row {
            file: file.into(),
            runs: vec![1],
            application: application.into(),
            synthetic: false,
            length_s: 60.0,
            timing: Timing::Present,
            metrics: Some(Metrics {
                valid: 6000,
                avg_fps: fps,
                ..Metrics::default()
            }),
            pacing: None,
            change_pct: Vec::new(),
        }
    }

    #[test]
    fn only_runs_that_belong_together_are_pooled() {
        let pooled = |runs: Vec<Run>, numbers: &[usize]| {
            pool(&source(runs), &selection(Timing::Present, numbers), None)
        };
        let restarted = vec![
            run("Game.exe", 7, "A", false),
            run("game.exe", 8, "B", false),
        ];
        let metrics = pooled(restarted, &[]).unwrap();
        assert_eq!((metrics.valid, metrics.avg_fps.round()), (202, 100.0));

        // Two swap chains of a process may be streams of one recording.
        let streams = || {
            vec![
                run("game.exe", 7, "A", false),
                run("game.exe", 7, "B", false),
            ]
        };
        assert!(pooled(streams(), &[]).is_err());
        assert!(pooled(streams(), &[1, 2]).is_ok());

        let mixed = vec![
            run("game.exe", 7, "A", false),
            run("dwm.exe", 8, "B", false),
        ];
        assert!(pooled(mixed, &[1, 2]).is_err());
    }

    #[test]
    fn application_timing_is_only_reported_where_it_was_measured() {
        let labelled = run("game.exe", 7, "A", true);
        let plain = run("game.exe", 8, "B", false);
        assert_eq!(
            measured_by(&labelled, Timing::Application),
            Timing::Application
        );
        assert_eq!(measured_by(&plain, Timing::Application), Timing::Present);
        assert_eq!(measured_by(&plain, Timing::Display), Timing::Display);

        // 50 FPS of one and 100 FPS of the other are no common frame rate.
        let runs = source(vec![labelled, plain]);
        assert!(pool(&runs, &selection(Timing::Application, &[]), None).is_err());
    }

    #[test]
    fn bursts_of_presents_are_noticed() {
        let mut run = run("game.exe", 7, "A", false);
        assert!(!analysis::presentation_pattern(&run, None).caution());
        for (index, frame) in run.frames.iter_mut().enumerate() {
            frame.present_ms = Some(if index % 2 == 1 { 0.1 } else { 19.9 });
        }
        assert!(analysis::presentation_pattern(&run, None).caution());
    }

    #[test]
    fn a_comparison_needs_a_baseline_and_something_to_compare() {
        let compared = |rows| Comparison::new(Timing::Present, None, rows);
        assert!(compared(vec![row("a.json", "game.exe", 100.0)]).is_err());
        let mut unmeasured = row("a.json", "game.exe", 100.0);
        unmeasured.metrics = None;
        assert!(compared(vec![unmeasured, row("b.json", "game.exe", 100.0)]).is_err());
    }

    #[test]
    fn a_short_comparison_row_is_identified_without_changing_the_data() {
        let mut short = row("short.json", "game.exe", 99.0);
        short.metrics.as_mut().unwrap().valid = 45;
        let rows = vec![row("long.json", "game.exe", 100.0), short];
        let comparison = Comparison::new(Timing::Present, None, rows).unwrap();
        let text = comparison.text();
        assert!(
            text.contains("Row 2 · Fewer than 100 valid intervals"),
            "{text}"
        );
        assert!(!text.contains("Row 1 ·"));
        assert_eq!(comparison.rows[1].metrics.as_ref().unwrap().valid, 45);
    }

    #[test]
    fn changes_are_relative_to_the_first_row() {
        let rows = vec![
            row("old/run.json", "game.exe", 100.0),
            row("new/run.json", "game.exe", 95.0),
        ];
        let comparison = Comparison::new(Timing::Present, None, rows).unwrap();

        let json = serde_json::to_value(&comparison).unwrap();
        assert_eq!(json["timing"], "present");
        assert!(json["rows"][0].get("change_pct").is_none());
        let changes = json["rows"][1]["change_pct"].as_object().unwrap();
        let change = changes["avg_fps"].as_f64().unwrap();
        assert!((change + 5.0).abs() < 1e-9, "{change}");
        assert!(!changes.contains_key("p1_fps"), "0 has no percentage");

        let text = comparison.text();
        assert!(text.contains("-5.0"), "{text}");
        // Both files have the same name, so their folders tell them apart.
        assert!(text.contains("old/run.json") && text.contains("new/run.json"));
        assert!(text.contains("Application  game.exe"), "{text}");
    }

    #[test]
    fn a_report_names_streams_sensors_and_what_is_missing() {
        let mut main = run("game.exe", 7, "0xA1", false);
        main.sensors = vec![SensorTrack {
            key: "gpu/power".into(),
            name: "GPU Power".into(),
            kind: "Power".into(),
            unit: "W".into(),
            samples: (0..=4_u32)
                .map(|index| Sample {
                    time_s: f64::from(index) / 4.0,
                    value: Some(250.0),
                })
                .collect(),
        }];
        let other = run("game.exe", 7, "0xB2", false);
        let report = Report {
            file: "run.json".into(),
            title: "Game",
            created: "",
            cpu: "",
            gpu: "",
            timing: Timing::Present,
            range: Some("..1".parse().unwrap()),
            runs: vec![
                evaluated(1, &main, analysis::analyze(&main, Timing::Present, None)),
                evaluated(2, &other, None),
            ],
            aggregate: None,
            warnings: &[],
        };

        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["range"]["end_s"], 1.0);
        assert!(json["range"]["start_s"].is_null());
        let run = &json["runs"][0];
        assert_eq!(run["pid"], 7);
        assert_eq!(run["frames"], 101);
        assert_eq!(run["sensors"][0]["mean"], 250.0);
        assert!(json["runs"][1]["metrics"].is_null());

        let text = report.text();
        for expected in [
            "game.exe 0xA1",
            "game.exe 0xB2",
            "Run 1 · Fewer than 1,000 valid intervals",
            "up to 1 s",
            "GPU Power",
            "100.0",
        ] {
            assert!(text.contains(expected), "no {expected} in\n{text}");
        }
        assert!(!text.contains("CPU"), "a field without a value\n{text}");
    }
}
