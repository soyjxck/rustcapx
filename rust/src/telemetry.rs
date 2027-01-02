//! Hardware readings for a recording: the load of the CPU and the memory in use from Windows, and
//! the load, temperature, power, memory, clocks and fan target of NVIDIA cards from NVML. Of all
//! other GPUs, Windows tells the engine loads and the dedicated memory in use. It also does for
//! NVIDIA cards if none answers NVML.
//!
//! | Name | Kind | Unit | Key |
//! |---|---|---|---|
//! | CPU Total | Load | % | `/cpu/0/load/0` |
//! | RAM Used | Data | GB | `/ram/data/0` |
//! | RAM Usage | Load | % | `/ram/load/0` |
//! | RAM Total | Data | GB | `/ram/data/1` |
//! | GPU Core | Load | % | `/gpu-nvidia/<PCI address>/load/0` |
//! | GPU Core | Temperature | °C | `/gpu-nvidia/<PCI address>/temperature/0` |
//! | GPU Power | Power | W | `/gpu-nvidia/<PCI address>/power/0` |
//! | GPU Memory Used | Data | GB | `/gpu-nvidia/<PCI address>/data/0` |
//! | GPU Core | Clock | MHz | `/gpu-nvidia/<PCI address>/clock/0` |
//! | GPU Memory | Clock | MHz | `/gpu-nvidia/<PCI address>/clock/1` |
//! | GPU Memory Total | Data | GB | `/gpu-nvidia/<PCI address>/data/1` |
//! | GPU Fan Target | Control | % | `/gpu-nvidia/<PCI address>/control/0` |
//! | GPU 3D Engine | Load | % | `/gpu-windows/<LUID>/load/0` |
//! | GPU Compute Engine | Load | % | `/gpu-windows/<LUID>/load/1` |
//! | GPU Copy Engine | Load | % | `/gpu-windows/<LUID>/load/2` |
//! | GPU Video Decode Engine | Load | % | `/gpu-windows/<LUID>/load/3` |
//! | GPU Video Encode Engine | Load | % | `/gpu-windows/<LUID>/load/4` |
//! | GPU Video Processing Engine | Load | % | `/gpu-windows/<LUID>/load/5` |
//! | GPU Video Codec Engine | Load | % | `/gpu-windows/<LUID>/load/6` |
//! | GPU Dedicated Memory Used | Data | GB | `/gpu-windows/<LUID>/data/0` |
//!
//! Nothing is loaded, opened or read before [`Recorder::start`], and then everything is only read.
//! No driver or service is installed or started, no setting is changed, and no administrator rights
//! are needed.
//!
//! - **A source** is the CPU, the memory, the GPUs or the other GPUs beside those of NVIDIA. A
//!   driver can take long to answer, so every source is opened, read and closed on a thread of its
//!   own. One that hangs or fails takes neither the others nor its earlier readings along, and it
//!   delays the end of a recording by at most half a second.
//! - **A GPU** comes from NVML or from Windows, never from both in one recording. NVML knows more and
//!   is asked first. Only if no card answers it, the counters of Windows stand in for it. Otherwise
//!   they have the GPUs of other makers, because the game may run on one of those while a GeForce is
//!   idle. The two do not mean the same by load, so their tracks have different names and keys.
//!   `adapters` describes what those of Windows mean and what they leave out. All of them are about a
//!   whole GPU with every program on it, not about the recorded game alone.
//! - **Missing.** A sensor becomes a track with its first value, so what this PC does not have
//!   leaves none. From then on a read without an answer is a sample without a value. The last value
//!   is never repeated. When a whole source tells nothing, or nothing for a while, a warning says
//!   why, and the status says it already during the recording. `health` has the rules for both.
//! - **Totals.** What is in use of a memory and all of it are always from the same answer. "RAM
//!   Total" is what Windows can use, a bit less than what is installed. The two of a card are not
//!   made into a load of its memory.
//! - **The fan target** is how fast the driver wants the first fan of a card to run, in percent of
//!   the highest speed at which NVIDIA finds its noise tolerable. It can be above 100. It is not
//!   measured: a fan that is blocked has the same target, and nothing here tells the RPM of one.
//! - **A card answers** if it tells anything that is measured. The size of its memory and its fan
//!   target alone are gaps, because a driver could know them after it has lost the card.
//! - **Time** counts in seconds from the start, and a sample has the time that its value is about.
//!   Windows averages CPU and GPU engine loads between reads. Each average gets the midpoint
//!   of that interval, however long it was. All other values are about the moment of
//!   their read, and sensors that are read together share their times, as records expect it. Nobody
//!   knows when the values of a slow read were true, so one that takes more than half a second is a
//!   gap, and no average begins with it.
//! - **NVML** averages the load itself, and on many cards the power as well. Depending on the card
//!   that is about the last sixth of a second to a second. NVML does not tell which, so nothing is
//!   guessed: the samples have the time of their read and can be late by up to half a second.
//! - **Names**, kinds, units and the form of the keys are those of CapFrameX, so that rules for
//!   imported records hold here too. Only the fan target has a name of its own, because "GPU Fan"
//!   is how fast one runs. A rule must not go by the last number of a key: `/ram/data/1` is "RAM
//!   Available" in CapFrameX.
//! - **The key** of a GPU has its PCI address, such as `0000:01:00.0`, because the order in which
//!   NVML lists GPUs can change. Windows only tells its LUID, such as
//!   `luid_0x00000000_0x0000d1a3_phys_0`, which is another one after the next start of the PC.
//! - **The number** of a GPU is a part of its name, and no two GPUs of a recording share one. The
//!   first is named "GPU", the next one "GPU1". NVIDIA cards come first, then other cards, then the
//!   graphics of a processor. HWiNFO's are numbered in the same order.
//!
//! All unsafe code is in `native` and `pdh`. The code that interprets the answers is compiled
//! everywhere, so its tests need neither Windows nor a device.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::{
    model::{Sample, SensorTrack},
    system_info::gpus::Gpu,
};
use anyhow::{Context, Result};
use health::{Cause, Device, Health};
use std::{
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[forbid(unsafe_code)]
mod adapters;
#[forbid(unsafe_code)]
mod gpu;
#[forbid(unsafe_code)]
mod health;
#[cfg(windows)]
pub(crate) mod native;
#[cfg(windows)]
mod pdh;
#[forbid(unsafe_code)]
mod system;
#[cfg(test)]
mod tests;

/// Reading more often tells nothing new: NVML averages the power of current cards over a second and
/// the load over a sixth of a second or more. It could also disturb the game that is recorded.
/// "Using power monitoring in GPU monitor tools causes micro stutter" was an open issue of NVIDIA's
/// driver 399.24.
const MIN_INTERVAL: Duration = Duration::from_millis(250);
const MAX_INTERVAL: Duration = Duration::from_secs(5);

/// Microsoft asks for at least a second between two collections of a performance counter.
const COUNTER_PERIOD: Duration = Duration::from_secs(1);

/// The average that a counter tells between two reads does not count if that time was longer than
/// this many periods. The PC may have slept in it, and one value would stand for a lot of time.
const MAX_PERIODS: f64 = 3.0;

/// The longest read whose values count, and so the most by which the time of a sample can be off.
/// For an average that holds for the reads at both of its ends.
const MAX_READ_S: f64 = 0.5;

/// A source without a new sample for this many periods hangs, and its last one is out of date. A
/// busy PC can delay a thread, so it is given a second at least.
const STALE_PERIODS: u32 = 3;
const MIN_STALE: Duration = Duration::from_secs(1);

/// The user hears about a source that tells nothing for that many periods, but not before this time
/// has passed: opening a driver takes far longer than a read, and shorter gaps show in the tracks.
const MIN_OUTAGE: Duration = Duration::from_secs(3);

/// How long the end of a recording waits for all threads together.
const SHUTDOWN_LIMIT: Duration = Duration::from_millis(500);

/// The most samples of a track, 6 MB. That is 18 hours at the shortest interval. A recording that
/// goes on for longer loses its oldest quarter, and its warnings say so.
const MAX_SAMPLES: usize = 1 << 18;

/// CapFrameX counts the bytes of its kind "Data" like Windows: a GB has 2^30.
const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// A running recording. Dropping it ends it too, without its readings.
pub struct Recorder {
    origin: Instant,
    workers: Vec<Worker>,
    monitor_only: bool,
    /// How many GPUs have a number, whichever source reads them.
    gpus: Arc<AtomicUsize>,
}

/// The thread of a source and what it has read.
struct Worker {
    /// What the warnings call its sensors.
    name: &'static str,
    log: Arc<Log>,
    thread: JoinHandle<()>,
}

impl Recorder {
    /// Starts to read all sensors once per `interval`, which is kept between 250 ms and 5 s. The
    /// performance counters of Windows are read once per second at most: the load of the CPU, and
    /// the GPUs that NVML does not read.
    ///
    /// Returns at once, because the sources open on their threads. The call is second 0 of all
    /// times, which come from QueryPerformanceCounter like those of the frames. It only fails if
    /// Windows cannot start a thread.
    pub fn start(interval: Duration) -> Result<Self> {
        Self::start_at(Instant::now(), interval, false)
    }

    #[cfg(windows)]
    pub(crate) fn start_at(
        origin: Instant,
        interval: Duration,
        monitor_only: bool,
    ) -> Result<Self> {
        let mut recorder = Self::new();
        recorder.origin = origin;
        recorder.monitor_only = monitor_only;
        let interval = interval.clamp(MIN_INTERVAL, MAX_INTERVAL);
        recorder.add("CPU", interval.max(COUNTER_PERIOD), |log| {
            let idle = pdh::IdleCounter::open().ok_or(Cause::NoCounters)?;
            Ok(system::Cpu::new(log, idle))
        })?;
        recorder.add("RAM", interval, |log| {
            Ok(system::Memory::new(log, native::physical_memory))
        })?;
        recorder.add_gpus(
            interval,
            native::Session::open,
            pdh::GpuCounters::open,
            crate::system_info::gpus::list,
        )?;
        Ok(recorder)
    }

    /// Always fails, because the sensors are only read on Windows.
    #[cfg(not(windows))]
    pub(crate) fn start_at(
        _origin: Instant,
        _interval: Duration,
        _monitor_only: bool,
    ) -> Result<Self> {
        anyhow::bail!("Hardware sensors are only read on Windows")
    }

    /// The last sample of every sensor that has answered so far. It has no value if the last read
    /// had none or if there has not been one for a while. The time of an average is before that of
    /// its read, so the age of a sample does not tell whether it is out of date.
    pub fn latest(&self) -> Vec<SensorTrack> {
        let logs = self.workers.iter().map(|worker| &worker.log);
        logs.flat_map(|log| log.latest()).collect()
    }

    /// Whether every source has been read twice or has ended. A load can be the average between two
    /// reads, so until then [`Self::latest`] may lack one that this PC does have.
    pub(crate) fn is_settled(&self) -> bool {
        let is_settled = |worker: &Worker| {
            worker.log.reads.load(Ordering::Acquire) >= 2 || worker.thread.is_finished()
        };
        self.workers.iter().all(is_settled)
    }

    /// Why readings are missing at this moment, in whole sentences. There is none as long as every
    /// source answers, and none about a source that answers again.
    ///
    /// This works like the warnings at the end: a source has a few seconds before it counts as
    /// silent, and one that is gone for good is reported at once. Asking changes nothing, neither
    /// the readings nor those warnings, and it waits for no driver. The sentences stay the same for
    /// as long as the trouble does, so they can be asked for whenever something is drawn.
    #[cfg(feature = "desktop")]
    pub(crate) fn status(&self) -> Vec<String> {
        let status = |worker: &Worker| worker.log.status(worker.name);
        self.workers.iter().flat_map(status).collect()
    }

    /// Ends the recording and returns everything that was read until this call.
    ///
    /// Waits for the threads, but at most half a second. A thread that hangs in a driver then ends
    /// by itself as soon as the driver answers.
    pub fn finish(self) -> Vec<SensorTrack> {
        let (tracks, _) = self.finish_with_warnings();
        tracks
    }

    /// The same as [`Self::finish`], with what the user should know about the readings: why those
    /// of a source are missing or have ended, for how long it told nothing, and whether the
    /// recording was too long for its tracks. Every warning is one or a few whole sentences, and
    /// there is none if everything worked.
    ///
    /// Nothing is said about a single sensor that this PC does not have, or about a recording that
    /// was over before anybody can tell a slow source from one that hangs.
    pub(crate) fn finish_with_warnings(mut self) -> (Vec<SensorTrack>, Vec<String>) {
        let end_s = self.origin.elapsed().as_secs_f64();
        let workers = std::mem::take(&mut self.workers);
        // Before the threads are told to end. What they read from now on is not in it.
        let taken: Vec<_> = workers.iter().map(|worker| worker.log.take()).collect();
        stop(&workers);

        let sources = workers.iter().zip(&taken);
        let mut warnings: Vec<String> = sources
            .flat_map(|(worker, tracks)| worker.warnings(end_s, !tracks.is_empty()))
            .collect();
        // All sources that were read often enough have lost samples, but one warning will do.
        let kept_s = workers.iter().filter_map(|worker| worker.log.kept_s());
        warnings.extend(kept_s.reduce(f64::max).map(health::too_long));
        (taken.into_iter().flatten().collect(), warnings)
    }

    fn new() -> Self {
        Self {
            origin: Instant::now(),
            workers: Vec::new(),
            monitor_only: false,
            gpus: Arc::default(),
        }
    }

    /// Starts the threads of the GPUs: one for those that [`open_gpus`] finds, and one for the
    /// others.
    fn add_gpus<N, C>(
        &mut self,
        interval: Duration,
        nvml: impl FnMut() -> Result<N, gpu::Refusal> + Send + 'static,
        windows: impl Fn() -> Option<C> + Clone + Send + 'static,
        list: impl Fn() -> Vec<Gpu> + Send + 'static,
    ) -> Result<()>
    where
        N: gpu::Nvml + 'static,
        C: adapters::Counters + 'static,
    {
        let (answers, nvml_answers) = mpsc::channel();
        let stand_in = windows.clone();
        self.add("GPU", interval, move |log| {
            let gpus = open_gpus(log, nvml, stand_in)?;
            if log.state().health.refusal.is_none() {
                // It does not matter whether anybody still waits for this.
                let _ = answers.send(());
            }
            Ok(gpus)
        })?;
        let period = interval.max(COUNTER_PERIOD);
        self.add_optional("Other GPU", period, move |log| {
            open_others(log, &nvml_answers, list, windows)
        })
    }

    /// Starts the thread of a source. If this PC does not have it, `open` returns the cause and the
    /// thread ends.
    fn add<S: Source + 'static>(
        &mut self,
        name: &'static str,
        period: Duration,
        open: impl FnOnce(&Log) -> Result<S, Cause> + Send + 'static,
    ) -> Result<()> {
        let log = Log::new(self.origin, period);
        self.spawn(name, log, |log| open(log).map(Some))
    }

    /// The same for a source that a PC may well lack. `open` returns None then, and the user does not
    /// hear about it. Nobody misses its readings before `open` or a read has asked for them.
    fn add_optional<S: Source + 'static>(
        &mut self,
        name: &'static str,
        period: Duration,
        open: impl FnOnce(&Log) -> Result<Option<S>, Cause> + Send + 'static,
    ) -> Result<()> {
        let log = Log::new(self.origin, period);
        log.state().health = Health::quiet();
        self.spawn(name, log, open)
    }

    fn spawn<S: Source + 'static>(
        &mut self,
        name: &'static str,
        mut log: Log,
        open: impl FnOnce(&Log) -> Result<Option<S>, Cause> + Send + 'static,
    ) -> Result<()> {
        log.monitor_only = self.monitor_only;
        log.gpus = Arc::clone(&self.gpus);
        let log = Arc::new(log);
        let shared = Arc::clone(&log);
        let thread = thread::Builder::new()
            .name(format!("sensors-{}", name.to_ascii_lowercase()))
            .spawn(move || {
                let read = || match open(&shared) {
                    Ok(Some(mut source)) => shared.fill(&mut source),
                    Ok(None) => {}
                    Err(cause) => shared.end(cause),
                };
                // Nobody joins this thread to hear about a panic, because that could take for ever:
                // a thread is only gone after Windows has told all libraries, and that waits for
                // the thread of another source while it hangs in the loading of one. What the panic
                // says is not for a record, because it can have the path of a file in it.
                if catch_unwind(AssertUnwindSafe(read)).is_err() {
                    shared.end(Cause::Crashed);
                }
            })
            .context("Could not start a thread for the sensors")?;
        self.workers.push(Worker { name, log, thread });
        Ok(())
    }
}

