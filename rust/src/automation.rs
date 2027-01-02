//! Local MCP server over standard input/output. File arguments grant access to
//! selected recordings. Additional capabilities require explicit startup options.
//! See rust/README.md for supported tools and the access boundaries.

use crate::model::Session;
use anyhow::{Context, Result, bail, ensure};
use protocol::Server;
use std::io::{self, BufRead, ErrorKind, IsTerminal, Write};
use std::path::PathBuf;

mod labels;
mod library;
mod live;
#[cfg(all(windows, feature = "desktop"))]
mod preferences;
mod protocol;
#[cfg(test)]
mod tests;
mod tools;

/// The most captures one server loads when it starts.
const MAX_SESSIONS: usize = 64;

/// Longest request in bytes. A call needs a fraction of it, but clients may send their icons along.
const MAX_REQUEST_BYTES: usize = 1024 * 1024;

/// Serves the captures at `paths` on standard input and output until the client closes one of them.
///
/// Fails before it reads a request if there is no path or a capture cannot be opened.
pub fn run(paths: &[PathBuf]) -> Result<()> {
    listen(Server::new(load(paths)?))
}

/// The client supplies grants at process creation. No RPC can grant new access.
#[derive(clap::Parser, Default)]
#[command(
    name = "rustcapx-mcp",
    version,
    about = "RustCapX MCP server — Analyze selected frame recordings over stdio"
)]
struct Options {
    /// Explicit files to serve, in session order.
    files: Vec<PathBuf>,
    /// Discover recent local JSON and CSV recordings in this one folder.
    #[arg(long, conflicts_with = "files")]
    library: Option<PathBuf>,
    /// Permit bounded native captures of this process only, in memory.
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    allow_capture_pid: Option<u32>,
    /// Permit a tool to sample live system sensors.
    #[arg(long)]
    allow_sensors: bool,
    /// Grant read access to visual settings in this preferences.json.
    #[cfg(all(windows, feature = "desktop"))]
    #[arg(long)]
    profile: Option<PathBuf>,
    /// Also allow edits to the visual settings of the selected profile.
    #[cfg(all(windows, feature = "desktop"))]
    #[arg(long, requires = "profile")]
    allow_visual_edits: bool,
}

pub fn run_cli() -> Result<()> {
    use clap::Parser;
    listen(Server::configured(Options::parse())?)
}

fn listen(server: Server) -> Result<()> {
    let input = io::stdin().lock();
    if input.is_terminal() {
        eprintln!("This server is meant to be started by an MCP client. Press Ctrl+C to end it.");
    }
    serve_server(server, input, io::stdout().lock())
}

fn load(paths: &[PathBuf]) -> Result<Vec<Session>> {
    if paths.is_empty() {
        bail!("No capture to serve\n\nUsage: rustcapx-mcp <capture file>...");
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
#[cfg(test)]
fn serve(sessions: &[Session], input: impl BufRead, output: impl Write) -> Result<()> {
    serve_server(Server::new(sessions.to_vec()), input, output)
}

fn serve_server(mut server: Server, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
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
