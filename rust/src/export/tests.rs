//! The exports as a whole. What a single part does is tested where it is.

use super::*;
use crate::model::{Frame, Metadata, Metrics, Sample, SensorTrack, StreamId, Window};
use crate::{analysis, edit, sensors};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const TIMINGS: [Timing; 3] = [Timing::Present, Timing::Display, Timing::Application];

/// Texts that must not leave the PC, each where a record can have it.
const COMMENT: &str = "comment-of-jane";
const COMPUTER: &str = "JANES-PC";
const FOLDER: &str = "janes-folder";
const SWAP_CHAIN: &str = "0x000001F2A3B4C5D0";
const SENSOR_KEY: &str = "/nvme/janes-drive/temperature/0";
const NOTE: &str = "note-about-jane";
/// Long enough not to turn up in the digits of a result by chance.
const PROCESS: u32 = 3_735_928_559;
const PRIVATE: [&str; 10] = [
    COMMENT,
    COMPUTER,
    FOLDER,
    SWAP_CHAIN,
    SENSOR_KEY,
    NOTE,
    "3735928559",
    "janes-drive",
    "01:33",
    "+01:00",
];

/// A run of about ten seconds with a slow frame, a pause and all measurements.
fn game(application: &str, ms: f64) -> Run {
    let mut time_s = 0.0;
    let frames = (0..1200).map(|index| {
        let present_ms = match index {
            700 => 90.0,
            _ if index % 7 == 0 => 1.25 * ms,
            _ => ms,
        };
        time_s += present_ms / 1000.0;
        if index == 900 {
            time_s += 1.5;
        }
        Frame {
            time_s,
            present_ms: Some(present_ms),
            display_ms: (index != 40).then_some(present_ms),
            gpu_busy_ms: Some(0.8 * ms),
            cpu_busy_ms: Some(0.3 * ms),
            latency_ms: Some(4.0 * ms),
            animation_ms: Some(if index % 2 == 0 { 0.2 } else { -0.2 }),
            dropped: Some(index == 40),
            frame_type: Some("Application".into()),
            present_mode: Some(
                if index < 1100 {
                    "Hardware: Independent Flip"
                } else {
                    "Composed: Flip"
                }
                .into(),
            ),
            ..Frame::default()
        }
    });
    let frames: Vec<Frame> = frames.collect();
    let track = |name: &str, kind: &str, unit: &str, level: f64| SensorTrack {
        key: SENSOR_KEY.into(),
        name: name.into(),
        kind: kind.into(),
        unit: unit.into(),
        samples: (0..48_u32)
            .map(|index| Sample {
                time_s: f64::from(index) / 4.0,
                value: (index != 20).then(|| level + f64::from(index % 5)),
            })
            .collect(),
    };
    Run {
        id: StreamId {
            application: application.into(),
            pid: PROCESS,
            swap_chain: SWAP_CHAIN.into(),
        },
        runtime: "DXGI".into(),
        frames,
        sensors: vec![
            track("GPU Power", "Power", "W", 300.0),
            track("GPU Core", "Temperature", "°C", 61.0),
            SensorTrack {
                name: "CPU Core".into(),
                samples: vec![Sample::default(); 3],
                ..SensorTrack::default()
            },
        ],
        extras: Metadata::from([("Source".into(), json!(format!("C:\\{FOLDER}\\a.json")))]),
    }
}

