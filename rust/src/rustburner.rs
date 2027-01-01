//! Optional RustBurner v1 sensor source. One selected GPU and the host, in
//! the same Windows account and desktop session. No driver or administrator
//! access. All handles close between polls, including on a failed read.
//!
//! On a recording the source timestamps are projected onto the recording's
//! monotonic clock. Older readings can appear in the HUD, never in the saved
//! recording. An interrupted source produces a gap and can recover. An index
//! that now points to another adapter cannot overwrite the original series.
#![cfg_attr(not(windows), allow(dead_code))]

#[forbid(unsafe_code)]
mod measurements;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod wire;

use crate::model::{Sample, SensorTrack};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    Absent,
    Denied,
    Invalid,
    Changed,
    Stale,
    Interrupted,
}

impl Problem {
    fn message(self) -> &'static str {
        match self {
            Self::Absent => {
                "No RustBurner feed. Enable sharing in RustBurner under Settings → Integrations and check the GPU number."
            }
            Self::Denied => "RustBurner sharing is unavailable to this Windows account.",
            Self::Invalid => "RustBurner supplied an invalid or incomplete sensor reading.",
            Self::Changed => {
                "The RustBurner GPU changed during recording. Start a new capture to use the new device."
            }
            Self::Stale => "RustBurner readings expired. Waiting for a fresh measurement.",
            Self::Interrupted => "The RustBurner reader stopped unexpectedly.",
        }
    }
}

#[derive(Default, Debug)]
struct Batch {
    gpu: Option<(f64, Vec<SensorTrack>)>,
    host: Option<(f64, Vec<SensorTrack>)>,
}

#[cfg(windows)]
fn read(index: u32) -> Result<Vec<u8>, Problem> {
    let view = wire::View::open(&wire::name(index)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Problem::Absent,
        std::io::ErrorKind::PermissionDenied => Problem::Denied,
        _ => Problem::Invalid,
    })?;
    wire::packets(&view, 1)
        .ok()
        .and_then(|mut packets| packets.pop())
        .ok_or(Problem::Invalid)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// An explicitly chosen RustBurner feed for an application drawing its own
/// RustCapX HUD texture. There is no capture, driver session or worker thread.
/// Read this from a HUD worker a few times a second, off the presentation path.
#[cfg(feature = "desktop")]
pub struct HudFeed {
    index: u32,
    origin: Instant,
    client: measurements::Client,
    log: Log,
}

#[cfg(feature = "desktop")]
impl HudFeed {
    /// Select a RustBurner GPU. No Windows mapping is opened until the first sample.
    pub fn new(index: u32) -> anyhow::Result<Self> {
        anyhow::ensure!(index <= 31, "Choose a RustBurner GPU number from 0 to 31.");
        anyhow::ensure!(cfg!(windows), "RustBurner sharing needs Windows.");
        Ok(Self {
            index,
            origin: Instant::now(),
            client: measurements::Client::default(),
            log: Log {
                monitor_only: true,
                ..Default::default()
            },
        })
    }

    /// Supply the latest hardware fields only. On failure, clear previously
    /// shown hardware fields. The host still supplies its own frame timings.
    pub fn sample(&mut self) -> anyhow::Result<crate::overlay::Readout> {
        #[cfg(windows)]
        let packet = read(self.index);
        #[cfg(not(windows))]
        let packet = Err(Problem::Absent);
        self.consume(packet, now_ms(), self.origin.elapsed().as_secs_f64())
    }

    fn consume(
        &mut self,
        packet: Result<Vec<u8>, Problem>,
        now: i64,
        elapsed: f64,
    ) -> anyhow::Result<crate::overlay::Readout> {
        let batch = packet.and_then(|b| self.client.decode(self.index, &b, now, elapsed));
        self.log.update(batch, elapsed);
        if self.log.issue == Some(Problem::Changed) {
            anyhow::bail!(
                "The RustBurner GPU changed. Disable the feed and select the GPU again to use the new device."
            );
        }
        if let Some(problem) = self.log.issue {
            anyhow::bail!("{}", problem.message());
        }
        Ok(crate::overlay::Readout::recent(
            None,
            &self.log.latest(),
            0.,
            false,
        ))
    }
}

const LIMIT: usize = 1_000_000;

#[derive(Default)]
struct Series {
    label: SensorTrack,
    samples: VecDeque<Sample>,
    latest: Option<Sample>,
}

impl Series {
    fn push(&mut self, sample: Sample, limit: usize) -> bool {
        if self.latest.is_some_and(|last| last.time_s >= sample.time_s) {
            return false;
        }
        self.latest = Some(sample);
        if limit == 0 || sample.time_s < 0.0 {
            return false;
        }
        self.samples.push_back(sample);
        self.trim(limit)
    }

    fn trim(&mut self, limit: usize) -> bool {
        let extra = self.samples.len().saturating_sub(limit);
        self.samples.drain(..extra);
        extra > 0
    }
}

#[derive(Default)]
struct Log {
    series: BTreeMap<String, Series>,
    issue: Option<Problem>,
    interrupted: bool,
    trimmed: bool,
    monitor_only: bool,
}

