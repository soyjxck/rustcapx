//! Whole conversations with the server, without a process or a network.

use super::*;
use crate::model::{Frame, Metadata, Run, Sample, SensorTrack, StreamId, Timing};
use crate::{analysis, edit};
use serde_json::{Value, json};
use std::io::BufReader;

/// The names of the tools in version 0.1, which its clients still send, and those they have now.
const FORMER_NAMES: [(&str, &str); 5] = [
    ("cfx_list_sessions", "rustcapx_list_sessions"),
    ("cfx_analyze_run", "rustcapx_analyze_run"),
    ("cfx_frame_samples", "rustcapx_frame_samples"),
    ("cfx_compare_runs", "rustcapx_compare_runs"),
    ("cfx_sensor_summary", "rustcapx_sensor_summary"),
];

/// A run of 1000 equal frames, and three sensors read once per second for ten seconds.
fn steady(frame_ms: f64) -> Session {
    let frames = (0_u32..1000).map(|index| Frame {
        time_s: f64::from(index) * frame_ms / 1000.0,
        present_ms: Some(frame_ms),
        ..Frame::default()
    });
    let track = |name: &str, kind: &str, unit: &str, value: Option<f64>| {
        let samples = (0_u32..=10).map(|second| Sample {
            time_s: f64::from(second),
            value,
        });
        SensorTrack {
            name: name.into(),
            kind: kind.into(),
            unit: unit.into(),
            samples: samples.collect(),
            ..SensorTrack::default()
        }
    };
    let mut sensors = vec![
        track("GPU Power", "Power", "W", Some(95.0)),
        track("Drive WD-WX12D34567", "Temperature", "°C", Some(41.5)),
        track("GPU Core", "Load", "%", None),
    ];
    sensors[0].samples[4].value = None;
    Session {
        runs: vec![Run {
            frames: frames.collect(),
            sensors,
            ..Run::default()
        }],
        ..Session::default()
    }
}

/// Labels every second frame as generated, as a capture does if the driver reports them.
fn label_generated(session: &mut Session) {
    for (index, frame) in session.runs[0].frames.iter_mut().enumerate() {
        let labels = ["Application", "AMD FSR-FG"];
        frame.frame_type = Some(labels[index % 2].into());
    }
}

/// Sends lines to a new server and returns its replies.
fn converse(sessions: &[Session], lines: &[String]) -> Vec<Value> {
    let mut output = Vec::new();
    serve(sessions, lines.join("\n").as_bytes(), &mut output).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect()
}

/// A request as clients send it after `initialize`.
fn plain(id: u32, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

/// A request as clients without a handshake send it.
fn stateless(id: u32, method: &str, mut params: Value) -> String {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    plain(id, method, params)
}

/// The structured result of a tool call, or the text of its error.
///
/// A tool that version 0.1 had is also called by its former name, which has to get the same reply.
/// So what the tests find out about arguments, limits and withheld names holds for both names.
fn call(sessions: &[Session], tool: &str, arguments: Value) -> Result<Value, String> {
    let former = FORMER_NAMES.into_iter().find(|(_, name)| *name == tool);
    let names = std::iter::once(tool).chain(former.map(|(former, _)| former));
    let calls: Vec<String> = names
        .map(|name| {
            let params = json!({ "name": name, "arguments": arguments });
            stateless(1, "tools/call", params)
        })
        .collect();
    let replies = converse(sessions, &calls);
    assert_eq!(replies.len(), calls.len());
    for reply in &replies {
        assert_eq!(*reply, replies[0], "{tool}");
    }
    let result = &replies[0]["result"];
    let text = result["content"][0]["text"].as_str().unwrap();
    if result["isError"] == true {
        return Err(text.to_owned());
    }
    let structured = result["structuredContent"].clone();
    assert_eq!(serde_json::from_str::<Value>(text).unwrap(), structured);
    Ok(structured)
}

/// The comparison of the first runs of some sessions.
fn compare(sessions: &[Session], numbers: &[usize], timing: &str) -> Result<Value, String> {
    let runs: Vec<Value> = numbers
        .iter()
        .map(|number| json!({ "session": number }))
        .collect();
    let arguments = json!({ "runs": runs, "timing": timing });
    call(sessions, "rustcapx_compare_runs", arguments)
}

#[test]
fn without_a_capture_there_is_only_the_usage() {
    let error = run(&[]).unwrap_err().to_string();
    assert!(
        error.contains("Usage: rustcapx-mcp <capture file>"),
        "{error}"
    );
}

#[test]
fn a_capture_that_cannot_be_loaded_ends_the_start() {
    let error = run(&[PathBuf::from("no-such-capture.json")]).unwrap_err();
    let error = format!("{error:#}");
    assert!(error.contains("no-such-capture.json"), "{error}");

    let too_many = vec![PathBuf::from("no-such-capture.json"); MAX_SESSIONS + 1];
    let error = run(&too_many).unwrap_err().to_string();
    assert!(error.contains("65 captures are too many"), "{error}");
}

#[test]
fn aggregate_limit_is_checked_before_parsing_each_capture() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.json");
    std::fs::write(&path, b"test").unwrap();
    let inputs = [path.clone(), path];
    assert!(check_input_bytes(&inputs, 8).is_ok());
    assert!(check_input_bytes(&inputs, 7).is_err());
}

#[test]
fn a_current_client_needs_no_handshake() {
    let replies = converse(
        &[steady(10.0)],
        &[
            stateless(1, "server/discover", json!({})),
            stateless(2, "tools/list", json!({})),
            stateless(
                3,
                "tools/call",
                json!({ "name": "rustcapx_list_sessions", "arguments": null }),
            ),
            stateless(4, "ping", json!({})),
            stateless(5, "tools/list", json!({ "cursor": "2" })),
        ],
    );
    let ids: Vec<&Value> = replies.iter().map(|reply| &reply["id"]).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5]);

    let discovery = &replies[0]["result"];
    let versions = json!(["2026-07-28", "2025-11-25", "2025-06-18", "2024-11-05"]);
    assert_eq!(discovery["supportedVersions"], versions);
    assert_eq!(discovery["capabilities"], json!({ "tools": {} }));
    let tools: Vec<&Value> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| &tool["name"])
        .collect();
    let expected: Vec<_> = tools::TOOLS.iter().map(|tool| tool.name).collect();
    assert_eq!(tools, expected);
    for reply in &replies[..3] {
        let result = &reply["result"];
        assert_eq!(result["resultType"], "complete");
        let server = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
        assert_eq!(server["name"], "rustcapx-mcp");
    }
    for reply in &replies[..2] {
        assert_eq!(reply["result"]["cacheScope"], "public");
        assert!(reply["result"]["ttlMs"].is_u64());
    }
    // The revision dropped ping, and the only page of tools has no successor.
    assert_eq!(replies[3]["error"]["code"], -32601);
    assert_eq!(replies[4]["error"]["code"], -32602);
}

#[test]
fn a_request_without_a_handshake_states_version_and_capabilities() {
    let version = "io.modelcontextprotocol/protocolVersion";
    let capabilities = "io.modelcontextprotocol/clientCapabilities";
    let list = |meta: Value| plain(1, "tools/list", json!({ "_meta": meta }));
    let replies = converse(
        &[],
        &[
            list(json!({ version: "2026-07-28" })),
            list(json!({ version: 20260728, capabilities: {} })),
            list(json!({ capabilities: {} })),
            // Known, but its clients have to send initialize first.
            list(json!({ version: "2025-11-25", capabilities: {} })),
            list(json!({ version: "1900-01-01", capabilities: {} })),
        ],
    );
    for reply in &replies[..4] {
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
    }
    let error = &replies[4]["error"];
    assert_eq!(error["code"], -32022);
    assert_eq!(error["data"]["requested"], "1900-01-01");
    assert_eq!(error["data"]["supported"][0], "2026-07-28");
}

#[test]
fn an_older_client_begins_with_a_handshake() {
    let hello = json!({
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "clientInfo": { "name": "test", "version": "1" },
    });
    let analyze = json!({ "name": "rustcapx_analyze_run", "arguments": { "session": 1 } });
    let replies = converse(
        &[steady(10.0)],
        &[
            plain(1, "tools/list", json!({})),
            plain(2, "initialize", hello),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.into(),
            plain(3, "ping", json!({})),
            plain(4, "tools/list", json!({})),
            plain(5, "tools/call", analyze),
            plain(6, "server/discover", json!({})),
            stateless(7, "server/discover", json!({})),
        ],
    );
    assert_eq!(replies.len(), 7);
    assert_eq!(replies[0]["error"]["code"], -32602);
    let welcome = &replies[1]["result"];
    assert_eq!(welcome["protocolVersion"], "2025-06-18");
    assert_eq!(welcome["capabilities"], json!({ "tools": {} }));
    assert_eq!(welcome["serverInfo"]["name"], "rustcapx-mcp");
    assert_eq!(replies[2]["result"], json!({}));
    assert!(replies[3]["result"]["tools"].is_array());
    let answer = &replies[4]["result"]["structuredContent"];
    assert_eq!(answer["statistics"]["avg_fps"], 100.0);
    for reply in &replies[1..5] {
        assert_eq!(reply["result"].get("resultType"), None, "{reply}");
    }
    // Discovery belongs to the revision without a handshake, which stays available.
    assert_eq!(replies[5]["error"]["code"], -32601);
    assert_eq!(replies[6]["result"]["resultType"], "complete");
}