impl Worker {
    /// What the user should know about a source after a recording that ended at `end_s`, when its
    /// thread was told to end and has had time for it.
    fn warnings(&self, end_s: f64, has_readings: bool) -> Vec<String> {
        let is_waiting = !self.thread.is_finished();
        let patience_s = self.log.patience_s();
        let mut state = self.log.state();
        state.health.finish(end_s, patience_s, is_waiting);
        let mut warnings = state.health.warnings(self.name, has_readings);
        let devices = state.devices.iter_mut();
        warnings.extend(devices.flat_map(|device| device.warnings(end_s, patience_s)));
        warnings
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        stop(&self.workers);
    }
}

/// Tells the threads to end and waits until they have closed their sources, up to the limit.
fn stop(workers: &[Worker]) {
    for worker in workers {
        worker.log.stop.store(true, Ordering::Relaxed);
        // Whoever wakes up from this sees the flag.
        worker.thread.thread().unpark();
    }
    let deadline = Instant::now() + SHUTDOWN_LIMIT;
    while workers.iter().any(|worker| !worker.thread.is_finished()) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(1));
    }
}

/// Something that is read at regular intervals. It lives on one thread.
trait Source {
    fn poll(&mut self, log: &Log);
}

impl Source for Box<dyn Source> {
    fn poll(&mut self, log: &Log) {
        (**self).poll(log);
    }
}

