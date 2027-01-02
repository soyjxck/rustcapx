//! Tables for spreadsheets and for tools that read CSV.
//!
//! Both have commas, decimal points and the line ends of RFC 4180. Missing values are empty,
//! except for the explicit unknown-drop marker in the raw frame table.

use super::numbers::{exact, rounded};
use super::summary::{RunSummary, Source, Summary};
use crate::model::{Frame, Metrics, Run};
use anyhow::{Context, Result};
use csv::{Terminator, Writer, WriterBuilder};
use std::borrow::Cow;

/// Excel takes a CSV file for the code page of the system unless it starts with this.
const BYTE_ORDER_MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// What identifies a raw export wherever the file ends up. It stands in a column of its own, so the
/// header stays the first line, and in the first row only.
const NOTICE_TITLE: &str = "RawExportNotice";
const NOTICE: &str = "Raw frame data with the program name, process ID and swap chain address. \
                      Share a summary export instead.";
/// Goes with the notice if the run has measurements that the table has no column for.
const NO_TRACKS: &str = " Sensors and further latencies, such as click to photon, are only in the \
                         sensor export.";

struct SummaryColumn {
    title: &'static str,
    cell: fn(&Summary, &RunSummary) -> String,
}

/// One row describes one run. The results come first, and the columns are the same in every file,
/// so rows of several files can stand below each other. A new column therefore goes to the end.
const SUMMARY_COLUMNS: &[SummaryColumn] = &[
    SummaryColumn {
        title: "Run",
        cell: |_, run| run.number.to_string(),
    },
    SummaryColumn {
        title: "Record",
        cell: |summary, _| text(&summary.title).into_owned(),
    },
    SummaryColumn {
        title: "Taken from",
        cell: |_, run| label(run.source.as_deref()),
    },
    SummaryColumn {
        title: "Program",
        cell: |_, run| label(run.application.as_deref()),
    },
    SummaryColumn {
        title: "Timing",
        cell: |_, run| Source::of(run.timing).name.to_owned(),
    },
    SummaryColumn {
        title: "Average FPS",
        cell: |_, run| metric(run, |metrics| metrics.avg_fps),
    },
    SummaryColumn {
        title: "P1 FPS",
        cell: |_, run| metric(run, |metrics| metrics.p1_fps),
    },
    SummaryColumn {
        title: "P0.1 FPS",
        cell: |_, run| metric(run, |metrics| metrics.p01_fps),
    },
    SummaryColumn {
        title: "1% low average FPS",
        cell: |_, run| metric(run, |metrics| metrics.low1_fps),
    },
    SummaryColumn {
        title: "0.1% low average FPS",
        cell: |_, run| metric(run, |metrics| metrics.low01_fps),
    },
    SummaryColumn {
        title: "Mean frame time (ms)",
        cell: |_, run| metric(run, |metrics| metrics.mean_ms),
    },
    SummaryColumn {
        title: "P99 frame time (ms)",
        cell: |_, run| metric(run, |metrics| metrics.p99_ms),
    },
    SummaryColumn {
        title: "P99.9 frame time (ms)",
        cell: |_, run| metric(run, |metrics| metrics.p999_ms),
    },
    SummaryColumn {
        title: "Fastest frame (ms)",
        cell: |_, run| metric(run, |metrics| metrics.min_ms),
    },
    SummaryColumn {
        title: "Slowest frame (ms)",
        cell: |_, run| metric(run, |metrics| metrics.max_ms),
    },
    SummaryColumn {
        title: "Standard deviation (ms)",
        cell: |_, run| metric(run, |metrics| metrics.stddev_ms),
    },
    SummaryColumn {
        title: "Stutters",
        cell: |_, run| counted(run.metrics.as_ref().map(|metrics| metrics.stutter_count)),
    },
    SummaryColumn {
        title: "Stutter time (ms)",
        cell: |_, run| metric(run, |metrics| metrics.stutter_ms),
    },
    SummaryColumn {
        title: "Stutter share of time (%)",
        cell: |_, run| metric(run, |metrics| metrics.stutter_pct),
    },
    SummaryColumn {
        title: "Valid intervals",
        cell: |_, run| counted(run.metrics.as_ref().map(|metrics| metrics.valid)),
    },
    SummaryColumn {
        title: "Missing intervals",
        cell: |_, run| counted(run.metrics.as_ref().map(|metrics| metrics.missing)),
    },
    SummaryColumn {
        title: "Recorded frames",
        cell: |_, run| run.frames.to_string(),
    },
    SummaryColumn {
        title: "Frames marked as dropped",
        cell: |_, run| counted(run.dropped),
    },
    SummaryColumn {
        title: "Length (s)",
        cell: |_, run| number(run.length_s),
    },
    SummaryColumn {
        title: "Gaps",
        cell: |_, run| run.gaps.0.to_string(),
    },
    SummaryColumn {
        title: "Gap time (s)",
        cell: |_, run| rounded(run.gaps.1),
    },
    SummaryColumn {
        title: "GPU busy mean (ms)",
        cell: |_, run| reading(run, "gpu_busy"),
    },
    SummaryColumn {
        title: "CPU busy mean (ms)",
        cell: |_, run| reading(run, "cpu_busy"),
    },
    SummaryColumn {
        title: "PC latency mean (ms)",
        cell: |_, run| reading(run, "pc_latency"),
    },
    SummaryColumn {
        title: "Absolute animation error mean (ms)",
        cell: |_, run| reading(run, "animation_error"),
    },
    SummaryColumn {
        title: "FPS per 10 W GPU power",
        cell: |_, run| number(run.fps_per_10w),
    },
    SummaryColumn {
        title: "Graphics API",
        cell: |_, run| label(run.runtime.as_deref()),
    },
    SummaryColumn {
        title: "Edits",
        cell: |_, run| run.edits.to_string(),
    },
    SummaryColumn {
        title: "Captured",
        cell: |_, run| run.captured.map_or_else(String::new, |day| day.to_string()),
    },
    SummaryColumn {
        title: "CPU",
        cell: |_, run| label(run.cpu.as_deref()),
    },
    SummaryColumn {
        title: "GPU",
        cell: |_, run| label(run.gpu.as_deref()),
    },
    SummaryColumn {
        title: "Synthetic",
        cell: |_, run| run.synthetic.to_string(),
    },
    SummaryColumn {
        title: "GPU power sensor",
        cell: |_, run| label(run.power_sensor()),
    },
    SummaryColumn {
        title: "Frames labelled as generated",
        cell: |_, run| counted(run.generated),
    },
    SummaryColumn {
        title: "Reported frame generation (x)",
        cell: |_, run| number(run.pattern.peak_reported_multiplier),
    },
    SummaryColumn {
        title: "Presents per burst",
        cell: |_, run| number(run.pattern.estimated_presents_per_burst),
    },
];

