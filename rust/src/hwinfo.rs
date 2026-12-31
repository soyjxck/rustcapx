//! Optional readings from HWiNFO shared memory. Keys start with `/cpu-hwinfo/<socket>/`,
//! `/gpu-hwinfo/<index>/` (an `i` prefix identifies integrated graphics), or `/ram-hwinfo/`.
//! Device indices belong to this provider alone. Each key ends in the kind and quantity.
//!
//! HWiNFO shares its readings with other programs while "Shared Memory Support" is on in its
//! settings. Its user has to switch that on, and the free version switches it off after 12 hours.
//! This module takes what is shared and nothing else:
//!
//! - **Opt-in.** [`Client`] and [`Recorder`] are for users who asked for HWiNFO in this program as
//!   well. Nothing is opened before the first sample. HWiNFO is never started, its settings are
//!   left alone, and once it stops sharing, a sample only says so.
//! - **Read-only.** A sample opens the memory with the right to read it, copies it and closes it.
//!   It holds HWiNFO's mutex during the copy, but only if that is free, and never waits for it. A
//!   [`Recorder`] looks again a few times instead. Nothing stays open between two samples, because
//!   that would keep the memory alive after HWiNFO has ended.
//! - **Checked.** The bytes come from another program, so `layout` checks every count, size and
//!   offset before it follows one. Without the mutex HWiNFO could write during the copy, so the
//!   copy is compared with the memory again.
//! - **Names.** `catalog` lists the readings that are taken, by their English labels, and the keys,
//!   names, kinds and units of the tracks. No text of HWiNFO gets into a record. One can hold the
//!   serial number of a drive or whatever a user typed.
//! - **CPU cores.** Core and thread numbers start at one in tracks. For example, the HWiNFO
//!   reading `P-core 0 T1 Effective Clock` becomes `CPU Core #1 P Thread #2 Effective Clock`
//!   with key `/cpu-hwinfo/0/clock/core-1-p-thread-2-effective-clock`. Only a reported core
//!   type is included. Individual readings never supply a missing package measurement.
//! - **GPU memory.** Occupancy, controller load and bus activity are independent percentages.
//!   Dedicated, shared and dynamic allocations have separate tracks. A memory or SoC power
//!   reading describes that component alone and cannot supply whole-card energy efficiency.
//! - **Units.** Temperature in °C (converted from °F if necessary), power in W, clocks in MHz,
//!   usage in %, fan speed in RPM and memory in binary GB (2^30 bytes). Voltage and current are
//!   in V and A, including inputs in mV and mA. A core VID is a voltage request. Effective clocks
//!   include idle time. Neither replaces an actual rail voltage or a conventional clock.
//!   Unknown units are skipped and counted in [`Diagnostics`]. Invalid samples leave gaps.
//! - **Age.** What HWiNFO leaves behind when it stops reading its sensors still looks like a
//!   reading. It counts for as long as three polls may take and is a gap from then on.
//! - **Time.** New readings have the time at which they were found. HWiNFO read its sensors up to
//!   one interval of the caller earlier. It tells when, but only in whole seconds. That is used for
//!   readings that were already there at the first sample or after an interruption: they have the
//!   time at which that second began, so they never pass for newer than they are, and they count
//!   for as much less. A [`Recorder`] shows them, but does not record what may be from before its
//!   second 0.
//!
//! All unsafe code is in `native`. The rest is compiled everywhere, so its tests need neither
//! Windows nor HWiNFO.

use crate::model::SensorTrack;
use catalog::{Catalog, Taken};
use layout::Shared;
use std::{
    error, fmt,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[forbid(unsafe_code)]
mod catalog;
#[forbid(unsafe_code)]
pub(crate) mod cores;
#[forbid(unsafe_code)]
mod layout;
#[cfg(windows)]
mod native;
#[forbid(unsafe_code)]
mod recorder;
#[cfg(test)]
mod tests;

pub use recorder::{Finished, Options, Recorder};

/// After so many polls without news the last readings are out of date.
const STALE_POLLS: u32 = 3;

/// The time between two polls if HWiNFO does not tell it. It is 2 s unless the user changed it, and
/// a slower one must not look like a standstill.
const ASSUMED_PERIOD: Duration = Duration::from_secs(5);

/// The least time until readings are out of date. HWiNFO tells the time of a poll in whole seconds,
/// and a game can keep it waiting.
const MIN_PATIENCE: Duration = Duration::from_secs(3);

/// A poll can have been so much later than HWiNFO tells, because it leaves out the fraction.
const POLL_PRECISION: Duration = Duration::from_secs(1);

/// How often a [`Recorder`] looks again at once if HWiNFO is writing. Nobody needs the mutex for
/// longer than it takes to copy a few hundred kilobytes, unless the PC is busy.
const RETRIES: usize = 4;

/// Which readings are taken.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Selection {
    /// CPU temperature, power, clock, voltage and current. [`telemetry`](crate::telemetry) reads
    /// none of them, so the two go together.
    #[default]
    Cpu,
    /// Also the load of the CPU, the GPUs and the memory. A record that has `telemetry` as well
    /// gets two tracks for some of them. Their keys differ, but their names can be the same.
    Hardware,
}

