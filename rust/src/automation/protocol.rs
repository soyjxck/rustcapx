//! JSON-RPC messages, the protocol revisions and the methods they offer.

use super::tools::{self, TOOLS};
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
const INSTRUCTIONS: &str = "Frame time captures of games, chosen by the user when this server was \
    started. Begin with rustcap_list_sessions. Sessions are numbered from 1 in the order of the \
    server's command line, runs from 1 within their session. A synthetic run is an example or a \
    simulation, never the measurement of a game. The names of games, hardware, files and people \
    are withheld: ask the user which session is which if it matters.";

/// The state of one connection.
pub struct Server<'a> {
    sessions: &'a [Session],
    /// Whether `initialize` came, which older clients send before anything else.
    initialized: bool,
}

impl<'a> Server<'a> {
    pub fn new(sessions: &'a [Session]) -> Self {
        Self {
            sessions,
            initialized: false,
        }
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
            "tools/list" => list_tools(&params)?,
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
                result["ttlMs"] = json!(CACHE_MS);
                result["cacheScope"] = json!("public");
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

    fn call_tool(&self, params: &Map<String, Value>) -> Result<Value, Failure> {
        let name = params.get("name").and_then(Value::as_str);
        let name = name.unwrap_or_default();
        let Some(tool) = tools::named(name) else {
            let text = format!("Unknown tool: {}", excerpt(name));
            return Err(Failure::new(INVALID_PARAMS, text));
        };
        let none = Map::new();
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => &none,
            Some(Value::Object(arguments)) => arguments,
            Some(_) => return Err(Failure::new(INVALID_PARAMS, "arguments must be an object")),
        };
        Ok(tool_result(tool.call(self.sessions, arguments)))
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
        id => id.is_i64() || id.is_u64(),
    }
}

fn supported_versions() -> Vec<&'static str> {
    [STATELESS].into_iter().chain(HANDSHAKE).collect()
}

fn capabilities() -> Value {
    json!({ "tools": {} })
}

fn server_info() -> Value {
    json!({ "name": "rustcap-mcp", "version": env!("CARGO_PKG_VERSION") })
}

fn list_tools(params: &Map<String, Value>) -> Result<Value, Failure> {
    if params.get("cursor").is_some_and(|cursor| !cursor.is_null()) {
        let text = "Unknown cursor, the tool list has one page";
        return Err(Failure::new(INVALID_PARAMS, text));
    }
    let tools: Vec<Value> = TOOLS.iter().map(|tool| tool.definition()).collect();
    Ok(json!({ "tools": tools }))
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
