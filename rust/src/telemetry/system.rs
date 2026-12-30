//! The load of the CPU, and the memory in use beside all of it.

use super::{Cause, GB, Log, Source, is_in_time, track};
use std::mem;

/// A counter of the time in which the processors had nothing to do.
pub(super) trait IdleTime {
    /// Reads the counter. False if it cannot be read.
    fn collect(&mut self) -> bool;

    /// The part of the time between the last two collections that was idle, in percent.
    fn percent(&self) -> Option<f64>;
}

/// The load of all processors together: the part of the time in which they were not idle. It is the
/// average since the collection before.
///
/// `GetSystemTimes` is not used for it. Since Windows 11 22H2 its idle time can be far too long, so
/// that a full load reads a few percent (PresentMon pull request 167), and its other times are late
/// for a sleeping processor. With more than 64 processors it only knows a part of them.
pub(super) struct Cpu<C> {
    counter: C,
    track: usize,
    /// When the counter was collected last, which is where the time of the next load begins. A
    /// collection that failed does not count. None if nobody knows.
    collected_s: Option<f64>,
    /// Whether the counter has ever moved. None until two collections can be compared.
    moved: Option<bool>,
}

impl<C: IdleTime> Cpu<C> {
    pub fn new(log: &Log, counter: C) -> Self {
        Self {
            counter,
            track: log.add([track("/cpu/0/load/0", "CPU Total", "Load", "%")]),
            collected_s: None,
            moved: None,
        }
    }

    /// Collects the counter and returns the load since the last time.
    fn busy_percent(&mut self, log: &Log) -> Option<f64> {
        let began_s = log.now();
        if !self.counter.collect() {
            return None;
        }
        let now_s = log.now();
        // Nobody knows when a slow collection was made, so no load can begin with it.
        let known_s = is_in_time(began_s, now_s).then_some(now_s);
        let passed_s = now_s - mem::replace(&mut self.collected_s, known_s)?;
        let idle = self.counter.percent()?;

        // Two other idle counters of Windows were reported to stand still. As long as this one has
        // not moved, nobody can tell that from a full load.
        let has_moved = self.moved == Some(true) || idle > 0.0;
        self.moved = Some(has_moved);
        // The time in which the PC slept passes for the counter, but not as idle time.
        let is_known = has_moved && log.is_current(passed_s);
        is_known.then_some((100.0 - idle).clamp(0.0, 100.0))
    }
}

impl<C: IdleTime> Source for Cpu<C> {
    fn poll(&mut self, log: &Log) {
        let since_s = self.collected_s;
        let began_s = log.begin_read();
        let busy = self.busy_percent(log);
        if since_s.is_none() && self.collected_s.is_some() {
            // The first collection only is where the time of the second one begins.
            return;
        }
        log.write(self.track, began_s..log.now(), since_s, [busy]);
        if self.moved == Some(false) {
            log.blame(Cause::StandsStill);
        }
    }
}

/// Bytes of physical memory, both from one answer.
pub(super) struct PhysicalMemory {
    /// All that Windows can use. That is a bit less than what is installed.
    pub total: u64,
    pub available: u64,
}

/// The physical memory that is not available, in GB and as a part of all of it, and all of it.
pub(super) struct Memory<F> {
    read: F,
    tracks: usize,
}

impl<F: FnMut() -> Option<PhysicalMemory>> Memory<F> {
    pub fn new(log: &Log, read: F) -> Self {
        let tracks = log.add([
            track("/ram/data/0", "RAM Used", "Data", "GB"),
            track("/ram/load/0", "RAM Usage", "Load", "%"),
            track("/ram/data/1", "RAM Total", "Data", "GB"),
        ]);
        Self { read, tracks }
    }
}

impl<F: FnMut() -> Option<PhysicalMemory>> Source for Memory<F> {
    fn poll(&mut self, log: &Log) {
        log.record(self.tracks, || {
            // Two numbers that do not fit together tell nothing, not even how much there is.
            let bytes = (self.read)().and_then(|memory| {
                let used = memory.total.checked_sub(memory.available)?;
                (memory.total > 0).then_some((used as f64, memory.total as f64))
            });
            [
                bytes.map(|(used, _)| used / GB),
                bytes.map(|(used, total)| 100.0 * used / total),
                bytes.map(|(_, total)| total / GB),
            ]
        });
    }
}
