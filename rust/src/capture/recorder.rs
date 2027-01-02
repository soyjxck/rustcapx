//! Files PresentMon's rows into runs, one for every swap chain of the recorded process.

use super::{lock, stream::Stream, supervisor::Signal};
use crate::{
    csv_import::RowReader,
    model::{Frame, Run, StreamId},
};
use anyhow::{Context, Result, ensure};
use csv::{ByteRecord, ReaderBuilder, StringRecord};
use std::{
    cmp::Reverse,
    fmt::Display,
    io::{self, Read},
    iter,
    sync::Mutex,
    time::Duration,
};

/// About one gigabyte, or almost six hours at 144 FPS.
pub(super) const MAX_FRAMES: usize = 3_000_000;
/// The most frames a preview holds.
const PREVIEW_FRAMES: usize = 1500;
const MONITOR_STREAMS: usize = 8;
const MAX_STREAMS: usize = 4096;
/// The preview shows the swap chain that presented most in this time. A game that replaces its swap
/// chain would otherwise disappear from it until the new one has more frames than the old one.
const PREVIEW_CHOICE_S: f64 = 2.0;
/// So many rows in a row have to lie outside the window before they change anything. A single odd
/// time neither ends the recording nor moves its beginning.
const OUTSIDE_ROWS: usize = 3;
/// Lines that may come before the header.
const MAX_PREAMBLE: usize = 20;
/// A row of PresentMon has about 300 bytes.
const MAX_LINE_BYTES: usize = 64 * 1024;
/// The column with the time of the present call, in ms since PresentMon began. Older builds call it
/// seconds, but with `qpc_time_ms` it holds milliseconds all the same.
const PRESENTED: [&str; 2] = ["TimeInMs", "TimeInSeconds"];

/// The frames of one process within a window of time.
///
/// The window begins with the first frame and lasts as long as the user asked. It is measured on
/// the clock of the frames, because their rows arrive in batches and up to seconds late.
#[derive(Debug, Default)]
pub(super) struct Recorder {
    pid: u32,
    /// File name of the process. PresentMon may not know it, or write it with wrong letters.
    name: Option<String>,
    duration_s: f64,
    max_frames: usize,
    pub monitor_only: bool,
    /// When the user ended the recording, on the clock of the frames.
    pub stopped_s: Option<f64>,
    start_s: f64,
    last_s: f64,
    streams: Vec<Stream>,
    frames: usize,
    pub received: u64,
    outside_in_a_row: usize,
    /// The latest row is from after the window.
    past_end: bool,
    began_anew: bool,
    full: bool,
    pub tally: Tally,
}

/// Rows that did not become part of the recording the usual way.
#[derive(Debug, Default)]
pub(super) struct Tally {
    /// Rows from before or after the window. Some always follow its end.
    pub outside: usize,
    pub foreign: usize,
    pub unreadable: usize,
    pub first_unreadable: Option<String>,
    /// These are part of it, but came after a later frame.
    pub late: usize,
    /// The rows say when their frames were presented, which gives late ones their right place.
    pub timed: bool,
    /// What is special about the intervals between presents in this table.
    pub note: Option<String>,
}

impl Recorder {
    pub fn new(pid: u32, name: Option<String>, duration: Duration) -> Self {
        Self {
            pid,
            name,
            duration_s: duration.as_secs_f64(),
            max_frames: MAX_FRAMES,
            ..Default::default()
        }
    }

    /// In monitor mode bound memory by the recent active streams and the
    /// preview size. Count *all* accepted frames for startup and time limits.
    pub fn keep_recent(&mut self) {
        self.monitor_only = true;
        self.max_frames = usize::MAX;
    }

