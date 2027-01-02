//! JSON-RPC messages, the protocol revisions and the methods they offer.

#[cfg(all(windows, feature = "desktop"))]
use super::preferences;
use super::{
    Options, library, live,
    tools::{self, TOOLS},
};
use crate::model::Session;
use serde_json::{Map, Value, json};

/// The revision without a handshake: every request states its version and the client's capabilities.
const STATELESS: &str = "2026-07-28";

/// The revisions that start with `initialize`, newest first. 2025-03-26 is missing because its
/// servers have to accept batches, which the revisions before and after it do not have.
const HANDSHAKE: [&str; 3] = ["2025-11-25", "2025-06-18", "2024-11-05"];

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const UNSUPPORTED_VERSION: i32 = -32022;

/// Longest id of a request. Every reply repeats it.
const MAX_ID_BYTES: usize = 256;

/// Longest tool result. A reply holds it twice, as text and as structured content, and the quotes
/// of the text once more as escapes, so no reply reaches 1 MiB.
const MAX_RESULT_BYTES: usize = 256 * 1024;

/// How long a client may keep the tool list. It cannot change while the server runs.
const CACHE_MS: u32 = 3_600_000;

/// What clients may tell their model about this server.
const INSTRUCTIONS: &str = "User-selected frame recordings and any optional permissions explicitly granted at startup. \
    Begin with rustcapx_list_sessions. Sessions are numbered from 1 in import order, \
    runs from 1 within their session. A synthetic run is an example or a \
    simulation, never the measurement of a game. The names of games, hardware, files and people \
    are withheld: ask the user which session is which if it matters.";

/// The state of one connection.
pub struct Server {
    sessions: Vec<Session>,
    library: Option<library::Library>,
    live: live::Live,
    live_count: usize,
    #[cfg(all(windows, feature = "desktop"))]
    profile: Option<preferences::Preferences>,
    /// Whether `initialize` came, which older clients send before anything else.
    initialized: bool,
}

impl Server {
    pub fn new(sessions: Vec<Session>) -> Self {
        Self {
            sessions,
            initialized: false,
            library: None,
            live: live::Live::new(None, false),
            live_count: 0,
            #[cfg(all(windows, feature = "desktop"))]
            profile: None,
        }
    }

    pub(super) fn configured(opts: Options) -> anyhow::Result<Self> {
        let mut this = Self::new(if opts.files.is_empty() {
            vec![]
        } else {
            super::load(&opts.files)?
        });
        if let Some(root) = opts.library {
            let mut folder = library::Library::new(root)?;
            folder.refresh(&mut this.sessions)?;
            this.library = Some(folder);
        }
        this.live = live::Live::new(opts.allow_capture_pid, opts.allow_sensors);
        #[cfg(all(windows, feature = "desktop"))]
        if let Some(path) = opts.profile {
            this.profile = Some(preferences::Preferences::new(
                path,
                opts.allow_visual_edits,
            )?);
        }
        anyhow::ensure!(
            !this.sessions.is_empty() || !this.extra_tools().is_empty(),
            "Select a recording or an explicit grant. See rustcapx-mcp --help."
        );
        Ok(this)
    }

    fn extra_tools(&self) -> Vec<Value> {
        let mut list = self.live.list();
        if self.library.is_some() {
            list.push(library::descriptor());
        }
        #[cfg(all(windows, feature = "desktop"))]
        if let Some(profile) = &self.profile {
            list.extend(profile.list());
        }
        list
    }