pub(super) fn summary(summary: &Summary) -> Result<Vec<u8>> {
    let mut table = table(BYTE_ORDER_MARK.to_vec());
    table.write_record(SUMMARY_COLUMNS.iter().map(|column| column.title))?;
    for run in &summary.runs {
        table.write_record(
            SUMMARY_COLUMNS
                .iter()
                .map(|column| (column.cell)(summary, run)),
        )?;
    }
    finish(table)
}

struct FrameColumn {
    title: &'static str,
    cell: for<'a> fn(&'a Run, &'a Frame) -> Cow<'a, str>,
}

/// The names are those of PresentMon, so the tools for its logs can read the file, and so can this
/// app, which gets every value back. `QPCTimeInMs` is the exception: PresentMon's own name for that
/// clock would make importers place the frames by it, also where only some of them have one.
const FRAME_COLUMNS: &[FrameColumn] = &[
    FrameColumn {
        title: "Application",
        cell: |run, _| text(&run.id.application),
    },
    FrameColumn {
        // 0 stands for an unknown process, and a reader of the column needs a number.
        title: "ProcessID",
        cell: |run, _| run.id.pid.to_string().into(),
    },
    FrameColumn {
        title: "SwapChainAddress",
        cell: |run, _| text(&run.id.swap_chain),
    },
    FrameColumn {
        title: "PresentRuntime",
        cell: |run, _| text(&run.runtime),
    },
    FrameColumn {
        title: "SyncInterval",
        cell: |_, frame| whole(frame.sync_interval),
    },
    FrameColumn {
        title: "LayerIndex",
        cell: |_, frame| whole(frame.layer),
    },
    FrameColumn {
        title: "AllowsTearing",
        cell: |_, frame| flag(frame.tearing),
    },
    FrameColumn {
        title: "PresentMode",
        cell: |_, frame| text(frame.present_mode.as_deref().unwrap_or_default()),
    },
    FrameColumn {
        title: "FrameType",
        cell: |_, frame| text(frame.frame_type.as_deref().unwrap_or_default()),
    },
    FrameColumn {
        title: "TimeInSeconds",
        cell: |_, frame| measured(Some(frame.time_s)),
    },
    FrameColumn {
        title: "MsBetweenPresents",
        cell: |_, frame| measured(frame.present_ms),
    },
    FrameColumn {
        title: "MsBetweenDisplayChange",
        cell: |_, frame| measured(frame.display_ms),
    },
    FrameColumn {
        title: "MsInPresentAPI",
        cell: |_, frame| measured(frame.in_present_ms),
    },
    FrameColumn {
        title: "MsUntilRenderComplete",
        cell: |_, frame| measured(frame.render_complete_ms),
    },
    FrameColumn {
        title: "MsUntilDisplayed",
        cell: |_, frame| measured(frame.until_displayed_ms),
    },
    FrameColumn {
        title: "MsPCLatency",
        cell: |_, frame| measured(frame.latency_ms),
    },
    FrameColumn {
        title: "MsCPUBusy",
        cell: |_, frame| measured(frame.cpu_busy_ms),
    },
    FrameColumn {
        title: "MsGPUBusy",
        cell: |_, frame| measured(frame.gpu_busy_ms),
    },
    FrameColumn {
        title: "MsAnimationError",
        cell: |_, frame| measured(frame.animation_ms),
    },
    FrameColumn {
        title: "QPCTimeInMs",
        cell: |_, frame| measured(frame.qpc_ms),
    },
    FrameColumn {
        title: "Dropped",
        // Never empty. `DROPPED_UNKNOWN` tells which of the zeros are no answer.
        cell: |_, frame| flag(Some(frame.dropped.unwrap_or_default())),
    },
];