/// Opens the source of the GPUs: NVML or, if no card answers it, the counters that Windows has for
/// the GPUs of any make. Fails if this PC has neither. [`open_others`] opens what NVML leaves out.
///
/// The choice is made once and holds for the whole recording, even if that source stops answering
/// or the other one could answer later. Otherwise a card would show up twice, and its load would
/// change its meaning in the middle of a recording.
fn open_gpus<N, C>(
    log: &Log,
    nvml: impl FnMut() -> Result<N, gpu::Refusal> + 'static,
    windows: impl FnOnce() -> Option<C>,
) -> Result<Box<dyn Source>, Cause>
where
    N: gpu::Nvml + 'static,
    C: adapters::Counters + 'static,
{
    match gpu::Gpus::open(log, nvml) {
        Ok(cards) => return Ok(Box::new(cards)),
        Err(refusal) => log.state().health.refusal = Some(refusal),
    }
    // A card that NVML only lists is numbered again, like all others.
    log.gpus.store(0, Ordering::Relaxed);
    let counters = windows().ok_or(Cause::NoCounters)?;
    log.slow_down(COUNTER_PERIOD);
    Ok(Box::new(adapters::Adapters::new(counters)))
}

/// Opens the counters that Windows has for the GPUs beside those of NVIDIA. None if this PC has no
/// other one, or if no card answers NVML. Then these counters are open already, for all GPUs.
///
/// Somebody sends to `nvml` as soon as a card has answered it, and drops the other end if none does.
fn open_others<C: adapters::Counters>(
    log: &Log,
    nvml: &Receiver<()>,
    list: impl FnOnce() -> Vec<Gpu>,
    windows: impl FnOnce() -> Option<C>,
) -> Result<Option<adapters::Adapters<C>>, Cause> {
    if nvml.recv().is_err() || log.stopping() || list().iter().all(Gpu::is_nvidia) {
        return Ok(None);
    }
    log.begin_read();
    let counters = windows().ok_or(Cause::NoCounters)?;
    Ok(Some(adapters::Adapters::beside_nvml(counters)))
}