    /// The reply to one line of input, or nothing if it asks for none.
    pub fn reply(&mut self, line: &[u8]) -> Option<String> {
        if line.trim_ascii().is_empty() {
            return None;
        }
        let mut message = match serde_json::from_slice::<Value>(line) {
            Ok(Value::Object(message)) => message,
            Ok(_) => {
                let text = "A message must be a single JSON-RPC object";
                return Some(Failure::new(INVALID_REQUEST, text).reply(None));
            }
            Err(error) => {
                let text = format!("Parse error: {error}");
                return Some(Failure::new(PARSE_ERROR, text).reply(None));
            }
        };
        let is_answer = message.contains_key("result") || message.contains_key("error");
        if is_answer && !message.contains_key("method") {
            // This server asks nothing. Two programs that report stray answers to each other as
            // errors would never stop.
            return None;
        }
        let id = message.remove("id");
        if id.as_ref().is_some_and(|id| !is_request_id(id)) {
            let text = format!("An id must be an integer or at most {MAX_ID_BYTES} bytes of text");
            return Some(Failure::new(INVALID_REQUEST, text).reply(None));
        }
        let Some(Value::String(method)) = message.remove("method") else {
            let text = "A message must name its method";
            return Some(Failure::new(INVALID_REQUEST, text).reply(id));
        };
        // A message without an id is a notification, which is never answered. None has an effect:
        // requests are answered one by one, so even a cancellation comes too late.
        let id = id?;
        let result = if message.get("jsonrpc").and_then(Value::as_str) == Some("2.0") {
            self.answer(&method, message.remove("params"))
        } else {
            Err(Failure::new(INVALID_REQUEST, "jsonrpc must be \"2.0\""))
        };
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
            Err(failure) => failure.reply(Some(id)),
        })
    }

    fn answer(&mut self, method: &str, params: Option<Value>) -> Result<Value, Failure> {
        let params = match params {
            None => Map::new(),
            Some(Value::Object(params)) => params,
            Some(_) => return Err(Failure::new(INVALID_PARAMS, "params must be an object")),
        };
        if method == "initialize" {
            return self.initialize(&params);
        }
        let stateless = self.is_stateless(method, &params)?;
        let mut result = match method {
            "tools/list" => list_tools(&params, self.extra_tools())?,
            "tools/call" => self.call_tool(&params)?,
            "server/discover" if stateless => json!({
                "supportedVersions": supported_versions(),
                "capabilities": capabilities(),
                "instructions": INSTRUCTIONS,
            }),
            "ping" if !stateless => json!({}),
            _ => {
                let text = format!("Method not found: {}", excerpt(method));
                return Err(Failure::new(METHOD_NOT_FOUND, text));
            }
        };
        if stateless {
            result["resultType"] = json!("complete");
            result["_meta"] = json!({ META_SERVER: server_info() });
            if method != "tools/call" {
                // The revision requires both hints, and clients refuse a list without them. Tools
                // of a grant are only there for whoever gave it.
                let is_granted = !self.extra_tools().is_empty();
                result["ttlMs"] = json!(CACHE_MS);
                result["cacheScope"] = json!(if is_granted { "private" } else { "public" });
            }
        }
        Ok(result)
    }

    /// Opens a connection the way of the older revisions.
    fn initialize(&mut self, params: &Map<String, Value>) -> Result<Value, Failure> {
        let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) else {
            let text = "initialize must name a protocolVersion";
            return Err(Failure::new(INVALID_PARAMS, text));
        };
        // The dates sort as text. An unsupported version is answered with the newest one before
        // it, which its client is the most likely to know as well.
        let version = HANDSHAKE
            .into_iter()
            .find(|version| *version <= requested)
            .unwrap_or(HANDSHAKE[0]);
        self.initialized = true;
        Ok(json!({
            "protocolVersion": version,
            "capabilities": capabilities(),
            "serverInfo": server_info(),
            "instructions": INSTRUCTIONS,
        }))
    }

    /// Whether a request follows the revision without a handshake, which shows in its `_meta`.
    /// One connection may mix such requests with those after an `initialize`.
    fn is_stateless(&self, method: &str, params: &Map<String, Value>) -> Result<bool, Failure> {
        let meta = params.get("_meta");
        let version = meta.and_then(|meta| meta.get(META_VERSION));
        let capabilities = meta.and_then(|meta| meta.get(META_CAPABILITIES));
        match version {
            Some(Value::String(version)) if version == STATELESS => {
                if capabilities.is_some_and(Value::is_object) {
                    Ok(true)
                } else {
                    let text = format!("_meta must contain the object {META_CAPABILITIES}");
                    Err(Failure::new(INVALID_PARAMS, text))
                }
            }
            Some(Value::String(version)) if !HANDSHAKE.contains(&version.as_str()) => {
                Err(Failure {
                    code: UNSUPPORTED_VERSION,
                    message: "Unsupported protocol version".into(),
                    data: Some(json!({
                        "supported": supported_versions(),
                        "requested": excerpt(version),
                    })),
                })
            }
            Some(Value::String(_)) | None if self.initialized || method == "ping" => Ok(false),
            _ => {
                let text = format!(
                    "Name {META_VERSION} and {META_CAPABILITIES} in the _meta of every request, or \
                     send initialize first"
                );
                Err(Failure::new(INVALID_PARAMS, text))
            }
        }
    }

    fn call_tool(&mut self, params: &Map<String, Value>) -> Result<Value, Failure> {
        let name = params.get("name").and_then(Value::as_str);
        let name = name.unwrap_or_default();

        let mut arguments = match params.get("arguments") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(arguments)) => arguments.clone(),
            Some(_) => return Err(Failure::new(INVALID_PARAMS, "arguments must be an object")),
        };
        arguments.values_mut().for_each(write_integers);
        let arguments = &arguments;
        if let Some(tool) = tools::named(name) {
            return Ok(tool_result(tool.call(&self.sessions, arguments)));
        }
        if name == library::NAME
            && let Some(folder) = &mut self.library
        {
            if !arguments.is_empty() {
                return Ok(tool_result(
                    Err("Library refresh takes no arguments".into()),
                ));
            }
            return Ok(tool_result(
                folder
                    .refresh(&mut self.sessions)
                    .map_err(|_| "The granted library is unavailable.".into()),
            ));
        }
        #[cfg(all(windows, feature = "desktop"))]
        if let Some(profile) = &mut self.profile
            && profile.list().iter().any(|d| d["name"] == name)
        {
            return Ok(tool_result(profile.call(name, arguments)));
        }
        if !self.live.list().iter().any(|d| d["name"] == name) {
            return Err(Failure::new(
                INVALID_PARAMS,
                format!("Unknown tool: {}", excerpt(name)),
            ));
        }
        // Keep all completed session IDs stable, with a separate limit for live runs.
        if name == "rustcapx_start_capture" && self.live_count >= 8 {
            return Ok(tool_result(Err(
                "Eight captures retained. Restart MCP for another series.".into(),
            )));
        }
        let mut answer = self.live.call(name, arguments);
        if let Some(session) = self.live.take_session(self.sessions.len() + 1) {
            self.sessions.push(session);
            self.live_count += 1;
            if let Ok(value) = &mut answer {
                value["session"] = json!(self.sessions.len());
            }
        }
        Ok(tool_result(answer))
    }
}