/// Stands behind `Dropped` if the run has a frame that does not say whether it was dropped, with a
/// 1 for every such frame.
///
/// The original CapFrameX takes any `Dropped` that is no whole number for a dropped frame, also an
/// empty one. The column has to be there though: without it, the original lists the record without
/// its game, date and length.
const DROPPED_UNKNOWN: FrameColumn = FrameColumn {
    title: crate::csv_import::DROPPED_UNKNOWN,
    cell: |_, frame| flag(Some(frame.dropped.is_none())),
};

pub(super) fn frames(run: &Run) -> Result<Vec<u8>> {
    let has_unknown = run.frames.iter().any(|frame| frame.dropped.is_none());
    let marker = has_unknown.then_some(&DROPPED_UNKNOWN);
    let columns: Vec<&FrameColumn> = FRAME_COLUMNS.iter().chain(marker).collect();

    let mut samples = run.sensors.iter().flat_map(|track| &track.samples);
    let has_readings = samples.any(|sample| sample.value.is_some());
    let notice = [NOTICE, if has_readings { NO_TRACKS } else { "" }].concat();

    let mut table = table(Vec::with_capacity(512 + 192 * run.frames.len()));
    let titles = columns.iter().map(|column| column.title);
    table.write_record(titles.chain([NOTICE_TITLE]))?;
    for (index, frame) in run.frames.iter().enumerate() {
        for column in &columns {
            table.write_field((column.cell)(run, frame).as_bytes())?;
        }
        table.write_field(if index == 0 { &notice } else { "" })?;
        // Ends the row.
        table.write_record(None::<&[u8]>)?;
    }
    finish(table)
}

fn table(start: Vec<u8>) -> Writer<Vec<u8>> {
    WriterBuilder::new()
        .terminator(Terminator::CRLF)
        .from_writer(start)
}

fn finish(table: Writer<Vec<u8>>) -> Result<Vec<u8>> {
    table.into_inner().context("Could not finish the table")
}