impl Log {
    fn add(&mut self, gpu: bool, time_s: f64, tracks: Vec<SensorTrack>) {
        let mut incoming = BTreeMap::new();
        let previous = self.series.len();
        for mut label in tracks {
            if let Some(sample) = label.samples.pop() {
                let key = label.key.clone();
                incoming.insert(key.clone(), sample);
                self.series.entry(key).or_insert_with(|| Series {
                    label,
                    ..Default::default()
                });
            }
        }
        let limit = if self.monitor_only {
            0
        } else {
            LIMIT / self.series.len().max(1)
        };
        for (key, series) in &mut self.series {
            if key.starts_with("/gpu-") == gpu {
                let sample = incoming.remove(key).unwrap_or(Sample {
                    time_s,
                    value: None,
                });
                self.trimmed |= series.push(sample, limit);
            } else if previous != 0 && limit > 0 {
                self.trimmed |= series.trim(limit);
            }
        }
    }

    fn update(&mut self, batch: Result<Batch, Problem>, elapsed: f64) {
        match batch {
            Ok(data) => {
                if data.gpu.is_some() {
                    self.issue = None;
                }
                if let Some((time, tracks)) = data.gpu {
                    self.add(true, time, tracks);
                }
                if let Some((time, tracks)) = data.host {
                    self.add(false, time, tracks);
                }
            }
            Err(reason) => {
                if self.issue.is_none() && !self.series.is_empty() {
                    self.interrupted = true;
                    self.add(true, elapsed, vec![]);
                    self.add(false, elapsed, vec![]);
                }
                self.issue = Some(reason);
            }
        }
    }

    fn notes(&self) -> Vec<String> {
        let mut notes = vec![];
        if let Some(issue) = self.issue {
            notes.push(issue.message().to_string());
        } else if self.interrupted {
            notes.push("RustBurner stopped responding during part of the recording. Missing readings have gaps.".into());
        }
        if self.trimmed {
            notes.push(
                "RustBurner reached the sample limit. The oldest readings were left out.".into(),
            );
        }
        notes
    }

    #[cfg(feature = "desktop")]
    fn latest(&self) -> Vec<SensorTrack> {
        self.series
            .values()
            .filter_map(|series| {
                let sample = series.latest?;
                Some(SensorTrack {
                    samples: vec![sample],
                    ..series.label.clone()
                })
            })
            .collect()
    }

    fn finish(&mut self) -> (Vec<SensorTrack>, Vec<String>) {
        let mut notes = self.notes();
        let tracks: Vec<_> = std::mem::take(&mut self.series)
            .into_values()
            .filter(|t| t.samples.iter().any(|s| s.value.is_some()))
            .map(|series| SensorTrack {
                samples: series.samples.into(),
                ..series.label
            })
            .collect();
        if notes.is_empty() && tracks.is_empty() && !self.monitor_only {
            notes.push("RustBurner returned no measurements during this recording.".into());
        }
        (tracks, notes)
    }
}

pub(crate) struct Recorder {
    log: Arc<Mutex<Log>>,
    stop: mpsc::SyncSender<()>,
    worker: Option<JoinHandle<()>>,
}

fn lock(log: &Mutex<Log>) -> MutexGuard<'_, Log> {
    log.lock().unwrap_or_else(|p| p.into_inner())
}

impl Recorder {
    pub(crate) fn start(
        origin: Instant,
        interval: Duration,
        monitor_only: bool,
        index: u32,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(index <= 31, "Choose a RustBurner GPU number from 0 to 31.");
        #[cfg(windows)]
        {
            Self::run(origin, interval, monitor_only, index, read)
        }
        #[cfg(not(windows))]
        {
            let _ = (origin, interval, monitor_only);
            anyhow::bail!("RustBurner sharing needs Windows.")
        }
    }

    fn run(
        origin: Instant,
        interval: Duration,
        monitor_only: bool,
        index: u32,
        mut fetch: impl FnMut(u32) -> Result<Vec<u8>, Problem> + Send + 'static,
    ) -> anyhow::Result<Self> {
        let interval = interval.clamp(Duration::from_millis(250), Duration::from_secs(5));
        let log = Arc::new(Mutex::new(Log {
            monitor_only,
            ..Default::default()
        }));
        let sink = Arc::clone(&log);
        let (stop, rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("rustcapx-rustburner".into())
            .spawn(move || {
                let mut client = measurements::Client::default();
                loop {
                    let bytes = fetch(index);
                    let now = now_ms();
                    let elapsed = origin.elapsed().as_secs_f64();
                    let batch = bytes.and_then(|b| client.decode(index, &b, now, elapsed));
                    if !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                        break;
                    }
                    lock(&sink).update(batch, elapsed);
                    if !matches!(
                        rx.recv_timeout(interval),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })?;
        Ok(Self {
            log,
            stop,
            worker: Some(worker),
        })
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn latest(&self) -> Vec<SensorTrack> {
        lock(&self.log).latest()
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn status(&self) -> Vec<String> {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            return vec![Problem::Interrupted.message().into()];
        }
        lock(&self.log).notes()
    }

    pub(crate) fn request_stop(&self) {
        let _ = self.stop.try_send(());
    }

    pub(crate) fn finish(mut self) -> (Vec<SensorTrack>, Vec<String>) {
        self.request_stop();
        if let Some(worker) = self.worker.take() {
            let deadline = Instant::now() + Duration::from_millis(500);
            while !worker.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
            }
            if !worker.is_finished() || worker.join().is_err() {
                lock(&self.log).issue = Some(Problem::Interrupted);
            }
        }
        lock(&self.log).finish()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.request_stop();
    }
}
