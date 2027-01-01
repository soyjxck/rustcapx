//! Reports and data files, made in memory. The caller writes them to disk.
//!
//! - [`html`], [`summary_csv`] and [`summary_json`] are summaries for sharing. All three see nothing
//!   but one selection of results and labels, so what is not selected cannot get into them: no
//!   comment, no name of a computer or a user, no path, no process ID or swap chain address, no key
//!   of a sensor, no text of an import note, and of the metadata only the few details of the system
//!   that [`html`] lists. The labels they do show are cleaned of folders, addresses, serial numbers
//!   and names that the record itself gives away.
//! - [`frames_csv`] is the raw export of one run. It names the program, its process and its swap
//!   chain, and says so in a column of its own.
//!
//! Text from a record is never trusted. In the report it is always escaped, in a table it can never
//! become a formula. The report runs no script and loads nothing.
//!
//! Every function is pure. The same record gives the same bytes, so no file says when it was made,
//! and none of them changes the numbers: those come from [`analysis`](crate::analysis) and
//! [`sensors`](crate::sensors). Missing readings stay empty, apart from the legacy
//! drop flag described in [`frames_csv`].

mod chart;
mod json;
mod labels;
mod markup;
mod numbers;
mod page;
mod plot;
mod spreadsheet;
mod style;
mod summary;
#[cfg(test)]
mod tests;

use crate::model::{Run, Session, Timing};
use anyhow::Result;
use summary::Summary;

/// Formats derived from summary statistics. Raw frame/sensor exports and full
/// captures are deliberately not members of this list.
#[derive(Debug, Clone, Copy)]
pub enum ReportFormat {
    Html,
    Csv,
    Json,
}

/// The desktop and CLI leave all user-provided labels out unless the person
/// exporting the report opts in. The named library functions below retain
/// cleaned labels for integrations that already request them.
pub fn report(
    session: &Session,
    timing: Timing,
    format: ReportFormat,
    include_labels: bool,
) -> Result<Vec<u8>> {
    selected_report(session, timing, format, include_labels, None)
}

/// A CLI selection retains the input file's run numbers even when noncontiguous.
pub(crate) fn selected_report(
    session: &Session,
    timing: Timing,
    format: ReportFormat,
    include_labels: bool,
    numbers: Option<&[usize]>,
) -> Result<Vec<u8>> {
    let mut summary = Summary::new(session, timing);
    if let Some(numbers) = numbers {
        anyhow::ensure!(numbers.len() == summary.runs.len(), "Missing run numbers");
        for (run, &number) in summary.runs.iter_mut().zip(numbers) {
            run.number = number;
        }
    }
    if !include_labels {
        summary.remove_labels();
    }
    match format {
        ReportFormat::Html => Ok(page::render(&summary).into_bytes()),
        ReportFormat::Json => json::write(&summary),
        ReportFormat::Csv => spreadsheet::summary(&summary),
    }
}

/// The program and version in a file.
const GENERATOR: &str = concat!("RustCapX ", env!("CARGO_PKG_VERSION"));

/// What a record can have and a summary never has.
const LEFT_OUT: [&str; 9] = [
    "the comment",
    "names of the computer and its user",
    "folders and file paths",
    "process IDs and swap chain addresses",
    "sensor keys and serial numbers",
    "the time of day of the capture and its time zone",
    "the text of import notes",
    "other metadata of the record",
    "the raw values of single frames and sensor samples",
];

/// A report with charts and tables as one HTML file that works offline.
///
/// All results are those of `timing`. A run without a valid interval of it says so and shows no
/// other timing instead.
pub fn html(session: &Session, timing: Timing) -> Result<String> {
    Ok(page::render(&Summary::new(session, timing)))
}

/// A table for spreadsheets with one row per run and the same columns in every file. Sensors are
/// only in the report and in [`summary_json`].
///
/// UTF-8 with a byte order mark, so that Excel reads names correctly.
pub fn summary_csv(session: &Session, timing: Timing) -> Result<Vec<u8>> {
    spreadsheet::summary(&Summary::new(session, timing))
}

/// Every frame of a run with its recorded values, under the column names of PresentMon. The app can
/// open the file again.
///
/// The legacy reader interprets a blank drop flag as a dropped frame. For unknown status
/// it receives `Dropped=0`. Rust preserves that distinction via `DroppedUnknown=1`.
///
/// This is raw data: it has the name of the program, its process ID and its swap chain address.
pub fn frames_csv(run: &Run) -> Result<Vec<u8>> {
    spreadsheet::frames(run)
}

/// The results of all runs and sensors for other programs.
pub fn summary_json(session: &Session, timing: Timing) -> Result<Vec<u8>> {
    json::write(&Summary::new(session, timing))
}
