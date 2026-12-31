//! A recording of the readings that HWiNFO shares. It works like that of
//! [`telemetry`](crate::telemetry), so that both can run at the same time.
//!
//! - **Missing.** A reading becomes a track with its first value. If HWiNFO stops during the
//!   recording, all tracks get one sample without a value, which ends their last reading, and no
//!   more until HWiNFO goes on. The last value is never repeated.
//! - **Time.** The tracks have a sample whenever HWiNFO has read its sensors, all at the same time,
//!   as records expect it. Their times never go back.
//! - **Start.** When a recording begins, HWiNFO has readings from a moment ago. They are shown for
//!   as long as they hold, but they are no part of the recording. Neither is a reading of the
//!   second in which it began, unless the thread saw it coming.
//! - **Trouble.** If HWiNFO is writing when the thread looks, it looks again a few times. If the
//!   thread itself hangs or fails, the recording keeps what it has, and a warning says so.

use super::{Client, Diagnostics, Now, Reader, Selection, Unavailable, Update, layout::Shared};
use crate::model::{Sample, SensorTrack};
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const MIN_INTERVAL: Duration = Duration::from_millis(250);
const MAX_INTERVAL: Duration = Duration::from_secs(5);

/// How long the thread waits before it looks again if HWiNFO was writing. All these pauses together
/// are much shorter than an interval, and the end of the recording ends them too.
const RETRY_PAUSE: Duration = Duration::from_millis(10);

/// When the thread has not looked at HWiNFO for so many intervals, nobody knows whether the last
/// readings still hold. A busy PC can delay it, so it is given a second at least.
const LATE_INTERVALS: u32 = 3;
const MIN_LATE: Duration = Duration::from_secs(1);

/// How long the end of a recording waits for the thread, which has nothing to wait for itself.
const SHUTDOWN_LIMIT: Duration = Duration::from_millis(500);

/// The most samples of a track, 6 MB. A recording that goes on for longer loses its oldest quarter,
/// and a warning says so.
const MAX_SAMPLES: usize = 1 << 18;

/// What to record.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Second 0 of all times. Recorders with the same one share their timeline. Nothing from before
    /// it is recorded.
    pub origin: Instant,
    pub selection: Selection,
    /// How often to look for new readings, kept between 250 ms and 5 s. HWiNFO reads its sensors
    /// every 2 s unless its user changed that.
    pub interval: Duration,
    /// Keeps only the last sample of every track.
    pub monitor_only: bool,
}

/// A finished recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub tracks: Vec<SensorTrack>,
    /// What the user should know about them, every problem once.
    pub warnings: Vec<String>,
}

/// A running recording. Dropping it ends it too, without its readings.
pub struct Recorder {
    state: Arc<State>,
    /// None as soon as its end was waited for.
    thread: Option<JoinHandle<()>>,
}

/// What the thread and the recorder share.
struct State {
    options: Options,
    stop: AtomicBool,
    log: Mutex<Log>,
}

impl Recorder {
    /// Starts to look at what HWiNFO shares. Only for a user who asked for it.
    ///
    /// HWiNFO does not have to share anything yet. Its readings are recorded as soon as it does,
    /// and until then [`Self::diagnostics`] tells what is missing. So this only fails if there
    /// cannot be another thread, and on other systems than Windows.
    pub fn start(options: Options) -> Result<Self> {
        if cfg!(not(windows)) {
            return Err(Unavailable::Unsupported.into());
        }
        let options = Options {
            interval: options.interval.clamp(MIN_INTERVAL, MAX_INTERVAL),
            ..options
        };
        Self::run(options, Client::new(options.selection).reader)
    }