/// The error of a line that was skipped because of its length.
pub fn too_long(limit: usize) -> String {
    let text = format!("A message may be at most {limit} bytes long");
    Failure::new(INVALID_REQUEST, text).reply(None)
}

/// Why a request got no result.
struct Failure {
    code: i32,
    message: String,
    data: Option<Value>,
}

impl Failure {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// The reply that reports it. MCP leaves out the id if the request's own cannot be used.
    fn reply(self, id: Option<Value>) -> String {
        let mut reply = json!({
            "jsonrpc": "2.0",
            "error": { "code": self.code, "message": self.message },
        });
        if let Some(data) = self.data {
            reply["error"]["data"] = data;
        }
        if let Some(id) = id {
            reply["id"] = id;
        }
        reply.to_string()
    }
}

fn is_request_id(id: &Value) -> bool {
    match id {
        Value::String(text) => text.len() <= MAX_ID_BYTES,
        // An integer may be written as 1.0, as in the arguments of a tool.
        id => id.as_f64().is_some_and(|id| id.fract() == 0.0),
    }
}

fn supported_versions() -> Vec<&'static str> {
    [STATELESS].into_iter().chain(HANDSHAKE).collect()
}

fn capabilities() -> Value {
    json!({ "tools": {} })
}

fn server_info() -> Value {
    json!({ "name": "rustcapx-mcp", "version": env!("CARGO_PKG_VERSION") })
}

fn list_tools(params: &Map<String, Value>, extra: Vec<Value>) -> Result<Value, Failure> {
    if params.get("cursor").is_some_and(|cursor| !cursor.is_null()) {
        let text = "Unknown cursor, the tool list has one page";
        return Err(Failure::new(INVALID_PARAMS, text));
    }
    let tools: Vec<Value> = TOOLS
        .iter()
        .map(|tool| tool.definition())
        .chain(extra)
        .collect();
    Ok(json!({ "tools": tools }))
}