/// Text for a cell, on one line.
///
/// A spreadsheet runs a cell that starts like a formula, also one from a CSV file, and a record can
/// come from anybody. An apostrophe in front keeps it text. The wide forms of the signs count too,
/// since some versions of Excel take them for the usual ones.
///
/// Excel splits a CSV file at the list separator of Windows. That is a semicolon in German, French
/// or Spanish, and then the text behind one is a cell of its own, whatever stands around it.
pub(crate) fn text(value: &str) -> Cow<'_, str> {
    // Tabs and line breaks also start a cell. No name needs them.
    let line = if value.contains(char::is_control) {
        Cow::Owned(value.replace(char::is_control, " "))
    } else {
        Cow::Borrowed(value)
    };
    if !line.split(';').any(is_formula) {
        return line;
    }
    let cells = line.split(';').map(|cell| {
        let mark = if is_formula(cell) { "'" } else { "" };
        [mark, cell].concat()
    });
    Cow::Owned(cells.collect::<Vec<_>>().join(";"))
}

/// Whether a spreadsheet can take a cell for a formula. What it skips at the start does not count,
/// and a quotation mark there can be one around the cell.
fn is_formula(cell: &str) -> bool {
    let start = cell.trim_start_matches(|character: char| {
        character.is_whitespace() || matches!(character, '"' | '\u{feff}')
    });
    start.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
}

fn label(value: Option<&str>) -> String {
    text(value.unwrap_or_default()).into_owned()
}

fn metric(run: &RunSummary, of: fn(&Metrics) -> f64) -> String {
    number(run.metrics.as_ref().map(of))
}

/// The mean of a measurement that comes with every frame.
fn reading(run: &RunSummary, key: &str) -> String {
    let reading = run.readings.iter().find(|reading| reading.key == key);
    number(reading.and_then(|reading| reading.stats.mean))
}

fn number(value: Option<f64>) -> String {
    value.map_or_else(String::new, rounded)
}

fn counted(value: Option<usize>) -> String {
    value.map_or_else(String::new, |count| count.to_string())
}

fn measured(value: Option<f64>) -> Cow<'static, str> {
    value.map_or(Cow::Borrowed(""), |value| Cow::Owned(exact(value)))
}

fn whole(value: Option<i32>) -> Cow<'static, str> {
    value.map_or(Cow::Borrowed(""), |value| Cow::Owned(value.to_string()))
}