/// What a sample found.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// HWiNFO has read its sensors since the last sample. Every track has one sample, all of them
    /// at the same time. One without a value is a reading that no PC can have.
    New(Vec<SensorTrack>),
    /// It has not, or it was writing at that moment. The readings of the last [`Update::New`] still
    /// hold. To record them once more would invent a measurement.
    Unchanged,
}

/// Why there are no current readings. As text it is a sentence for the user, without its period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// This is not Windows.
    Unsupported,
    /// There is no shared memory. Either HWiNFO is not running or its user has not switched the
    /// sharing on.
    NotShared,
    /// HWiNFO has stopped sharing, because the time of its free version is over or it was told to.
    Ended,
    /// Windows does not let this user read the memory. Old versions of HWiNFO only shared with
    /// programs that run as administrator, so a newer one can help. Nothing here asks for rights.
    Denied,
    /// HWiNFO is just writing its first readings. After those, a sample is [`Update::Unchanged`]
    /// instead for as long as they hold.
    Busy,
    /// HWiNFO has not read its sensors for too long.
    Stale,
    /// The thread of a [`Recorder`] has not come back from its last look for too long. Only
    /// [`Recorder::diagnostics`] tells this and the next one.
    Late,
    /// The thread of a [`Recorder`] has failed, which is a fault of this program.
    Crashed,
    /// HWiNFO shares readings, but none that is taken.
    NothingKnown,
    /// The layout has a version that this module does not know.
    UnknownVersion(u32),
    /// The bytes cannot be from HWiNFO. The text says what is wrong with the memory.
    Damaged(&'static str),
    /// Windows refused for another reason, which has this error code.
    Failed(u32),
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("HWiNFO can only be read on Windows"),
            Self::NotShared => f.write_str(
                "HWiNFO shares no readings. Open its sensors and switch on Shared Memory Support \
                 in its settings",
            ),
            Self::Ended => f.write_str(
                "HWiNFO has stopped sharing its readings. The free version does so after 12 hours, \
                 until Shared Memory Support is switched on again",
            ),
            Self::Denied => {
                f.write_str("Windows does not let this program read what HWiNFO shares")
            }
            Self::Busy => f.write_str("HWiNFO has not finished writing its first readings"),
            Self::Stale => f.write_str(
                "HWiNFO has stopped reading its sensors. Check whether its sensor window is open",
            ),
            Self::Late => f.write_str(
                "The last look at HWiNFO has not ended in time, perhaps because the PC is busy",
            ),
            Self::Crashed => {
                f.write_str("The part of this program that reads HWiNFO has failed unexpectedly")
            }
            Self::NothingKnown => {
                f.write_str("HWiNFO shares none of the readings that are recorded here")
            }
            Self::UnknownVersion(version) => write!(
                f,
                "HWiNFO shares its readings in a format that is not known here (version {version})"
            ),
            Self::Damaged(what) => write!(f, "The shared memory of HWiNFO is not usable: {what}"),
            Self::Failed(code) => {
                write!(f, "Windows could not open HWiNFO's memory (error {code})")
            }
        }
    }
}

impl error::Error for Unavailable {}

/// What a report about a problem needs. It has the same size after a minute and after a day, and
/// says nothing about the PC but numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Diagnostics {
    /// Version and revision of the layout.
    pub layout: Option<(u32, u32)>,
    /// The time from one poll of the sensors to the next, if HWiNFO tells it.
    pub period: Option<Duration>,
    /// How many sensors and readings the last copy had.
    pub sensors: usize,
    pub readings: usize,
    /// How many of the readings became tracks.
    pub taken: usize,
    /// Readings that would have, were their unit known.
    pub unknown_units: usize,
    /// Readings of sensors that do not exist.
    pub orphans: usize,
    /// All samples so far, those with new readings, and how often one found HWiNFO writing, which
    /// can be more than once if it looked again.
    pub samples: u64,
    pub updates: u64,
    pub collisions: u64,
    /// Copies that were made without HWiNFO's mutex, because there was none, it was denied, or a
    /// program ended without giving it back. They were the same when they were compared with the
    /// memory again.
    pub unlocked: u64,
    /// Why the last sample had no current readings. None if it had.
    pub problem: Option<Unavailable>,
}