    /// Files one row and says what the supervisor has to know about it. `presented_ms` is the time
    /// of its present call, on any clock that all rows share.
    pub fn push(
        &mut self,
        mut id: StreamId,
        runtime: String,
        frame: Frame,
        presented_ms: Option<f64>,
    ) -> Option<Signal> {
        if id.pid != self.pid {
            self.tally.foreign += 1;
            return None;
        }
        let time_s = frame.time_s;
        if !time_s.is_finite() {
            self.reject("the frame has no time");
            return None;
        }
        if self.frames > 0 && !self.covers(time_s) {
            self.tally.outside += 1;
            self.outside_in_a_row += 1;
            self.past_end = time_s > self.start_s;
            if self.outside_in_a_row < OUTSIDE_ROWS {
                return None;
            }
            if self.frames > 1 || self.began_anew {
                let full = self.past_end && !self.full;
                self.full |= full;
                return full.then_some(Signal::Full);
            }
            // Nothing followed the only frame so far: it does not belong to this recording.
            self.began_anew = true;
            self.frames = 0;
            self.streams.clear();
        }
        self.outside_in_a_row = 0;
        self.past_end = false;
        if self.frames == self.max_frames {
            self.tally.outside += 1;
            return None;
        }

        let mut signal = None;
        if self.frames == 0 {
            self.start_s = time_s;
            self.last_s = time_s;
            signal = Some(Signal::FirstFrame);
        }
        if let Some(name) = &self.name {
            id.application.clone_from(name);
        }
        let known = self.streams.iter().position(|stream| stream.run.id == id);
        if known.is_none() {
            if self.monitor_only && self.streams.len() >= MONITOR_STREAMS {
                if let Some((oldest, _)) = self
                    .streams
                    .iter()
                    .enumerate()
                    .min_by(|a, b| a.1.latest_s.total_cmp(&b.1.latest_s))
                {
                    self.streams.swap_remove(oldest);
                }
            } else if self.streams.len() >= MAX_STREAMS {
                self.reject("too many distinct swap chains");
                return None;
            }
        }
        let index = known.unwrap_or_else(|| {
            self.streams.push(Stream::new(id, time_s));
            self.streams.len() - 1
        });
        let stream = &mut self.streams[index];
        if stream.run.runtime.is_empty() {
            stream.run.runtime = runtime;
        }
        if self.monitor_only && stream.run.frames.len() >= 2 * PREVIEW_FRAMES {
            stream.forget_oldest(PREVIEW_FRAMES);
        }
        self.tally.timed |= presented_ms.is_some();
        self.tally.late += usize::from(stream.push(frame, presented_ms));
        self.received = self.received.wrapping_add(1);
        self.last_s = self.last_s.max(time_s);
        self.frames += 1;
        if self.frames == self.max_frames {
            signal = Some(Signal::FrameLimit);
        }
        signal
    }

    /// Counts a row that could not be read and keeps the first reason.
    pub fn reject(&mut self, reason: impl Display) {
        self.tally.unreadable += 1;
        self.tally
            .first_unreadable
            .get_or_insert_with(|| reason.to_string());
    }

    fn covers(&self, time_s: f64) -> bool {
        (self.start_s..=self.start_s + self.duration_s).contains(&time_s)
    }

    /// Whether the rows reach beyond the window, so that none of it is missing. Of a process that
    /// hardly presents, a single row says so when no other follows. A recording that ran out of
    /// room is not full in this sense, even if later rows show that the window is over.
    pub fn is_full(&self) -> bool {
        (self.full || self.past_end) && self.frames < self.max_frames
    }

    /// Time from the first to the last frame.
    pub fn length_s(&self) -> f64 {
        elapsed_s(self.start_s, self.last_s)
    }

    /// Time from the first frame to the last present. A frame has the time at which the CPU began
    /// to work on it, and its interval ends with its present.
    pub fn last_present_s(&self) -> f64 {
        let frames = self.streams.iter().flat_map(|stream| &stream.run.frames);
        let presents = frames.map(|frame| frame.time_s + frame.present_ms.unwrap_or(0.0) / 1e3);
        elapsed_s(self.start_s, presents.fold(self.last_s, f64::max))
    }

    /// How long the recording lasted when the user ended it. `None` if nobody did or the frames
    /// have another clock.
    pub fn stopped_after_s(&self) -> Option<f64> {
        let first = self.streams.first()?.run.frames.first()?;
        let is_same_clock = (first.qpc_ms? - first.time_s * 1e3).abs() < 1.0;
        let after_s = elapsed_s(self.start_s, self.stopped_s?).min(self.duration_s);
        (is_same_clock && after_s >= 0.0).then_some(after_s)
    }

