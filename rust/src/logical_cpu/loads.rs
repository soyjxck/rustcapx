//! How busy the logical processors were between two reads of the performance counter.
//!
//! The counter has the time for which every processor was idle, and the load is the rest of the
//! time. A read that cannot be right is left out instead of being repaired:
//!
//! - A load takes two reads in a row that worked, so its time is always the one between them. After
//!   a read that failed, the next one is only where another load can begin.
//! - Other idle counters of Windows were reported to stand still, and then every processor looks
//!   busy all the time. So nothing counts until any of the idle times has moved. From then on a
//!   processor without idle time is a busy one.
//! - The time in which the PC slept passes for the counter, but not as idle time. So there is no
//!   load when two reads are too far apart.

use super::{Problem, topology::Instance};
use std::{collections::BTreeMap, mem, ops::Range};

/// The longest read whose values count, and so the most by which the time of a load can be off.
const MAX_READ_S: f64 = 0.5;

/// The most idle time that counts, in percent of the time between two reads. Windows does not look
/// at both clocks at the same moment, so it can be a bit more than all of the time. Far more is a
/// mistake, and then the processor was not simply idle.
const MAX_IDLE: f64 = 110.0;

/// The performance counter with the idle time of all logical processors.
pub(super) trait Counter {
    /// The idle time of a processor up to a read. It takes two of them to tell something.
    type Idle: Copy;

    /// Reads all processors at once and hands over every instance by its name, with None for an
    /// idle time that is not valid. Fails with the error of Windows.
    fn read(&mut self, each: impl FnMut(&str, Option<Self::Idle>)) -> Result<(), u32>;

    /// The part of the time between two reads for which a processor was idle, in percent. None if
    /// the two do not fit together.
    fn percent(&self, before: Self::Idle, now: Self::Idle) -> Option<f64>;
}

/// What the counter has for every single processor that it lists.
type Read<C> = BTreeMap<Instance, Option<<C as Counter>::Idle>>;

/// The load of every processor in the last read, in percent. None for one without a valid idle time
/// in both reads.
pub(super) type Loads = BTreeMap<Instance, Option<f64>>;

/// What a read adds to the recording.
pub(super) struct Update {
    /// The time since the read before, in seconds. The first read has none.
    pub since: Option<Range<f64>>,
    /// Empty if no processor has a load for that time.
    pub loads: Loads,
    /// Why there are none. That is also None when the read itself was fine and only lacks a good
    /// one before it.
    pub problem: Option<Problem>,
}

/// Compares every read of the counter with the one before.
pub(super) struct Meter<C: Counter> {
    counter: C,
    /// The longest time that a load can be about, in seconds.
    max_span_s: f64,
    /// When the last read was made, whatever came of it.
    read_s: Option<f64>,
    /// What it told. Empty if the next one cannot be compared with it.
    before: Read<C>,
    /// Whether any idle time has ever moved.
    has_moved: bool,
}

impl<C: Counter> Meter<C> {
    pub fn new(counter: C, max_span_s: f64) -> Self {
        Self {
            counter,
            max_span_s,
            read_s: None,
            before: Read::<C>::new(),
            has_moved: false,
        }
    }

    /// Reads the counter. `now` tells the time in seconds.
    pub fn poll(&mut self, now: impl Fn() -> f64) -> Update {
        let began_s = now();
        let mut read = Read::<C>::new();
        let answer = self.counter.read(|name, idle| {
            if let Some(instance) = Instance::from_name(name) {
                // Nobody can tell apart two that have the same name.
                let is_new = !read.contains_key(&instance);
                read.insert(instance, idle.filter(|_| is_new));
            }
        });
        let ended_s = now();
        // Windows looked at the processors somewhere in between.
        let read_s = began_s.midpoint(ended_s);
        let since = self.read_s.replace(read_s).map(|last_s| last_s..read_s);
        let before = mem::take(&mut self.before);

        let result = match answer {
            Err(code) => Err(Problem::Failed(code)),
            Ok(()) if ended_s - began_s > MAX_READ_S => Err(Problem::Late),
            Ok(()) => {
                let loads = self.compare(&before, &read, since.as_ref());
                self.before = read;
                loads
            }
        };
        let (loads, problem) = match result {
            Ok(loads) => (loads, None),
            Err(problem) => (Loads::new(), Some(problem)),
        };
        Update {
            since,
            loads,
            problem,
        }
    }

    /// The loads between two reads. There are none yet if `before` is empty.
    fn compare(
        &mut self,
        before: &Read<C>,
        read: &Read<C>,
        since: Option<&Range<f64>>,
    ) -> Result<Loads, Problem> {
        if read.values().all(Option::is_none) {
            return Err(Problem::NoValues);
        }
        let Some(since) = since.filter(|_| !before.is_empty()) else {
            return Ok(Loads::new());
        };
        if since.end - since.start > self.max_span_s {
            return Err(Problem::Paused);
        }

        let mut loads = Loads::new();
        for (&instance, &now) in read {
            let idle = before.get(&instance).copied().flatten();
            let idle = idle
                .zip(now)
                .and_then(|(before, now)| self.counter.percent(before, now))
                .filter(|percent| (0.0..=MAX_IDLE).contains(percent));
            self.has_moved |= idle > Some(0.0);
            loads.insert(instance, idle.map(|percent| (100.0 - percent).max(0.0)));
        }
        if loads.values().all(Option::is_none) {
            return Err(Problem::NoValues);
        }
        if !self.has_moved {
            return Err(Problem::StandsStill);
        }
        Ok(loads)
    }
}