fn record() -> Session {
    Session {
        title: "Example game".into(),
        comment: COMMENT.into(),
        created: "2026-12-30T01:33:07+01:00".into(),
        cpu: "AMD Ryzen 7 9800X3D".into(),
        gpu: "NVIDIA GeForce RTX 4090".into(),
        runs: vec![game("game.exe", 8.0), game("game.exe", 7.0)],
        metadata: serde_json::from_value(json!({
            "DeviceName": COMPUTER,
            "Path": format!("D:\\{FOLDER}\\record.json"),
            "SystemRam": "32 GB",
        }))
        .unwrap(),
        warnings: vec![format!("{NOTE}: C:\\{FOLDER}\\record.json, line 3")],
    }
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

/// All summaries of a record in all timings.
fn summaries(session: &Session) -> Vec<String> {
    let of = |timing| {
        [
            html(session, timing).unwrap(),
            text(summary_csv(session, timing).unwrap()),
            text(summary_json(session, timing).unwrap()),
        ]
    };
    TIMINGS.into_iter().flat_map(of).collect()
}

fn document(session: &Session, timing: Timing) -> Value {
    serde_json::from_slice(&summary_json(session, timing).unwrap()).unwrap()
}

/// The attributes of a tag. The report writes all of them in double quotes.
fn attributes(tag: &str) -> Vec<(&str, &str)> {
    let mut parts = tag.split('"');
    let mut attributes = Vec::new();
    while let (Some(name), Some(value)) = (parts.next(), parts.next()) {
        let name = name.trim_end_matches('=');
        attributes.push((name.rsplit(' ').next().unwrap(), value));
    }
    attributes
}

/// Checks that tags are closed in order, that an id exists once and that every reference to one
/// leads somewhere. Since text is escaped, a `<` always begins a tag.
#[track_caller]
fn assert_well_formed(html: &str) {
    let mut open = Vec::new();
    let mut ids = BTreeSet::new();
    let mut references = Vec::new();
    for piece in html.split('<').skip(1) {
        let (tag, _) = piece.split_once('>').expect("the end of a tag");
        if tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(open.pop(), Some(name), "</{name}>");
            continue;
        }
        for (name, value) in attributes(tag) {
            match name {
                "id" => assert!(ids.insert(value), "two elements with the id {value}"),
                "aria-labelledby" | "aria-describedby" => references.push(value),
                "href" => references.push(value.strip_prefix('#').expect("a link in the page")),
                _ => assert!(!name.starts_with("on") && name != "src", "{tag}"),
            }
        }
        let name = tag.split([' ', '/']).next().unwrap();
        if name != "meta" && !tag.ends_with('/') {
            open.push(name);
        }
    }
    assert!(open.is_empty(), "still open: {open:?}");
    for reference in references {
        assert!(ids.contains(reference), "nothing has the id {reference}");
    }
}

#[test]
fn a_report_is_a_complete_page() {
    for timing in TIMINGS {
        let html = html(&record(), timing).unwrap();
        assert!(html.starts_with("<!doctype html>\n<html lang=\"en\">"));
        assert!(html.ends_with("</html>\n"));
        assert_well_formed(&html);
        assert!(html.contains(include_str!("../../../docs/site/mark.svg")));
        for part in [
            "Example game",
            "game.exe",
            "30 December 2026",
            "32 GB",
            "RTX 4090",
        ] {
            assert!(html.contains(part), "no {part}");
        }
        for number in ["NaN", "inf ", "-0.0"] {
            assert!(!html.contains(number), "{number} in the report");
        }
    }
}

#[test]
fn every_chart_is_described_and_has_a_table() {
    let html = html(&record(), Timing::Present).unwrap();
    // A comparison, and two charts for each of the two runs.
    assert_eq!(html.matches("<svg class=\"chart\" role=\"img\"").count(), 5);
    assert_eq!(html.matches("<desc ").count(), 5);
    assert_eq!(
        html.matches("<details><summary>Show as a table</summary>")
            .count(),
        4
    );
    // A trend for every sensor with readings.
    assert_eq!(
        html.matches("<svg class=\"trend\" aria-hidden=\"true\"")
            .count(),
        4
    );
    let tables = html.matches("<table>").count();
    assert_eq!(html.matches("<caption>").count(), tables);
}

#[test]
fn a_report_shows_the_numbers_of_the_analysis() {
    let session = record();
    for timing in TIMINGS {
        let html = html(&session, timing).unwrap();
        for run in &session.runs {
            let metrics = analysis::analyze(run, timing, None).unwrap();
            for number in [
                format!("{:.1} FPS", metrics.avg_fps),
                format!("{:.1} FPS", metrics.p1_fps),
                format!("{:.1} FPS", metrics.low01_fps),
                format!("{:.2} ms", metrics.p99_ms),
                format!("{:.2} ms", metrics.max_ms),
            ] {
                assert!(html.contains(&number), "{timing:?}: no {number}");
            }
        }
        // The pause and the slow frame are in the timeline of every timing.
        assert!(html.contains("1 gap without a valid frame, 1.5 s in all"));
        assert!(html.contains("Run 2 is the fastest with "));
    }
}