/// Looks at the readings of HWiNFO whenever it is asked to. It has no thread and keeps nothing
/// open. [`Recorder`] does the rest for a recording.
pub struct Client {
    reader: Reader<Open>,
}

type Open = fn() -> Result<native::View, Unavailable>;

impl Client {
    /// Only for a user who asked for HWiNFO. Nothing is opened yet.
    pub fn new(selection: Selection) -> Self {
        Self {
            reader: Reader::new(selection, native::View::open as Open),
        }
    }

    /// Copies what HWiNFO shares now. New samples get the time `time_s`, on whatever timeline the
    /// caller has. Only readings that were already there at the first sample or after an
    /// interruption get an earlier one, which can be before the caller began. No time is before
    /// that of the samples before it.
    ///
    /// This never waits, neither for HWiNFO nor for another program that reads it. Asking more
    /// often than HWiNFO reads its sensors costs little and makes the times more exact.
    pub fn sample(&mut self, time_s: f64) -> Result<Update, Unavailable> {
        self.reader.sample(time_s)
    }

    pub fn diagnostics(&self) -> Diagnostics {
        self.reader.diagnostics
    }
}

/// A client for any memory, so that tests can have one of their own.
struct Reader<F> {
    open: F,
    catalog: Catalog,
    /// The last copy.
    bytes: Vec<u8>,
    seen: Option<Seen>,
    /// The time of the last tracks.
    newest_s: f64,
    began: Instant,
    diagnostics: Diagnostics,
}

/// The last readings, which the next ones are compared with.
struct Seen {
    polled_s: i64,
    taken: Vec<Taken>,
    /// When they were found.
    found: Duration,
    /// How old they were then, if only the time that HWiNFO tells could say it. None if they were
    /// out of date already.
    age: Option<Duration>,
    /// How long they hold without news.
    patience: Duration,
    /// Whether there was a sample since then, even one that found HWiNFO writing.
    is_checked: bool,
}

/// The time of a look on a clock that nobody can set, and on the one of which HWiNFO tells the
/// time.
#[derive(Debug, Clone, Copy)]
struct Now {
    steady: Duration,
    unix_s: f64,
}

impl<F> Reader<F> {
    fn new(selection: Selection, open: F) -> Self {
        Self {
            open,
            catalog: Catalog::new(selection),
            bytes: Vec::new(),
            seen: None,
            newest_s: f64::NEG_INFINITY,
            began: Instant::now(),
            diagnostics: Diagnostics::default(),
        }
    }
}

impl<V: Shared, F: FnMut() -> Result<V, Unavailable>> Reader<F> {
    /// Looks once and never waits.
    fn sample(&mut self, time_s: f64) -> Result<Update, Unavailable> {
        self.sample_at(Now::since(self.began), time_s)
    }

    fn sample_at(&mut self, now: Now, time_s: f64) -> Result<Update, Unavailable> {
        let result = self.look(now, time_s);
        self.settle(now, result)
    }

    /// The same for a thread that has the time to look again while HWiNFO is writing, which it does
    /// [`RETRIES`] times at most.
    ///
    /// `clock` tells the time of every look. `pause` waits before the next one and tells whether
    /// anyone still wants it. The result comes with the time of the last look.
    fn sample_with_retries(
        &mut self,
        mut clock: impl FnMut() -> (Now, f64),
        mut pause: impl FnMut() -> bool,
    ) -> (f64, Result<Update, Unavailable>) {
        let (mut now, mut time_s) = clock();
        let mut result = self.look(now, time_s);
        for _ in 0..RETRIES {
            if result != Err(Unavailable::Busy) || !pause() {
                break;
            }
            (now, time_s) = clock();
            result = self.look(now, time_s);
        }
        (time_s, self.settle(now, result))
    }

    fn look(&mut self, now: Now, time_s: f64) -> Result<Update, Unavailable> {
        let result = self.read(now, time_s);
        let is_collision = result == Err(Unavailable::Busy);
        self.diagnostics.collisions += u64::from(is_collision);
        result
    }

    /// Makes a sample of what the last look found.
    fn settle(
        &mut self,
        now: Now,
        mut result: Result<Update, Unavailable>,
    ) -> Result<Update, Unavailable> {
        if result == Err(Unavailable::Busy)
            && let Some(seen) = &mut self.seen
        {
            // That takes HWiNFO a moment, in which the last readings still hold.
            result = seen.hold(now, false);
        }
        let counts = &mut self.diagnostics;
        counts.samples += 1;
        match result {
            Ok(Update::New(_)) => counts.updates += 1,
            // Kept, so that they do not pass for new ones the next time.
            Ok(Update::Unchanged) | Err(Unavailable::Stale) => {}
            // The next readings have nothing to do with the last ones.
            Err(_) => self.seen = None,
        }
        counts.problem = result.as_ref().err().copied();
        result
    }