/// Whether the values of a read count, which nobody can place in time if it took too long.
fn is_in_time(began_s: f64, ended_s: f64) -> bool {
    ended_s - began_s <= MAX_READ_S
}

/// What one source has read so far.
struct Log {
    /// Second 0.
    origin: Instant,
    /// See [`Log::period`].
    period_ns: AtomicU64,
    monitor_only: bool,
    /// See [`Log::next_gpu`].
    gpus: Arc<AtomicUsize>,
    stop: AtomicBool,
    state: Mutex<State>,
    /// How often the source has been read.
    reads: AtomicU64,
}

struct State {
    /// Those of a source in the order in which it added them, also without a sample.
    sensors: Vec<Sensor>,
    health: Health,
    /// The devices of a source that can have several, in the same order.
    devices: Vec<Device>,
}

/// A track that is still growing.
struct Sensor {
    track: SensorTrack,
    /// When the read of the last sample ended, which can be later than the time of the sample.
    read_s: f64,
}

impl Log {
    fn new(origin: Instant, period: Duration) -> Self {
        Self {
            origin,
            period_ns: AtomicU64::new(period.as_nanos() as u64),
            monitor_only: false,
            gpus: Arc::default(),
            stop: AtomicBool::new(false),
            state: Mutex::new(State {
                sensors: Vec::new(),
                health: Health::new(),
                devices: Vec::new(),
            }),
            reads: AtomicU64::new(0),
        }
    }

