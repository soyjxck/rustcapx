//! The raw frames of a run as CSV, read by this crate and by the original CapFrameX.
//!
//! The original does not run here. [`dropped_in_the_original`] and [`LISTED_COLUMNS`] repeat what
//! `RecordManager.ConvertPresentDataLinesToSessionRun` and `FileRecordInfo.StandardIsValid` of
//! version 1.9.3.3 do with the table.

use rustcapx::model::{Frame, Run, Session, StreamId};
use rustcapx::{csv_import, export};
use serde_json::json;

/// The columns of a run in which every frame says whether it was dropped.
const COLUMNS: &str = "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,\
    LayerIndex,AllowsTearing,PresentMode,FrameType,TimeInSeconds,MsBetweenPresents,\
    MsBetweenDisplayChange,MsInPresentAPI,MsUntilRenderComplete,MsUntilDisplayed,MsPCLatency,\
    MsCPUBusy,MsGPUBusy,MsAnimationError,QPCTimeInMs,Dropped,RawExportNotice";

/// Without one of these, the original lists a record without its game, date and length.
const LISTED_COLUMNS: [&str; 5] = [
    "Application",
    "Dropped",
    "TimeInSeconds",
    "MsBetweenPresents",
    "MsBetweenDisplayChange",
];

/// The start of a log that does not say which frames were dropped, as those of PresentMon 2.
const LOG: &str = "Application,ProcessID,SwapChainAddress,TimeInSeconds,MsBetweenPresents,\
    MsBetweenDisplayChange";

/// A run whose frames say this about having been dropped.
fn run_of(dropped: &[Option<bool>]) -> Run {
    let frame = |(index, &dropped): (u32, &Option<bool>)| Frame {
        time_s: f64::from(index) / 100.0,
        present_ms: Some(10.0),
        // Two frames can come on screen together. A dropped one has no such time.
        display_ms: (dropped != Some(true)).then_some(0.0),
        dropped,
        ..Frame::default()
    };
    Run {
        id: StreamId {
            application: "Game.exe".into(),
            pid: 7,
            swap_chain: "0xA1".into(),
        },
        runtime: "DXGI".into(),
        frames: (0..).zip(dropped).map(frame).collect(),
        ..Run::default()
    }
}

fn exported(run: &Run) -> String {
    String::from_utf8(export::frames_csv(run).expect("raw frames")).expect("UTF-8")
}

#[track_caller]
fn import(table: &str) -> Session {
    let session = csv_import::read(table.as_bytes()).expect("a table of frames");
    assert_eq!(session.runs.len(), 1);
    session
}

#[track_caller]
fn failure(table: &str) -> String {
    let error = csv_import::read(table.as_bytes()).expect_err("a damaged table");
    format!("{error:#}")
}

#[track_caller]
fn column(table: &str, name: &str) -> Vec<String> {
    let mut reader = csv::Reader::from_reader(table.as_bytes());
    let titles = reader.headers().expect("header");
    let index = titles.iter().position(|title| title == name);
    let index = index.unwrap_or_else(|| panic!("no column {name}"));
    let rows = reader.records().map(|row| row.expect("row"));
    rows.map(|row| row[index].to_owned()).collect()
}

/// The original takes a frame for dropped unless its cell is the whole number 0. An empty cell is
/// no number.
#[track_caller]
fn dropped_in_the_original(table: &str) -> Vec<bool> {
    let cells = column(table, "Dropped").into_iter();
    cells.map(|cell| cell.parse::<i32>() != Ok(0)).collect()
}