#[test]
fn short_run_has_a_visible_warning_both_by_itself_and_in_comparison() {
    let mut session = record();
    let render = |s: &Session| html(s, Timing::Present).unwrap();
    assert!(!render(&session).contains("Fewer than 1,000 valid intervals"));
    session.runs[0].frames.truncate(146);
    assert_eq!(
        render(&session)
            .matches("Fewer than 1,000 valid intervals")
            .count(),
        2
    );
    session.runs.truncate(1);
    assert_eq!(
        render(&session)
            .matches("Fewer than 1,000 valid intervals")
            .count(),
        1
    );
}

#[test]
fn a_summary_never_has_what_is_private() {
    let mut session = record();
    // The names a summary does show, with something private in them.
    session.title = format!("C:\\{FOLDER}\\Example game");
    session.cpu = format!("AMD Ryzen 7 9800X3D in {COMPUTER}");
    session.runs[0].id.application = format!("D:\\{FOLDER}\\game.exe");
    session.runs[0].runtime = format!("DXGI {SWAP_CHAIN}");
    session.runs[0].sensors[1].name = format!("GPU Core of {}", COMPUTER.to_lowercase());
    session.runs[0].frames[0].present_mode = Some(format!("//{FOLDER}/share/mode"));
    let other = record();
    let combined = edit::combine(&[&session, &other], "Both").unwrap();
    for session in [&session, &combined] {
        for summary in summaries(session) {
            for private in PRIVATE {
                assert!(!summary.contains(private), "{private} in {summary}");
            }
            assert!(!summary.contains(&COMPUTER.to_lowercase()), "{summary}");
            assert!(summary.contains("game.exe"));
        }
    }
    // The raw export is no summary, and says so.
    let raw = text(frames_csv(&session.runs[1]).unwrap());
    assert!(raw.contains(SWAP_CHAIN) && raw.contains(&PROCESS.to_string()));
    assert!(raw.contains("Raw frame data"));
}

#[test]
fn text_of_a_record_stays_text() {
    let hostile = "</title><script>alert(1)</script>\"><img src=x onerror=alert(2)>'&";
    let mut session = record();
    session.title = hostile.into();
    session.cpu = hostile.into();
    session.gpu = hostile.into();
    session.created = hostile.into();
    session.metadata.insert("OS".into(), hostile.into());
    session.warnings.push(hostile.into());
    let run = &mut session.runs[0];
    run.id.application = hostile.into();
    run.runtime = hostile.into();
    for frame in &mut run.frames[..5] {
        frame.present_mode = Some(hostile.into());
        frame.frame_type = Some(hostile.into());
    }
    for track in &mut run.sensors {
        track.name = hostile.into();
        track.kind = hostile.into();
        track.unit = hostile.into();
    }
    let html = html(&session, Timing::Present).unwrap();
    assert_well_formed(&html);
    assert!(html.contains("&lt;/title&gt;&lt;script&gt;alert(1)"));
    for tag in ["<script", "<img", "onerror=alert(2)>"] {
        assert!(!html.contains(tag), "{tag} in the report");
    }
}