    /// The same for any memory and at any interval.
    pub(super) fn run<V, F>(options: Options, mut reader: Reader<F>) -> Result<Self>
    where
        V: Shared + 'static,
        F: FnMut() -> Result<V, Unavailable> + Send + 'static,
    {
        let state = Arc::new(State::new(options));
        let thread = thread::Builder::new()
            .name("sensors-hwinfo".to_owned())
            .spawn({
                let state = Arc::clone(&state);
                move || {
                    let fill = AssertUnwindSafe(|| state.fill(&mut reader));
                    if catch_unwind(fill).is_err() {
                        state.log().fault = Some(Unavailable::Crashed);
                    }
                }
            })
            .context("Could not start a thread for HWiNFO")?;
        Ok(Self {
            state,
            thread: Some(thread),
        })
    }

    /// The last sample of every track. It has no value while there are no current readings. When
    /// the recording has just begun, it can be from before second 0.
    pub fn latest(&self) -> Vec<SensorTrack> {
        let oldest_s = self.state.oldest_s();
        self.state.log().latest(oldest_s)
    }

    /// How it is going. [`Diagnostics::problem`] tells why there are no current readings, also if
    /// that is because of the thread.
    pub fn diagnostics(&self) -> Diagnostics {
        let oldest_s = self.state.oldest_s();
        let log = self.state.log();
        // Once it is told to end, the thread does not have to look again.
        let is_late = log.looked_s < oldest_s && !self.state.is_stopping();
        let fault = log.fault.or(is_late.then_some(Unavailable::Late));
        Diagnostics {
            problem: fault.or(log.diagnostics.problem),
            ..log.diagnostics
        }
    }

    /// Ends the recording and returns everything that was read until this call.
    ///
    /// Waits for the thread, but at most half a second. If it hangs or has failed, there is a
    /// warning, and everything that it had read before that is still returned. A thread that hangs
    /// ends by itself as soon as its look does.
    pub fn finish(mut self) -> Finished {
        let has_ended = self.stop();
        let mut log = mem::take(&mut *self.state.log());
        if !has_ended {
            log.fault = Some(Unavailable::Late);
        }
        log.finish()
    }

    /// Signal both sets of sensors before waiting for a provider to finish.
    pub(crate) fn request_stop(&self) {
        self.state.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = &self.thread {
            worker.thread().unpark();
        }
    }

    /// Tells the thread to end and waits for that, but not for long. Returns whether it has.
    ///
    /// Nobody joins it, because there is no limit for that. A thread has done everything when it is
    /// finished, but it is only gone after Windows has told all libraries, which has to wait for
    /// any other thread that hangs while it loads one.
    fn stop(&mut self) -> bool {
        self.request_stop();
        // A timed-out worker must not incur a second wait in Drop.
        let Some(worker) = self.thread.take() else {
            return true;
        };
        let deadline = Instant::now() + SHUTDOWN_LIMIT;
        while !worker.is_finished() {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(1));
        }
        true
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

impl State {
    fn new(options: Options) -> Self {
        let log = Log {
            // The thread is not late before it has had time for its first look.
            looked_s: options.origin.elapsed().as_secs_f64(),
            ..Log::new(options.monitor_only)
        };
        Self {
            options,
            stop: AtomicBool::new(false),
            log: Mutex::new(log),
        }
    }

    fn now(&self) -> f64 {
        self.options.origin.elapsed().as_secs_f64()
    }

    /// If the thread has not looked at HWiNFO since then, it is late.
    fn oldest_s(&self) -> f64 {
        let late = (self.options.interval * LATE_INTERVALS).max(MIN_LATE);
        self.now() - late.as_secs_f64()
    }

    fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Never held while HWiNFO is looked at.
    fn log(&self) -> MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks at HWiNFO until the recording ends.
    fn fill<V, F>(&self, reader: &mut Reader<F>)
    where
        V: Shared,
        F: FnMut() -> Result<V, Unavailable>,
    {
        let interval = self.options.interval;
        let began = reader.began;
        let clock = || {
            let time_s = self.now();
            (Now::since(began), time_s)
        };
        let mut due = Instant::now();
        while !self.is_stopping() {
            let (time_s, result) = reader.sample_with_retries(clock, || {
                self.wait_until(Instant::now() + RETRY_PAUSE);
                !self.is_stopping()
            });
            if self.is_stopping() {
                break;
            }
            self.log().add(time_s, result, reader.diagnostics);
            // What was missed is not made up for.
            due = (due + interval).max(Instant::now() + interval / 2);
            self.wait_until(due);
        }
    }