#[test]
fn an_unknown_drop_is_none_in_the_original_and_stays_unknown_here() {
    let dropped = [None, Some(false), Some(true), None];
    let run = run_of(&dropped);
    let table = exported(&run);
    let marked = COLUMNS.replace("Dropped,", "Dropped,DroppedUnknown,");
    assert_eq!(table.lines().next(), Some(marked.as_str()));
    assert_eq!(column(&table, "Dropped"), ["0", "0", "1", "0"]);
    assert_eq!(column(&table, "DroppedUnknown"), ["1", "0", "0", "1"]);
    assert_eq!(
        dropped_in_the_original(&table),
        dropped.map(|dropped| dropped == Some(true))
    );

    let session = import(&table);
    assert_eq!(session.runs[0].frames, run.frames);
    // The marker belongs to the field and is not listed among what the import left out.
    let columns = &session.metadata["csv"];
    assert_eq!(columns["fields"]["dropped"], "Dropped");
    assert_eq!(columns["left_out"], json!(["RawExportNotice"]));
}

#[test]
fn a_trimmed_notice_does_not_remove_the_last_frame() {
    let run = run_of(&[None, Some(true), Some(false), None]);
    let table = exported(&run);
    let trimmed = table
        .lines()
        .map(|line| line.strip_suffix(',').unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\r\n");
    assert_eq!(import(&trimmed).runs[0].frames, run.frames);
}

#[test]
fn a_log_without_drop_flags_does_not_become_a_run_of_dropped_frames() {
    let mut log = LOG.to_owned();
    for hundredths in 10..40 {
        log += &format!("\nGame.exe,7,0xA1,5.{hundredths},10,10");
    }
    let recorded = import(&log);
    let frames = &recorded.runs[0].frames;
    assert!(frames.iter().all(|frame| frame.dropped.is_none()));

    let table = exported(&recorded.runs[0]);
    assert_eq!(dropped_in_the_original(&table), [false; 30]);
    let titles: Vec<&str> = table.lines().next().unwrap().split(',').collect();
    for name in LISTED_COLUMNS {
        assert!(titles.contains(&name), "{name}");
    }
    assert_eq!(import(&table).runs[0].frames, *frames);
}

#[test]
fn a_run_that_knows_all_drops_has_no_marker() {
    let run = run_of(&[Some(false), Some(true), Some(false)]);
    let table = exported(&run);
    assert_eq!(table.lines().next(), Some(COLUMNS));
    assert_eq!(column(&table, "Dropped"), ["0", "1", "0"]);
    assert_eq!(import(&table).runs[0].frames, run.frames);
    // Neither has one without frames.
    assert_eq!(exported(&Run::default()).lines().next(), Some(COLUMNS));
}

#[test]
fn the_marker_takes_back_a_zero_and_nothing_else() {
    let cells = [
        ("0", "1", None),
        ("0", "0", Some(false)),
        ("0", "", Some(false)),
        ("1", "1", Some(true)),
        // The raw frames had empty cells before there was a marker.
        ("", "", None),
    ];
    let mut table = format!("{LOG},Dropped,DroppedUnknown\n");
    for (index, (dropped, unknown, _)) in cells.iter().enumerate() {
        table += &format!("Game.exe,7,0xA1,0.0{index},10,10,{dropped},{unknown}\n");
    }
    let session = import(&table);
    let frames = session.runs[0].frames.iter();
    let dropped: Vec<_> = frames.map(|frame| frame.dropped).collect();
    assert_eq!(dropped, cells.map(|(_, _, dropped)| dropped));

    let error = failure(&table.replace(",0,1\n", ",0,yes\n"));
    let expected = "Line 2: DroppedUnknown is 'yes', not a whole number";
    assert!(error.starts_with(expected), "{error}");
}

#[test]
fn a_spreadsheet_may_add_empty_cells_and_no_values() {
    let run = run_of(&[None, Some(true), Some(false)]);
    let table = exported(&run);
    let widened: String = table.lines().map(|line| format!("{line},,\r\n")).collect();
    assert_eq!(import(&widened).runs[0].frames, run.frames);

    let error = failure(&format!("{},,5\r\n", table.trim_end()));
    let expected = "Line 4: the row has 25 columns and the header 23";
    assert!(error.starts_with(expected), "{error}");
}
