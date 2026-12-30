//! The load of every logical processor, each in a track of its own, as Windows counts it.
//!
//! | Name | Kind | Unit | Key |
//! |---|---|---|---|
//! | CPU Core #1 Thread #1 | Load | % | `/cpu-logical/0/load/0` |
//! | CPU Core #1 Thread #2 | Load | % | `/cpu-logical/1/load/0` |
//! | CPU Core #9 | Load | % | `/cpu-logical/16/load/0` |
//!
//! This is only for users who asked for it. Nothing is loaded, opened or read before
//! [`Recorder::start`], and then everything is only read: a performance counter of Windows at
//! regular intervals, and once which processors belong together. It installs nothing, changes
//! nothing and needs no administrator rights. The other sources of sensors have no part in it.
//!
//! - **The load** is the part of the time for which a processor was not idle, in percent, as in
//!   CapFrameX. All programs together make it, not the recorded game alone, and the clock has no
//!   part in it. `loads` has the rules for it.
//! - **Time.** A load is an average over the time between two reads. Its sample has the middle of
//!   that time, in seconds since the origin. All processors are read at once and share their times,
//!   as records expect it.
//! - **Missing.** A processor becomes a track with its first load. From then on there is a sample
//!   for every time between two reads, without a value if one of the two failed, took too long or
//!   had nothing valid for this processor, or if the PC slept. Nothing is repeated or filled in.
//! - **Names** are those of CapFrameX. Cores and threads count from 1, and the only thread of a
//!   core has no number. The number in the key counts all logical processors from 0. `topology` has
//!   the rules for both, and says why no core is called P or E.
//! - **Limits.** There are at most 128 tracks and a million samples together. With a read per
//!   second that is 8 hours for 32 processors and 2 hours for 128. A longer recording loses its
//!   oldest samples. A monitor keeps the last sample of every track and nothing else.
//! - **Trouble.** The counter is opened, read and closed on a thread of its own, so nobody else
//!   waits for Windows. The end of a recording waits for half a second at most. Whatever is
//!   missing or was left out ends up in a warning.
//!
//! All unsafe code is in `native`. The rest is compiled everywhere, so its tests need neither
//! Windows nor its counters.
#![cfg_attr(not(all(windows, feature = "desktop")), allow(dead_code))]