#[test]
fn a_report_needs_no_network() {
    let html = html(&record(), Timing::Present).unwrap();
    // The embedded SVG's XML namespace identifies its format and makes no request.
    let html = html.replace(r#" xmlns="http://www.w3.org/2000/svg""#, "");
    for source in [
        "://", "url(", "@import", "<link", "<iframe", "<object", "<form", " src=",
    ] {
        assert!(!html.contains(source), "{source} in the report");
    }
    let policy = html.find("Content-Security-Policy").unwrap();
    assert!(policy < html.find("<title>").unwrap());
    assert!(html.contains("default-src 'none'"));
}

#[test]
fn the_same_record_gives_the_same_bytes() {
    assert_eq!(summaries(&record()), summaries(&record()));
    let run = game("game.exe", 8.0);
    assert_eq!(frames_csv(&run).unwrap(), frames_csv(&run.clone()).unwrap());
}

#[test]
fn json_has_the_results_and_says_what_is_missing() {
    let mut session = record();
    for frame in &mut session.runs[1].frames {
        frame.display_ms = None;
    }
    let document = document(&session, Timing::Display);
    assert_eq!(document["format"], "capframex-summary");
    assert_eq!(document["captured_on"], "2026-12-30");
    assert_eq!(document["timing"]["source"], "display");
    assert_eq!(document["import_notes"], 1);

    let [first, second] = &document["runs"].as_array().unwrap()[..] else {
        unreachable!()
    };
    let run = &session.runs[0];
    let metrics: Metrics = serde_json::from_value(first["metrics"].clone()).unwrap();
    assert_eq!(Some(metrics), analysis::analyze(run, Timing::Display, None));
    assert_eq!(first["frames_marked_dropped"], 1);
    assert_eq!(first["gaps"], 1);
    assert_eq!(first["present_modes"][1]["frames"], 100);
    assert_eq!(first["readings_ms"][0]["key"], "gpu_busy");

    let (start_s, end_s) = (run.frames[0].time_s, run.frames[1199].time_s);
    let range = Some(Window { start_s, end_s });
    let power = sensors::summarize(&run.sensors[0], range).unwrap();
    assert_eq!(first["sensors"][0]["name"], "GPU Power");
    assert_eq!(first["sensors"][0]["mean"], power.mean);
    assert_eq!(first["sensors"][0]["valid"], power.valid);
    // A sensor without a reading is listed, with nothing in place of its values.
    assert_eq!(first["sensors"][2]["valid"], 0);
    assert!(first["sensors"][2]["mean"].is_null());

    // No display time is no result, and present times do not take its place.
    assert!(second["metrics"].is_null());
    let html = html(&session, Timing::Display).unwrap();
    assert!(html.contains("This run has no valid time between display changes"));
    assert!(html.contains("Only run 1 has valid intervals of this timing."));
    assert_well_formed(&html);
}

#[test]
fn a_made_up_run_is_called_one() {
    let mut session = record();
    assert!(
        !html(&session, Timing::Present)
            .unwrap()
            .contains("Synthetic")
    );
    session.runs[1].runtime = "Synthetic".into();
    let html = html(&session, Timing::Present).unwrap();
    assert!(html.contains("<strong>Includes synthetic data.</strong>"));
    assert!(!html.contains("Nothing was measured"));
    let document = document(&session, Timing::Present);
    assert_eq!(document["runs"][0]["synthetic"], false);
    assert_eq!(document["runs"][1]["synthetic"], true);
}

#[test]
fn a_part_of_a_run_is_called_one() {
    let whole = game("game.exe", 8.0);
    let range = Window {
        start_s: 1.0,
        end_s: 3.0,
    };
    let session = Session {
        runs: vec![edit::cut(&whole, range).unwrap()],
        ..Session::default()
    };
    let html = html(&session, Timing::Present).unwrap();
    assert!(html.contains("It is a part of a longer recording"));
    assert_eq!(document(&session, Timing::Present)["runs"][0]["edits"], 1);
}

/// The part of a report about one of its runs.
#[track_caller]
fn section(html: &str, run: usize) -> &str {
    let start = format!("<section id=\"run-{run}\"");
    let (_, rest) = html.split_once(&start).expect("a section for the run");
    rest.split("<section").next().unwrap()
}

/// The cells of a summary table in one of its columns.
#[track_caller]
fn cells(table: &[u8], title: &str) -> Vec<String> {
    let mut reader = csv::Reader::from_reader(table);
    let mut titles = reader.headers().unwrap().iter();
    let column = titles.position(|found| found == title);
    let column = column.unwrap_or_else(|| panic!("no column {title}"));
    let rows = reader.records().map(|row| row.unwrap());
    rows.map(|row| row[column].to_owned()).collect()
}

#[test]
fn every_run_of_a_combined_record_has_its_own_date_and_devices() {
    let part = |created: &str, cpu: &str, gpu: &str| {
        let mut part = record();
        part.runs.truncate(1);
        part.created = created.into();
        part.cpu = cpu.into();
        part.gpu = gpu.into();
        part
    };
    let old = part("2026-03-02T18:00:00+01:00", "Ryzen 7 5800X3D", "RTX 3080");
    let new = part("2026-12-30T18:00:00+01:00", "Ryzen 7 9800X3D", "RTX 5080");
    let both = edit::combine(&[&old, &new], "Upgrade").unwrap();

    let table = summary_csv(&both, Timing::Present).unwrap();
    assert_eq!(cells(&table, "Captured"), ["2026-03-02", "2026-12-30"]);
    assert_eq!(cells(&table, "CPU"), [&*old.cpu, &*new.cpu]);
    assert_eq!(cells(&table, "GPU"), [&*old.gpu, &*new.gpu]);

    // The record as a whole keeps the date of its newest run and the names of all devices.
    let document = document(&both, Timing::Present);
    assert_eq!(document["captured_on"], "2026-12-30");
    assert_eq!(document["gpu"], "RTX 3080 / RTX 5080");
    for (run, day, source) in [(0, "2026-03-02", &old), (1, "2026-12-30", &new)] {
        let run = &document["runs"][run];
        assert_eq!(run["captured_on"], day);
        assert_eq!(
            (&run["cpu"], &run["gpu"]),
            (&json!(source.cpu), &json!(source.gpu))
        );
    }

    let page = html(&both, Timing::Present).unwrap();
    assert_well_formed(&page);
    assert!(page.contains("<dd>2 March 2026 to 30 December 2026</dd>"));
    let first = section(&page, 1);
    for part in ["<dd>2 March 2026</dd>", "Ryzen 7 5800X3D", "RTX 3080"] {
        assert!(first.contains(part), "no {part} in {first}");
    }
    assert!(!first.contains("RTX 5080") && !first.contains("9800X3D"));
    // What all runs share is said once.
    let page = html(&record(), Timing::Present).unwrap();
    assert!(!section(&page, 1).contains("<dt>Graphics card</dt>"));
    assert!(!section(&page, 1).contains("<dt>Captured</dt>"));

    // Without labels nothing of it is left, not even that the runs differ.
    for format in [ReportFormat::Html, ReportFormat::Csv, ReportFormat::Json] {
        let file = text(report(&both, Timing::Present, format, false).unwrap());
        for label in ["2026-", "March", "Ryzen", "RTX", "Upgrade", "<dt>Captured"] {
            assert!(!file.contains(label), "{label} in {file}");
        }
    }
}

#[test]
fn a_file_without_labels_still_says_that_frames_were_generated() {
    let mut session = record();
    for (index, frame) in session.runs[1].frames.iter_mut().enumerate() {
        let label = ["Application", "AMD FSR-FG"][index % 2];
        frame.frame_type = Some(label.into());
    }
    let export =
        |session: &Session, timing, format| report(session, timing, format, false).unwrap();
    for timing in TIMINGS {
        let page = text(export(&session, timing, ReportFormat::Html));
        let run = section(&page, 2);
        assert!(
            run.contains("Labelled as generated: 600 of 1,200 frames (50.0%)."),
            "{run}"
        );
        assert!(!page.contains("FSR-FG"));
        assert!(!section(&page, 1).contains("abelled as generated"));
        // The comparison is what most readers look at.
        let warned = page.contains("Signs of frame generation in run 2.");
        assert_eq!(warned, timing != Timing::Application, "{timing:?}");

        let table = export(&session, timing, ReportFormat::Csv);
        assert_eq!(cells(&table, "Frames labelled as generated"), ["0", "600"]);
        let file: Value =
            serde_json::from_slice(&export(&session, timing, ReportFormat::Json)).unwrap();
        assert!(file["runs"][0]["presentation_pattern"].is_null());
        assert_eq!(
            file["runs"][1]["presentation_pattern"]["generated_labels"],
            600
        );
    }

    // No label says it here, but the presents do, and the log of another run.
    session.runs.truncate(1);
    session.runs.push(session.runs[0].clone());
    for (index, frame) in session.runs[0].frames.iter_mut().enumerate() {
        frame.present_ms = Some(if index % 2 == 0 { 15.8 } else { 0.2 });
    }
    session.runs[1].sensors.push(SensorTrack {
        key: "framegenmultiplier".into(),
        unit: "x".into(),
        samples: vec![Sample {
            time_s: 1.0,
            value: Some(4.0),
        }],
        ..SensorTrack::default()
    });
    for timing in [Timing::Present, Timing::Display] {
        let page = text(export(&session, timing, ReportFormat::Html));
        assert!(section(&page, 1).contains("bursts of about 2.0, as with frame generation"));
        assert!(section(&page, 2).contains("up to 4.0× frame generation"));
        assert!(page.contains("Signs of frame generation in runs 1, 2."));
        let table = export(&session, timing, ReportFormat::Csv);
        assert_eq!(cells(&table, "Presents per burst"), ["2", ""]);
        assert_eq!(cells(&table, "Reported frame generation (x)"), ["", "4"]);
    }

    // A record without labels does not say that there were none.
    for frame in &mut session.runs[0].frames {
        frame.frame_type = None;
    }
    let table = export(&session, Timing::Present, ReportFormat::Csv);
    assert_eq!(cells(&table, "Frames labelled as generated"), ["", "0"]);
}

#[test]
fn a_run_without_results_does_not_claim_that_nothing_is_missing() {
    let mut session = record();
    for frame in &mut session.runs[0].frames {
        frame.display_ms = None;
        frame.dropped = None;
    }
    session.runs[1].frames.clear();
    let page = html(&session, Timing::Display).unwrap();
    assert!(section(&page, 1).contains("1,200 frames without a valid time between display"));
    assert!(section(&page, 2).contains("The run has no frames."));
    assert!(!page.contains("No missing intervals"));
}

#[test]
fn a_file_says_whether_its_labels_were_left_out() {
    let session = record();
    for labels in [false, true] {
        let export = |format| report(&session, Timing::Present, format, labels).unwrap();
        let page = text(export(ReportFormat::Html));
        assert_well_formed(&page);
        assert_eq!(page.contains("devices and sensors are shown"), labels);
        assert_eq!(page.contains("This one was made without them"), !labels);

        let file: Value = serde_json::from_slice(&export(ReportFormat::Json)).unwrap();
        assert_eq!(file["labels_included"], labels);
        assert_eq!(file["gpu"].is_null(), !labels);
        let left_out = file["left_out"].as_array().unwrap();
        for (items, are_listed) in [(&LABELS[..], !labels), (&LEFT_OUT[..], true)] {
            for item in items {
                assert_eq!(left_out.contains(&json!(item)), are_listed, "{item}");
                assert_eq!(
                    page.contains(&format!("<li>{item}</li>")),
                    are_listed,
                    "{item}"
                );
            }
        }
    }
}

#[test]
fn records_with_next_to_nothing_can_be_exported() {
    let frame = |time_s, present_ms| Frame {
        time_s,
        present_ms,
        ..Frame::default()
    };
    let runs: [Vec<Frame>; 5] = [
        vec![],
        vec![frame(0.0, None)],
        vec![frame(3.0, Some(10.0))],
        vec![frame(f64::NAN, Some(10.0)), frame(0.0, Some(f64::INFINITY))],
        vec![
            frame(-1e12, Some(1e300)),
            frame(1e12, Some(1e-300)),
            frame(0.0, Some(5.0)),
        ],
    ];
    let mut sessions = vec![Session::default()];
    for frames in runs {
        let run = Run {
            frames,
            sensors: vec![SensorTrack::default()],
            ..Run::default()
        };
        frames_csv(&run).unwrap();
        sessions.push(Session {
            runs: vec![run.clone()],
            ..Session::default()
        });
        sessions.push(Session {
            runs: vec![game("game.exe", 8.0), run],
            ..Session::default()
        });
    }
    for session in &sessions {
        for timing in TIMINGS {
            assert_well_formed(&html(session, timing).unwrap());
            assert_eq!(
                document(session, timing)["runs"].as_array().unwrap().len(),
                session.runs.len()
            );
            let table = text(summary_csv(session, timing).unwrap());
            assert_eq!(table.lines().count(), 1 + session.runs.len());
        }
    }
    let empty = html(&Session::default(), Timing::Present).unwrap();
    assert!(empty.contains("Untitled capture") && empty.contains("This record has no runs."));
}

#[test]
fn a_record_of_many_runs_stays_readable() {
    let mut run = game("game.exe", 8.0);
    run.frames.truncate(100);
    run.sensors.clear();
    let session = Session {
        runs: vec![run; 60],
        ..Session::default()
    };
    let html = html(&session, Timing::Present).unwrap();
    assert_well_formed(&html);
    assert!(html.contains("shown for the first 40 of 60 runs"));
    assert!(html.contains("All runs average "));
    assert!(html.contains("<th scope=\"row\">Run 60 "));
    assert!(html.len() < 3_000_000, "{} bytes", html.len());
    assert_eq!(
        document(&session, Timing::Present)["runs"]
            .as_array()
            .unwrap()
            .len(),
        60
    );
}
