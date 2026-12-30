//! Read-only access to captures for AI clients: an MCP server on standard input and output.
//!
//! `rustcap-mcp <capture file>...` loads the captures named on its command line and answers
//! questions about them until its input ends. MCP clients start it themselves, for example with
//!
//! ```json
//! {
//!   "mcpServers": {
//!     "rustcap": {
//!       "command": "rustcap-mcp",
//!       "args": ["D:\\Captures\\before.json", "D:\\Captures\\after.json"]
//!     }
//!   }
//! }
//! ```
//!
//! # What a client can do
//!
//! CapFrameX, the original .NET application, offers MCP over HTTP. It listens on every network
//! interface with the administrator rights of the application, answers any web page, takes file
//! paths as record ids and can change settings and start captures. Here the command line grants
//! everything there is:
//!
//! - **The named captures and no other file.** They are loaded before the first request is read, and
//!   their paths are not kept. Requests refer to them by number, and no argument is free text.
//! - **Reading and nothing else.** An answer is computed from the loaded captures. This module opens
//!   no socket, starts no program and writes nothing but its replies.
//! - **No names.** Captures hold the name of the PC, comments, process names, hardware and dates.
//!   None of it is in a reply, which consists of numbers and of words from this source code. The one
//!   exception are sensor names made of common hardware terms. This also keeps text that somebody
//!   put into a capture away from the model that reads the replies.
//!
//! An error at the start goes to standard error and may name a file, for the person who typed it.
//!
//! # Tools
//!
//! - `rustcap_list_sessions`: the sessions and their runs, with frame counts and time ranges
//! - `rustcap_analyze_run`: frame rate and frame time statistics
//! - `rustcap_frame_samples`: the frame times, summed up where there are more than fit
//! - `rustcap_compare_runs`: the statistics of several runs and how far they are apart
//! - `rustcap_sensor_summary`: what the sensors read
//!
//! Version 0.1 called them `cfx_list_sessions` and so on. Its clients may still send those five
//! names, which reach the same tools under the same rules, but no reply offers them. Every other
//! name is unknown, also those of the tools of CapFrameX, which begin with `cfx_` as well.
//!
//! Sessions, runs and sensors are counted from 1. All but the first tool take a run and a range in
//! seconds, and those about frames a timing. A wrong argument is a tool result with `isError` that
//! says what to change, because clients need not show protocol errors to their model.
//!
//! The numbers are those of the desktop and the command line, with the same reservations:
//!
//! - An answer names the timing that was measured. Runs of different timings are listed beside each
//!   other, but no percentage compares them.
//! - An example or a simulation is marked as `synthetic`, so that nobody takes it for a game.
//! - Without a range, sensors count from the first to the last frame of the run.
//!
//! # Protocol
//!
//! Every line is one JSON-RPC 2.0 message. Clients of both generations of MCP are served, also on
//! the same connection:
//!
//! - `2026-07-28` has no handshake. Each request names its version and the capabilities of the client
//!   in `_meta`, and `server/discover` lists the versions this server supports.
//! - `2025-11-25`, `2025-06-18` and `2024-11-05` begin with `initialize`. A client that asks for
//!   another version is offered the newest of these that is not newer.
//!
//! # Limits
//!
//! A request may be 1 MiB long, a longer one is skipped and reported. Replies stay below 1 MiB, and
//! their tables below a number of rows the client can lower. Requests are answered one after another
//! in their order, so a client cannot start work faster than it is done.

use crate::model::Session;
use anyhow::{Context, Result, bail, ensure};
use protocol::Server;
use std::io::{self, BufRead, ErrorKind, IsTerminal, Write};
use std::path::PathBuf;

mod labels;
mod protocol;
#[cfg(test)]
mod tests;
mod tools;

/// The most captures one server keeps in memory.
const MAX_SESSIONS: usize = 64;

/// Longest request in bytes. A call needs a fraction of it, but clients may send their icons along.
const MAX_REQUEST_BYTES: usize = 1024 * 1024;

/// Serves the captures at `paths` on standard input and output until the client closes one of them.
///
/// Fails before it reads a request if there is no path or a capture cannot be opened.
pub fn run(paths: &[PathBuf]) -> Result<()> {
    let sessions = load(paths)?;
    let input = io::stdin().lock();
    if input.is_terminal() {
        eprintln!("This server is meant to be started by an MCP client. Press Ctrl+C to end it.");
    }
    serve(&sessions, input, io::stdout().lock())
}

fn load(paths: &[PathBuf]) -> Result<Vec<Session>> {
    if paths.is_empty() {
        bail!("No capture to serve\n\nUsage: rustcap-mcp <capture file>...");
    }
    ensure!(
        paths.len() <= MAX_SESSIONS,
        "{} captures are too many, the limit is {MAX_SESSIONS}",
        paths.len()
    );
    // A client may select a library in one invocation. Limit the combined input
    // to the same budget that the desktop reader allows for one recording.
    check_input_bytes(paths, crate::storage::MAX_RECORDING_BYTES)?;
    let mut sessions = Vec::with_capacity(paths.len());
    for path in paths {
        let session = crate::storage::open(path)?;
        ensure!(
            !session.runs.is_empty(),
            "{} contains no run",
            path.display()
        );
        sessions.push(session);
    }
    Ok(sessions)
}

fn check_input_bytes(paths: &[PathBuf], limit: u64) -> Result<()> {
    let mut remaining = limit;
    for path in paths {
        let file = path
            .metadata()
            .with_context(|| format!("Cannot read {}", path.display()))?;
        ensure!(file.is_file(), "{} is not a file", path.display());
        remaining = remaining
            .checked_sub(file.len())
            .context("Selected captures exceed the combined input limit. Open a smaller group.")?;
    }
    Ok(())
}

/// Answers the lines of `input` until it ends or nobody reads `output` any more.
fn serve(sessions: &[Session], mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    let mut server = Server::new(sessions);
    let mut line = Vec::new();
    loop {
        let next = next_line(&mut input, &mut line, MAX_REQUEST_BYTES);
        let reply = match next.context("Could not read a request")? {
            Line::End => return Ok(()),
            Line::Complete => server.reply(&line),
            Line::TooLong => Some(protocol::too_long(MAX_REQUEST_BYTES)),
        };
        let Some(mut reply) = reply else { continue };
        reply.push('\n');
        let written = output.write_all(reply.as_bytes());
        match written.and_then(|()| output.flush()) {
            Err(error) if error.kind() == ErrorKind::BrokenPipe => return Ok(()),
            written => written.context("Could not write a reply")?,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Line {
    Complete,
    TooLong,
    End,
}

/// Reads a line without its end into `line`. A line of more than `limit` bytes is read to its end
/// but not kept, so it takes no memory and the next one is still understood.
fn next_line(input: &mut impl BufRead, line: &mut Vec<u8>, limit: usize) -> io::Result<Line> {
    line.clear();
    let mut too_long = false;
    loop {
        let available = match input.fill_buf() {
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            available => available?,
        };
        let end = available.iter().position(|&byte| byte == b'\n');
        let part = &available[..end.unwrap_or(available.len())];
        too_long |= line.len() + part.len() > limit;
        if !too_long {
            line.extend_from_slice(part);
        }
        let at_end_of_input = available.is_empty();
        let used = end.map_or(available.len(), |end| end + 1);
        input.consume(used);
        if at_end_of_input && !too_long && line.is_empty() {
            return Ok(Line::End);
        }
        if at_end_of_input || end.is_some() {
            return Ok(if too_long {
                Line::TooLong
            } else {
                Line::Complete
            });
        }
    }
}