#[test]
fn a_handshake_settles_on_a_version_both_sides_know() {
    for (requested, offered) in [
        ("2025-11-25", "2025-11-25"),
        ("2025-06-18", "2025-06-18"),
        ("2024-11-05", "2024-11-05"),
        // Its clients can know older versions, but not newer ones.
        ("2025-03-26", "2024-11-05"),
        // This one has no handshake.
        ("2026-07-28", "2025-11-25"),
        ("2024-10-07", "2025-11-25"),
        ("latest", "2025-11-25"),
    ] {
        let hello = json!({ "protocolVersion": requested });
        let replies = converse(&[], &[plain(1, "initialize", hello)]);
        let version = &replies[0]["result"]["protocolVersion"];
        assert_eq!(version, offered, "{requested}");
    }
    let replies = converse(&[], &[plain(1, "initialize", json!({}))]);
    assert_eq!(replies[0]["error"]["code"], -32602);
}

#[test]
fn a_malformed_message_gets_an_error() {
    let long_id = format!(
        r#"{{"jsonrpc":"2.0","id":"{}","method":"ping"}}"#,
        "x".repeat(257)
    );
    let cases = [
        (r#"{"jsonrpc":"2.0","id":1"#, -32700, None),
        ("Content-Length: 40", -32700, None),
        ("[]", -32600, None),
        (
            r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
            -32600,
            None,
        ),
        (
            r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
            -32600,
            None,
        ),
        (
            r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#,
            -32600,
            None,
        ),
        (long_id.as_str(), -32600, None),
        (r#"{"jsonrpc":"2.0","id":7}"#, -32600, Some(7_i32)),
        (
            r#"{"jsonrpc":"1.0","id":8,"method":"ping"}"#,
            -32600,
            Some(8),
        ),
        (
            r#"{"jsonrpc":"2.0","id":9,"method":"ping","params":[]}"#,
            -32602,
            Some(9),
        ),
    ];
    let lines: Vec<String> = cases.iter().map(|case| case.0.to_owned()).collect();
    let replies = converse(&[], &lines);
    assert_eq!(replies.len(), cases.len());
    for (reply, (line, code, id)) in replies.iter().zip(cases) {
        assert_eq!(reply["error"]["code"], code, "{line}");
        assert_eq!(reply.get("id"), id.map(Value::from).as_ref(), "{line}");
    }
}

#[test]
fn what_asks_for_no_reply_gets_none() {
    let lines = [
        "",
        " \t\r",
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#,
        r#"{"jsonrpc":"2.0","method":"tools/call","params":7}"#,
        r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":""}}"#,
    ];
    assert_eq!(converse(&[], &lines.map(String::from)), [] as [Value; 0]);
}

#[test]
fn a_message_that_is_too_long_does_not_end_the_connection() {
    let ping = |length: usize| {
        let mut line = plain(1, "ping", json!({}));
        line.extend(std::iter::repeat_n(' ', length - line.len()));
        line
    };
    let replies = converse(&[], &[ping(MAX_REQUEST_BYTES + 1), ping(MAX_REQUEST_BYTES)]);
    assert_eq!(replies[0]["error"]["code"], -32600);
    assert_eq!(replies[0].get("id"), None);
    let pong = json!({ "jsonrpc": "2.0", "id": 1, "result": {} });
    assert_eq!(replies[1..], [pong]);
}

#[test]
fn a_line_is_kept_up_to_the_limit() {
    let mut input = BufReader::with_capacity(3, "12345678\n123456789\n\nlast".as_bytes());
    let mut line = Vec::new();
    for (expected, content) in [
        (Line::Complete, Some("12345678")),
        (Line::TooLong, None),
        (Line::Complete, Some("")),
        (Line::Complete, Some("last")),
        (Line::End, None),
        (Line::End, None),
    ] {
        assert_eq!(next_line(&mut input, &mut line, 8).unwrap(), expected);
        assert!(line.len() <= 8);
        if let Some(content) = content {
            assert_eq!(line, content.as_bytes());
        }
    }
    let mut unfinished = "123456789".as_bytes();
    let end = next_line(&mut unfinished, &mut line, 8).unwrap();
    assert_eq!(end, Line::TooLong);
}

#[test]
fn a_client_that_stops_reading_ends_the_server() {
    struct Closed(ErrorKind);
    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(self.0.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let ping = plain(1, "ping", json!({}));
    let serve_to = |output: Closed| serve(&[], ping.as_bytes(), output);
    assert!(serve_to(Closed(ErrorKind::BrokenPipe)).is_ok());
    assert!(serve_to(Closed(ErrorKind::StorageFull)).is_err());
}

#[test]
fn sessions_are_listed_in_their_order() {
    let mut sessions = [steady(10.0), steady(5.0)];
    sessions[1].warnings.push("A row was skipped".into());
    let list = |arguments: Value| call(&sessions, "rustcapx_list_sessions", arguments).unwrap();
    let all = list(json!({}));
    let columns = json!([
        "session",
        "run",
        "frames",
        "start_s",
        "end_s",
        "sensors",
        "warnings",
        "synthetic"
    ]);
    assert_eq!(all["columns"], columns);
    let rows = json!([
        [1, 1, 1000, 0.0, 9.99, 3, 0, false],
        [2, 1, 1000, 0.0, 4.995, 3, 1, false]
    ]);
    assert_eq!(all["rows"], rows);
    assert_eq!(all["next_offset"], Value::Null);

    let first = list(json!({ "max_rows": 1 }));
    assert_eq!(first["rows"], json!([rows[0]]));
    assert_eq!(first["next_offset"], 1);
    let second = list(json!({ "max_rows": 1, "offset": 1 }));
    assert_eq!(second["rows"], json!([rows[1]]));
    assert_eq!(second["next_offset"], Value::Null);
    assert_eq!(list(json!({ "offset": 99 }))["rows"], json!([]));
}

#[test]
fn a_run_is_analyzed_as_a_whole_or_in_part() {
    let sessions = [steady(5.0), steady(10.0)];
    let analyze = |arguments: Value| call(&sessions, "rustcapx_analyze_run", arguments).unwrap();
    let whole = analyze(json!({ "session": 2 }));
    assert_eq!(whole["session"], 2);
    assert_eq!(whole["run"], 1);
    assert_eq!(whole["timing"], "present");
    assert_eq!(whole["range"], Value::Null);
    for (name, value) in [
        ("valid", json!(1000)),
        ("missing", json!(0)),
        ("avg_fps", json!(100.0)),
        ("low1_fps", json!(100.0)),
        ("mean_ms", json!(10.0)),
        ("stddev_ms", json!(0.0)),
        ("stutter_count", json!(0)),
    ] {
        assert_eq!(whole["statistics"][name], value, "{name}");
    }

    // Both ends belong to the range.
    let part = analyze(json!({ "session": 2, "run": 1, "start_s": 1, "end_s": 2.0 }));
    assert_eq!(part["range"], json!({ "start_s": 1.0, "end_s": 2.0 }));
    assert_eq!(part["statistics"]["valid"], 101);
    // An open end reaches to the last frame, although the sensors were read once more after it.
    let rest = analyze(json!({ "session": 2, "start_s": 9.0, "end_s": null }));
    assert_eq!(rest["range"], json!({ "start_s": 9.0, "end_s": 9.99 }));
    assert_eq!(rest["statistics"]["valid"], 100);
}

#[test]
fn a_reported_time_leads_back_to_its_frame() {
    let mut session = steady(10.0);
    // Half of these times are reported too early and half too late, some of them by half a step.
    for (index, frame) in session.runs[0].frames.iter_mut().enumerate() {
        frame.time_s += [0.000_04, 0.000_06, 0.000_05, 0.000_15][index % 4];
    }
    for index in [0, 250, 501, 502, 503, 999] {
        session.runs[0].frames[index].present_ms = Some(100.0);
    }
    let sessions = [session];
    let ask = |tool: &str, arguments: Value| call(&sessions, tool, arguments).unwrap();
    let found = ask("rustcapx_freezes", json!({ "session": 1 }));
    assert_eq!(found["matches"], 6);
    for row in found["rows"].as_array().unwrap() {
        let at = json!({ "session": 1, "start_s": row[0], "end_s": row[0] });
        for tool in ["rustcapx_freezes", "rustcapx_frame_samples"] {
            let again = ask(tool, at.clone());
            assert_eq!(again["rows"], json!([row]), "{tool}");
            // The answer names the range that was asked for, not the one that allows for rounding.
            assert_eq!(
                again["range"],
                json!({ "start_s": row[0], "end_s": row[0] })
            );
        }
    }

    // What one table calls a stretch has the same frames in all others.
    let slow = ask("rustcapx_low_fps_windows", json!({ "session": 1 }));
    assert_eq!(slow["matches"], 4);
    for row in slow["rows"].as_array().unwrap() {
        let part = json!({ "session": 1, "start_s": row[0], "end_s": row[1] });
        let part = ask("rustcapx_analyze_run", part);
        assert_eq!(part["statistics"]["valid"], row[2], "{row}");
    }
    let whole = ask(
        "rustcapx_frame_samples",
        json!({ "session": 1, "max_rows": 10 }),
    );
    for rows in whole["rows"].as_array().unwrap().windows(2) {
        let part = json!({ "session": 1, "start_s": rows[0][0], "end_s": rows[1][0] });
        assert_eq!(
            ask("rustcapx_frame_samples", part)["frames"],
            101,
            "{rows:?}"
        );
    }
    let listed = ask("rustcapx_list_sessions", json!({}));
    let (first, last) = (&listed["rows"][0][3], &listed["rows"][0][4]);
    for bounds in [
        json!({ "start_s": first }),
        json!({ "end_s": last }),
        json!({ "start_s": last }),
    ] {
        let mut part = bounds.clone();
        part["session"] = json!(1);
        let frames = if bounds["start_s"] == *last { 1 } else { 1000 };
        assert_eq!(
            ask("rustcapx_analyze_run", part)["statistics"]["valid"],
            frames,
            "{bounds}"
        );
    }
}

#[test]
fn a_reported_duration_reaches_its_own_threshold() {
    let mut session = steady(10.0);
    session.runs[0].frames[250].present_ms = Some(199.999_6);
    let sessions = [session];
    for (tool, threshold) in [
        ("rustcapx_freezes", "threshold_ms"),
        ("rustcapx_low_fps_windows", "min_duration_ms"),
    ] {
        let found = call(&sessions, tool, json!({ "session": 1 })).unwrap();
        assert_eq!(found["longest_ms"], 200.0);
        let again = json!({ "session": 1, threshold: found["longest_ms"] });
        let again = call(&sessions, tool, again).unwrap();
        assert_eq!(again["matches"], 1, "{tool}");
    }
}

#[test]
fn an_answer_names_the_timing_that_was_measured() {
    let mut session = steady(10.0);
    let analyze = |session: &Session, timing: &str| {
        let arguments = json!({ "session": 1, "timing": timing });
        call(
            std::slice::from_ref(session),
            "rustcapx_analyze_run",
            arguments,
        )
    };
    let error = analyze(&session, "display").unwrap_err();
    assert!(error.contains("no \"display\" times"), "{error}");
    let unlabelled = analyze(&session, "application").unwrap();
    assert_eq!(unlabelled["timing"], "present");

    label_generated(&mut session);
    let labelled = analyze(&session, "application").unwrap();
    assert_eq!(labelled["timing"], "application");
    assert_eq!(labelled["statistics"]["avg_fps"], 50.0);
}

#[test]
fn frame_times_are_summed_up_until_they_fit() {
    let mut session = steady(10.0);
    session.runs[0].frames[502].present_ms = Some(100.0);
    let sessions = [session];
    let samples = |arguments: Value| call(&sessions, "rustcapx_frame_samples", arguments);

    let whole = samples(json!({ "session": 1 })).unwrap();
    assert_eq!(whole["frames"], 1000);
    assert_eq!(whole["frames_per_row"], 5);
    let columns = json!(["start_s", "frames", "min_ms", "mean_ms", "max_ms"]);
    assert_eq!(whole["columns"], columns);
    assert_eq!(whole["rows"].as_array().unwrap().len(), 200);
    assert_eq!(whole["rows"][99], json!([4.95, 5, 10.0, 10.0, 10.0]));
    assert_eq!(whole["rows"][100], json!([5.0, 5, 10.0, 28.0, 100.0]));

    let part = samples(json!({ "session": 1, "start_s": 5.01, "end_s": 5.03 })).unwrap();
    assert_eq!(part["columns"], json!(["time_s", "ms"]));
    let rows = json!([[5.01, 10.0], [5.02, 100.0], [5.03, 10.0]]);
    assert_eq!(part["rows"], rows);

    // The rows never exceed the limit, also when the frames do not divide evenly.
    let few = samples(json!({ "session": 1, "max_rows": 7 })).unwrap();
    assert_eq!(few["rows"].as_array().unwrap().len(), 7);
    assert_eq!(few["rows"][6][1], 142);
}

#[test]
fn the_longest_tables_fit_into_a_reply() {
    let mut session = steady(1.0 / 3.0);
    let run = &mut session.runs[0];
    let frames: Vec<Frame> = run.frames.iter().cycle().take(4000).cloned().collect();
    run.frames = frames;
    run.sensors = vec![run.sensors[0].clone(); 501];
    let sessions = [session];
    let frames = json!({ "session": 1, "max_rows": 2000 });
    let frames = call(&sessions, "rustcapx_frame_samples", frames).unwrap();
    assert_eq!(frames["rows"].as_array().unwrap().len(), 2000);
    let sensors = json!({ "session": 1, "max_rows": 500 });
    let sensors = call(&sessions, "rustcapx_sensor_summary", sensors).unwrap();
    assert_eq!(sensors["next_offset"], 500);
    let compared = compare(&sessions, &[1; 16], "present").unwrap();
    assert_eq!(compared["runs"].as_array().unwrap().len(), 16);
    let many = [Session {
        runs: vec![Run::default(); 501],
        ..Session::default()
    }];
    let listed = call(&many, "rustcapx_list_sessions", json!({ "max_rows": 500 })).unwrap();
    assert_eq!(listed["next_offset"], 500);
}

#[test]
fn event_pages_keep_whole_selection_totals_and_show_the_limit() {
    let mut sessions = [steady(10.)];
    let frames = &mut sessions[0].runs[0].frames;
    frames[100].present_ms = Some(100.);
    frames[500].present_ms = Some(120.);
    frames[600].present_ms = Some(50.);
    let args = json!({"session": 1, "max_rows": 1});
    let spikes = call(&sessions, "rustcapx_stutters", args.clone()).unwrap();
    let metrics = call(&sessions, "rustcapx_analyze_run", json!({"session": 1})).unwrap();
    assert_eq!(spikes["matches"], metrics["statistics"]["stutter_count"]);
    assert_eq!(spikes["time_pct"], metrics["statistics"]["stutter_pct"]);
    assert_eq!(spikes["duration_ms"], 270.);
    assert_eq!(spikes["rows"], json!([[1., 100., 25.]]));
    assert_eq!(spikes["next_offset"], 1);
    let freezes = call(&sessions, "rustcapx_freezes", args).unwrap();
    assert_eq!(freezes["matches"], 2);
    assert_eq!(freezes["duration_ms"], 220.);
    assert_eq!(freezes["longest_ms"], 120.);
    assert_eq!(freezes["rows"], json!([[1., 100.]]));
    let next = json!({"session": 1, "offset": freezes["next_offset"]});
    let page = call(&sessions, "rustcapx_freezes", next).unwrap();
    assert_eq!(page["rows"], json!([[5., 120.]]));
    assert_eq!(page["next_offset"], Value::Null);
    let part = json!({"session": 1, "threshold_ms": 50., "start_s": 6.});
    let page = call(&sessions, "rustcapx_freezes", part).unwrap();
    assert_eq!(page["rows"], json!([[6., 50.]]));
    let large = json!({"session": 1, "threshold_ms": 1., "max_rows": 500});
    let page = call(&sessions, "rustcapx_freezes", large).unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 500);
    assert_eq!(page["next_offset"], 500);
}

#[test]
fn event_tools_distinguish_an_empty_page_from_an_unmeasured_channel() {
    let sessions = [steady(10.)];
    for tool in [
        "rustcapx_stutters",
        "rustcapx_freezes",
        "rustcapx_low_fps_windows",
    ] {
        let args = json!({"session": 1, "offset": usize::MAX});
        let answer = call(&sessions, tool, args).unwrap();
        assert_eq!(answer["valid"], 1000);
        assert_eq!(answer["matches"], 0);
        assert_eq!(answer["time_pct"], 0.);
        assert_eq!(answer["rows"], json!([]));
        assert_eq!(answer["next_offset"], Value::Null);
        let absent = json!({"session": 1, "timing": "display"});
        assert!(
            call(&sessions, tool, absent)
                .unwrap_err()
                .contains("display")
        );
    }
}

#[test]
fn slow_windows_respect_gaps_and_the_same_tolerance_as_consistency() {
    let mut sessions = [steady(10.)];
    let frames = &mut sessions[0].runs[0].frames;
    frames.truncate(7);
    for (frame, ms) in frames.iter_mut().zip([10., 20., 30., 0., 20., 16.667, 40.]) {
        frame.present_ms = Some(ms);
        frame.display_ms = Some(ms);
    }
    let args = json!({"session": 1, "timing": "application"});
    let windows = call(&sessions, "rustcapx_low_fps_windows", args.clone()).unwrap();
    assert_eq!(windows["timing"], "present");
    assert_eq!(windows["matches"], 3);
    assert_eq!(windows["duration_ms"], 110.);
    assert_eq!(windows["rows"][0], json!([0.01, 0.02, 2, 50., 40., 30.]));
    assert_eq!(windows["rows"][2], json!([0.06, 0.06, 1, 40., 25., 40.]));
    let consistency = call(&sessions, "rustcapx_run_consistency", args).unwrap();
    let report = &consistency["consistency"];
    assert_eq!(report["over"]["ms"], windows["duration_ms"]);
    assert_eq!(report["longest_over_ms"], windows["longest_ms"]);
    assert_eq!(report["longest_over_frames"], 2);
    let display = json!({"session": 1, "timing": "display", "min_duration_ms": 70.});
    let visible = call(&sessions, "rustcapx_low_fps_windows", display).unwrap();
    assert_eq!(visible["matches"], 1);
    assert_eq!(visible["rows"][0], json!([0.01, 0.04, 3, 70., 42.857, 30.]));
}

#[test]
fn regression_checks_use_the_direction_of_each_metric_and_comparable_runs() {
    let mut sessions = [
        steady(10.),
        steady(20.),
        steady(5.),
        steady(20.),
        steady(20.),
    ];
    for session in &mut sessions {
        session.runs[0].id.application = "same".into();
    }
    sessions[3].runs[0].id.application = "other".into();
    sessions[4].runs[0].runtime = "Synthetic".into();
    let runs: Vec<_> = (1..=sessions.len())
        .map(|session| json!({"session": session}))
        .collect();
    let args = json!({"runs": runs, "threshold_pct": 50.});
    let answer = call(&sessions, "rustcapx_regressions", args).unwrap();
    let compared = &answer["runs"];
    assert_eq!(
        compared[1]["regressions"],
        json!(["avg_fps", "p1_fps", "low1_fps", "p99_ms", "p999_ms"])
    );
    assert_eq!(compared[1]["change_pct"]["avg_fps"], -50.);
    assert_eq!(compared[2]["regressions"], json!([]));
    for index in [3usize, 4] {
        assert_eq!(compared[index].get("regressions"), Some(&Value::Null));
        assert_eq!(compared[index]["change_pct"], Value::Null);
    }
    label_generated(&mut sessions[1]);
    let mixed = json!({"runs": runs, "timing": "application", "end_s": 1.});
    let mixed = call(&sessions, "rustcapx_regressions", mixed).unwrap();
    assert_eq!(mixed["same_timing"], false);
    assert_eq!(mixed["runs"][1]["regressions"], Value::Null);
    assert!(mixed["runs"][1]["sample_warning"].is_string());
}

#[test]
fn sensor_pages_are_time_ordered_and_keep_missing_samples() {
    let mut sessions = [steady(10.)];
    sessions[0].runs[0].sensors[0].samples.reverse();
    let timeline = |args| call(&sessions, "rustcapx_sensor_timeline", args).unwrap();
    let page = timeline(json!({"session": 1, "sensor": 1, "offset": 3, "max_rows": 2}));
    assert_eq!(page["name"], "GPU Power");
    assert_eq!(page["samples"], 10);
    assert_eq!(page["rows"], json!([[3., 95.], [4., null]]));
    assert_eq!(page["next_offset"], 5);
    let tail = timeline(json!({"session": 1, "sensor": 2, "start_s": 10., "end_s": 10.}));
    assert_eq!(tail["rows"], json!([[10., 41.5]]));
    assert_eq!(tail["name"], Value::Null);
    assert_eq!(tail["next_offset"], Value::Null);
}

#[test]
fn delivery_and_pc_latency_keep_unknowns_and_independent_channels() {
    let mut sessions = [steady(10.)];
    label_generated(&mut sessions[0]);
    let frames = &mut sessions[0].runs[0].frames;
    frames.truncate(6);
    frames[0].latency_ms = Some(20.);
    frames[1].latency_ms = Some(30.);
    frames[2].latency_ms = Some(0.);
    frames[3].latency_ms = Some(f64::NAN);
    frames[4].latency_ms = Some(-10.);
    frames[0].dropped = Some(true);
    frames[1].dropped = Some(false);
    frames[1].display_ms = Some(20.);
    frames[2].until_displayed_ms = Some(12.);
    frames[3].render_complete_ms = Some(5.);
    let args = json!({"session": 1});
    let report = call(&sessions, "rustcapx_frame_delivery", args.clone()).unwrap();
    assert_eq!(report["origins"]["generated"], 3);
    assert_eq!(
        report["drops"],
        json!({"dropped": 1, "not_dropped": 1, "unknown": 4})
    );
    assert_eq!(report["present"]["avg_fps"], 100.);
    assert_eq!(report["display"]["avg_fps"], 50.);
    assert_eq!(report["coverage"]["display"], 1);
    let all = call(&sessions, "rustcapx_latency_coverage", args).unwrap();
    assert_eq!(all["valid"], 2);
    assert_eq!(all["valid"], report["coverage"]["latency"]);
    assert_eq!(all["until_displayed_samples"], 1);
    assert_eq!(all["render_complete_samples"], 1);
    assert_eq!(all["sufficient"], false);
    assert_eq!(all["mean_ms"], Value::Null);
    let part = json!({"session": 1, "end_s": 0.04});
    let part = call(&sessions, "rustcapx_latency_coverage", part).unwrap();
    assert_eq!(part["coverage_pct"], 40.);
    assert_eq!(part["mean_ms"], 25.);
    let empty = json!({"session": 1, "start_s": 1., "end_s": 2.});
    let empty = call(&sessions, "rustcapx_latency_coverage", empty).unwrap();
    assert_eq!(empty["rows"], 0);
    assert_eq!(empty["coverage_pct"], Value::Null);
    assert_eq!(empty["sufficient"], false);
}

#[test]
fn diagnostics_bound_the_slowest_rows_and_insights_follow_the_shared_report() {
    let mut sessions = [steady(10.)];
    sessions[0].warnings.push("untrusted import text".into());
    let run = &mut sessions[0].runs[0];
    run.runtime = "Synthetic".into();
    run.frames[57].present_ms = Some(85.);
    run.frames[58].time_s = 0.;
    let args = json!({"session": 1});
    let result = call(&sessions, "rustcapx_diagnostics", args.clone()).unwrap();
    assert_eq!(result["import_warnings"], 1);
    assert_eq!(result["diagnostics"]["reversed_timestamps"], 1);
    assert_eq!(result["diagnostics"]["over_budget"], 1);
    let slowest = result["diagnostics"]["slowest"].as_array().unwrap();
    assert_eq!(slowest.len(), 10);
    assert_eq!(slowest[0]["index"], 57);
    assert!(!result.to_string().contains("untrusted"));
    let answer = call(&sessions, "rustcapx_insights", args).unwrap();
    assert_eq!(answer["synthetic"], true);
    assert_eq!(
        answer["insights"],
        crate::insights::analyze(&sessions[0].runs[0])
    );
}

#[test]
fn recorded_analyses_reject_unknown_inputs_and_out_of_bounds_parameters() {
    let sessions = [steady(10.)];
    for (tool, args, expected) in [
        (
            "rustcapx_insights",
            json!({"session": 1, "path": "file"}),
            "path",
        ),
        (
            "rustcapx_sensor_timeline",
            json!({"session": 1, "sensor": 0}),
            "sensor",
        ),
        ("rustcapx_sensor_timeline", json!({"session": 1}), "sensor"),
        (
            "rustcapx_stutters",
            json!({"session": 1, "factor": 0.}),
            "factor",
        ),
        (
            "rustcapx_freezes",
            json!({"session": 1, "threshold_ms": -1.}),
            "threshold_ms",
        ),
        (
            "rustcapx_freezes",
            json!({"session": 1, "max_rows": 501}),
            "max_rows",
        ),
        (
            "rustcapx_low_fps_windows",
            json!({"session": 1, "target_fps": 0.}),
            "target_fps",
        ),
        (
            "rustcapx_run_consistency",
            json!({"session": 1, "timing": "display"}),
            "display",
        ),
        (
            "rustcapx_diagnostics",
            json!({"session": 1, "target_fps": 1001.}),
            "target_fps",
        ),
        (
            "rustcapx_regressions",
            json!({"runs": [], "threshold_pct": -5.}),
            "threshold_pct",
        ),
    ] {
        let error = call(&sessions, tool, args).unwrap_err();
        assert!(error.contains(expected), "{tool}: {error}");
    }
}

#[test]
fn runs_are_compared_with_the_first() {
    let mut sessions = [steady(10.0), steady(5.0)];
    // Windows ignores the case of file names.
    let names = [("Game.exe", "one"), ("game.exe", "another")];
    for (session, (application, gpu)) in sessions.iter_mut().zip(names) {
        session.gpu = gpu.into();
        session.runs[0].id.application = application.into();
    }
    let compare = |runs: Value| call(&sessions, "rustcapx_compare_runs", json!({ "runs": runs }));
    let answer = compare(json!([{ "session": 1 }, { "session": 2, "run": 1 }])).unwrap();
    assert_eq!(answer["same_application"], true);
    assert_eq!(answer["same_gpu"], false);
    assert_eq!(answer["same_cpu"], Value::Null);
    assert_eq!(answer["same_timing"], true);
    let runs = &answer["runs"];
    assert_eq!(runs[0].get("change_pct"), None);
    assert_eq!(runs[1]["session"], 2);
    assert_eq!(runs[1]["statistics"]["avg_fps"], 200.0);
    assert_eq!(runs[1]["change_pct"]["avg_fps"], 100.0);
    assert_eq!(runs[1]["change_pct"]["mean_ms"], -50.0);
    // Nothing is a percentage of zero.
    assert_eq!(runs[1]["change_pct"]["stutter_pct"], Value::Null);

    for count in [0, 1, 17] {
        let runs = vec![json!({ "session": 1 }); count];
        let error = compare(json!(runs)).unwrap_err();
        assert!(error.contains("2 to 16"), "{error}");
    }
}

#[test]
fn a_percentage_never_spans_two_timings() {
    // Sessions 1 and 2 hold the same frames, and so do 3 and 4. Only 1 and 3 label them.
    let mut sessions = [steady(10.0), steady(10.0), steady(5.0), steady(5.0)];
    label_generated(&mut sessions[0]);
    label_generated(&mut sessions[2]);
    for session in &mut sessions {
        for frame in &mut session.runs[0].frames {
            frame.display_ms = frame.present_ms;
        }
    }
    // For each run its timing, its average and how far that is from the baseline.
    let rows = |answer: &Value| {
        let row = |run: &Value| {
            json!([
                run["timing"],
                run["statistics"]["avg_fps"],
                run["change_pct"]["avg_fps"]
            ])
        };
        Value::Array(answer["runs"].as_array().unwrap().iter().map(row).collect())
    };
    for (numbers, timing, same_timing, expected) in [
        (
            [1, 2, 3, 4],
            "application",
            false,
            json!([
                ["application", 50.0, null],
                ["present", 100.0, null],
                ["application", 100.0, 100.0],
                ["present", 200.0, null]
            ]),
        ),
        (
            [2, 1, 4, 3],
            "application",
            false,
            json!([
                ["present", 100.0, null],
                ["application", 50.0, null],
                ["present", 200.0, 100.0],
                ["application", 100.0, null]
            ]),
        ),
        // All of them are labelled, or none is and all fall back to the same timing.
        (
            [1, 3, 1, 3],
            "application",
            true,
            json!([
                ["application", 50.0, null],
                ["application", 100.0, 100.0],
                ["application", 50.0, 0.0],
                ["application", 100.0, 100.0]
            ]),
        ),
        (
            [2, 4, 2, 4],
            "application",
            true,
            json!([
                ["present", 100.0, null],
                ["present", 200.0, 100.0],
                ["present", 100.0, 0.0],
                ["present", 200.0, 100.0]
            ]),
        ),
        // What the description of the tool advises for a mixed selection.
        (
            [1, 2, 3, 4],
            "present",
            true,
            json!([
                ["present", 100.0, null],
                ["present", 100.0, 0.0],
                ["present", 200.0, 100.0],
                ["present", 200.0, 100.0]
            ]),
        ),
        (
            [1, 2, 3, 4],
            "display",
            true,
            json!([
                ["display", 100.0, null],
                ["display", 100.0, 0.0],
                ["display", 200.0, 100.0],
                ["display", 200.0, 100.0]
            ]),
        ),
    ] {
        let case = format!("{numbers:?} by {timing}");
        let answer = compare(&sessions, &numbers, timing).unwrap();
        assert_eq!(rows(&answer), expected, "{case}");
        assert_eq!(answer["same_timing"], same_timing, "{case}");
    }

    // Only the percentages are withheld: the run keeps the numbers it has on its own.
    let mixed = compare(&sessions, &[1, 2], "application").unwrap();
    let alone = json!({ "session": 2, "timing": "application" });
    let alone = call(&sessions, "rustcapx_analyze_run", alone).unwrap();
    assert_eq!(mixed["runs"][1]["statistics"], alone["statistics"]);
    assert_eq!(mixed["runs"][1].get("change_pct"), Some(&Value::Null));
    assert_eq!(mixed["runs"][0].get("change_pct"), None);
}

#[test]
fn every_compared_run_needs_frame_times() {
    let mut labelled = steady(10.0);
    label_generated(&mut labelled);
    let mut generated = steady(10.0);
    for frame in &mut generated.runs[0].frames {
        frame.frame_type = Some("AMD AFMF".into());
    }
    let empty = Session {
        runs: vec![Run::default()],
        ..Session::default()
    };
    let sessions = [labelled, steady(5.0), empty, generated];
    for (numbers, timing, session, measured) in [
        ([1, 3], "present", 3, "present"),
        ([3, 1], "present", 3, "present"),
        // A run without frames has no labels either, so its presents were looked for.
        ([1, 3], "application", 3, "present"),
        ([2, 4], "application", 4, "application"),
        ([2, 1], "display", 2, "display"),
    ] {
        let error = compare(&sessions, &numbers, timing).unwrap_err();
        let reason = format!("Session {session} run 1 has no \"{measured}\" times");
        assert!(error.contains(&reason), "{numbers:?} by {timing}: {error}");
    }
    // The frames of session 2 end after 5 s.
    let late = json!({ "runs": [{ "session": 1 }, { "session": 2 }], "start_s": 6, "end_s": 8 });
    let error = call(&sessions, "rustcapx_compare_runs", late).unwrap_err();
    assert!(error.contains("Session 2 run 1 has no"), "{error}");

    let list = call(&sessions, "rustcapx_list_sessions", json!({})).unwrap();
    assert_eq!(list["rows"][2], json!([3, 1, 0, null, null, 0, 0, false]));
}

#[test]
fn percentages_are_those_of_the_command_line() {
    let mut sessions = [steady(10.0), steady(8.0)];
    sessions[0].runs[0].frames[100].present_ms = Some(40.0);
    sessions[1].runs[0].frames[200].present_ms = Some(60.0);
    let answer = compare(&sessions, &[1, 2], "present").unwrap();
    let [first, second] = sessions.map(|session| {
        let run = &session.runs[0];
        analysis::analyze(run, Timing::Present, None).unwrap()
    });
    for delta in edit::deltas(&first, &second) {
        let name = json!(delta.metric);
        let change = &answer["runs"][1]["change_pct"][name.as_str().unwrap()];
        let error = change.as_f64().unwrap() - delta.change_pct.unwrap();
        assert!(error.abs() <= 0.001, "{name}: {change}, not {delta:?}");
    }
}

#[test]
fn a_percentage_that_says_nothing_is_null() {
    // Identical fractional intervals now have exactly zero spread. Also
    // exercise a nonzero spread too small to show at the API's precision.
    let mut sessions = [steady(16.667), steady(16.667), steady(10.0), steady(10.0)];
    let metrics = analysis::analyze(&sessions[0].runs[0], Timing::Present, None).unwrap();
    assert_eq!(metrics.stddev_ms, 0.);
    sessions[1].runs[0].frames[500].present_ms = Some(50.0);
    let exact = compare(&sessions, &[1, 2], "present").unwrap();
    assert!(exact["runs"][1]["change_pct"]["stddev_ms"].is_null());
    sessions[0].runs[0].frames[500].present_ms = Some(16.668);
    let metrics = analysis::analyze(&sessions[0].runs[0], Timing::Present, None).unwrap();
    assert!(metrics.stddev_ms > 0.0 && metrics.stddev_ms < 0.0005);
    let answer = compare(&sessions, &[1, 2], "present").unwrap();
    let runs = &answer["runs"];
    assert_eq!(runs[0]["statistics"]["stddev_ms"], 0.0);
    assert!(runs[1]["statistics"]["stddev_ms"].as_f64().unwrap() > 0.5);
    assert_eq!(runs[1]["change_pct"]["stddev_ms"], Value::Null);

    // Session 4 is session 3 twice. It stutters for twice the time, but no more often.
    sessions[2].runs[0].frames[500].present_ms = Some(100.0);
    let once = sessions[2].runs[0].frames.clone();
    sessions[3].runs[0].frames = [once.clone(), once].concat();
    let answer = compare(&sessions, &[3, 4], "present").unwrap();
    let runs = &answer["runs"];
    assert_eq!(runs[0]["statistics"]["stutter_ms"], 100.0);
    assert_eq!(runs[1]["statistics"]["stutter_ms"], 200.0);
    assert_eq!(runs[1]["change_pct"]["stutter_ms"], Value::Null);
    assert_eq!(runs[1]["change_pct"]["stutter_pct"], 0.0);
}

#[test]
fn runs_of_a_combined_capture_keep_their_own_hardware() {
    let capture = |cpu: &str, gpu: &str| Session {
        cpu: cpu.into(),
        gpu: gpu.into(),
        ..steady(10.0)
    };
    let first = capture("Processor", "one");
    let second = capture("processor ", "another");
    let third = capture("", "one");
    // Whether run 1 has the processor and the graphics card of another run.
    let agree = |session: &Session, run: usize| {
        let runs = json!([{ "session": 1 }, { "session": 1, "run": run }]);
        let sessions = std::slice::from_ref(session);
        let answer = call(sessions, "rustcapx_compare_runs", json!({ "runs": runs })).unwrap();
        (answer["same_cpu"].as_bool(), answer["same_gpu"].as_bool())
    };

    let mut combined = edit::combine(&[&first, &second, &third], "All").unwrap();
    assert_eq!(agree(&combined, 2), (Some(true), Some(false)));
    assert_eq!(agree(&combined, 3), (None, Some(true)));

    // Here run 1 is the second capture. The others follow in their order.
    let nested = edit::combine(&[&second, &combined], "Nested").unwrap();
    assert_eq!(agree(&nested, 2), (Some(true), Some(false)));
    assert_eq!(agree(&nested, 3), (Some(true), Some(true)));
    assert_eq!(agree(&nested, 4), (None, Some(false)));

    // An edited copy keeps the devices of the runs it includes, even after
    // selecting individual runs out of a nested merge in reverse order.
    let selected = edit::extract(
        &nested,
        vec![(3, nested.runs[3].clone()), (1, nested.runs[1].clone())],
    );
    assert_eq!(agree(&selected, 2), (None, Some(true)));
    assert!(
        !serde_json::to_string(&selected)
            .unwrap()
            .contains("another")
    );
    edit::project(&mut combined, &[0, 1, 2]);
    assert_eq!(agree(&combined, 2), (Some(true), Some(false)));
    assert_eq!(agree(&combined, 3), (None, Some(true)));
    // A legacy writer may discard the source map. Never compare the
    // resulting aggregate GPU label as if it identified a single device.
    combined.metadata.clear();
    assert_eq!(agree(&combined, 2), (Some(true), None));
}

#[test]
fn a_synthetic_run_says_so_in_every_answer() {
    let runtimes = [
        ("DXGI", false),
        ("Synthetic", true),
        (" synthetic ", true),
        ("", false),
        ("Synthetic benchmark", false),
    ];
    let sessions = runtimes.map(|(runtime, _)| {
        let mut session = steady(10.0);
        session.runs[0].runtime = runtime.into();
        session
    });
    let list = call(&sessions, "rustcapx_list_sessions", json!({})).unwrap();
    let compared = compare(&sessions, &[1, 2, 3, 4, 5], "present").unwrap();
    for (index, (runtime, synthetic)) in runtimes.into_iter().enumerate() {
        assert_eq!(list["rows"][index][7], synthetic, "{runtime}");
        assert_eq!(compared["runs"][index]["synthetic"], synthetic, "{runtime}");
    }
    // Nothing else depends on it.
    for tool in [
        "rustcapx_analyze_run",
        "rustcapx_frame_samples",
        "rustcapx_sensor_summary",
        "rustcapx_stutters",
        "rustcapx_freezes",
        "rustcapx_low_fps_windows",
        "rustcapx_run_consistency",
        "rustcapx_frame_delivery",
        "rustcapx_latency_coverage",
        "rustcapx_diagnostics",
    ] {
        let mut answers = Vec::new();
        for (index, (runtime, synthetic)) in runtimes.into_iter().enumerate() {
            let mut answer = call(&sessions, tool, json!({ "session": index + 1 })).unwrap();
            assert_eq!(answer["synthetic"], synthetic, "{tool}: {runtime}");
            answer["synthetic"] = Value::Null;
            answer["session"] = Value::Null;
            answers.push(answer);
        }
        assert!(answers.windows(2).all(|pair| pair[0] == pair[1]), "{tool}");
    }
}

#[test]
fn a_saved_simulation_is_marked_and_keeps_its_names_to_itself() {
    let folder = tempfile::tempdir().unwrap();
    let trial = crate::pace_lab::Trial::new(100.0, &[2.0, 8.0, 3.0, 7.0]).unwrap();
    let simulation = trial.comparison();
    let paths = ["Hildegard.rustcapx.json", "Hildegard.json"].map(|name| folder.path().join(name));
    crate::storage::save_archive(&paths[0], &simulation).unwrap();
    crate::storage::save_new(&paths[1], &simulation).unwrap();
    let sessions = load(&paths).unwrap();

    let list = call(&sessions, "rustcapx_list_sessions", json!({})).unwrap();
    let rows = list["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|row| row[7] == true), "{list}");
    // The work takes 5 ms on average, and the limit of 100 FPS makes 10 ms of that.
    let runs = json!([{ "session": 1 }, { "session": 2, "run": 2 }]);
    let compared = call(&sessions, "rustcapx_compare_runs", json!({ "runs": runs })).unwrap();
    assert_eq!(compared["runs"][0]["synthetic"], true);
    assert_eq!(compared["runs"][1]["synthetic"], true);
    assert_eq!(compared["runs"][1]["change_pct"]["avg_fps"], -50.0);

    let parent = folder.path().file_name().unwrap().to_str().unwrap();
    for answer in [list.to_string(), compared.to_string()] {
        for name in ["Hildegard", parent, "Simulated", "simulation"] {
            assert!(!answer.contains(name), "{name}: {answer}");
        }
    }
}

/// Clients of earlier versions rely on these arguments and fields, whichever name of a tool they
/// know. An answer may get new ones beside them.
#[test]
fn known_arguments_and_fields_stay() {
    let mut sessions = [steady(10.0), steady(5.0)];
    label_generated(&mut sessions[0]);
    let one = json!({ "session": 1 });
    let two = json!({ "runs": [{ "session": 1 }, { "session": 2 }], "timing": "application" });
    let expected = [
        (
            "rustcapx_list_sessions",
            json!({}),
            "max_rows offset",
            "columns next_offset rows runs sessions",
        ),
        (
            "rustcapx_analyze_run",
            one.clone(),
            "end_s run session start_s timing",
            "range run session statistics timing",
        ),
        (
            "rustcapx_frame_samples",
            one.clone(),
            "end_s max_rows run session start_s timing",
            "columns frames frames_per_row range rows run session timing",
        ),
        (
            "rustcapx_compare_runs",
            two,
            "end_s runs start_s timing",
            "runs same_application same_cpu same_gpu",
        ),
        (
            "rustcapx_sensor_summary",
            one,
            "end_s kind max_rows offset run session start_s",
            "columns next_offset range rows run sensors session",
        ),
    ];
    for (name, arguments, known, fields) in expected {
        let tool = tools::named(name).unwrap();
        assert_eq!(tool.name, name);
        let definition = tool.definition();
        let properties = definition["inputSchema"]["properties"].as_object().unwrap();
        let mut properties: Vec<&str> = properties.keys().map(String::as_str).collect();
        properties.sort_unstable();
        assert_eq!(properties.join(" "), known, "{name}");
        let answer = call(&sessions, name, arguments).unwrap();
        for field in fields.split(' ') {
            assert!(answer.get(field).is_some(), "{name}: {field}");
        }
    }

    // On a common timing every measure has its place among the percentages, if only as null.
    let compared = compare(&sessions, &[1, 2], "present").unwrap();
    let run = &compared["runs"][1];
    for field in ["session", "run", "range", "timing"] {
        assert!(run.get(field).is_some(), "{field}");
    }
    let mut measures = run["statistics"].as_object().unwrap().clone();
    for count in ["valid", "missing", "stutter_count"] {
        assert!(measures.remove(count).is_some(), "{count}");
    }
    assert_eq!(measures.len(), 13);
    let changes = run["change_pct"].as_object().unwrap();
    assert_eq!(changes.len(), 13);
    assert!(measures.keys().all(|name| changes.contains_key(name)));
}

#[test]
fn sensors_are_summarized_under_known_names() {
    let sessions = [steady(10.0)];
    let summarize = |arguments: Value| call(&sessions, "rustcapx_sensor_summary", arguments);
    // The last of the eleven samples comes after the last frame.
    let power = json!([
        1,
        "GPU Power",
        "power",
        "W",
        9,
        1,
        95.0,
        95.0,
        95.0,
        95.0,
        0.9,
        1.0
    ]);
    // The serial number of the drive is withheld, its temperature is not.
    let drive = json!([
        2,
        null,
        "temperature",
        "°C",
        10,
        0,
        41.5,
        41.5,
        41.5,
        41.5,
        1.0,
        0.0
    ]);
    let load = json!([
        3, "GPU Core", "load", "%", 0, null, null, null, null, null, null, null
    ]);

    let all = summarize(json!({ "session": 1 })).unwrap();
    assert_eq!(all["sensors"], 3);
    assert_eq!(all["rows"], json!([power, drive, load]));
    assert_eq!(all["columns"].as_array().unwrap().len(), 12);
    let one = summarize(json!({ "session": 1, "kind": "temperature" })).unwrap();
    assert_eq!(one["rows"], json!([drive]));
    let page = summarize(json!({ "session": 1, "offset": 1, "max_rows": 1 })).unwrap();
    assert_eq!(page["rows"], json!([drive]));
    assert_eq!(page["next_offset"], 2);
    // The missing reading was taken at second 4.
    let part = summarize(json!({ "session": 1, "start_s": 5, "end_s": 7 })).unwrap();
    assert_eq!(part["rows"][0][4], 3);
    assert_eq!(part["rows"][0][5], 0);

    let error = summarize(json!({ "session": 1, "kind": "Drive" })).unwrap_err();
    assert!(error.contains("temperature"), "{error}");
}

#[test]
fn a_sensor_that_stopped_early_has_a_low_coverage() {
    let mut session = steady(10.0);
    session.runs[0].sensors[1].samples.truncate(3);
    let sessions = [session];
    for arguments in [
        json!({ "session": 1 }),
        json!({ "session": 1, "start_s": 0 }),
    ] {
        let answer = call(&sessions, "rustcapx_sensor_summary", arguments).unwrap();
        let columns = answer["columns"].as_array().unwrap();
        let cell = |name: &str| {
            let column = columns.iter().position(|column| column == name);
            answer["rows"][1][column.unwrap()].as_f64().unwrap()
        };
        // None of its samples is missing, but most of the run has none.
        assert_eq!((cell("valid"), cell("missing")), (3.0, 0.0));
        assert!(cell("coverage") < 0.3, "{answer}");
        assert!(cell("longest_gap_s") > 7.0, "{answer}");
    }
}

#[test]
fn every_reading_of_a_mangohud_log_has_its_name_and_unit() {
    let log = "fps,frametime,cpu_load,cpu_power,gpu_load,cpu_temp,gpu_temp,gpu_core_clock,\
        gpu_mem_clock,gpu_vram_used,gpu_power,ram_used,swap_used,process_rss,cpu_mhz,elapsed\n\
        100,10,20,56,96,54,67,2400,10100,7.2,300,12.4,0,2.25,4200,10000000\n\
        100,10,30,57,98,53,66,2400,10100,7.2,310,12.5,0,2.3,4250,20000000\n";
    let session = crate::csv_import::read(log.as_bytes()).unwrap();
    let summary = call(
        &[session],
        "rustcapx_sensor_summary",
        json!({ "session": 1 }),
    )
    .unwrap();
    let rows = summary["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 13);
    for row in rows {
        assert!(!row.as_array().unwrap().contains(&Value::Null), "{row}");
    }
    assert_eq!(rows[7][1], "GPU Memory Used");
    assert_eq!(rows[7][3], "GiB");
}

#[test]
fn readings_around_the_frames_only_count_if_asked_for() {
    // The log starts 5 s before the first frame and ends 5 s after the last one.
    let mut session = steady(10.0);
    let samples = (-5_i32..=15).map(|second| Sample {
        time_s: f64::from(second),
        value: Some(match second {
            0..=9 => 95.0,
            _ => 11.0,
        }),
    });
    session.runs[0].sensors[0].samples = samples.collect();
    let power = |session: &Session, arguments: Value| {
        let sessions = std::slice::from_ref(session);
        let answer = call(sessions, "rustcapx_sensor_summary", arguments).unwrap();
        answer["rows"][0].clone()
    };
    let during = json!([
        1,
        "GPU Power",
        "power",
        "W",
        10,
        0,
        95.0,
        95.0,
        95.0,
        95.0,
        1.0,
        0.0
    ]);
    assert_eq!(power(&session, json!({ "session": 1 })), during);
    // The app says the same about this run.
    let app = crate::sensor_export::summarize(&session.runs[0], None)[0].unwrap();
    assert_eq!((app.valid, app.missing, app.mean), (10, 0, 95.0));

    let whole = json!([
        1,
        "GPU Power",
        "power",
        "W",
        21,
        0,
        11.0,
        51.0,
        95.0,
        95.0,
        1.0,
        0.0
    ]);
    let range = json!({ "session": 1, "start_s": -5, "end_s": 15 });
    assert_eq!(power(&session, range), whole);
    // Without frames there is no time to limit the readings to.
    session.runs[0].frames.clear();
    assert_eq!(power(&session, json!({ "session": 1 })), whole);
}

#[test]
fn an_end_left_out_is_that_of_the_run_and_not_of_the_sensor_log() {
    // The PC idles for five minutes before the first frame and for one after the last.
    let mut session = steady(10.0);
    let samples = (-300_i32..=70).map(|second| Sample {
        time_s: f64::from(second),
        value: Some(if (0..10).contains(&second) {
            300.0
        } else {
            30.0
        }),
    });
    session.runs[0].sensors[0].samples = samples.collect();
    let ask = |session: &Session, tool: &str, mut arguments: Value| {
        arguments["session"] = json!(1);
        call(std::slice::from_ref(session), tool, arguments)
    };
    for (bounds, range, readings) in [
        (
            json!({ "end_s": 5 }),
            json!({ "start_s": 0.0, "end_s": 5.0 }),
            6,
        ),
        (
            json!({ "start_s": 5 }),
            json!({ "start_s": 5.0, "end_s": 9.99 }),
            5,
        ),
    ] {
        let summary = ask(&session, "rustcapx_sensor_summary", bounds.clone()).unwrap();
        assert_eq!(summary["range"], range);
        assert_eq!(summary["rows"][0][4], readings, "{summary}");
        assert_eq!(summary["rows"][0][7], 300.0, "{summary}");
        let mut timeline = bounds;
        timeline["sensor"] = json!(1);
        let timeline = ask(&session, "rustcapx_sensor_timeline", timeline).unwrap();
        assert_eq!(timeline["samples"], readings);
    }
    // Whoever wants the readings around the run names both ends.
    let before = json!({ "end_s": -1 });
    let error = ask(&session, "rustcapx_sensor_summary", before).unwrap_err();
    assert!(error.contains("the run lasts from 0 to 9.99 s"), "{error}");
    let before = json!({ "start_s": -300, "end_s": -1 });
    let before = ask(&session, "rustcapx_sensor_summary", before).unwrap();
    assert_eq!(before["rows"][0][7], 30.0);

    // A log alone has no other times than its own.
    session.runs[0].frames.clear();
    let log = ask(&session, "rustcapx_sensor_summary", json!({ "end_s": -1 })).unwrap();
    assert_eq!(log["range"], json!({ "start_s": -300.0, "end_s": -1.0 }));
    assert_eq!(log["rows"][0][4], 300);
}

/// JSON Schema knows no difference between 1 and 1.0, and there are clients that always send the
/// second one.
#[test]
fn a_whole_number_may_have_a_fraction_of_zero() {
    let sessions = [steady(10.0), steady(5.0)];
    for (tool, integers, floats) in [
        (
            "rustcapx_list_sessions",
            json!({ "offset": 1, "max_rows": 1 }),
            json!({ "offset": 1.0, "max_rows": 1.0 }),
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": 2, "run": 1, "start_s": 1, "end_s": 2 }),
            json!({ "session": 2.0, "run": 1.0, "start_s": 1.0, "end_s": 2.0 }),
        ),
        (
            "rustcapx_frame_samples",
            json!({ "session": 1, "max_rows": 50 }),
            json!({ "session": 1.0, "max_rows": 5e1 }),
        ),
        (
            "rustcapx_sensor_timeline",
            json!({ "session": 1, "sensor": 2, "offset": 0 }),
            json!({ "session": 1.0, "sensor": 2.0, "offset": -0.0 }),
        ),
        (
            "rustcapx_compare_runs",
            json!({ "runs": [{ "session": 1 }, { "session": 2, "run": 1 }] }),
            json!({ "runs": [{ "session": 1.0 }, { "session": 2.0, "run": 1.0 }] }),
        ),
    ] {
        let expected = call(&sessions, tool, integers).unwrap();
        assert_eq!(call(&sessions, tool, floats), Ok(expected), "{tool}");
    }
    for wrong in [1.5, -1.0, 1e300] {
        let wrong = json!({ "session": wrong });
        let error = call(&sessions, "rustcapx_analyze_run", wrong).unwrap_err();
        assert!(error.contains("argument session"), "{error}");
    }

    let ping = r#"{"jsonrpc":"2.0","id":3.0,"method":"ping"}"#.to_owned();
    let pong = json!({ "jsonrpc": "2.0", "id": 3.0, "result": {} });
    assert_eq!(converse(&[], &[ping]), [pong]);
}

#[test]
fn a_wrong_argument_is_explained() {
    let sessions = [steady(10.0), steady(5.0)];
    for (tool, arguments, reason) in [
        ("rustcapx_analyze_run", json!({}), "session is missing"),
        (
            "rustcapx_analyze_run",
            json!({ "session": 0 }),
            "no session 0",
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": 3 }),
            "from 1 to 2",
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": 1, "run": 2 }),
            "no run 2",
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": "1" }),
            "argument session",
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": -1 }),
            "argument session",
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": 1, "path": "C:\\Windows\\win.ini" }),
            "but not path",
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": 1, "timing": "cpu" }),
            "argument timing",
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": 1, "start_s": 5, "end_s": 2 }),
            "from 5 to 2 s is empty",
        ),
        (
            "rustcapx_analyze_run",
            json!({ "session": 1, "start_s": 500, "end_s": 600 }),
            "in this range",
        ),
        (
            "rustcapx_frame_samples",
            json!({ "session": 1, "max_rows": 2001 }),
            "from 1 to 2000",
        ),
        (
            "rustcapx_sensor_summary",
            json!({ "session": 1, "max_rows": 0 }),
            "from 1 to 500",
        ),
        (
            "rustcapx_compare_runs",
            json!({ "runs": [{ "session": 1 }, { "path": "other.json" }] }),
            "unknown field `path`",
        ),
    ] {
        let error = call(&sessions, tool, arguments.clone()).unwrap_err();
        assert!(error.contains(reason), "{arguments}: {error}");
    }
}

#[test]
fn only_a_known_tool_is_called() {
    let tool = |name: &str, arguments: Value| {
        let params = json!({ "name": name, "arguments": arguments });
        stateless(1, "tools/call", params)
    };
    let long_name = "x".repeat(100_000);
    let replies = converse(
        &[],
        &[
            tool("cfx_get_record", json!({ "id": "D:\\Captures\\run.json" })),
            tool(&long_name, json!({})),
            tool("rustcapx_list_sessions", json!(["D:\\Captures"])),
            stateless(1, "tools/call", json!({})),
        ],
    );
    assert_eq!(replies.len(), 4);
    for reply in replies {
        assert_eq!(reply["error"]["code"], -32602);
        assert!(reply.to_string().len() < 1000);
    }
}

/// Clients of both generations, with calls that a tool answers, that it refuses and that never
/// reach it.
#[test]
fn a_client_of_version_0_1_keeps_its_tool_names() {
    let sessions = [steady(10.0), steady(5.0)];
    let one = json!({ "session": 1 });
    let two = json!({ "runs": [{ "session": 1 }, { "session": 2 }] });
    let arguments = [json!({}), one.clone(), one.clone(), two, one];
    for ((former, present), arguments) in FORMER_NAMES.into_iter().zip(arguments) {
        let replies_to = |name: &str| {
            let hello = json!({ "protocolVersion": "2025-11-25" });
            let params = |arguments: Value| json!({ "name": name, "arguments": arguments });
            let path = "D:\\Captures\\run.json";
            converse(
                &sessions,
                &[
                    plain(1, "initialize", hello),
                    plain(2, "tools/call", params(arguments.clone())),
                    stateless(3, "tools/call", params(arguments.clone())),
                    plain(4, "tools/call", params(json!({ "path": path }))),
                    plain(5, "tools/call", params(json!([path]))),
                ],
            )
        };
        let replies = replies_to(former);
        assert_eq!(replies, replies_to(present), "{former}");
        assert_eq!(replies.len(), 5);
        for reply in &replies[1..3] {
            let answer = &reply["result"]["structuredContent"];
            assert!(answer.is_object(), "{former}: {reply}");
        }
        // However it was called, the tool gives the name that the list shows.
        let refusal = &replies[3]["result"];
        assert_eq!(refusal["isError"], true, "{former}");
        let text = refusal["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with(&format!("{present} takes ")), "{text}");
        assert_eq!(replies[4]["error"]["code"], -32602, "{former}");
    }
}

#[test]
fn previous_analysis_names_resolve_to_the_same_tools() {
    for tool in tools::TOOLS {
        let old = tool.name.replacen("rustcapx_", "rustcap_", 1);
        assert_eq!(tools::named(&old).unwrap().name, tool.name);
    }
    let sessions = [steady(10.0)];
    let list = |name| call(&sessions, name, json!({})).unwrap();
    assert_eq!(
        list("rustcap_list_sessions"),
        list("rustcapx_list_sessions")
    );
}

/// All that a client can show its model before the first call is in these replies.
#[test]
fn the_former_names_are_not_offered() {
    let hello = json!({ "protocolVersion": "2025-11-25" });
    let replies = converse(
        &[],
        &[
            stateless(1, "server/discover", json!({})),
            stateless(2, "tools/list", json!({})),
            plain(3, "initialize", hello),
            plain(4, "tools/list", json!({})),
        ],
    );
    assert_eq!(replies.len(), 4);
    for reply in &replies {
        assert!(reply["result"].is_object(), "{reply}");
        let text = reply.to_string().to_lowercase();
        for name in ["cfx", "capframex", "rustcap_", "rustcap-mcp"] {
            assert!(!text.contains(name), "{name}: {reply}");
        }
    }
    let list = |index: usize| replies[index]["result"]["tools"].as_array().unwrap();
    assert_eq!(list(1), list(3));
    assert_eq!(list(1).len(), tools::TOOLS.len());
    for tool in list(1) {
        let name = tool["name"].as_str().unwrap();
        assert!(name.starts_with("rustcapx_"), "{name}");
        assert_eq!(tools::named(name).unwrap().name, name);
    }
}

/// The former names are a closed list. Neither their prefix nor a similar spelling is enough.
#[test]
fn no_other_name_leads_to_a_tool() {
    let names = [
        // Tools of CapFrameX, whose names have the former prefix, too.
        "cfx_compare_records",
        "cfx_get_sensor_summary",
        "cfx_set_config",
        "cfx_start_capture",
        // The present prefix does not lead to them either.
        "rustcap_start_capture",
        "rustcap_edit_overlay",
        "rustcap_get_live_sensor_snapshot",
        "rustcap_refresh_library",
        "rustcap_rustcapx_list_sessions",
        "rustcapx_get_record",
        "rustcapx_start_capture",
        // Almost a name.
        "",
        "cfx_",
        "rustcapx_",
        "list_sessions",
        "cfx-list-sessions",
        "cfx_list_session",
        "cfx_list_sessions ",
        "cfx_list_sessions\0",
        "CFX_LIST_SESSIONS",
        "Rustcapx_list_sessions",
        "cfx_rustcapx_list_sessions",
        "rustcapx_cfx_list_sessions",
        "mcp__capframex__cfx_list_sessions",
    ];
    let calls = names.map(|name| {
        let params = json!({ "name": name, "arguments": {} });
        stateless(1, "tools/call", params)
    });
    let replies = converse(&[steady(10.0)], &calls);
    assert_eq!(replies.len(), names.len());
    for (reply, name) in replies.iter().zip(names) {
        assert_eq!(reply["error"]["code"], -32602, "{name:?}");
        assert_eq!(reply["error"]["message"], format!("Unknown tool: {name}"));
        assert_eq!(reply.get("result"), None, "{name:?}");
    }
}

#[test]
fn tools_take_no_free_text_and_change_nothing() {
    fn assert_no_free_text(schema: &Value) {
        if schema["type"] == "string" {
            assert!(schema["enum"].is_array(), "{schema}");
        }
        for nested in schema.as_object().into_iter().flat_map(|it| it.values()) {
            assert_no_free_text(nested);
        }
    }
    let mut names = std::collections::BTreeSet::new();
    for tool in tools::TOOLS {
        assert!(names.insert(tool.name), "duplicate tool {}", tool.name);
        let legacy = tool.name.replacen("rustcapx_", "cfx_", 1);
        let was_known = FORMER_NAMES.iter().any(|(_, name)| *name == tool.name);
        assert_eq!(tools::named(&legacy).is_some(), was_known, "{legacy}");
        let definition = tool.definition();
        assert_no_free_text(&definition["inputSchema"]);
        assert_eq!(definition["inputSchema"]["additionalProperties"], false);
        assert_eq!(definition["annotations"]["readOnlyHint"], true);
        // Some clients cut or refuse longer descriptions.
        assert!(definition["description"].as_str().unwrap().len() <= 1024);
    }
}

#[test]
fn no_reply_repeats_what_a_capture_says_about_its_owner() {
    const SECRET: &str = "Hildegard";
    let secret = || SECRET.to_owned();
    let metadata = || Metadata::from([(secret(), json!(SECRET))]);
    let Run {
        mut frames,
        mut sensors,
        ..
    } = steady(10.0).runs.remove(0);
    for frame in &mut frames {
        frame.frame_type = Some(secret());
        frame.present_mode = Some(secret());
    }
    for sensor in &mut sensors {
        sensor.key = secret();
        sensor.name = format!("GPU Core {SECRET}");
        sensor.kind = secret();
        sensor.unit = secret();
    }
    // Every field is written out, so that a new one cannot be forgotten here.
    let session = Session {
        title: secret(),
        comment: secret(),
        created: secret(),
        cpu: secret(),
        gpu: secret(),
        runs: vec![Run {
            id: StreamId {
                application: secret(),
                pid: 987_654_321,
                swap_chain: secret(),
            },
            runtime: secret(),
            frames,
            sensors,
            extras: metadata(),
        }],
        metadata: metadata(),
        warnings: vec![secret()],
    };
    let sessions = [session.clone(), session];
    for registered in tools::TOOLS {
        let tool = registered.name;
        let arguments = match tool {
            "rustcapx_list_sessions" => json!({}),
            "rustcapx_compare_runs" | "rustcapx_regressions" => {
                json!({ "runs": [{ "session": 1 }, { "session": 2 }] })
            }
            "rustcapx_sensor_timeline" => json!({ "session": 1, "sensor": 1 }),
            _ => json!({ "session": 1 }),
        };
        let answer = call(&sessions, tool, arguments).unwrap().to_string();
        assert!(!answer.contains(SECRET), "{tool}: {answer}");
        assert!(!answer.contains("987654321"), "{tool}: {answer}");
    }
    let display = json!({ "session": 1, "timing": "display" });
    let error = call(&sessions, "rustcapx_analyze_run", display).unwrap_err();
    assert!(!error.contains(SECRET), "{error}");

    // The same goes for a combined capture, which describes its sources, and for runs that have no
    // timing in common.
    let mut combined = edit::combine(&[&sessions[0], &sessions[1]], SECRET).unwrap();
    for frame in combined.runs[0].frames.iter_mut().step_by(2) {
        frame.frame_type = Some("Application".into());
    }
    combined.runs[1].runtime = "Synthetic".into();
    let runs = json!([{ "session": 1 }, { "session": 1, "run": 2 }]);
    let runs = json!({ "runs": runs, "timing": "application" });
    let mixed = call(&[combined], "rustcapx_compare_runs", runs).unwrap();
    assert_eq!(mixed["same_timing"], false);
    assert_eq!(mixed["same_gpu"], true);
    assert_eq!(mixed["runs"][1]["synthetic"], true);
    let mixed = mixed.to_string();
    assert!(!mixed.contains(SECRET), "{mixed}");
    assert!(!mixed.contains("987654321"), "{mixed}");
}