    /// The latest frames of the swap chain that presents most right now, on the timeline its run
    /// will have.
    pub fn preview(&self) -> Option<Run> {
        let since_s = self.last_s - PREVIEW_CHOICE_S;
        let stream = self.streams.iter().max_by_key(|stream| {
            let frames = &stream.run.frames;
            let recent = frames.iter().rev().take_while(|f| f.time_s >= since_s);
            (recent.count(), frames.len())
        })?;
        let frames = &stream.run.frames;
        let latest = &frames[frames.len().saturating_sub(PREVIEW_FRAMES)..];
        Some(Run {
            id: stream.run.id.clone(),
            runtime: stream.run.runtime.clone(),
            frames: latest
                .iter()
                .map(|frame| Frame {
                    time_s: elapsed_s(stream.first_s, frame.time_s),
                    ..frame.clone()
                })
                .collect(),
            ..Default::default()
        })
    }

    /// The recorded runs in the form an imported table has: the one with the most frames comes
    /// first, and each has its frames in the order of time on a clock that starts with the first.
    pub fn into_runs(self) -> Vec<Run> {
        let mut runs = Vec::with_capacity(self.streams.len());
        for stream in self.streams {
            let Stream {
                mut run, first_s, ..
            } = stream;
            run.frames.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
            for frame in &mut run.frames {
                frame.time_s = elapsed_s(first_s, frame.time_s);
            }
            // Lines up the runs, which were recorded side by side.
            run.extras
                .insert("time_origin_s".to_owned(), first_s.into());
            runs.push(run);
        }
        runs.sort_by_key(|run| Reverse(run.frames.len()));
        runs
    }
}

/// PresentMon counts from the start of Windows in steps of 0.1 µs. Rounding to them removes the
/// noise a difference of two large numbers has.
fn elapsed_s(from_s: f64, to_s: f64) -> f64 {
    ((to_s - from_s) * 1e7).round() / 1e7
}

/// Reads PresentMon's rows until its output ends and files them.
pub(super) fn record(
    output: impl Read,
    recorder: &Mutex<Recorder>,
    mut report: impl FnMut(Signal),
) -> Result<()> {
    let mut csv = ReaderBuilder::new()
        .has_headers(false)
        // A row of another length is one unreadable row, not the end of the capture.
        .flexible(true)
        .from_reader(Lines::new(output));
    let mut columns: Option<Columns> = None;
    let mut preamble = 0;
    loop {
        let mut row = ByteRecord::new();
        let found = csv
            .read_byte_record(&mut row)
            .context("Could not read PresentMon's output")?;
        if !found {
            return Ok(());
        }
        if csv.get_ref().ended_inside_line() {
            lock(recorder).reject("the last row is incomplete");
            return Ok(());
        }
        let row = StringRecord::from_byte_record_lossy(row);
        if let Some(columns) = &mut columns {
            let parsed = columns.parse(&row);
            let mut recorder = lock(recorder);
            match parsed {
                Ok((id, runtime, frame, presented_ms)) => {
                    let signal = recorder.push(id, runtime, frame, presented_ms);
                    drop(recorder);
                    if let Some(signal) = signal {
                        report(signal);
                    }
                }
                Err(error) => recorder.reject(format_args!("{error:#}")),
            }
        } else if row.iter().any(is_process_id) {
            let found = Columns::new(&row)?;
            lock(recorder).tally.note = found.reader.note();
            columns = Some(found);
        } else {
            preamble += 1;
            ensure!(
                preamble <= MAX_PREAMBLE,
                "PresentMon wrote no table of frames"
            );
        }
    }
}

fn is_process_id(column: &str) -> bool {
    column.trim().eq_ignore_ascii_case("ProcessID")
}

/// The columns this PresentMon writes.
struct Columns {
    reader: RowReader,
    count: usize,
    begins_with_name: bool,
    presented: Option<usize>,
}

impl Columns {
    fn new(header: &StringRecord) -> Result<Self> {
        let first = header.get(0).unwrap_or_default().trim();
        let find = |name: &str| {
            let mut columns = header.iter();
            columns.position(|column| column.trim().eq_ignore_ascii_case(name))
        };
        Ok(Self {
            reader: RowReader::new(header).context("PresentMon wrote an unknown table")?,
            count: header.len(),
            begins_with_name: first.eq_ignore_ascii_case("Application"),
            presented: PRESENTED.into_iter().find_map(find),
        })
    }

