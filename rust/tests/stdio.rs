//! Use real child pipes to test the packaged stdio interface. No service or system integration.
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[test]
fn stdio_can_only_analyze_the_specified_recording() {
    let folder = tempfile::Builder::new()
        .prefix("private-mcp-")
        .tempdir()
        .unwrap();
    let input = folder.path().join("PrivateSource.csv");
    let mut csv = String::from(
        "Application,ProcessID,SwapChainAddress,PresentRuntime,TimeInMs,MsBetweenPresents\n",
    );
    let mut elapsed = 0;
    for i in 0..1_000 {
        let interval = if matches!(i, 250 | 500 | 750) { 40 } else { 10 };
        elapsed += interval;
        writeln!(
            csv,
            "PrivateGame.exe,7321,0xC0FFEE12,Synthetic,{elapsed},{interval}"
        )
        .unwrap();
    }
    std::fs::write(&input, csv).unwrap();
    let mut process = Command::new(env!("CARGO_BIN_EXE_rustcapx-mcp"))
        .arg(input)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = process.stdin.take().unwrap();
    for (i, (method, mut params)) in [
        ("server/discover", json!({})),
        ("tools/list", json!({})),
        (
            "tools/call",
            json!({"name":"rustcapx_list_sessions","arguments":{}}),
        ),
        (
            "tools/call",
            json!({"name":"rustcapx_analyze_run","arguments":{"session":1,"run":1}}),
        ),
        (
            "tools/call",
            json!({"name":"rustcapx_analyze_run","arguments":{"session":1,"path":"other.json"}}),
        ),
        (
            "tools/call",
            json!({"name":"rustcapx_start_capture","arguments":{}}),
        ),
        (
            "tools/call",
            json!({"name":"cfx_analyze_run","arguments":{"session":1,"run":1}}),
        ),
        (
            "tools/call",
            json!({"name":"cfx_start_capture","arguments":{}}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion":"2026-07-28",
            "io.modelcontextprotocol/clientCapabilities":{}
        });
        writeln!(
            pipe,
            "{}",
            json!({"id":i+1,"jsonrpc":"2.0","method":method,"params":params})
        )
        .unwrap();
    }
    drop(pipe);
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response = String::from_utf8(output.stdout).unwrap();
    for private in ["PrivateGame", "PrivateSource", "C0FFEE12", "private-mcp-"] {
        assert!(!response.contains(private), "disclosed {private}");
    }
    let replies = response
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 8);
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 15);
    assert!(
        tools
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == true)
    );
    assert!(
        tools
            .iter()
            .all(|t| t["name"].as_str().unwrap().starts_with("rustcapx_"))
    );
    let analysis = &replies[3]["result"]["structuredContent"];
    assert_eq!(analysis["synthetic"], true);
    let stats = &analysis["statistics"];
    assert_eq!(stats["valid"], 1_000);
    assert_eq!(stats["stutter_count"], 3);
    // 997 × 10 ms + 3 × 40 ms = 10.09 s. The server rounds to three decimals.
    assert_eq!(stats["avg_fps"], 99.108);
    assert_eq!(replies[4]["result"]["isError"], true);
    assert_eq!(replies[5]["error"]["code"], -32602);
    assert_eq!(replies[6]["result"], replies[3]["result"]);
    assert_eq!(replies[7]["error"]["code"], -32602);
}

/// A running server that is asked one thing after the other.
struct Server {
    process: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn start(arguments: &[&OsStr]) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_rustcapx-mcp"))
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = process.stdin.take().unwrap();
        let output = BufReader::new(process.stdout.take().unwrap());
        Self {
            process,
            input,
            output,
        }
    }

    fn ask(&mut self, method: &str, mut params: Value) -> Value {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        writeln!(self.input, "{request}").unwrap();
        let mut reply = String::new();
        self.output.read_line(&mut reply).unwrap();
        let mut reply: Value = serde_json::from_str(&reply).unwrap();
        assert!(reply["result"].is_object(), "{method}: {reply}");
        reply["result"].take()
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let params = json!({ "name": tool, "arguments": arguments });
        let mut result = self.ask("tools/call", params);
        assert_ne!(result["isError"], true, "{tool}: {result}");
        result["structuredContent"].take()
    }

    fn end(mut self) {
        drop(self.input);
        assert!(self.process.wait().unwrap().success());
    }
}

#[test]
fn a_granted_library_keeps_all_tools_and_delivers_the_next_recording() {
    let folder = tempfile::tempdir().unwrap();
    let old = include_bytes!("../../fixtures/synthetic/recordings/SyntheticShort.csv");
    for index in 0..66 {
        std::fs::write(folder.path().join(format!("old{index}.csv")), old).unwrap();
    }
    // Nothing here calls the tool of the sensors. The grant alone adds it to the list.
    let mut server = Server::start(&[
        "--library".as_ref(),
        folder.path().as_ref(),
        "--allow-sensors".as_ref(),
    ]);
    for method in ["server/discover", "tools/list"] {
        let result = server.ask(method, json!({}));
        assert_eq!(result["resultType"], "complete");
        // The revision requires both, and its clients refuse a list without them.
        assert!(result["ttlMs"].is_u64(), "{method}: {result}");
        assert_eq!(result["cacheScope"], "private", "{method}");
        if method == "tools/list" {
            assert_eq!(result["tools"].as_array().unwrap().len(), 17);
        }
    }
    let listed = server.call("rustcapx_list_sessions", json!({}));
    assert_eq!(listed["sessions"], 64);

    let new = include_bytes!("../../fixtures/synthetic/recordings/SyntheticPresentMon.csv");
    std::fs::write(folder.path().join("new.csv"), new).unwrap();
    let refreshed = server.call("rustcapx_refresh_library", json!({}));
    assert_eq!(refreshed["added"], 1);
    assert_eq!(refreshed["new_left_out"], 0);
    // Some clients send every number with a fraction.
    let listed = server.call("rustcapx_list_sessions", json!({ "offset": 64.0 }));
    assert_eq!(listed["rows"][0][0], 65);
    assert!(listed["rows"][0][2].as_u64() > Some(100), "{listed}");

    let stutters = server.call("rustcapx_stutters", json!({ "session": 65 }));
    assert_eq!(stutters["matches"], 3);
    for stutter in stutters["rows"].as_array().unwrap() {
        let at = json!({ "session": 65, "start_s": stutter[0], "end_s": stutter[0] });
        let samples = server.call("rustcapx_frame_samples", at);
        assert_eq!(samples["rows"], json!([[stutter[0], stutter[1]]]));
    }
    server.end();
}
