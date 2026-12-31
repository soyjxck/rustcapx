//! The intervals between presents for tables that do not have them.
//!
//! PresentMon 2.0 to 2.3 describe the CPU work on a frame instead, and so do later versions with
//! `--v2_metrics`. It starts when the present call of the frame before returns:
//!
//! ```text
//! CPUStart                present call                next CPUStart
//!    |------- CPUBusy ---------|------- CPUWait ---------|
//!    |-------------------- FrameTime --------------------|
//! ```
//!
//! So `FrameTime` is no interval between presents. Frames of 20 ms with 4 and 12 ms of CPU work in
//! turns are presented 28 and 12 ms apart.
//!
//! A frame is presented at `CPUStart + CPUBusy`. From a frame to the one that follows it, this
//! moves on by `FrameTime - CPUBusy` of the first and `CPUBusy` of the second. The interval is
//! taken from these durations, which have four decimals or more in every version. The clock only
//! confirms that the rows follow each other. A difference of its times would not do: the Intel
//! PresentMon app writes them in seconds with four digits, which are steps of 10 ms after 10 s.
//! Such a clock cannot show either that a row is missing, so these intervals are counted.
//!
//! The columns are computed in
//! <https://github.com/GameTechDev/PresentMon/blob/v2.2.0/PresentMon/OutputThread.cpp> and written
//! in <https://github.com/GameTechDev/PresentMon/blob/v2.2.0/PresentMon/CsvOutput.cpp>.

use super::row::RowParser;
use crate::model::{Frame, StreamId};
use anyhow::Result;
use csv::StringRecord;
use std::collections::HashMap;

/// The CPU work on a frame.
#[derive(Debug, Clone, Copy)]
struct Work {
    start_ms: f64,
    /// Until the next frame starts.
    frame_ms: f64,
    /// Until this one is presented.
    busy_ms: f64,
}

/// Finds the present intervals of one stream, row by row.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Presents {
    /// The frame before, if its row says when it was presented.
    last: Option<Work>,
    /// The intervals for which the clock is too coarse to show a missing row.
    pub unsure: usize,
}

impl Presents {
    /// The time since the present before, `None` if the rows do not tell it.
    ///
    /// `frame` has the recorded time, `frame_ms` is its `FrameTime` and `step_ms` the smallest step
    /// that its clock can have made.
    pub fn next(&mut self, frame: &Frame, frame_ms: Option<f64>, step_ms: f64) -> Option<f64> {
        let known = |ms: Option<f64>| ms.filter(|ms| *ms > 0.0);
        let Some((frame_ms, busy_ms)) = known(frame_ms)
            .zip(known(frame.cpu_busy_ms))
            .filter(|(frame_ms, busy_ms)| busy_ms <= frame_ms)
        else {
            // A generated frame has zeros. The driver makes one of AFMF from the present of the
            // application. Any other had a present call of its own, at a time that is not told.
            let label = frame.frame_type.as_deref().unwrap_or_default();
            if !label.eq_ignore_ascii_case("AMD AFMF") && !label.eq_ignore_ascii_case("AMD_AFMF") {
                self.last = None;
            }
            return None;
        };
        let work = Work {
            start_ms: frame.time_s * 1e3,
            frame_ms,
            busy_ms,
        };
        let last = self.last.replace(work)?;
        // Two times and a duration that were rounded can disagree by a step and a half. More than
        // that is a missing row, and the present before this one is not the last one here.
        let slack_ms = 1.5 * step_ms;
        if (work.start_ms - last.start_ms - last.frame_ms).abs() > slack_ms {
            return None;
        }
        self.unsure += usize::from(slack_ms >= last.frame_ms);
        let interval_ms = last.frame_ms - last.busy_ms + work.busy_ms;
        // To the nanosecond, without the noise in the last digits of a sum. A steady cadence would
        // not be steady with it.
        Some((interval_ms * 1e6).round() / 1e6)
    }
}

/// How exactly the clock of a table is written.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Precision {
    /// The most decimals of a time so far.
    decimals: i32,
    /// The most digits of a time so far, before and behind the point.
    digits: i32,
}

impl Precision {
    /// Takes one more time into account, as it is written.
    pub fn read(&mut self, text: &str) {
        let (number, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
        let decimals = number
            .split_once('.')
            .map_or(0, |(_, decimals)| decimals.len());
        let digits = number.bytes().filter(u8::is_ascii_digit);
        let digits = digits.skip_while(|digit| *digit == b'0').count();
        let exponent: i32 = exponent.parse().unwrap_or_default();
        self.decimals = self.decimals.max(decimals as i32 - exponent);
        self.digits = self.digits.max(digits as i32);
    }

    /// The smallest step the clock can have made at this time. A single time does not show it,
    /// because some programs leave out the zeros at its end.
    pub fn step(self, time: f64) -> f64 {
        let whole = time.abs().max(1.0).log10() as i32 + 1;
        10_f64.powi((whole - self.digits).max(-self.decimals))
    }
}

/// Reads the rows of a live PresentMon stream in their order.
///
/// Like [`RowParser`], which only knows one row at a time, but with the present intervals that
/// follow from two rows. PresentMon 2.0 to 2.3 has no others.
#[derive(Debug, Clone)]
pub struct RowReader {
    parser: RowParser,
    precision: Precision,
    presents: HashMap<StreamId, Presents>,
}

impl RowReader {
    /// Reads the header. Fails for the same reasons as [`RowParser::new`].
    pub fn new(header: &StringRecord) -> Result<Self> {
        Ok(Self {
            parser: RowParser::new(header)?,
            precision: Precision::default(),
            presents: HashMap::new(),
        })
    }

    /// Decodes the next row, otherwise like [`RowParser::parse`].
    pub fn parse(&mut self, row: &StringRecord) -> Result<(StreamId, String, Frame)> {
        let row = self.parser.aligned(row);
        let decoded = self.parser.decode(&row)?;
        let mut frame = decoded.frame;
        if let Some(time) = self.parser.cpu_start(&row) {
            self.precision.read(time);
            let step_ms = self.precision.step(frame.time_s * 1e3);
            let presents = self.presents.entry(decoded.id.clone()).or_default();
            frame.present_ms = presents.next(&frame, decoded.cpu_frame_ms, step_ms);
        }
        Ok((decoded.id, decoded.runtime, frame))
    }

    /// A warning for the recording if its present intervals are not those of a table.
    pub fn note(&self) -> Option<String> {
        self.parser.interval_note(true)
    }
}