/// Turns numbers like 1.0 into 1. To the schemas of the tools both are integers, and some clients
/// write every number with a fraction, but nothing that reads a count takes one.
fn write_integers(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(write_integers),
        Value::Object(fields) => fields.values_mut().for_each(write_integers),
        Value::Number(number) if number.is_f64() => {
            let number = number.as_f64().unwrap_or_default();
            // One that is too large for an i64 stays as it is. No count gets there.
            if number.fract() == 0.0 && number.abs() < i64::MAX as f64 {
                *value = json!(number as i64);
            }
        }
        _ => {}
    }
}

/// Wraps what a tool returned. Its errors are results too, because only those reach the model, which
/// can then correct its call.
fn tool_result(outcome: Result<Value, String>) -> Value {
    let error = match outcome {
        Ok(value) => {
            let text = value.to_string();
            if text.len() <= MAX_RESULT_BYTES {
                return json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": value,
                });
            }
            "The result is too long. Ask for fewer rows.".to_owned()
        }
        Err(error) => excerpt(&error),
    };
    json!({ "content": [{ "type": "text", "text": error }], "isError": true })
}

/// Text that may repeat what the client sent, cut to a length that keeps an error short.
fn excerpt(text: &str) -> String {
    const LONGEST: usize = 500;
    let mut characters = text.chars();
    let mut excerpt: String = characters.by_ref().take(LONGEST).collect();
    if characters.next().is_some() {
        excerpt.push('…');
    }
    excerpt
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(server: &mut Server, name: &str, args: Value) -> Result<Value, String> {
        server
            .answer("tools/call", Some(json!({"name":name,"arguments":args})))
            .map_err(|error| error.message)
    }

    #[test]
    fn cli_grants_are_required_even_for_direct_calls() {
        use clap::Parser;
        assert!(Server::configured(Options::default()).is_err());
        assert!(
            Options::try_parse_from(["rustcapx-mcp", "--library", "directory", "file.json"])
                .is_err()
        );
        assert!(Options::try_parse_from(["rustcapx-mcp", "--allow-capture-pid", "0"]).is_err());
        assert!(Options::try_parse_from(["rustcapx-mcp", "--allow-visual-edits"]).is_err());
        let mut server = Server::new(vec![]);
        server.initialized = true;
        for name in [
            "rustcapx_refresh_library",
            "rustcapx_get_capture_status",
            "rustcapx_start_capture",
            "rustcapx_stop_capture",
            "rustcapx_get_live_sensor_snapshot",
            "rustcapx_get_settings",
            "rustcapx_get_overlay",
            "rustcapx_set_settings",
            "rustcapx_edit_overlay",
        ] {
            assert!(invoke(&mut server, name, json!({})).is_err(), "{name}");
        }
    }

    #[test]
    fn scoped_server_refreshes_in_place_and_never_takes_a_path_or_pid_from_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options {
            library: Some(dir.path().into()),
            allow_capture_pid: Some(123),
            allow_sensors: true,
            ..Default::default()
        };
        let mut server = Server::configured(options).unwrap();
        server.initialized = true;
        assert_eq!(server.extra_tools().len(), 5);
        for tool in server.extra_tools() {
            // Some clients cut or refuse longer descriptions.
            let description = tool["description"].as_str().unwrap();
            assert!(description.len() <= 1024, "{description}");
        }
        assert_eq!(
            invoke(&mut server, "rustcapx_get_capture_status", json!({})).unwrap()["structuredContent"]
                ["state"],
            "idle"
        );
        for (name, args) in [
            ("rustcapx_refresh_library", json!({"path":"other"})),
            ("rustcapx_start_capture", json!({"pid":87,"duration_s":1})),
        ] {
            assert_eq!(invoke(&mut server, name, args).unwrap()["isError"], true);
        }
        std::fs::write(
            dir.path().join("unpublished.csv"),
            include_bytes!("../../../fixtures/synthetic/recordings/SyntheticPresentMon.csv"),
        )
        .unwrap();
        for count in [1, 0] {
            let result = invoke(&mut server, "rustcapx_refresh_library", json!({})).unwrap();
            assert_eq!(result["structuredContent"]["added"], count);
            assert!(!result.to_string().contains("unpublished"));
        }
        assert_eq!(server.sessions.len(), 1);
    }

    /// The official Python and TypeScript clients refuse a tool list without these two.
    #[test]
    fn cacheable_results_carry_their_hints_with_every_grant() {
        let folder = tempfile::tempdir().unwrap();
        let recording = folder.path().join("one.csv");
        let bytes = include_bytes!("../../../fixtures/synthetic/recordings/SyntheticShort.csv");
        std::fs::write(&recording, bytes).unwrap();
        #[cfg(all(windows, feature = "desktop"))]
        let profile = folder.path().join("preferences.json");
        #[cfg(all(windows, feature = "desktop"))]
        std::fs::write(&profile, b"{}").unwrap();
        let grants = [
            Options {
                files: vec![recording],
                ..Default::default()
            },
            Options {
                library: Some(folder.path().into()),
                ..Default::default()
            },
            Options {
                allow_capture_pid: Some(123),
                ..Default::default()
            },
            Options {
                allow_sensors: true,
                ..Default::default()
            },
            #[cfg(all(windows, feature = "desktop"))]
            Options {
                profile: Some(profile),
                ..Default::default()
            },
        ];
        for (index, options) in grants.into_iter().enumerate() {
            let mut server = Server::configured(options).unwrap();
            // Files open no tools of their own, so that list is the same for everybody.
            let scope = if index == 0 { "public" } else { "private" };
            for method in ["server/discover", "tools/list"] {
                let params = json!({ "_meta": { META_VERSION: STATELESS, META_CAPABILITIES: {} } });
                let Ok(result) = server.answer(method, Some(params)) else {
                    panic!("{method} failed");
                };
                assert!(result["ttlMs"].is_u64(), "{method}: {result}");
                assert_eq!(result["cacheScope"], scope, "{method}: {result}");
            }
        }
    }

    #[test]
    fn a_grant_takes_whole_numbers_with_a_fraction_of_zero() {
        let mut server = Server::configured(Options {
            allow_capture_pid: Some(123),
            ..Default::default()
        })
        .unwrap();
        server.initialized = true;
        for (seconds, reason) in [(5.0, "unavailable at startup"), (5.5, "from 1 to 300")] {
            let args = json!({ "duration_s": seconds });
            let reply = invoke(&mut server, "rustcapx_start_capture", args).unwrap();
            let text = reply["content"][0]["text"].as_str().unwrap();
            assert!(text.contains(reason), "{seconds}: {text}");
        }
    }

    #[cfg(all(windows, feature = "desktop"))]
    #[test]
    fn profile_grant_separates_read_access_from_editing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        std::fs::write(&path, b"{}").unwrap();
        for write in [false, true] {
            let mut server = Server::configured(Options {
                profile: Some(path.clone()),
                allow_visual_edits: write,
                ..Default::default()
            })
            .unwrap();
            server.initialized = true;
            assert_eq!(server.extra_tools().len(), if write { 4 } else { 2 });
            assert!(
                invoke(&mut server, "rustcapx_get_settings", json!({}))
                    .unwrap()
                    .get("structuredContent")
                    .is_some()
            );
            let reply = invoke(
                &mut server,
                "rustcapx_set_settings",
                json!({"target_fps":75}),
            );
            if write {
                assert!(reply.unwrap().get("structuredContent").is_some());
                let counts = json!({"history_runs": 3.0, "graph": {"frames": 90.0}});
                let reply = invoke(&mut server, "rustcapx_edit_overlay", counts).unwrap();
                assert_eq!(reply["structuredContent"]["history_runs"], 3);
                assert_eq!(reply["structuredContent"]["graph"]["frames"], 90);
            } else {
                assert!(reply.is_err());
                assert_eq!(std::fs::read(&path).unwrap(), b"{}");
            }
        }
    }

    #[test]
    fn an_oversized_result_becomes_an_error() {
        // The quotes around the text count as well.
        let longest = tool_result(Ok(json!("x".repeat(MAX_RESULT_BYTES - 2))));
        assert_eq!(longest.get("isError"), None);
        let longer = tool_result(Ok(json!("x".repeat(MAX_RESULT_BYTES - 1))));
        assert_eq!(longer["isError"], true);
        assert!(longer.to_string().len() < 200);
    }

    #[test]
    fn repeated_input_is_cut() {
        assert_eq!(excerpt("übrig"), "übrig");
        assert_eq!(excerpt(&"ü".repeat(500)), "ü".repeat(500));
        assert_eq!(excerpt(&"ü".repeat(501)), "ü".repeat(500) + "…");
    }
}