fn flag(value: Option<bool>) -> Cow<'static, str> {
    Cow::Borrowed(match value {
        Some(true) => "1",
        Some(false) => "0",
        None => "",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv_import;
    use crate::model::{Sample, SensorTrack, Session, StreamId, Timing};
    use csv::{Reader, StringRecord};

    /// The rows by the titles of their columns.
    fn read(bytes: &[u8]) -> (StringRecord, Vec<StringRecord>) {
        let mut reader = Reader::from_reader(bytes);
        let titles = reader.headers().unwrap().clone();
        let rows = reader.records().collect::<csv::Result<Vec<_>>>().unwrap();
        (titles, rows)
    }

    fn cell<'a>(titles: &StringRecord, row: &'a StringRecord, title: &str) -> &'a str {
        let column = titles.iter().position(|found| found == title);
        &row[column.unwrap_or_else(|| panic!("no column {title}"))]
    }

    fn game() -> Run {
        let frames = (0..40).map(|index| Frame {
            time_s: f64::from(index) / 3.0,
            present_ms: Some(1000.0 / 3.0),
            display_ms: (index != 5).then_some(1000.0 / 3.0),
            gpu_busy_ms: Some(0.1 + 0.2),
            // The first frame lacks what a recorder can only tell from the second one on.
            latency_ms: (index > 0).then_some(41.5),
            qpc_ms: (index > 0).then_some(9_000_000.25 + 333.5 * f64::from(index)),
            layer: (index > 0).then_some(index % 3),
            in_present_ms: Some(0.0),
            until_displayed_ms: Some(12.345_678),
            render_complete_ms: Some(-0.5),
            animation_ms: Some(-0.25),
            dropped: Some(index == 5),
            frame_type: Some("Application".into()),
            present_mode: Some("Hardware: Independent Flip".into()),
            sync_interval: Some(0),
            tearing: Some(true),
            ..Frame::default()
        });
        Run {
            id: StreamId {
                application: "Game, \"Deluxe\".exe".into(),
                pid: 4711,
                swap_chain: "0x000001F2A3B4C5D0".into(),
            },
            runtime: "DXGI".into(),
            frames: frames.collect(),
            ..Run::default()
        }
    }

    #[test]
    fn the_summary_has_one_row_per_run() {
        let mut second = game();
        second.frames.clear();
        let session = Session {
            title: "Über game".into(),
            created: "2026-12-30T01:33:00+01:00".into(),
            runs: vec![game(), second],
            ..Session::default()
        };
        let bytes = summary(&Summary::new(&session, Timing::Present)).unwrap();
        assert!(bytes.starts_with(&BYTE_ORDER_MARK));
        assert!(bytes.ends_with(b"\r\n"));

        let (titles, rows) = read(&bytes);
        assert_eq!(&titles[0], "Run");
        assert_eq!(rows.len(), 2);
        let first = |title: &str| cell(&titles, &rows[0], title);
        assert_eq!(first("Run"), "1");
        assert_eq!(first("Record"), "Über game");
        assert_eq!(first("Program"), "Game, \"Deluxe\".exe");
        assert_eq!(first("Timing"), "Present");
        assert_eq!(first("Average FPS"), "3");
        assert_eq!(first("Mean frame time (ms)"), "333.3333");
        assert_eq!(first("Valid intervals"), "40");
        assert_eq!(first("Frames marked as dropped"), "1");
        assert_eq!(first("Length (s)"), "13");
        assert_eq!(first("Absolute animation error mean (ms)"), "0.25");
        assert_eq!(first("CPU busy mean (ms)"), "");
        assert_eq!(first("Captured"), "2026-12-30");
        assert_eq!(first("Frames labelled as generated"), "0");
        assert_eq!(first("Presents per burst"), "");
        // A run without frames has no results, which is something else than results of 0.
        let second = |title: &str| cell(&titles, &rows[1], title);
        assert_eq!(second("Recorded frames"), "0");
        for title in ["Average FPS", "Stutters", "Valid intervals", "Length (s)"] {
            assert_eq!(second(title), "", "{title}");
        }
    }

    #[test]
    fn titles_are_unique_and_harmless() {
        let summary = SUMMARY_COLUMNS.iter().map(|column| column.title);
        let frames = FRAME_COLUMNS.iter().map(|column| column.title);
        for titles in [summary.collect::<Vec<_>>(), frames.collect()] {
            for (index, title) in titles.iter().enumerate() {
                assert!(!titles[..index].contains(title), "{title}");
                assert!(title.is_ascii() && text(title) == *title, "{title}");
            }
        }
    }

    #[test]
    fn no_text_of_a_record_becomes_a_formula() {
        for formula in [
            "=HYPERLINK(\"http://example.com\")",
            "+1+1",
            "-1+1",
            "@SUM(A1)",
            " \t=1+1",
            "\u{feff}=1+1",
            "＝1+1",
            "－1",
        ] {
            // A tab would start another cell.
            let line = formula.replace('\t', " ");
            assert_eq!(text(formula), format!("'{line}"));
            let mut run = game();
            run.id.application = formula.into();
            run.id.swap_chain = formula.into();
            run.runtime = formula.into();
            run.frames[0].frame_type = Some(formula.into());
            run.frames[0].present_mode = Some(formula.into());
            run.sensors = vec![SensorTrack {
                name: formula.into(),
                samples: vec![Sample::default()],
                ..SensorTrack::default()
            }];

            let (titles, rows) = read(&frames(&run).unwrap());
            for title in [
                "Application",
                "SwapChainAddress",
                "PresentRuntime",
                "FrameType",
                "PresentMode",
            ] {
                assert!(cell(&titles, &rows[0], title).starts_with('\''), "{title}");
            }
            // Numbers stay numbers, also below 0.
            assert_eq!(cell(&titles, &rows[0], "MsAnimationError"), "-0.25");

            let session = Session {
                title: formula.into(),
                cpu: formula.into(),
                gpu: formula.into(),
                runs: vec![run],
                ..Session::default()
            };
            let bytes = summary(&Summary::new(&session, Timing::Present)).unwrap();
            let (_, rows) = read(&bytes);
            let dangerous = ['=', '+', '-', '@', '＝', '＋', '－', '＠'];
            for cell in &rows[0] {
                let is_number = cell.parse::<f64>().is_ok();
                assert!(
                    is_number || !cell.trim_start().starts_with(dangerous),
                    "{cell}"
                );
            }
        }
    }

    #[test]
    fn no_text_becomes_a_formula_where_a_semicolon_separates_the_cells() {
        for (value, expected) in [
            ("Harbor;=1+2;stock", "Harbor;'=1+2;stock"),
            ("a; \u{feff}+1;-2", "a;' \u{feff}+1;'-2"),
            // Behind a quotation mark the cell begins again.
            ("a;\"=1+2", "a;'\"=1+2"),
            ("a\r\n=1+1", "a  =1+1"),
            ("a\n;＠SUM(A1)", "a ;'＠SUM(A1)"),
            ("Harbor; stock = 60-75 FPS", "Harbor; stock = 60-75 FPS"),
        ] {
            assert_eq!(text(value), expected);
        }

        let formulas = "Harbor;=1+2;\"=3+4;\t=5+6\n;=7+8";
        let mut run = game();
        run.id.application = formulas.into();
        run.frames[0].present_mode = Some(formulas.into());
        let session = Session {
            title: formulas.into(),
            cpu: formulas.into(),
            gpu: formulas.into(),
            runs: vec![run],
            ..Session::default()
        };
        let summary = summary(&Summary::new(&session, Timing::Present)).unwrap();
        for table in [summary, frames(&session.runs[0]).unwrap()] {
            // As with the list separator of a German Windows.
            let mut reader = csv::ReaderBuilder::new()
                .delimiter(b';')
                .flexible(true)
                .from_reader(&table[..]);
            let rows = reader.records().collect::<csv::Result<Vec<_>>>().unwrap();
            assert!(rows[0].len() > 4);
            for cell in rows.iter().flatten() {
                assert!(!is_formula(cell), "{cell}");
            }
        }
    }

    #[test]
    fn a_raw_export_says_what_it_is() {
        let bytes = frames(&game()).unwrap();
        assert!(bytes.starts_with(b"Application,ProcessID,SwapChainAddress,"));
        let (titles, rows) = read(&bytes);
        assert_eq!(titles.iter().next_back(), Some(NOTICE_TITLE));
        assert_eq!(cell(&titles, &rows[0], NOTICE_TITLE), NOTICE);
        assert_eq!(cell(&titles, &rows[1], NOTICE_TITLE), "");

        // A latency that came with every frame is no field of it, so the table says where it is.
        let mut measured = game();
        measured.sensors = vec![SensorTrack {
            name: "Click to photon".into(),
            samples: vec![Sample {
                time_s: 0.0,
                value: Some(41.5),
            }],
            ..SensorTrack::default()
        }];
        let (titles, rows) = read(&frames(&measured).unwrap());
        let notice = cell(&titles, &rows[0], NOTICE_TITLE);
        assert!(notice.starts_with(NOTICE) && notice.contains("sensor export"));

        let (titles, rows) = read(&frames(&Run::default()).unwrap());
        assert_eq!(titles.iter().next_back(), Some(NOTICE_TITLE));
        assert!(rows.is_empty());
    }

    #[test]
    fn raw_values_are_exact_and_gaps_stay_empty() {
        let run = game();
        let (titles, rows) = read(&frames(&run).unwrap());
        assert_eq!(rows.len(), run.frames.len());
        for (row, frame) in rows.iter().zip(&run.frames) {
            let number = |title: &str| cell(&titles, row, title).parse::<f64>().ok();
            assert_eq!(number("TimeInSeconds"), Some(frame.time_s));
            assert_eq!(number("MsBetweenPresents"), frame.present_ms);
            assert_eq!(number("MsBetweenDisplayChange"), frame.display_ms);
            assert_eq!(number("MsGPUBusy"), frame.gpu_busy_ms);
            assert_eq!(number("QPCTimeInMs"), frame.qpc_ms);
        }
        assert_eq!(cell(&titles, &rows[5], "MsBetweenDisplayChange"), "");
        assert_eq!(cell(&titles, &rows[5], "Dropped"), "1");
        assert_eq!(cell(&titles, &rows[6], "Dropped"), "0");
        for title in ["MsPCLatency", "LayerIndex", "QPCTimeInMs"] {
            assert_eq!(cell(&titles, &rows[0], title), "", "{title}");
        }
    }

    #[test]
    fn the_app_opens_its_own_raw_export() {
        let mut unknown = game();
        unknown.id.pid = 0;
        unknown.id.swap_chain.clear();
        for run in [game(), unknown] {
            let session = csv_import::read(&frames(&run).unwrap()[..]).unwrap();
            assert_eq!(session.runs.len(), 1);
            let opened = &session.runs[0];
            assert_eq!((&opened.id, &opened.runtime), (&run.id, &run.runtime));
            assert_eq!(opened.frames, run.frames);
        }
    }
}