    /// Copies the memory and compares the readings with the last ones.
    fn read(&mut self, now: Now, time_s: f64) -> Result<Update, Unavailable> {
        let (header, is_locked) = {
            // Closed at the end of this block, before anything is interpreted.
            let shared = (self.open)()?;
            let header = layout::copy(&shared, &mut self.bytes)?;
            (header, shared.is_locked())
        };
        let counts = &mut self.diagnostics;
        counts.unlocked += u64::from(!is_locked);
        counts.layout = Some((header.version, header.revision));
        counts.period = header.period;
        let taken = self.catalog.take(&header, &self.bytes, counts);
        if taken.is_empty() {
            return Err(Unavailable::NothingKnown);
        }

        let polled_s = header.polled_s;
        // Several polls can share a second. Then the values tell them apart.
        if let Some(seen) = &mut self.seen
            && seen.polled_s == polled_s
            && seen.taken == taken
        {
            return seen.hold(now, true);
        }

        let period = header.period.unwrap_or(ASSUMED_PERIOD);
        let patience = (period * STALE_POLLS).max(MIN_PATIENCE);
        let age = if self.seen.is_some() {
            // The last sample had another poll, so this one came after it, whatever a clock says.
            Some(Duration::ZERO)
        } else {
            now.age(polled_s, patience + POLL_PRECISION)
        };
        let tracks = age.map(|age| {
            let read_s = time_s - age.as_secs_f64();
            // After an interruption these can be the last readings once more.
            self.newest_s = read_s.max(self.newest_s).min(time_s);
            self.catalog.tracks(&taken, self.newest_s)
        });
        self.seen = Some(Seen {
            polled_s,
            taken,
            found: now.steady,
            age,
            patience,
            is_checked: false,
        });
        tracks.map(Update::New).ok_or(Unavailable::Stale)
    }
}

impl Seen {
    /// What a sample makes of the last readings. Either it found the same ones, or it was not
    /// `answered`, because HWiNFO was writing.
    fn hold(&mut self, now: Now, answered: bool) -> Result<Update, Unavailable> {
        let mut patience = self.patience;
        if !answered && !self.is_checked {
            // Whoever samples rarely has not looked for longer than they hold. To meet HWiNFO
            // writing then is no sign of a standstill. The next sample tells whether it is one.
            patience = patience.max(ASSUMED_PERIOD * STALE_POLLS);
        }
        self.is_checked = true;
        let Some(age) = self.age else {
            return Err(Unavailable::Stale);
        };
        let passed = now.steady.saturating_sub(self.found);
        // HWiNFO read them less than a second after the time that it tells.
        if passed <= patience && age + passed < patience + POLL_PRECISION {
            Ok(Update::Unchanged)
        } else {
            Err(Unavailable::Stale)
        }
    }
}

impl Now {
    /// The steady clock counts from `began`. It is read first, as is the caller's own time. If the
    /// thread is held up in between, readings seem older than they are and not newer.
    fn since(began: Instant) -> Self {
        let steady = began.elapsed();
        let unix = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            steady,
            unix_s: unix.map_or(0.0, |since| since.as_secs_f64()),
        }
    }

    /// How long ago the second `polled_s` began, in which HWiNFO read its sensors. None if that is
    /// more than `longest`, or if it is still to come, because then a clock was set.
    ///
    /// Only readings that were already there at the first look need this. HWiNFO read them up to
    /// [`POLL_PRECISION`] after that, so they are not older than this says.
    fn age(self, polled_s: i64, longest: Duration) -> Option<Duration> {
        let age_s = self.unix_s - polled_s as f64;
        // A time that was rounded up is ahead of the clock for a moment.
        let possible = -POLL_PRECISION.as_secs_f64()..=longest.as_secs_f64();
        possible
            .contains(&age_s)
            .then(|| Duration::from_secs_f64(age_s.max(0.0)))
    }
}

#[cfg(not(windows))]
mod native {
    use super::{Unavailable, layout::Shared};

    /// Never exists, because `open` always fails.
    pub(super) enum View {}

    impl View {
        pub fn open() -> Result<Self, Unavailable> {
            Err(Unavailable::Unsupported)
        }
    }

    impl Shared for View {
        fn size(&self) -> usize {
            match *self {}
        }

        fn is_locked(&self) -> bool {
            match *self {}
        }

        fn copy(&self, _length: usize, _into: &mut Vec<u8>) {
            match *self {}
        }

        fn begins_with(&self, _copy: &[u8]) -> bool {
            match *self {}
        }
    }
}