    /// The frame of the next row, its stream, its runtime and the time of its present call.
    fn parse(&mut self, row: &StringRecord) -> Result<(StreamId, String, Frame, Option<f64>)> {
        let joined;
        let row = match row.len().checked_sub(self.count) {
            Some(commas @ 1..) if self.begins_with_name => {
                joined = join_name(row, commas);
                &joined
            }
            _ => row,
        };
        let (id, runtime, frame) = self.reader.parse(row)?;
        let presented_ms = self
            .presented
            .and_then(|column| row.get(column)?.trim().parse().ok())
            .filter(|ms: &f64| ms.is_finite());
        Ok((id, runtime, frame, presented_ms))
    }
}

/// Undoes what a comma in the name of the executable does to a row. The name comes first and
/// PresentMon does not quote it, so all other columns would move.
fn join_name(row: &StringRecord, commas: usize) -> StringRecord {
    let name = row.iter().take(commas + 1).collect::<Vec<_>>().join(",");
    iter::once(name.as_str())
        .chain(row.iter().skip(commas + 1))
        .collect()
}

/// Watches a stream for line breaks. To the csv crate a row that breaks off is like any other, and
/// a line without an end would grow for as long as it goes on.
struct Lines<R> {
    stream: R,
    /// Bytes since the last line break.
    open: usize,
    ended: bool,
}

impl<R> Lines<R> {
    fn new(stream: R) -> Self {
        Self {
            stream,
            open: 0,
            ended: false,
        }
    }

    fn ended_inside_line(&self) -> bool {
        self.ended && self.open > 0
    }
}

