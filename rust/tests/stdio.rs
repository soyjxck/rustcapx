//! Use real child pipes to test the packaged stdio interface. No service or system integration.
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::io::Write;
use std::process::{Command, Stdio};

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