    /// Waits, but not beyond the end of the recording.
    fn wait_until(&self, due: Instant) {
        while !self.is_stopping() {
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
pub(super) struct Log {
    monitor_only: bool,
    tracks: Vec<Track>,
    /// A many-core CPU can publish hundreds of readings. Match them in one
    /// pass even when HWiNFO changes the order or drops some between polls.
    by_key: HashMap<String, usize>,
    /// When HWiNFO was looked at last.
    looked_s: f64,
    /// Why the readings ended for the first time after they had begun.
    outage: Option<Unavailable>,
    /// What is wrong with the thread, so that it does not look at HWiNFO any more.
    fault: Option<Unavailable>,
    /// From when on the tracks are complete. It is 0 unless they had to lose their oldest samples.
    kept_s: f64,
    /// Whether readings were recorded that had been copied without HWiNFO's mutex.
    is_unlocked: bool,
    diagnostics: Diagnostics,
}

/// A reading that has had a value.
struct Track {
    /// What is recorded. It has no samples as long as they are all from before the start.
    record: SensorTrack,
    /// The last sample, be it recorded or not.
    last: Sample,
}

impl Log {
    pub fn new(monitor_only: bool) -> Self {
        Self {
            monitor_only,
            ..Self::default()
        }
    }

    /// Adds what a sample at `time_s` found.
    pub fn add(
        &mut self,
        time_s: f64,
        result: Result<Update, Unavailable>,
        diagnostics: Diagnostics,
    ) {
        let was_locked = diagnostics.unlocked == self.diagnostics.unlocked;
        self.looked_s = time_s;
        self.diagnostics = diagnostics;
        let new = match result {
            Ok(Update::New(tracks)) => tracks,
            Ok(Update::Unchanged) => return,
            Err(reason) => {
                if self.tracks.iter().all(|track| track.last.value.is_none()) {
                    // Nothing has begun yet, or its end is already there.
                    return;
                }
                self.outage.get_or_insert(reason);
                Vec::new()
            }
        };

        // New readings share a time of their own, which can be before that of the look. A gap
        // begins with the look.
        let read = new.iter().find_map(|track| track.samples.last());
        let time_s = read.map_or(time_s, |sample| sample.time_s);
        let is_recorded = self.goes_on_at(time_s);
        self.is_unlocked |= is_recorded && !new.is_empty() && !was_locked;

        let existing = self.tracks.len();
        for known in &mut self.tracks {
            known.last = Sample {
                time_s,
                value: None,
            };
        }
        for mut track in new {
            let Some(last) = track.samples.last().copied().filter(|s| s.value.is_some()) else {
                continue;
            };
            if let Some(&index) = self.by_key.get(&track.key) {
                self.tracks[index].last = last;
                continue;
            }
            if !is_recorded {
                track.samples.clear();
            }
            self.by_key.insert(track.key.clone(), self.tracks.len());
            self.tracks.push(Track {
                record: track,
                last,
            });
        }
        // A newly discovered track already carries this poll's sample.
        for known in &mut self.tracks[..existing] {
            let samples = &mut known.record.samples;
            // It has its first sample when it has its first value.
            if !is_recorded || (samples.is_empty() && known.last.value.is_none()) {
                continue;
            }
            if self.monitor_only {
                samples.clear();
            } else if samples.len() >= MAX_SAMPLES {
                samples.drain(..MAX_SAMPLES / 4);
                self.kept_s = self.kept_s.max(samples[0].time_s);
            }
            samples.push(known.last);
        }
    }

    /// Whether a sample at `time_s` continues the recording. One from before its start does not,
    /// and neither does one from before its last sample: that can be the gap after which HWiNFO
    /// shares the same readings again.
    fn goes_on_at(&self, time_s: f64) -> bool {
        let mut records = self.tracks.iter().map(|track| &track.record);
        time_s >= 0.0
            && records.all(|record| {
                let last = record.samples.last();
                last.is_none_or(|last| time_s > last.time_s)
            })
    }

    /// The last sample of every track, without its value if the last look at HWiNFO was before
    /// `oldest_s`.
    pub fn latest(&self, oldest_s: f64) -> Vec<SensorTrack> {
        let latest = |track: &Track| SensorTrack {
            key: track.record.key.clone(),
            name: track.record.name.clone(),
            kind: track.record.kind.clone(),
            unit: track.record.unit.clone(),
            samples: vec![Sample {
                value: track.last.value.filter(|_| self.looked_s >= oldest_s),
                ..track.last
            }],
        };
        self.tracks.iter().map(latest).collect()
    }

    pub fn finish(self) -> Finished {
        let has_older = self.tracks.iter().any(|track| track.last.value.is_some());
        let records = self.tracks.into_iter().map(|track| track.record);
        let tracks: Vec<_> = records
            .filter(|record| !record.samples.is_empty())
            .collect();

        let mut warnings = Vec::new();
        if tracks.is_empty() {
            let mut warning = "HWiNFO had no readings for this recording.".to_owned();
            if let Some(reason) = self.diagnostics.problem {
                warning += &format!(" {reason}.");
            } else if has_older {
                warning += " It did not read its sensors again after the start.";
            }
            warnings.push(warning);
        } else if let Some(reason) = self.outage {
            warnings.push(format!(
                "HWiNFO had no readings for a part of this recording. {reason}."
            ));
        }
        let looked_s = self.looked_s;
        if let Some(fault) = self.fault {
            warnings.push(format!(
                "HWiNFO was not read after {looked_s:.1} s of this recording. {fault}."
            ));
        }
        if self.kept_s > 0.0 {
            let hours = self.kept_s / 3600.0;
            warnings.push(format!(
                "This recording is too long to keep all readings of HWiNFO. Those of its first \
                 {hours:.1} hours are incomplete."
            ));
        }
        if self.is_unlocked {
            warnings.push(
                "Some readings of HWiNFO were copied without its lock. They did not change while \
                 they were compared, but a few can still be from the poll before."
                    .to_owned(),
            );
        }
        let unknown_units = self.diagnostics.unknown_units;
        if unknown_units > 0 {
            warnings.push(format!(
                "{unknown_units} readings of HWiNFO were left out, because their unit is not known."
            ));
        }
        Finished { tracks, warnings }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgotten_recording_keeps_its_newest_readings_and_says_so() {
        let sample = |time_s: f64| Sample {
            time_s,
            value: Some(1.0),
        };
        let update = |time_s: f64| {
            let track = SensorTrack {
                samples: vec![sample(time_s)],
                ..Default::default()
            };
            Ok(Update::New(vec![track]))
        };
        let mut log = Log::new(false);
        log.add(0.0, update(0.0), Diagnostics::default());
        let times = (0..MAX_SAMPLES).map(|place| place as f64);
        log.tracks[0].record.samples = times.map(sample).collect();

        let end_s = MAX_SAMPLES as f64;
        log.add(end_s, update(end_s), Diagnostics::default());
        let finished = log.finish();
        let samples = &finished.tracks[0].samples;
        assert_eq!(samples.len(), MAX_SAMPLES - MAX_SAMPLES / 4 + 1);
        let first_s = (MAX_SAMPLES / 4) as f64;
        assert_eq!(samples.first(), Some(&sample(first_s)));
        assert_eq!(samples.last(), Some(&sample(end_s)));
        assert_eq!(finished.warnings.len(), 1);
        assert!(finished.warnings[0].contains("first 18.2 hours"));
    }
}