    /// The time from one read to the next.
    fn period(&self) -> Duration {
        Duration::from_nanos(self.period_ns.load(Ordering::Relaxed))
    }

    /// Leaves at least so much time between two reads from now on, for a source that turns out to
    /// need it only when it is opened.
    fn slow_down(&self, period: Duration) {
        let period_ns = period.as_nanos() as u64;
        self.period_ns.fetch_max(period_ns, Ordering::Relaxed);
    }

    /// Whether a counter that was read so many seconds ago still tells a useful average. After a
    /// while in which the PC slept or no read succeeded it does not.
    fn is_current(&self, passed_s: f64) -> bool {
        passed_s <= MAX_PERIODS * self.period().as_secs_f64()
    }

    /// For how long a source may tell nothing until that is an outage.
    fn patience_s(&self) -> f64 {
        let patience = (self.period() * STALE_PERIODS).max(MIN_OUTAGE);
        patience.as_secs_f64()
    }

    fn now(&self) -> f64 {
        self.origin.elapsed().as_secs_f64()
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Never held during a read, so nobody waits here for a driver.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads a source until the recording ends.
    fn fill(&self, source: &mut impl Source) {
        let mut due = Instant::now();
        while !self.stopping() {
            source.poll(self);
            self.reads.fetch_add(1, Ordering::Release);
            let period = self.period();
            // Missed reads are not made up for, and a slow driver has some rest between two reads.
            due = (due + period).max(Instant::now() + period / 2);
            self.wait_until(due);
        }
    }

    /// Waits, but not beyond the end of the recording.
    fn wait_until(&self, due: Instant) {
        while !self.stopping() {
            let left = due.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            thread::park_timeout(left);
        }
    }

    /// Adds sensors and returns the place of the first one.
    fn add(&self, sensors: impl IntoIterator<Item = SensorTrack>) -> usize {
        let mut state = self.state();
        let first = state.sensors.len();
        let sensors = sensors.into_iter();
        let sensors = sensors.map(|track| Sensor { track, read_s: 0.0 });
        state.sensors.extend(sensors);
        first
    }

    /// Adds a device of the source and returns its place. `name` is what the warnings call it.
    fn add_device(&self, name: String) -> usize {
        let mut state = self.state();
        state.devices.push(Device::new(name));
        state.devices.len() - 1
    }

    /// The number of the next GPU. All sources of a recording share the numbers.
    fn next_gpu(&self) -> usize {
        self.gpus.fetch_add(1, Ordering::Relaxed)
    }

    /// Returns the time at which a read begins. From then on the source has to answer.
    fn begin_read(&self) -> f64 {
        let now_s = self.now();
        self.state().health.ask(now_s);
        now_s
    }

    /// Reads sensors that belong together, from the place `first` on, and logs their values with
    /// the time at which the read ended. Returns whether any of the sensors answered.
    fn record<const N: usize>(
        &self,
        first: usize,
        read: impl FnOnce() -> [Option<f64>; N],
    ) -> bool {
        let began_s = self.begin_read();
        let values = read();
        self.write(first, began_s..self.now(), None, values);
        values.iter().any(Option::is_some)
    }

    /// Logs the values of sensors that belong together, from the place `first` on.
    ///
    /// They are about the moment in which their read ended. With `since_s` they are averages over
    /// the time from then until that moment instead, and get the middle of it: whoever interprets a
    /// track lets a reading hold for the time around it, half-way to the ones beside it.
    ///
    /// `since_s` is when the last read ended that succeeded. A gap for a failed read is therefore
    /// before the value of the next one, although that is about the time of both, and the times of
    /// a track always go up.
    fn write<const N: usize>(
        &self,
        first: usize,
        read: Range<f64>,
        since_s: Option<f64>,
        values: [Option<f64>; N],
    ) {
        let in_time = is_in_time(read.start, read.end);
        let values = values.map(|value| value.filter(|value| in_time && value.is_finite()));
        let time_s = since_s.map_or(read.end, |since_s| since_s.midpoint(read.end));
        let patience_s = self.patience_s();

        let mut state = self.state();
        let State {
            sensors, health, ..
        } = &mut *state;
        if values.iter().any(Option::is_some) {
            health.answer(since_s.unwrap_or(read.end), patience_s);
        } else {
            health.blame(if in_time { Cause::Failed } else { Cause::Late });
        }
        // The answer to a read that outlasts the recording finds no sensors any more.
        for (sensor, value) in sensors.iter_mut().skip(first).zip(values) {
            let samples = &mut sensor.track.samples;
            if value.is_none() && samples.is_empty() {
                continue;
            }
            if self.monitor_only {
                // Keep a failed read as a gap instead of reusing the last good value.
                samples.clear();
            } else if samples.len() >= MAX_SAMPLES {
                samples.drain(..MAX_SAMPLES / 4);
                health.kept_s = Some(samples[0].time_s);
            }
            samples.push(Sample { time_s, value });
            sensor.read_s = read.end;
        }
    }

    /// Tells more about why the last answer had no values. It means nothing if it had some.
    fn blame(&self, cause: Cause) {
        self.state().health.blame(cause);
    }

    /// The last answer had no values, and nobody has to miss them.
    fn excuse(&self) {
        self.state().health.excuse();
    }

    /// Notes which devices told nothing in a read that began at `asked_s`, although others did. Each
    /// comes with its place and the cause of its silence, None if it has answered.
    fn hear(&self, asked_s: f64, devices: impl IntoIterator<Item = (usize, Option<Cause>)>) {
        let patience_s = self.patience_s();
        let mut state = self.state();
        for (place, silence) in devices {
            state.devices[place].hear(asked_s, silence, patience_s);
        }
    }

    /// Nothing more is read from the source.
    fn end(&self, cause: Cause) {
        self.state().health.end(cause);
    }

    fn latest(&self) -> Vec<SensorTrack> {
        let state = self.state();
        let now_s = self.now();
        let stale_s = (self.period() * STALE_PERIODS).max(MIN_STALE).as_secs_f64();
        let latest = |sensor: &Sensor| {
            let known = &sensor.track;
            let last = *known.samples.last()?;
            let sample = if now_s - sensor.read_s <= stale_s {
                last
            } else {
                Sample {
                    time_s: now_s,
                    value: None,
                }
            };
            Some(SensorTrack {
                samples: vec![sample],
                ..track(&known.key, &known.name, &known.kind, &known.unit)
            })
        };
        state.sensors.iter().filter_map(latest).collect()
    }

    /// What is wrong with the source at this moment. `name` is what the warnings call its sensors.
    #[cfg(feature = "desktop")]
    fn status(&self, name: &str) -> Vec<String> {
        let state = self.state();
        let mut sensors = state.sensors.iter();
        let has_readings = sensors.any(|sensor| !sensor.track.samples.is_empty());
        let (now_s, patience_s) = (self.now(), self.patience_s());
        let mut status = state.health.status(name, has_readings, now_s, patience_s);
        let devices = state.devices.iter();
        status.extend(devices.flat_map(|device| device.status(now_s, patience_s)));
        status
    }

    /// Hands over all readings. Whatever is read later is lost.
    fn take(&self) -> Vec<SensorTrack> {
        let sensors = std::mem::take(&mut self.state().sensors);
        let tracks = sensors.into_iter().map(|sensor| sensor.track);
        tracks.filter(|track| !track.samples.is_empty()).collect()
    }

    /// From when on the tracks are complete, if they have lost older samples.
    fn kept_s(&self) -> Option<f64> {
        self.state().health.kept_s
    }
}

/// A sensor that has not been read yet.
fn track(
    key: impl Into<String>,
    name: impl Into<String>,
    kind: impl Into<String>,
    unit: impl Into<String>,
) -> SensorTrack {
    SensorTrack {
        key: key.into(),
        name: name.into(),
        kind: kind.into(),
        unit: unit.into(),
        samples: Vec::new(),
    }
}

/// What the names of the sensors of a GPU begin with. The first one is named like the only one of
/// most PCs, the others have their number, as in imported records.
fn gpu_name(number: usize) -> String {
    match number {
        0 => "GPU".to_owned(),
        _ => format!("GPU{number}"),
    }
}

/// What the warnings call a single GPU. "GPU" stands for all of them there.
fn device_name(number: usize) -> String {
    match number {
        0 => "First GPU".to_owned(),
        _ => gpu_name(number),
    }
}
