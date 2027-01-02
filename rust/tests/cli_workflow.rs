//! Exercise the actual CLI, file formats and exit codes. No commands that start
//! a recording, query hardware or talk to a service are invoked here.
use rustcapx::{
    model::{Frame, Run, Sample, SensorTrack, Session, StreamId},
    storage,
};
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};

fn cli(dir: &Path, args: &[&str], exit: i32) -> Output {
    assert_ne!(args.first(), Some(&"capture"));
    let out = Command::new(env!("CARGO_BIN_EXE_rustcapx-cli"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(exit),
        "{args:?} failed, {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn setup() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let run = Run {
        id: StreamId {
            application: "private-renderer.exe".into(),
            pid: 9,
            swap_chain: "0xAB".into(),
        },
        frames: (0..=10)
            .map(|i| Frame {
                time_s: f64::from(i) / 10.,
                present_ms: Some(100.),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    storage::save_archive(
        &dir.path().join("input.json"),
        &Session {
            title: "Sample".into(),
            gpu: "private-adapter".into(),
            comment: "private-note".into(),
            runs: vec![run],
            ..Default::default()
        },
    )
    .unwrap();
    fs::write(dir.path().join("sensors.csv"),
        "time_s,key,name,unit,value\n1,private-key,GPU Power,W,220\n1.5,private-key,GPU Power,W,\n2,private-key,GPU Power,W,235\n").unwrap();
    dir
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

fn messages(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).replace('\r', "")
}

/// A recording of 20 s in which one process presents every 10 ms. Every second a frame of another
/// one is in between.
fn two_streams(second: &str) -> String {
    let mut log = String::from(
        "Application,ProcessID,SwapChainAddress,Runtime,TimeInSeconds,MsBetweenPresents\n",
    );
    for i in 0..2000 {
        let time_s = f64::from(i) * 0.01;
        log += &format!("browser.exe,100,0xA1,DXGI,{time_s:.4},10\n");
        if i % 100 == 0 {
            log += &format!("browser.exe,{second},DXGI,{:.4},1000\n", time_s + 0.001);
        }
    }
    log
}

fn power(readings: impl Iterator<Item = f64>) -> SensorTrack {
    SensorTrack {
        name: "GPU Power".into(),
        kind: "Power".into(),
        unit: "W".into(),
        samples: readings
            .map(|time_s| Sample {
                time_s,
                value: Some(200.),
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn notes_of_selected_runs_keep_the_numbers_of_the_tables() {
    let tmp = setup();
    let root = tmp.path();
    let mut session = storage::open(&root.join("input.json")).unwrap();
    for pid in [10, 11, 12] {
        let mut run = session.runs[0].clone();
        run.id.pid = pid;
        session.runs.push(run);
    }
    let third = "Run 3: only about the third run";
    let twice = "Run 4 is the same recording as run 3 and counts twice in a figure over all runs";
    session.warnings = [
        third,
        "Run 1: only about the first run",
        "Runs 2-4: about three",
        twice,
    ]
    .map(Into::into)
    .into();
    storage::save_archive(&root.join("four.json"), &session).unwrap();

    let out = cli(root, &["analyze", "four.json", "--run", "4,3", "--json"], 0);
    let data = json(&out);
    for (place, run, pid) in [(0, 3, 11), (1, 4, 12)] {
        assert_eq!(data["runs"][place]["run"], run);
        assert_eq!(data["runs"][place]["pid"], pid);
    }
    let expected = [third, "Runs 2-4: about three", twice];
    assert_eq!(data["warnings"], serde_json::json!(expected));
    let told = messages(&out);
    for note in expected {
        assert!(
            told.contains(&format!("warning: four.json: {note}\n")),
            "{told}"
        );
    }
    assert!(!told.contains("the first run"));
    let all = cli(root, &["analyze", "four.json", "--json"], 0);
    assert_eq!(json(&all)["warnings"], serde_json::json!(session.warnings));

    // A file with these runs alone counts them from 1, but says what it read under the old number.
    let import = ["import", "four.json", "--run", "3", "-o", "third.json"];
    assert!(messages(&cli(root, &import, 0)).contains(third));
    let alone = storage::open(&root.join("third.json")).unwrap();
    assert_eq!(alone.warnings, ["only about the third run", "about three"]);
}

#[test]
fn simultaneous_processes_of_one_recording_are_not_pooled() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("log.csv"), two_streams("200,0xB2")).unwrap();
    let out = cli(root, &["analyze", "log.csv", "--aggregate"], 1);
    assert!(messages(&out).contains("runs 1 and 2 were recorded at the same time"));
    assert!(out.stdout.is_empty());
    // A saved copy still knows it, and so does a comparison.
    cli(root, &["import", "log.csv", "-o", "log.json"], 0);
    cli(root, &["compare", "log.json", "log.csv", "--aggregate"], 1);
    // What nobody else can know is up to the user.
    let named = [
        "analyze",
        "log.json",
        "--aggregate",
        "--run",
        "1,2",
        "--json",
    ];
    assert_eq!(json(&cli(root, &named, 0))["aggregate"]["valid"], 2020);

    // The parts that a cut leaves of one stream followed each other.
    cli(
        root,
        &["trim", "log.csv", "--remove", "5..6", "-o", "parts.json"],
        0,
    );
    let out = cli(root, &["analyze", "parts.json", "--aggregate"], 1);
    assert!(messages(&out).contains("runs 1 and 3 were recorded at the same time"));
    let one = [
        "trim", "log.csv", "--run", "1", "--remove", "5..6", "-o", "one.json",
    ];
    cli(root, &one, 0);
    cli(root, &["analyze", "one.json", "--aggregate"], 0);
}

#[test]
fn a_range_without_an_end_still_shows_that_a_sensor_stopped() {
    let tmp = setup();
    let root = tmp.path();
    let mut session = storage::open(&root.join("input.json")).unwrap();
    let times = |tenths: std::ops::RangeInclusive<i32>| tenths.map(|i| f64::from(i) / 10.);
    session.runs[0].sensors = vec![
        power(times(0..=5)),
        power(times(6..=10)),
        power(times(0..=10)),
    ];
    storage::save_archive(&root.join("stopped.json"), &session).unwrap();
    let measured = |range: &[&str]| {
        let args = ["analyze", "stopped.json", "--sensors", "--json"];
        let data = json(&cli(root, &[&args[..], range].concat(), 0));
        let sensors = data["runs"][0]["sensors"].as_array().unwrap().iter();
        sensors
            .map(|s| ["coverage", "longest_gap_s", "mean"].map(|name| s[name].as_f64().unwrap()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        measured(&["--range", "0.2.."]),
        measured(&["--range", "0.2..1"])
    );
    assert_eq!(
        measured(&["--range", "..0.8"]),
        measured(&["--range", "0..0.8"])
    );
    assert_eq!(measured(&["--range", "0..5"]), measured(&[]));
    let [stopped, late, complete] = measured(&["--range", "0.2.."])[..] else {
        panic!("three sensors")
    };
    assert!(stopped[0] < 0.5 && stopped[1] > 0.4, "{stopped:?}");
    assert!(late[0] < 0.6 && late[1] > 0.3, "{late:?}");
    assert!(complete[0] > 0.99 && complete[1] < 1e-9, "{complete:?}");

    // The table does not hide it either.
    let args = ["analyze", "stopped.json", "--sensors", "--range", "0.2.."];
    let text = String::from_utf8(cli(root, &args, 0).stdout).unwrap();
    let coverage = format!("{:.1}", 100. * stopped[0]);
    let row = text
        .lines()
        .find(|line| line.starts_with("GPU Power"))
        .unwrap();
    assert!(
        text.contains("Coverage %") && row.ends_with(&coverage),
        "{text}"
    );
}

#[test]
fn an_error_cannot_control_the_terminal() {
    let tmp = setup();
    let root = tmp.path();
    let head = "Application,ProcessID,SwapChainAddress,Runtime,TimeInSeconds,MsBetweenPresents";
    fs::write(
        root.join("header.csv"),
        "\u{1b}]52;c;Y2FsYw==\u{7}a,b\n1,2\n",
    )
    .unwrap();
    fs::write(
        root.join("cell.csv"),
        format!("{head}\ngame.exe,1,0x1,DXGI,\u{1b}[2J,10\n"),
    )
    .unwrap();
    let mut session = storage::open(&root.join("input.json")).unwrap();
    session.runs.push(session.runs[0].clone());
    session.runs[1].id.application = "\u{1b}[31mother\nerror: none.exe".into();
    storage::save_archive(&root.join("names.json"), &session).unwrap();
    let check = |file: &str, out: &Output| {
        let told = messages(out);
        let is_control = |c: char| c.is_control() && c != '\n';
        assert!(!told.contains(is_control), "{told:?}");
        // One line says what failed and why.
        let errors = told.lines().filter(|line| line.starts_with("error: "));
        assert_eq!(errors.count(), 1, "{told}");
        assert!(told.contains(file), "{told}");
    };
    for file in ["header.csv", "cell.csv"] {
        check(file, &cli(root, &["analyze", file], 1));
        // The MCP server opens the same files and can be started by hand.
        let server = Command::new(env!("CARGO_BIN_EXE_rustcapx-mcp"))
            .current_dir(root)
            .arg(file)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(server.status.code(), Some(1));
        check(file, &server);
    }
    let pool = ["analyze", "names.json", "--aggregate"];
    check("names.json", &cli(root, &pool, 1));
}

#[test]
fn a_note_with_times_does_not_outlive_its_timeline() {
    let tmp = setup();
    let root = tmp.path();
    let mut session = storage::open(&root.join("input.json")).unwrap();
    let frames = (0..=100).map(|i| Frame {
        time_s: f64::from(i) / 10.,
        present_ms: Some(100.),
        ..Default::default()
    });
    session.runs[0].frames = frames.collect();
    storage::save_archive(&root.join("long.json"), &session).unwrap();
    let readings = (4..=10).map(|second| format!("{second},200\n"));
    let log = format!("time_s,GPU Power [W]\n{}", readings.collect::<String>());
    fs::write(root.join("late.csv"), log).unwrap();
    cli(
        root,
        &["attach", "long.json", "late.csv", "-o", "power.json"],
        0,
    );
    let whole = storage::open(&root.join("power.json")).unwrap();
    let note = "GPU Power [W] has no reading from 0.0 to 4.0 s of the run";
    assert_eq!(whole.warnings, [note]);

    let old = format!("Before the cut: {note}");
    for (source, how, part, output) in [
        ("power.json", "--keep", "5..9", "kept.json"),
        ("power.json", "--remove", "5..6", "rest.json"),
        ("kept.json", "--keep", "1..2", "twice.json"),
    ] {
        cli(root, &["trim", source, how, part, "-o", output], 0);
        let cut = storage::open(&root.join(output)).unwrap();
        assert_eq!(cut.warnings, [old.as_str()], "{output}");
    }
}

#[test]
fn an_analysis_tells_the_runs_of_a_group_apart() {
    let tmp = setup();
    let root = tmp.path();
    let mut session = storage::open(&root.join("input.json")).unwrap();
    session.cpu = "Same processor".into();
    for (name, day, gpu) in [
        ("old", "2026-03-02", "First card"),
        ("new", "2026-12-30", ""),
    ] {
        session.created = format!("{day}T18:00:00+01:00");
        session.gpu = gpu.into();
        session.runs[0].id.pid += 1;
        storage::save_archive(&root.join(format!("{name}.json")), &session).unwrap();
    }
    cli(
        root,
        &["merge", "old.json", "new.json", "-o", "both.json"],
        0,
    );
    let data = json(&cli(root, &["analyze", "both.json", "--json"], 0));
    assert_eq!(data["created"], "2026-12-30T18:00:00+01:00");
    assert_eq!(data["runs"][0]["created"], "2026-03-02T18:00:00+01:00");
    assert_eq!(data["runs"][0]["gpu"], "First card");
    assert_eq!(data["runs"][1]["gpu"], "");
    assert_eq!(data["runs"][1]["cpu"], "Same processor");

    let text = String::from_utf8(cli(root, &["analyze", "both.json"], 0).stdout).unwrap();
    for line in [
        "CPU          Same processor",
        "  1  2026-03-02T18:00:00+01:00  First card",
        "  2  2026-12-30T18:00:00+01:00  -",
    ] {
        assert!(
            text.lines().any(|found| found == line),
            "no {line:?} in\n{text}"
        );
    }
    assert!(!text.lines().any(|line| line.starts_with("Recorded")));
}

#[test]
fn a_frame_table_says_which_latencies_it_leaves_out() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut log = String::from(
        "Application,ProcessID,SwapChainAddress,PresentRuntime,TimeInSeconds,MsBetweenPresents,\
         MsPCLatency,MsClickToPhotonLatency,MsAllInputToPhotonLatency\n",
    );
    for i in 0..100 {
        log += &format!(
            "game.exe,1,0x1,DXGI,{:.2},10,30,40,41\n",
            f64::from(i) / 100.
        );
    }
    fs::write(root.join("log.csv"), log).unwrap();
    let export = |source: &str, format: &str, name: &str| {
        let args = ["export", source, "--format", format, "-o", name];
        let told = messages(&cli(root, &args, 0));
        (told, fs::read_to_string(root.join(name)).unwrap())
    };
    let (told, frames) = export("log.csv", "frames", "frames.csv");
    for name in ["Click to photon", "All input to photon", "--format sensors"] {
        assert!(told.contains(name), "{told}");
    }
    assert!(frames.contains("MsPCLatency") && !frames.contains("ClickToPhoton"));
    // The file says it as well, for whoever gets it without this message.
    assert!(
        frames
            .lines()
            .nth(1)
            .unwrap()
            .contains("only in the sensor export")
    );
    let (told, sensors) = export("log.csv", "sensors", "sensors.csv");
    assert!(!told.contains("leaves out"));
    assert!(sensors.contains("Click to photon,ms,40"));
    // Nothing is missing from a table of frames that only had these fields.
    let (told, frames) = export("frames.csv", "frames", "again.csv");
    assert!(!told.contains("leaves out") && !frames.contains("only in the sensor export"));
}

#[test]
fn the_frame_itself_belongs_to_the_average_a_stutter_exceeds() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let count = |slow_ms: f64| {
        let mut log = String::from("Application,TimeInSeconds,MsBetweenPresents\n");
        let mut time_s = 0.;
        for i in 0..1500 {
            let ms = if i % 100 == 99 { slow_ms } else { 2. };
            time_s += ms / 1e3;
            log += &format!("game.exe,{time_s:.6},{ms}\n");
        }
        fs::write(root.join("log.csv"), log).unwrap();
        let data = json(&cli(root, &["analyze", "log.csv", "--json"], 0));
        data["runs"][0]["metrics"]["stutter_count"].clone()
    };
    // Both take more than 2.5 times the 2 ms of the frames before them.
    assert_eq!(count(5.6), 0);
    assert_eq!(count(5.9), 15);
    let help = cli(root, &["help", "analyze"], 0).stdout;
    let help = String::from_utf8(help).unwrap();
    assert!(help.contains("2.5 times the moving average up to and including them"));
}

#[test]
fn selections_never_serialize_a_neighboring_record_or_process() {
    let tmp = setup();
    let root = tmp.path();
    let mut keep = storage::open(&root.join("input.json")).unwrap();
    keep.title = "Chosen run".into();
    keep.comment = "Room temperature".into();
    keep.created = "2026-01-01T10:00:00Z".into();
    keep.cpu = "Selected processor".into();
    keep.gpu = "Selected graphics".into();
    keep.runs[0].id.application = "Selected.exe".into();
    let mut other = keep.clone();
    other.title = "OMITTED title".into();
    other.comment = "OMITTED note".into();
    other.created = "2026-03-01T10:00:00Z".into();
    other.cpu = "OMITTED processor".into();
    other.gpu = "OMITTED graphics".into();
    other
        .metadata
        .insert("DeviceName".into(), "OMITTED machine".into());
    other.runs[0].id.application = "OMITTED.exe".into();
    other.runs[0].id.pid = 739241;
    other.warnings.push("OMITTED note".into());
    storage::save_archive(&root.join("one.json"), &other).unwrap();
    storage::save_archive(&root.join("two.json"), &keep).unwrap();
    cli(
        root,
        &["merge", "one.json", "two.json", "-o", "group.json"],
        0,
    );
    cli(
        root,
        &["merge", "one.json", "group.json", "-o", "nested.json"],
        0,
    );
    fs::create_dir(root.join("exchange")).unwrap();
    let check = |bytes: &str| {
        assert!(
            !bytes.contains("OMITTED") && !bytes.contains("739241"),
            "{bytes}"
        );
        assert!(bytes.contains("Selected.exe"), "{bytes}");
    };
    fs::write(root.join("multi.csv"),concat!(
        "Application,ProcessID,SwapChainAddress,Runtime,TimeInSeconds,MsBetweenPresents,Resolution\n",
        "OMITTED.exe,739241,0x1,DXGI,1.0,10,OMITTED_RES\n",
        "Selected.exe,9,0x2,DXGI,1.0,10,1920x1080\n",
        "OMITTED.exe,739241,0x1,DXGI,1.01,10,OMITTED_RES\n",
        "Selected.exe,9,0x2,DXGI,1.01,10,1920x1080\n",
        "OMITTED.exe,739241,0x1,DXGI,1.02,10,OMITTED_RES\n"
    )).unwrap();
    for (src, index) in [
        ("group.json", "2"),
        ("nested.json", "3"),
        ("multi.csv", "2"),
    ] {
        let name = format!("part-{index}-{src}.rustcapx.json");
        cli(
            root,
            &["import", src, "--run", index, "--archive", "-o", &name],
            0,
        );
        let part = fs::read_to_string(root.join(&name)).unwrap();
        check(&part);
        if src.ends_with(".json") {
            let parsed = storage::open(&root.join(&name)).unwrap();
            assert_eq!(parsed.comment, keep.comment);
            assert_eq!(parsed.created, keep.created);
            assert_eq!(parsed.cpu, keep.cpu);
            assert_eq!(parsed.gpu, keep.gpu);
        } else {
            let parsed = storage::open(&root.join(&name)).unwrap();
            assert_eq!(parsed.title, "Selected.exe");
            assert_eq!(parsed.metadata["ResolutionInfo"], "1920x1080");
        }
        let result = cli(
            root,
            &[
                "share", "send", src, "--run", index, "--folder", "exchange", "--apply", "--full",
                "--json",
            ],
            0,
        );
        let text = String::from_utf8(result.stdout).unwrap();
        check(&text);
        let response: Value = serde_json::from_str(&text).unwrap();
        let id = response["preview"]["item"]["id"].as_str().unwrap();
        let original = root
            .join("exchange/RustCapX-Share")
            .join(format!("rustcapx-run-{id}.rustcapx.json"));
        check(&fs::read_to_string(original).unwrap());
    }
}

#[test]
fn sharing_is_explicit_reduced_by_default_and_never_overwrites() {
    let tmp = setup();
    let root = tmp.path();
    let folder = root.join("exchange");
    fs::create_dir(&folder).unwrap();
    let send = |switches: &[&str]| {
        let mut args = vec![
            "share",
            "send",
            "input.json",
            "--folder",
            "exchange",
            "--json",
        ];
        args.extend_from_slice(switches);
        serde_json::from_slice::<Value>(&cli(root, &args, 0).stdout).unwrap()
    };
    let preview = send(&[]);
    assert_eq!(preview["status"], "preview");
    assert!(!preview.to_string().contains("private-"));
    let with_note = send(&["--note", "Stock settings"]);
    assert_ne!(
        with_note["preview"]["item"]["id"],
        preview["preview"]["item"]["id"]
    );
    assert!(
        with_note["preview"]["description"]
            .as_str()
            .unwrap()
            .contains("Stock settings")
    );
    cli(
        root,
        &[
            "share",
            "send",
            "input.json",
            "--folder",
            "exchange",
            "--apply",
            "--note",
            "different",
            "--expect-id",
            with_note["preview"]["item"]["id"].as_str().unwrap(),
        ],
        1,
    );
    cli(
        root,
        &[
            "share",
            "send",
            "input.json",
            "--folder",
            "exchange",
            "--apply",
            "--full",
            "--expect-id",
            preview["preview"]["item"]["id"].as_str().unwrap(),
        ],
        1,
    );
    assert_eq!(folder.read_dir().unwrap().count(), 0);
    let reduced = send(&[
        "--apply",
        "--expect-id",
        preview["preview"]["item"]["id"].as_str().unwrap(),
    ]);
    assert_eq!(reduced["status"], "written");
    assert_eq!(send(&["--apply"])["status"], "already present");
    let list = || {
        serde_json::from_slice::<Vec<Value>>(
            &cli(
                root,
                &["share", "list", "--folder", "exchange", "--json"],
                0,
            )
            .stdout,
        )
        .unwrap()
    };
    let entries = list();
    assert_eq!(entries.len(), 1);
    assert!(entries[0]["modified"].is_string());
    assert!(!entries[0].to_string().contains("private-"));
    let summary_id = entries[0]["id"].as_str().unwrap();
    let inspect = |id: &str, exit| {
        cli(
            root,
            &["share", "inspect", id, "--folder", "exchange", "--json"],
            exit,
        )
    };
    let summary: Value = serde_json::from_slice(&inspect(summary_id, 0).stdout).unwrap();
    assert!(!summary["timings"].as_array().unwrap().is_empty());
    assert!(!summary.to_string().contains("private-"));
    let receive = |id: &str, exit| {
        cli(
            root,
            &[
                "share",
                "receive",
                id,
                "--folder",
                "exchange",
                "--apply",
                "--output",
                "download.json",
            ],
            exit,
        )
    };
    receive(summary_id, 1);
    assert!(!root.join("download.json").exists());
    let full = send(&["--full"]);
    assert_eq!(full["status"], "preview");
    assert_eq!(list().len(), 1);
    let archive = send(&["--full", "--apply"]);
    assert_eq!(list().len(), 2);
    let id = archive["preview"]["item"]["id"].as_str().unwrap();
    inspect(id, 1);
    let validated = cli(
        root,
        &["share", "receive", id, "--folder", "exchange", "--json"],
        0,
    );
    let details: Value = serde_json::from_slice(&validated.stdout).unwrap();
    assert_eq!(details["status"], "validated");
    assert_eq!(details["id"], id);
    assert!(!details["contents"].as_array().unwrap().is_empty());
    assert!(!root.join("download.json").exists());
    receive(id, 0);
    let path = root.join("download.json");
    let copy = storage::open(&path).unwrap();
    assert_eq!(
        copy.runs,
        storage::open(&root.join("input.json")).unwrap().runs
    );
    let original = fs::read(&path).unwrap();
    receive(id, 1);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn pacer_discloses_the_shortest_interval_in_text_and_machine_output() {
    let temp = tempfile::tempdir().unwrap();
    let args = ["pace", "--fps", "100", "--work-ms", "4,25,4,4"];
    let text = String::from_utf8(cli(temp.path(), &args, 0).stdout).unwrap();
    assert!(
        text.lines()
            .any(|line| line.starts_with("Shortest interval") && line.ends_with("5.0000 ms"))
    );
    assert!(
        text.lines()
            .any(|line| line.starts_with("Short intervals") && line.contains("1 (more than 1 µs"))
    );
    let mut args = args.to_vec();
    args.push("--json");
    let result: Value = serde_json::from_slice(&cli(temp.path(), &args, 0).stdout).unwrap();
    let summary = &result["summary"];
    assert_eq!(summary["min_interval_ms"], 5.);
    assert_eq!(summary["short_intervals"], 1);
    assert_eq!(summary["spacing_tolerance_ms"], 0.001);
}

#[test]
fn pacer_selects_serial_work_without_copying_source_identity() {
    let tmp = setup();
    let root = tmp.path();
    let args = [
        "pace",
        "--fps",
        "5",
        "--capture",
        "input.json",
        "--column",
        "present",
        "--start",
        "3",
        "--frames",
        "4",
        "--json",
        "--output",
        "paced.rustcapx.json",
    ];
    let simulated: Value = serde_json::from_slice(&cli(root, &args, 0).stdout).unwrap();
    assert_eq!(simulated["mode"], "simulation");
    assert_eq!(simulated["summary"]["samples"], 4);
    assert_eq!(simulated["summary"]["mean_wait_ms"], 100.);
    let path = root.join("paced.rustcapx.json");
    assert!(!fs::read_to_string(&path).unwrap().contains("private-"));
    let data = storage::open(&path).unwrap();
    assert_eq!(data.runs.len(), 2);
    assert!(
        data.runs
            .iter()
            .all(|r| r.runtime == "Synthetic" && r.frames.len() == 4)
    );
    cli(root, &args, 1);
    cli(
        root,
        &[
            "pace",
            "--fps",
            "5",
            "--capture",
            "input.json",
            "--column",
            "gpu",
        ],
        1,
    );
    cli(root, &["pace", "--fps", "0", "--work-ms", "8"], 2);
    cli(root, &["pace", "--fps", "100", "--work-ms", "NaN"], 1);
}

#[test]
fn labelled_exports_and_trim_follow_the_original_run_through_groups() {
    let tmp = setup();
    let root = tmp.path();
    let mut data = storage::open(&root.join("input.json")).unwrap();
    data.title = "Stock".into();
    data.created = "2026-11-13T10:15:00+01:00".into();
    storage::save_archive(&root.join("a.json"), &data).unwrap();
    data.title = "Tuned".into();
    data.created = "2026-11-03T12:00:00+01:00".into();
    for f in &mut data.runs[0].frames {
        f.present_ms = Some(50.);
    }
    storage::save_archive(&root.join("b.json"), &data).unwrap();
    cli(root, &["merge", "a.json", "b.json", "-o", "pair.json"], 0);
    cli(
        root,
        &[
            "export",
            "pair.json",
            "--run",
            "2",
            "--include-labels",
            "--format",
            "json",
            "-o",
            "summary.json",
        ],
        0,
    );
    let info: Value =
        serde_json::from_slice(&fs::read(root.join("summary.json")).unwrap()).unwrap();
    assert_eq!(info["runs"][0]["run"], 2);
    assert_eq!(info["runs"][0]["source_title"], "Tuned");
    assert_eq!(info["runs"][0]["metrics"]["avg_fps"], 20.);
    assert_eq!(info["captured_on"], "2026-11-03");
    cli(
        root,
        &[
            "trim",
            "pair.json",
            "--run",
            "2",
            "--remove",
            "0.3..0.7",
            "-o",
            "cut.json",
        ],
        0,
    );
    cli(
        root,
        &[
            "export",
            "cut.json",
            "--include-labels",
            "--format",
            "csv",
            "-o",
            "result.csv",
        ],
        0,
    );
    let mut csv = csv::Reader::from_path(root.join("result.csv")).unwrap();
    let index = csv
        .headers()
        .unwrap()
        .iter()
        .position(|title| title == "Taken from")
        .unwrap();
    let names: Vec<_> = csv
        .records()
        .map(|r| r.unwrap()[index].to_string())
        .collect();
    assert_eq!(names, ["Tuned", "Tuned"]);
}

#[test]
fn mixed_application_fallback_exports_use_effective_clocks_and_omit_rankings() {
    let tmp = setup();
    let root = tmp.path();
    let mut data = storage::open(&root.join("input.json")).unwrap();
    data.runs.push(data.runs[0].clone());
    for (i, row) in data.runs[0].frames.iter_mut().enumerate() {
        row.frame_type = Some(
            if i % 2 == 0 {
                "Application"
            } else {
                "AMD FSR-FG"
            }
            .into(),
        );
    }
    storage::save_archive(&root.join("mixed.json"), &data).unwrap();
    let mixed = cli(
        root,
        &["compare", "mixed.json", "--timing", "application", "--json"],
        1,
    );
    assert!(mixed.stdout.is_empty());
    assert!(String::from_utf8_lossy(&mixed.stderr).contains("different timing sources"));
    cli(root, &["compare", "mixed.json", "--timing", "present"], 0);
    for format in ["json", "html", "csv"] {
        cli(
            root,
            &[
                "export",
                "mixed.json",
                "--timing",
                "application",
                "--format",
                format,
                "-o",
                &format!("report.{format}"),
            ],
            0,
        );
    }
    let info: Value = serde_json::from_slice(&fs::read(root.join("report.json")).unwrap()).unwrap();
    assert_eq!(info["timing"]["source"], "mixed");
    assert_eq!(info["timing"]["requested"], "application");
    assert_eq!(info["runs"][0]["timing"], "application");
    assert_eq!(info["runs"][1]["timing"], "present");
    assert_eq!(info["runs"][1]["application_fallback"], true);
    let html = fs::read_to_string(root.join("report.html")).unwrap();
    assert!(html.contains("Rankings and relative changes are unavailable"));
    assert!(!html.contains("100.0% more") && !html.contains("id=\"rates\""));
    let mut table = csv::Reader::from_path(root.join("report.csv")).unwrap();
    let index = table
        .headers()
        .unwrap()
        .iter()
        .position(|title| title == "Timing")
        .unwrap();
    let sources: Vec<_> = table
        .records()
        .map(|r| r.unwrap()[index].to_string())
        .collect();
    assert_eq!(sources, ["Application", "Present"]);
}

#[test]
fn pacing_comparisons_keep_their_own_ranges_and_report_the_clock_used() {
    let folder = setup();
    let root = folder.path();
    let mut data = storage::open(&root.join("input.json")).unwrap();
    let mut second = data.runs[0].clone();
    for (index, frame) in second.frames.iter_mut().enumerate() {
        frame.present_ms = Some(if index % 2 == 0 { 60. } else { 140. });
    }
    data.runs.push(second);
    storage::save_archive(&root.join("two.json"), &data).unwrap();
    let compare = [
        "compare",
        "two.json",
        "--pacing",
        "10",
        "--range",
        "0.2..0.5",
        "--timing",
        "application",
    ];
    let mut json_args = compare.to_vec();
    json_args.push("--json");
    let out = cli(root, &json_args, 0);
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["timing"], "present");
    assert_eq!(data["requested_timing"], "application");
    let rows = &data["rows"];
    assert_eq!(rows[0]["pacing"]["valid"], 4);
    assert_eq!(rows[0]["pacing"]["mean_step_ms"], 0.);
    assert_eq!(rows[1]["pacing"]["mean_step_ms"], 80.);
    assert_eq!(rows[1]["pacing"]["over"]["frames"], 2);
    assert_eq!(rows[1]["change_pct"]["avg_fps"], 0.);
    let text = String::from_utf8(cli(root, &compare, 0).stdout).unwrap();
    assert!(text.contains("Frame pacing at 10 FPS") && text.contains("80.000"));
    assert!(text.contains("All rows use present timing"));
    cli(
        root,
        &["compare", "two.json", "--aggregate", "--pacing", "10"],
        2,
    );
    cli(root, &["compare", "two.json", "--pacing", "NaN"], 2);
}

#[test]
fn pacing_is_per_run_and_per_range_and_rejects_bad_targets() {
    let folder = setup();
    let root = folder.path();
    let out = cli(
        root,
        &[
            "analyze",
            "input.json",
            "--range",
            "0.2..0.5",
            "--pacing",
            "10",
            "--json",
        ],
        0,
    );
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    let s = &data["runs"][0]["pacing"];
    assert_eq!(s["valid"], 4);
    assert_eq!(s["over"]["frames"], 0);
    assert_eq!(s["step_counts"][0], 3);
    assert_eq!(s["mean_step_ms"], 0.);
    let out = cli(root, &["analyze", "input.json", "--pacing", "20"], 0);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("11 of 11 frames") && text.contains("550.000 ms total excess"));
    for invalid in ["0", "NaN", "1001"] {
        cli(root, &["analyze", "input.json", "--pacing", invalid], 2);
    }
}

#[test]
fn sensor_log_notes_only_travel_with_the_run_they_describe() {
    let tmp = setup();
    let root = tmp.path();
    let mut session = storage::open(&root.join("input.json")).unwrap();
    session.runs.push(session.runs[0].clone());
    storage::save_archive(&root.join("pair.json"), &session).unwrap();
    fs::write(
        root.join("offset.csv"),
        concat!(
            "time_s,key,name,unit,value\n",
            "0,power,GPU Power,W,120\n",
            "1,power,GPU Power,W,125\n",
            "5,late,OMITTED,W,17\n"
        ),
    )
    .unwrap();
    cli(
        root,
        &[
            "attach",
            "pair.json",
            "offset.csv",
            "--run",
            "2",
            "-o",
            "attached.json",
        ],
        0,
    );
    let result = storage::open(&root.join("attached.json")).unwrap();
    assert!(
        result
            .warnings
            .iter()
            .any(|s| s.starts_with("Run 2: ") && s.contains("OMITTED"))
    );
    cli(
        root,
        &[
            "import",
            "attached.json",
            "--run",
            "1",
            "--archive",
            "-o",
            "first.rustcapx.json",
        ],
        0,
    );
    assert!(
        !fs::read_to_string(root.join("first.rustcapx.json"))
            .unwrap()
            .contains("OMITTED")
    );
}

#[test]
fn attach_and_reopen_a_log_with_an_earlier_clock_and_missing_sample() {
    let dir = setup();
    let root = dir.path();
    let original = fs::read(root.join("input.json")).unwrap();
    let attach = [
        "attach",
        "input.json",
        "sensors.csv",
        "--offset",
        "-1",
        "--output",
        "combined.json",
    ];
    cli(root, &attach, 0);
    let data = storage::open(&root.join("combined.json")).unwrap();
    let run = &data.runs[0];
    assert_eq!(run.sensors.len(), 1);
    assert_eq!(
        run.sensors[0]
            .samples
            .iter()
            .map(|s| (s.time_s, s.value))
            .collect::<Vec<_>>(),
        [(0., Some(220.)), (0.5, None), (1., Some(235.))]
    );
    assert_eq!(run.extras["sensor_log_imports"][0]["offset_s"], -1.);
    assert!(run.frames.iter().all(|f| f.dropped.is_none()));
    let saved = fs::read(root.join("combined.json")).unwrap();
    cli(root, &attach, 1);
    assert_eq!(saved, fs::read(root.join("combined.json")).unwrap());
    cli(
        root,
        &[
            "export",
            "combined.json",
            "--format",
            "sensors",
            "-o",
            "readings.csv",
        ],
        0,
    );
    let readings = fs::read_to_string(root.join("readings.csv")).unwrap();
    assert!(!readings.contains("private-"));
    assert_eq!(
        rustcapx::power_log::read(readings.as_bytes()).unwrap()[0].samples,
        run.sensors[0].samples
    );
    cli(
        root,
        &[
            "import",
            "combined.json",
            "--archive",
            "-o",
            "full.rustcapx.json",
        ],
        0,
    );
    assert_eq!(
        storage::open(&root.join("full.rustcapx.json")).unwrap(),
        data
    );
    assert_eq!(original, fs::read(root.join("input.json")).unwrap());
}

#[test]
fn attach_can_save_an_archive() {
    let dir = setup();
    let root = dir.path();
    let attach = ["attach", "input.json", "sensors.csv", "--offset", "-1"];
    for (name, archive) in [("record.json", None), ("full.json", Some("--archive"))] {
        let output = ["--output", name];
        let args: Vec<&str> = attach.into_iter().chain(archive).chain(output).collect();
        cli(root, &args, 0);
    }
    let open = |name: &str| storage::open(&root.join(name)).unwrap();
    assert_eq!(open("full.json").runs, open("record.json").runs);
    let text = fs::read_to_string(root.join("full.json")).unwrap();
    let archive: Session = serde_json::from_str(&text).unwrap();
    assert_eq!(archive, open("full.json"));
    assert!(!text.contains("SensorData2"));
}

#[test]
fn trim_compare_merge_and_export_do_not_implicitly_select_a_stream() {
    let dir = setup();
    let root = dir.path();
    cli(
        root,
        &["trim", "input.json", "--keep", "0.2..0.7", "-o", "cut.json"],
        0,
    );
    assert_eq!(
        storage::open(&root.join("cut.json")).unwrap().runs[0]
            .frames
            .len(),
        6
    );
    cli(
        root,
        &["merge", "input.json", "cut.json", "-o", "group.json"],
        0,
    );
    let session = storage::open(&root.join("group.json")).unwrap();
    assert_eq!(session.runs.len(), 2);
    for op in ["analyze", "compare"] {
        let out = cli(root, &[op, "group.json", "--json"], 0);
        let _: Value = serde_json::from_slice(&out.stdout).unwrap();
    }
    cli(
        root,
        &["attach", "group.json", "sensors.csv", "-o", "rejected.json"],
        1,
    );
    cli(
        root,
        &[
            "export",
            "group.json",
            "--format",
            "frames",
            "-o",
            "rejected.csv",
        ],
        1,
    );
    cli(
        root,
        &[
            "export",
            "group.json",
            "--format",
            "frames",
            "--run",
            "2",
            "-o",
            "frames.csv",
        ],
        0,
    );
    assert_eq!(
        csv::Reader::from_path(root.join("frames.csv"))
            .unwrap()
            .records()
            .count(),
        6
    );
    cli(
        root,
        &[
            "export",
            "group.json",
            "--format",
            "html",
            "-o",
            "report.html",
        ],
        0,
    );
    let html = fs::read_to_string(root.join("report.html")).unwrap();
    assert!(!html.contains("private-note") && !html.contains("private-renderer.exe"));
    cli(root, &["analyze", "input.json", "--run", "0"], 2);
    assert!(!root.join("rejected.json").exists() && !root.join("rejected.csv").exists());
}

#[test]
fn summaries_require_opt_in_for_names_but_never_copy_comments() {
    let dir = setup();
    let root = dir.path();
    let mut session = storage::open(&root.join("input.json")).unwrap();
    session.title = "private-title".into();
    session.created = "2024-03-15T08:37:14Z".into();
    let run = &mut session.runs[0];
    run.runtime = "private-runtime".into();
    run.frames[0].present_mode = Some("private-mode".into());
    run.frames[0].frame_type = Some("private-label".into());
    run.sensors.push(SensorTrack {
        name: "private-sensor".into(),
        key: "private-key".into(),
        kind: "private-type".into(),
        unit: "private-unit".into(),
        samples: vec![Sample {
            time_s: 0.5,
            value: Some(222.),
        }],
    });
    storage::save_archive(&root.join("with-details.json"), &session).unwrap();
    for format in ["html", "csv", "json"] {
        let a = format!("summary.{format}");
        let b = format!("labelled.{format}");
        cli(
            root,
            &["export", "with-details.json", "--format", format, "-o", &a],
            0,
        );
        cli(
            root,
            &[
                "export",
                "with-details.json",
                "--format",
                format,
                "-o",
                &b,
                "--include-labels",
            ],
            0,
        );
        let brief = fs::read_to_string(root.join(&a)).unwrap();
        assert!(
            !brief.contains("private-") && !brief.contains("2024-03-15"),
            "{format}"
        );
        let named = fs::read_to_string(root.join(&b)).unwrap();
        assert!(named.contains("private-renderer.exe"), "{format}");
        assert!(
            !named.contains("private-note") && !named.contains("private-key"),
            "{format}"
        );
    }
}