use crate::model::{Sample, SensorTrack};
use anyhow::{Context, Result};
use loads::{Counter, Meter, Update};
use std::{
    collections::BTreeSet,
    fmt, mem,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use topology::{Instance, Topology, numbered};

#[forbid(unsafe_code)]
mod loads;
#[cfg(windows)]
mod native;
#[cfg(test)]
mod tests;
#[forbid(unsafe_code)]
mod topology;

/// Microsoft asks for at least a second between two collections of a performance counter.
const MIN_INTERVAL: Duration = Duration::from_secs(1);
const MAX_INTERVAL: Duration = Duration::from_secs(5);

/// When the thread gives no sign for so many intervals, nobody knows whether the last loads still
/// hold. No load is an average over a longer time either. Opening the counter takes far longer than
/// a read, so there is a time that the thread always has.
const PATIENT_INTERVALS: u32 = 3;
const MIN_PATIENCE: Duration = Duration::from_secs(3);

/// How long the end of a recording waits for the thread.
const SHUTDOWN_LIMIT: Duration = Duration::from_millis(500);

/// The most tracks of a recording.
const MAX_PROCESSORS: usize = 128;

/// The most samples of all tracks together, 24 MB.
const MAX_SAMPLES: usize = 1_000_000;

/// Why the processors are only numbered although Windows describes them.
const OTHER_PROCESSORS: &str =
    "The performance counter lists other processors than Windows describes";

/// A running recording. Dropping it ends it too, without its loads.
pub(crate) struct Recorder {
    shared: Arc<Shared>,
    /// None as soon as its end was waited for.
    thread: Option<JoinHandle<()>>,
}

/// What a recording is made from.
struct Source<C> {
    counter: C,
    /// Which processors belong together. The error says why nobody knows, as a sentence without its
    /// period.
    topology: Result<Topology, String>,
}

/// What the thread and the recorder share.
struct Shared {
    /// Second 0 of all times.
    origin: Instant,
    /// The time from one read to the next.
    interval: Duration,
    /// When the recording was told to end.
    ended: OnceLock<Instant>,
    log: Mutex<Log>,
}

impl Recorder {
    /// Starts to read the load of all logical processors. Only for a user who asked for it.
    ///
    /// Second 0 of all times is `origin`, so recorders with the same one share their timeline. The
    /// counter is read once per `interval`, which is kept between 1 s and 5 s. With `monitor_only`
    /// there is never more than the last sample of a track.
    ///
    /// Returns at once, because the counter is opened on the thread. So this only fails if there
    /// cannot be one, and on other systems than Windows. Whatever goes wrong later is in
    /// [`Self::status`], and in the end in the warnings of [`Self::finish`].
    #[cfg(windows)]
    pub(crate) fn start(origin: Instant, interval: Duration, monitor_only: bool) -> Result<Self> {
        let interval = interval.clamp(MIN_INTERVAL, MAX_INTERVAL);
        Self::run(origin, interval, monitor_only, native::open)
    }

    /// Always fails, because the counter is one of Windows.
    #[cfg(not(windows))]
    pub(crate) fn start(
        _origin: Instant,
        _interval: Duration,
        _monitor_only: bool,
    ) -> Result<Self> {
        anyhow::bail!("The load of logical processors is only read on Windows")
    }

    /// The same for any counter and at any interval.
    fn run<C: Counter + 'static>(
        origin: Instant,
        interval: Duration,
        monitor_only: bool,
        open: impl FnOnce() -> Result<Source<C>, Problem> + Send + 'static,
    ) -> Result<Self> {
        let log = Log {
            monitor_only,
            // From now on the thread has time to open the counter.
            active_s: origin.elapsed().as_secs_f64(),
            ..Log::default()
        };
        let shared = Arc::new(Shared {
            origin,
            interval,
            ended: OnceLock::new(),
            log: Mutex::new(log),
        });
        let thread = thread::Builder::new()
            .name("sensors-cpu-logical".to_owned())
            .spawn({
                let shared = Arc::clone(&shared);
                move || shared.work(open)
            })
            .context("Could not start a thread for the load of the logical processors")?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// The last sample of every track. It has no value if the last read had none, or if there has
    /// not been one for a while. A load is about the time between two reads, so its time is always
    /// some half an interval ago and does not tell whether it is out of date.
    pub(crate) fn latest(&self) -> Vec<SensorTrack> {
        let now_s = self.shared.now();
        self.shared.log().latest(now_s, self.shared.patience_s())
    }

    /// Why there are no current loads, or why they are not those of cores and threads. It is a text
    /// for the user without its last period. None as long as nothing is wrong.
    pub(crate) fn status(&self) -> Option<String> {
        let now_s = self.shared.now();
        self.shared.log().status(now_s, self.shared.patience_s())
    }

    /// Tells the thread to end and returns at once. The recording ends here, so whoever has several
    /// sources can end all of them before waiting for one.
    pub(crate) fn request_stop(&self) {
        // Only the first time counts.
        let _ = self.shared.ended.set(Instant::now());
        if let Some(worker) = &self.thread {
            worker.thread().unpark();
        }
    }

    /// Ends the recording. Returns everything that was read until then, and what the user should
    /// know about it in whole sentences, which is nothing if all went well.
    ///
    /// Waits for the thread, but at most half a second. One that hangs in Windows ends by itself as
    /// soon as it has its answer, which is dropped.
    pub(crate) fn finish(mut self) -> (Vec<SensorTrack>, Vec<String>) {
        self.stop();
        let end_s = self.shared.end_s();
        let log = mem::take(&mut *self.shared.log());
        log.finish(end_s, self.shared.patience_s())
    }

    /// Ends the thread and waits until it has closed the counter, up to the limit.
    fn stop(&mut self) {
        self.request_stop();
        // Nobody waits a second time for a thread that hangs.
        let Some(worker) = self.thread.take() else {
            return;
        };
        let deadline = Instant::now() + SHUTDOWN_LIMIT;
        // It is not joined. Windows tells all libraries of the program when a thread goes, and that
        // can take as long as another thread hangs in one of them.
        while !worker.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Shared {
    /// The time of an instant in seconds since the origin.
    fn seconds(&self, instant: Instant) -> f64 {
        let since = instant.saturating_duration_since(self.origin);
        since.as_secs_f64()
    }

    fn now(&self) -> f64 {
        self.seconds(Instant::now())
    }

    /// When the recording ended. As long as it goes on, that is now.
    fn end_s(&self) -> f64 {
        let ended = self.ended.get().copied();
        self.seconds(ended.unwrap_or_else(Instant::now))
    }

    fn is_ending(&self) -> bool {
        self.ended.get().is_some()
    }

    /// See [`PATIENT_INTERVALS`].
    fn patience_s(&self) -> f64 {
        let patience = (self.interval * PATIENT_INTERVALS).max(MIN_PATIENCE);
        patience.as_secs_f64()
    }

    /// Never held while Windows is asked for something.
    fn log(&self) -> MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens the counter and reads it until the recording ends. The thread does nothing else.
    fn work<C: Counter>(&self, open: impl FnOnce() -> Result<Source<C>, Problem>) {
        let read = || match open() {
            Ok(source) => self.fill(source),
            Err(problem) => self.log().end(problem),
        };
        // Caught here, because nobody joins the thread to hear about a panic.
        if catch_unwind(AssertUnwindSafe(read)).is_err() {
            // Diagnostics can end up in shared archives. A panic can include
            // arbitrary local paths, user labels or values from a provider.
            self.log().end(Problem::Crashed);
        }
    }

    /// Reads the counter until the recording ends.
    fn fill<C: Counter>(&self, source: Source<C>) {
        let mut meter = Meter::new(source.counter, self.patience_s());
        let mut due = Instant::now();
        while !self.is_ending() {
            let began_s = self.now();
            self.log().active_s = began_s;
            let update = meter.poll(|| self.now());
            if self.is_ending() {
                // The time of this read goes beyond the end.
                return;
            }
            let now_s = self.now();
            self.log().add(now_s, update, &source.topology);
            // Missed reads are not made up for.
            due = (due + self.interval).max(Instant::now() + self.interval / 2);
            self.wait_until(due);
        }
    }

    /// Waits, but not beyond the end of the recording.
    fn wait_until(&self, due: Instant) {
        while !self.is_ending() {
            let left = due.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            thread::park_timeout(left);
        }
    }
}

/// What was read so far.
#[derive(Default)]
struct Log {
    monitor_only: bool,
    /// In the order of their processors. They are there as soon as any of them has a load.
    sensors: Vec<Sensor>,
    /// How many logical processors there are, with those that are too many to be recorded.
    processors: usize,
    /// Why the processors are only numbered, as a sentence without its period.
    unplaced: Option<String>,
    /// When the thread gave its last sign: it asked Windows or got an answer.
    active_s: f64,
    /// Why there are no loads. None if the last read had some, and before the first one.
    problem: Option<Problem>,
    /// Whether the thread has given up, although the recording goes on.
    has_ended: bool,
    /// For how many seconds there were no loads, and why the last time.
    missing_s: f64,
    cause: Option<Problem>,
    /// From when on the tracks are complete, if they had to lose older samples.
    kept_s: Option<f64>,
}

/// A logical processor. It has no samples before its first load.
struct Sensor {
    instance: Instance,
    track: SensorTrack,
}

impl Log {
    /// Adds what a read told that ended at `now_s`.
    fn add(&mut self, now_s: f64, update: Update, topology: &Result<Topology, String>) {
        self.active_s = now_s;
        if update.loads.is_empty() {
            // The next read after a failed one has no problem of its own and no loads either.
            self.problem = update.problem.or(self.problem.take());
            // Until the first read, the thread was opening the counter.
            let since = update.since.clone().unwrap_or(0.0..now_s);
            self.missing_s += since.end - since.start;
            self.cause = self.problem.clone().or(Some(Problem::Late));
        } else {
            self.problem = None;
            if self.sensors.is_empty() {
                let listed: BTreeSet<Instance> = update.loads.keys().copied().collect();
                self.place(&listed, topology);
            }
        }

        let Some(since) = update.since else {
            return;
        };
        let time_s = since.start.midpoint(since.end);
        let most = MAX_SAMPLES / self.sensors.len().max(1);
        for sensor in &mut self.sensors {
            let value = update.loads.get(&sensor.instance).copied().flatten();
            let samples = &mut sensor.track.samples;
            if value.is_none() && samples.is_empty() {
                continue;
            }
            if self.monitor_only {
                // A gap takes the place of the last load as well.
                samples.clear();
            } else if samples.len() >= most {
                samples.drain(..most / 4);
                self.kept_s = Some(samples[0].time_s);
            }
            samples.push(Sample { time_s, value });
        }
    }

    /// Gives the processors their tracks. The counter has `listed` them.
    fn place(&mut self, listed: &BTreeSet<Instance>, topology: &Result<Topology, String>) {
        let names = match topology {
            Ok(topology) => topology.names(listed).ok_or(OTHER_PROCESSORS.to_owned()),
            Err(reason) => Err(reason.clone()),
        };
        let mut names = names.unwrap_or_else(|reason| {
            self.unplaced = Some(reason);
            numbered(listed)
        });
        self.processors = names.len();
        names.truncate(MAX_PROCESSORS);
        let sensors = names.into_iter().enumerate();
        let sensors = sensors.map(|(index, (instance, name))| Sensor {
            instance,
            track: SensorTrack {
                key: format!("/cpu-logical/{index}/load/0"),
                name,
                kind: "Load".to_owned(),
                unit: "%".to_owned(),
                samples: Vec::new(),
            },
        });
        self.sensors = sensors.collect();
    }

    /// The thread ends before the recording does.
    fn end(&mut self, problem: Problem) {
        self.problem = Some(problem);
        self.has_ended = true;
    }

    /// Whether the thread should have given a sign since the last one.
    fn is_silent(&self, now_s: f64, patience_s: f64) -> bool {
        !self.has_ended && now_s - self.active_s > patience_s
    }

    /// Why there are no current loads. None if there are, or if it is too early to tell.
    fn trouble(&self, now_s: f64, patience_s: f64) -> Option<Problem> {
        if self.is_silent(now_s, patience_s) {
            Some(Problem::NoAnswer)
        } else {
            self.problem.clone()
        }
    }

    /// See [`Recorder::status`].
    fn status(&self, now_s: f64, patience_s: f64) -> Option<String> {
        let trouble = self.trouble(now_s, patience_s);
        let trouble = trouble.map(|problem| problem.to_string());
        trouble.or_else(|| self.unplaced.as_deref().map(only_numbered))
    }

    /// See [`Recorder::latest`].
    fn latest(&self, now_s: f64, patience_s: f64) -> Vec<SensorTrack> {
        let is_current = !self.has_ended && !self.is_silent(now_s, patience_s);
        let latest = |sensor: &Sensor| {
            let known = &sensor.track;
            let mut last = *known.samples.last()?;
            if !is_current {
                last = Sample {
                    time_s: now_s,
                    value: None,
                };
            }
            Some(SensorTrack {
                key: known.key.clone(),
                name: known.name.clone(),
                kind: known.kind.clone(),
                unit: known.unit.clone(),
                samples: vec![last],
            })
        };
        self.sensors.iter().filter_map(latest).collect()
    }

    /// The tracks of a recording that ended at `end_s`, and the warnings about them.
    fn finish(self, end_s: f64, patience_s: f64) -> (Vec<SensorTrack>, Vec<String>) {
        let has_stopped = self.has_ended || self.is_silent(end_s, patience_s);
        let problem = self.trouble(end_s, patience_s);
        let placed = self.sensors.len();
        let tracks = self.sensors.into_iter().map(|sensor| sensor.track);
        let tracks: Vec<SensorTrack> = tracks.filter(|track| !track.samples.is_empty()).collect();

        let mut warnings = Vec::new();
        if tracks.is_empty() {
            let reason = match problem {
                Some(problem) => problem.to_string(),
                None => "The recording was too short to measure one".to_owned(),
            };
            warnings.push(format!("Logical processor loads are missing. {reason}."));
            return (tracks, warnings);
        }
        if let Some(problem) = problem.filter(|_| has_stopped) {
            warnings.push(format!("Logical processor loads stopped early. {problem}."));
        } else if let Some(cause) = self.cause.filter(|_| self.missing_s > patience_s) {
            let seconds = self.missing_s;
            warnings.push(format!(
                "Logical processor loads are missing for {seconds:.0} s. {cause}."
            ));
        }
        let silent = placed - tracks.len();
        if silent > 0 {
            warnings.push(format!(
                "{silent} of {placed} logical processors never had a valid load."
            ));
        }
        if self.processors > placed {
            let all = self.processors;
            warnings.push(format!(
                "Only the first {placed} of {all} logical processors were recorded."
            ));
        }
        if let Some(reason) = self.unplaced {
            warnings.push(format!("{}.", only_numbered(&reason)));
        }
        if let Some(kept_s) = self.kept_s {
            let minutes = kept_s / 60.0;
            warnings.push(format!(
                "The recording is too long to keep the loads of all logical processors. Those of \
                 its first {minutes:.0} minutes are missing."
            ));
        }
        (tracks, warnings)
    }
}

/// What it means for the user that nobody knows the cores of the processors.
fn only_numbered(reason: &str) -> String {
    format!("Logical processors are only numbered, without their cores and threads. {reason}")
}

/// Why there are no loads. As text it is a sentence for the user, without its period.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Problem {
    /// Windows does not have the counter, or its counters are switched off or damaged. This is its
    /// error.
    Unavailable(u32),
    /// Windows could not read the counter, with this error.
    Failed(u32),
    /// The counter has no processor with a valid idle time.
    NoValues,
    /// The read took so long that nobody knows when its values were true.
    Late,
    /// No idle time has ever moved, which looks like a full load.
    StandsStill,
    /// Too much time has passed between two reads.
    Paused,
    /// The thread is still waiting for Windows.
    NoAnswer,
    /// An internal error ended the thread.
    Crashed,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Unavailable(code) => {
                let text = "Windows has no working performance counter for logical processors";
                return write!(f, "{text} (error 0x{code:08X})");
            }
            Self::Failed(code) => {
                let text = "Windows could not read the performance counter";
                return write!(f, "{text} (error 0x{code:08X})");
            }
            Self::NoValues => "The performance counter has no valid value for logical processors",
            Self::Late => "Windows took too long to read the performance counter",
            Self::StandsStill => {
                "Windows counted no idle time, so its counter stands still or all processors were \
                 busy all the time"
            }
            Self::Paused => {
                "The time between two reads was too long, because the PC slept or was overloaded"
            }
            Self::NoAnswer => "Windows did not answer when asked for the performance counter",
            Self::Crashed => "The processor counter worker stopped unexpectedly",
        };
        f.write_str(text)
    }
}