impl<R: Read> Read for Lines<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.stream.read(buffer)?;
        self.open = match buffer[..count].iter().rposition(|byte| *byte == b'\n') {
            Some(last) => count - last - 1,
            None => self.open + count,
        };
        self.ended = count == 0 && !buffer.is_empty();
        if self.open > MAX_LINE_BYTES {
            return Err(io::Error::other("a line does not end"));
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PID: u32 = 4242;

    /// The columns of PresentMon 2.6 with the options of a capture and the PC latency.
    const HEADER: &str = "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,\
        PresentFlags,VidPnSourceId,LayerIndex,AllowsTearing,PresentMode,FrameType,TimeInMs,\
        MsBetweenSimulationStart,MsBetweenPresents,MsBetweenDisplayChange,MsInPresentAPI,\
        MsRenderPresentLatency,MsUntilDisplayed,MsPCLatency,CPUStartQPCTimeInMs,MsBetweenAppStart,\
        MsCPUBusy,MsCPUWait,MsGPULatency,MsGPUTime,MsGPUBusy,MsGPUWait,MsAnimationError,\
        AnimationTime,MsFlipDelay,MsInstrumentedLatency,PresentId";

    fn recorder(seconds: u64) -> Recorder {
        Recorder::new(PID, Some("Game.exe".into()), Duration::from_secs(seconds))
    }

    fn stream(application: &str, pid: u32, chain: &str) -> StreamId {
        StreamId {
            application: application.into(),
            pid,
            swap_chain: chain.into(),
        }
    }

    fn at(time_s: f64) -> Frame {
        Frame {
            time_s,
            present_ms: Some(10.0),
            ..Default::default()
        }
    }

    /// Files a frame of the recorded process.
    fn push(recorder: &mut Recorder, chain: &str, time_s: f64) -> Option<Signal> {
        let id = stream("Game.exe", PID, chain);
        recorder.push(id, "DXGI".into(), at(time_s), None)
    }

    fn times(run: &Run) -> Vec<f64> {
        run.frames.iter().map(|frame| frame.time_s).collect()
    }

    #[test]
    fn monitoring_bounds_history_and_keeps_the_original_clock_and_termination() {
        let mut r = recorder(10);
        r.keep_recent();
        for i in 0..=2 * PREVIEW_FRAMES + 17 {
            let signal = push(&mut r, "A", 100. + i as f64 / 1000.);
            if i == 0 {
                assert!(matches!(signal, Some(Signal::FirstFrame)));
            } else {
                assert!(signal.is_none());
            }
            assert!(r.streams[0].run.frames.len() <= 2 * PREVIEW_FRAMES);
        }
        let p = r.preview().unwrap();
        assert_eq!(p.frames.len(), PREVIEW_FRAMES);
        assert_eq!(p.frames.last().unwrap().time_s, 3.017);
        assert_eq!(r.length_s(), 3.017);
        for i in 0..MONITOR_STREAMS + 3 {
            push(&mut r, &format!("stream{i}"), 104. + i as f64 / 100.);
        }
        assert_eq!(r.streams.len(), MONITOR_STREAMS);
        assert!(r.streams.iter().all(|s| s.run.id.swap_chain != "A"));
        for _ in 1..OUTSIDE_ROWS {
            assert!(push(&mut r, "A", 111.).is_none());
        }
        assert!(matches!(push(&mut r, "A", 111.), Some(Signal::Full)));
    }

    /// A row of a table with `HEADER`. The time is on the clock that starts with Windows.
    fn row(application: &str, pid: u32, chain: u32, time_ms: f64) -> String {
        let id = format!("{application},{pid},0x{chain:X}");
        timed_row(&id, time_ms - 500_000.0, time_ms, 10.0)
    }

    /// The same with the time of the present call since PresentMon began, the start of the frame
    /// and the time since the present before.
    fn timed_row(id: &str, presented_ms: f64, start_ms: f64, interval_ms: f64) -> String {
        format!(
            "{id},DXGI,0,0,0,0,1,Hardware: Independent Flip,Application,{presented_ms:.4},NA,\
             {interval_ms:.4},10.0000,0.0500,4.0000,9.0000,25.0000,{start_ms:.4},10.0000,3.0000,\
             1.0000,1.0000,5.0000,5.0000,0.1000,0.0000,0.0000,0.0000,NA,1"
        )
    }

    /// Hands over a few bytes at a time, so that rows arrive in pieces.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let count = buffer.len().min(7);
            self.0.read(&mut buffer[..count])
        }
    }

    /// Records one second of a saved output, as if it came from PresentMon. The process keeps its
    /// name to itself.
    fn replay(output: impl AsRef<[u8]>) -> (Recorder, Vec<Signal>, Result<()>) {
        let recorder = Mutex::new(Recorder::new(PID, None, Duration::from_secs(1)));
        let mut signals = Vec::new();
        let result = record(Trickle(output.as_ref()), &recorder, |signal| {
            signals.push(signal);
        });
        (recorder.into_inner().unwrap(), signals, result)
    }

    fn table(rows: impl IntoIterator<Item = String>) -> String {
        let mut table = format!("{HEADER}\r\n");
        for row in rows {
            table.push_str(&row);
            table.push_str("\r\n");
        }
        table
    }

    #[test]
    fn frames_of_other_processes_stay_out() {
        let mut recorder = recorder(20);
        let other = |recorder: &mut Recorder, time_s| {
            let id = stream("Game.exe", PID + 4, "0xA");
            recorder.push(id, "DXGI".into(), at(time_s), None)
        };
        assert_eq!(other(&mut recorder, 99.0), None);
        assert_eq!(push(&mut recorder, "0xA", 100.0), Some(Signal::FirstFrame));
        assert_eq!(other(&mut recorder, 100.01), None);
        assert_eq!(push(&mut recorder, "0xA", 100.02), None);
        assert_eq!(recorder.tally.foreign, 2);

        let runs = recorder.into_runs();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].id, stream("Game.exe", PID, "0xA"));
        assert_eq!(times(&runs[0]), [0.0, 0.02]);
    }

    #[test]
    fn the_window_is_cut_on_the_clock_of_the_frames() {
        let mut recorder = recorder(1);
        push(&mut recorder, "0xA", 100.0);
        // A generated frame shares its start time with the application frame beside it.
        for time_s in [100.5, 100.5, 100.99, 100.99] {
            assert_eq!(push(&mut recorder, "0xA", time_s), None);
        }
        assert!(!recorder.is_full());
        assert_eq!(push(&mut recorder, "0xA", 101.01), None);
        assert_eq!(push(&mut recorder, "0xA", 101.01), None);
        assert_eq!(push(&mut recorder, "0xA", 101.02), Some(Signal::Full));
        assert_eq!(push(&mut recorder, "0xA", 101.03), None);
        // The rows of another swap chain may still be on their way.
        assert_eq!(push(&mut recorder, "0xB", 100.6), None);

        assert!(recorder.is_full());
        assert_eq!(recorder.tally.outside, 4);
        assert_eq!(recorder.length_s(), 0.99);
        let runs = recorder.into_runs();
        assert_eq!(times(&runs[0]), [0.0, 0.5, 0.5, 0.99, 0.99]);
        assert_eq!(runs[1].frames.len(), 1);
    }

    #[test]
    fn one_row_from_after_the_window_shows_that_it_is_covered() {
        let mut recorder = recorder(20);
        for time_s in [100.0, 108.0, 116.0] {
            push(&mut recorder, "0xA", time_s);
        }
        assert!(!recorder.is_full());
        // At this pace the next row would come too late to wait for it.
        assert_eq!(push(&mut recorder, "0xA", 124.0), None);
        assert!(recorder.is_full());
        assert_eq!(times(&recorder.into_runs()[0]), [0.0, 8.0, 16.0]);
    }

    #[test]
    fn a_single_odd_time_changes_nothing() {
        let mut recorder = recorder(20);
        for time_s in [100.0, 100.01, 0.0, 100.02, 1e9, f64::NAN, 100.03] {
            push(&mut recorder, "0xA", time_s);
        }
        assert!(!recorder.is_full());
        assert_eq!(recorder.tally.outside, 2);
        assert_eq!(recorder.tally.unreadable, 1);
        assert_eq!(times(&recorder.into_runs()[0]), [0.0, 0.01, 0.02, 0.03]);
    }

    #[test]
    fn an_odd_first_time_does_not_fix_the_window() {
        for odd in [0.0, 1e9] {
            let mut recorder = recorder(20);
            assert_eq!(push(&mut recorder, "0xA", odd), Some(Signal::FirstFrame));
            assert_eq!(push(&mut recorder, "0xA", 100.0), None);
            assert_eq!(push(&mut recorder, "0xA", 100.01), None);
            let begins_anew = push(&mut recorder, "0xA", 100.02);
            assert_eq!(begins_anew, Some(Signal::FirstFrame));
            assert_eq!(push(&mut recorder, "0xA", 100.03), None);
            assert!(!recorder.is_full());
            assert_eq!(times(&recorder.into_runs()[0]), [0.0, 0.01]);
        }
    }

    #[test]
    fn every_swap_chain_is_a_run_of_its_own() {
        let mut recorder = recorder(20);
        push(&mut recorder, "0xA", 100.0);
        for step in 0..4 {
            push(&mut recorder, "0xB", 100.5 + f64::from(step) / 100.0);
        }
        push(&mut recorder, "0xA", 100.6);

        let runs = recorder.into_runs();
        let chains: Vec<_> = runs.iter().map(|run| run.id.swap_chain.as_str()).collect();
        assert_eq!(chains, ["0xB", "0xA"]);
        assert_eq!(times(&runs[0]), [0.0, 0.01, 0.02, 0.03]);
        assert_eq!(runs[0].extras["time_origin_s"], 100.5);
        assert_eq!(times(&runs[1]), [0.0, 0.6]);
        assert_eq!(runs[1].extras["time_origin_s"], 100.0);
        assert!(runs.iter().all(|run| run.runtime == "DXGI"));
    }

    #[test]
    fn late_rows_are_put_in_order() {
        let mut recorder = recorder(20);
        push(&mut recorder, "0xA", 100.0);
        for time_s in [100.03, 100.01, 100.02, 100.04] {
            push(&mut recorder, "0xB", time_s);
        }
        assert_eq!(recorder.tally.late, 2);
        let runs = recorder.into_runs();
        assert_eq!(runs[0].id.swap_chain, "0xB");
        assert_eq!(times(&runs[0]), [0.0, 0.01, 0.02, 0.03]);
        assert_eq!(runs[0].extras["time_origin_s"], 100.01);
    }

    #[test]
    fn the_name_comes_from_the_process_if_it_can_be_told() {
        let mut recorder = recorder(20);
        for name in ["<unknown>", "Game.exe", "<error>", ""] {
            let id = stream(name, PID, "0xA");
            recorder.push(id, String::new(), at(100.0), None);
        }
        let id = stream("GAME.EXE", PID, "0xA");
        recorder.push(id, "DXGI".into(), at(100.0), None);
        let runs = recorder.into_runs();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].id.application, "Game.exe");
        assert_eq!(runs[0].frames.len(), 5);
        assert_eq!(runs[0].runtime, "DXGI");
    }

    #[test]
    fn the_recording_has_a_limit() {
        let mut recorder = recorder(20);
        recorder.max_frames = 3;
        push(&mut recorder, "0xA", 100.0);
        push(&mut recorder, "0xA", 100.01);
        assert_eq!(push(&mut recorder, "0xB", 100.02), Some(Signal::FrameLimit));
        assert_eq!(push(&mut recorder, "0xA", 100.03), None);
        // The rows go on beyond the window, which does not bring back the frames left out.
        for time_s in [120.01, 120.02, 120.03] {
            push(&mut recorder, "0xA", time_s);
        }
        assert!(!recorder.is_full());
        let frames: usize = recorder
            .into_runs()
            .iter()
            .map(|run| run.frames.len())
            .sum();
        assert_eq!(frames, 3);
    }

    #[test]
    fn an_emptied_recorder_takes_nothing_more() {
        let mut recorder = Recorder::default();
        assert_eq!(push(&mut recorder, "0xA", 100.0), None);
        assert!(recorder.preview().is_none());
        assert!(recorder.into_runs().is_empty());
    }

    #[test]
    fn the_preview_follows_the_swap_chain_in_use() {
        let mut recorder = recorder(60);
        assert!(recorder.preview().is_none());
        for step in 0..2000 {
            push(&mut recorder, "0xA", 100.0 + f64::from(step) / 200.0);
        }
        let preview = recorder.preview().unwrap();
        assert_eq!(preview.id.swap_chain, "0xA");
        assert_eq!(preview.frames.len(), PREVIEW_FRAMES);
        assert_eq!(preview.frames[0].time_s, 2.5);
        assert_eq!(preview.frames.last().unwrap().time_s, 9.995);

        // The game replaces its swap chain, which has far fewer frames so far.
        for step in 0..250 {
            push(&mut recorder, "0xB", 110.0 + f64::from(step) / 100.0);
        }
        let preview = recorder.preview().unwrap();
        assert_eq!(preview.id.swap_chain, "0xB");
        assert_eq!(preview.runtime, "DXGI");
        assert_eq!(preview.frames.len(), 250);
        assert_eq!(preview.frames[0].time_s, 0.0);
    }

    #[test]
    fn replays_a_saved_output() {
        let rows = (0..104).map(|step| {
            let (pid, chain) = match step {
                7 => (PID + 4, 0xA),
                50 | 60 => (PID, 0xB),
                _ => (PID, 0xA),
            };
            row("Game.exe", pid, chain, 500_000.0 + f64::from(step) * 10.0)
        });
        let (recorder, signals, result) = replay(table(rows));
        result.unwrap();
        assert_eq!(signals, [Signal::FirstFrame, Signal::Full]);
        assert_eq!(recorder.tally.foreign, 1);
        assert_eq!(recorder.tally.unreadable, 0);

        // One second from the first frame on: rows 0 to 100, less the three others.
        let runs = recorder.into_runs();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].frames.len(), 98);
        assert_eq!(times(&runs[1]), [0.0, 0.1]);
        let frame = &runs[0].frames[1];
        assert_eq!(frame.time_s, 0.01);
        // Stays on the common clock, by which sensor readings are placed.
        assert_eq!(frame.qpc_ms, Some(500_010.0));
        assert_eq!(frame.present_ms, Some(10.0));
        assert_eq!(runs[0].id.application, "Game.exe");
        assert_eq!(runs[0].id.pid, PID);
        assert_eq!(runs[0].runtime, "DXGI");
    }

    #[test]
    fn rows_that_presentmon_wrote_in_the_wrong_order_are_put_right() {
        // One present every 10 ms, whose call takes 0.5 ms. PresentMon completes the fourth before
        // the third and counts every row from the one it wrote before.
        let mut previous_ms = 0.0;
        let rows = [1, 2, 4, 3, 5, 6].map(|index| {
            let presented_ms = f64::from(index) * 10.0;
            let interval_ms = f64::max(presented_ms - previous_ms, 0.0);
            let start_ms = 500_000.5 + previous_ms;
            previous_ms = presented_ms;
            timed_row("Game.exe,4242,0xA", presented_ms, start_ms, interval_ms)
        });
        let table = table(rows);
        // Older builds have another name for the column with the same content.
        for name in PRESENTED {
            let output = table.replace(",TimeInMs,", &format!(",{name},"));
            assert!(output.contains(name));
            let (recorder, _, result) = replay(output);
            result.unwrap();
            assert_eq!((recorder.tally.late, recorder.tally.unreadable), (1, 0));
            let runs = recorder.into_runs();
            assert_eq!(times(&runs[0]), [0.0, 0.01, 0.02, 0.03, 0.04, 0.05]);
            for frame in &runs[0].frames {
                assert_eq!(frame.present_ms, Some(10.0), "{name}");
            }
        }
    }

    #[test]
    fn a_table_without_present_intervals_gets_them_from_its_rows() {
        // PresentMon 2.3 only has the CPU work. Here that takes 4 and 12 of 20 ms in turns.
        let header = "Application,ProcessID,SwapChainAddress,CPUStartQPCTime,FrameTime,CPUBusy";
        let rows = [(0, 4), (20, 12), (40, 4), (60, 12)].map(|(start_ms, busy_ms)| {
            let start_ms = 500_000 + start_ms;
            format!("Game.exe,4242,0xA,{start_ms}.0000,20.0000,{busy_ms}.0000")
        });
        let output = format!("{header}\r\n{}\r\n", rows.join("\r\n"));
        let (recorder, _, result) = replay(output);
        result.unwrap();
        let note = recorder.tally.note.as_deref().unwrap_or_default();
        assert!(note.contains("no present intervals"), "{note}");
        let runs = recorder.into_runs();
        assert_eq!(times(&runs[0]), [0.0, 0.02, 0.04, 0.06]);
        let intervals = runs[0].frames.iter().map(|frame| frame.present_ms);
        let intervals: Vec<_> = intervals.collect();
        assert_eq!(intervals, [None, Some(28.0), Some(12.0), Some(28.0)]);
    }

    #[test]
    fn a_comma_in_the_name_does_not_shift_the_columns() {
        let name = "Crash, Bang, Boom.exe";
        let rows = [500_000.0, 500_010.0].map(|time_ms| row(name, PID, 0xA, time_ms));
        let (recorder, _, result) = replay(table(rows));
        result.unwrap();
        assert_eq!(recorder.tally.unreadable, 0);
        let runs = recorder.into_runs();
        assert_eq!(runs[0].id.application, name);
        assert_eq!(times(&runs[0]), [0.0, 0.01]);
    }

    #[test]
    fn unreadable_rows_are_counted_and_cost_no_others() {
        let good = |time_ms| row("Game.exe", PID, 0xA, time_ms);
        let short = "Game.exe,4242,0xA,DXGI".to_owned();
        let long = good(500_010.0) + ",1,2";
        let table = table([good(500_000.0), short, long, good(500_020.0)]);
        // PresentMon was terminated while it wrote the last row.
        let output = table + &good(500_030.0)[..40];
        let (recorder, _, result) = replay(output);
        result.unwrap();
        assert_eq!(recorder.tally.unreadable, 3);
        assert!(recorder.tally.first_unreadable.is_some());
        assert_eq!(times(&recorder.into_runs()[0]), [0.0, 0.02]);
    }

    #[test]
    fn a_name_in_another_encoding_does_not_end_the_capture() {
        let mut output = table([]).into_bytes();
        let row = row("Caf#.exe", PID, 0xA, 500_000.0) + "\r\n";
        output.extend(
            row.bytes()
                .map(|byte| if byte == b'#' { 0xE9 } else { byte }),
        );
        let (recorder, _, result) = replay(output);
        result.unwrap();
        assert_eq!(recorder.into_runs()[0].id.application, "Caf\u{FFFD}.exe");
    }

    #[test]
    fn output_that_is_no_table_ends_the_capture() {
        // A line or two before the header do no harm.
        let rows = table([row("Game.exe", PID, 0xA, 500_000.0)]);
        let (recorder, _, result) = replay(format!("Started recording.\r\n{rows}"));
        result.unwrap();
        assert_eq!(recorder.into_runs().len(), 1);

        let (_, _, result) = replay("usage: something else\n".repeat(MAX_PREAMBLE + 1));
        assert!(result.unwrap_err().to_string().contains("no table"));
        let (_, _, result) = replay("x".repeat(MAX_LINE_BYTES + 8));
        assert!(format!("{:#}", result.unwrap_err()).contains("does not end"));

        // PresentMon ends without a word when nothing was presented.
        let (recorder, signals, result) = replay("");
        result.unwrap();
        assert!(signals.is_empty() && recorder.into_runs().is_empty());
    }
}
