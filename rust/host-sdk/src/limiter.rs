//! The frame limiters behind the handles of `rustcapx_host_pacer`.

use crate::HANDLES;
use crate::abi::PaceSample;
use crate::status::{Failure, Outcome};
use rustcapx::pacer::{Pacer, Policy};
use std::fmt::Display;
use std::time::{Duration, Instant};

/// `RUSTCAPX_HOST_POLICY_CADENCE`, `RUSTCAPX_HOST_POLICY_STRICT` and `RUSTCAPX_HOST_POLICY_BALANCED`.
pub(crate) const CADENCE: u32 = 0;
pub(crate) const STRICT: u32 = 1;
pub(crate) const BALANCED: u32 = 2;

/// Holds frames back. The tests put in one that never sleeps.
pub(crate) trait Limiter: Send {
    fn wait(&mut self) -> PaceSample;
    fn reset(&mut self);
    fn set_rate(&mut self, frames_per_second: f64) -> Outcome;
    fn set_policy(&mut self, policy: Policy);
}

impl Limiter for Pacer {
    fn wait(&mut self) -> PaceSample {
        let sample = Pacer::wait(self);
        PaceSample {
            wait_ms: sample.wait_ms,
            interval_ms: sample.interval_ms,
            late_ms: sample.late_ms,
            skipped_slots: sample.skipped_slots,
            ..PaceSample::EMPTY
        }
    }

    fn reset(&mut self) {
        Pacer::reset(self);
    }

    fn set_rate(&mut self, frames_per_second: f64) -> Outcome {
        Pacer::set_rate(self, frames_per_second).map_err(refused_rate)
    }

    fn set_policy(&mut self, policy: Policy) {
        Pacer::set_policy(self, policy);
    }
}

/// The pacer itself refuses a rate outside `RUSTCAPX_HOST_MIN_FPS` and `RUSTCAPX_HOST_MAX_FPS`.
/// Programs like to pass 0 for no limit, so the reason names the function that does this.
fn refused_rate(reason: impl Display) -> Failure {
    Failure::invalid_argument(format!(
        "{reason:#}. To run without a limit, call rustcapx_host_pacer_set_enabled"
    ))
}

/// What a handle leads to: a limiter that the program can turn off.
struct Gate {
    limiter: Box<dyn Limiter>,
    is_enabled: bool,
    /// When the last frame passed while the limiter was off. `None` before the first one.
    last_pass: Option<Instant>,
}

impl Gate {
    fn new(limiter: impl Limiter + 'static) -> Self {
        Self {
            limiter: Box::new(limiter),
            is_enabled: true,
            last_pass: None,
        }
    }

    fn wait(&mut self) -> PaceSample {
        if self.is_enabled {
            self.limiter.wait()
        } else {
            self.pass(Instant::now())
        }
    }

    /// Takes the place of a wait while the limiter is off. It measures and never sleeps.
    fn pass(&mut self, now: Instant) -> PaceSample {
        let last = self.last_pass.replace(now);
        let interval = last.map_or(Duration::ZERO, |last| now.duration_since(last));
        PaceSample {
            interval_ms: interval.as_nanos() as f64 / 1e6,
            ..PaceSample::EMPTY
        }
    }

    /// Makes the next wait a first one, whether the limiter is on or off.
    fn reset(&mut self) {
        self.limiter.reset();
        self.last_pass = None;
    }

    /// A change starts over, so no slot and no interval reaches from one mode into the other. The
    /// mode that is already set changes nothing: a program may pass it in every frame.
    fn set_enabled(&mut self, is_enabled: bool) {
        if self.is_enabled != is_enabled {
            self.is_enabled = is_enabled;
            self.reset();
        }
    }
}

pub(crate) fn create(frames_per_second: f64) -> Outcome<usize> {
    insert(Pacer::new(frames_per_second).map_err(refused_rate)?)
}

pub(crate) fn insert(limiter: impl Limiter + 'static) -> Outcome<usize> {
    HANDLES.insert(Gate::new(limiter))
}

pub(crate) fn wait(handle: usize) -> Outcome<PaceSample> {
    HANDLES.with(handle, |gate: &mut Gate| Ok(gate.wait()))
}

pub(crate) fn reset(handle: usize) -> Outcome {
    HANDLES.with(handle, |gate: &mut Gate| {
        gate.reset();
        Ok(())
    })
}

pub(crate) fn set_enabled(handle: usize, enabled: u32) -> Outcome {
    let is_enabled = match enabled {
        0 => false,
        1 => true,
        _ => {
            let reason = format!("enabled is {enabled}. Choose 0 or 1");
            return Err(Failure::invalid_argument(reason));
        }
    };
    HANDLES.with(handle, |gate: &mut Gate| {
        gate.set_enabled(is_enabled);
        Ok(())
    })
}

pub(crate) fn set_rate(handle: usize, frames_per_second: f64) -> Outcome {
    HANDLES.with(handle, |gate: &mut Gate| {
        gate.limiter.set_rate(frames_per_second)
    })
}

pub(crate) fn set_policy(handle: usize, policy: u32) -> Outcome {
    let policy = match policy {
        CADENCE => Policy::Cadence,
        STRICT => Policy::Strict,
        BALANCED => Policy::Balanced,
        _ => {
            let reason = format!("There is no policy {policy}. Choose 0 to {BALANCED}");
            return Err(Failure::invalid_argument(reason));
        }
    };
    HANDLES.with(handle, |gate: &mut Gate| {
        gate.limiter.set_policy(policy);
        Ok(())
    })
}

pub(crate) fn destroy(handle: usize) -> Outcome {
    HANDLES.remove::<Gate>(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The intervals of frames that pass at these times, in microseconds after the start.
    fn intervals<const N: usize>(gate: &mut Gate, start: Instant, times: [u64; N]) -> [f64; N] {
        times.map(|us| {
            let now = start + Duration::from_micros(us);
            gate.pass(now).interval_ms
        })
    }

    #[test]
    fn without_the_limit_an_interval_lasts_from_one_wait_to_the_next() {
        let start = Instant::now();
        let mut gate = Gate::new(Pacer::new(60.0).unwrap());
        gate.set_enabled(false);
        let measured = intervals(&mut gate, start, [0, 4250, 4250, 21_000]);
        assert_eq!(measured, [0.0, 4.25, 0.0, 16.75]);

        // The same mode again keeps the last wait. A reset and a change forget it.
        gate.set_enabled(false);
        assert_eq!(intervals(&mut gate, start, [22_000]), [1.0]);
        gate.reset();
        assert_eq!(intervals(&mut gate, start, [30_000, 31_500]), [0.0, 1.5]);
        gate.set_enabled(true);
        gate.set_enabled(false);
        assert_eq!(intervals(&mut gate, start, [40_000, 42_000]), [0.0, 2.0]);
    }
}
