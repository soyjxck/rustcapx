//! The rate that the application asks for, and a limiter for each of its queues.

use ash::vk;
use rustcapx::pace_lab::parse_rate;
use rustcapx::pacer::{Pacer, Policy};
use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The variable that turns the limit on, for example with `60` or `60000/1001`.
const FPS_VARIABLE: &str = "RUSTCAPX_VULKAN_FPS";
const POLICY_VARIABLE: &str = "RUSTCAPX_VULKAN_POLICY";

/// Holds the calling thread back until its next present is due.
pub(crate) trait Limiter: Send {
    fn wait(&mut self);
}

impl Limiter for Pacer {
    fn wait(&mut self) {
        // The pacer's own method, which also returns how the wait went.
        Pacer::wait(self);
    }
}

/// Makes the limiter of one queue. None leaves the queue without a limit.
pub(crate) type LimiterFactory = Arc<dyn Fn() -> Option<Box<dyn Limiter>> + Send + Sync>;

/// Decides for a new instance whether its presents are limited. The tests bring their own answer,
/// because they all share one environment.
pub(crate) trait OptIn {
    fn limiters() -> Option<LimiterFactory>;
}

/// The environment of the application.
pub(crate) struct Environment;

impl OptIn for Environment {
    fn limiters() -> Option<LimiterFactory> {
        limiters_for(
            &env::var_os(FPS_VARIABLE)?,
            env::var_os(POLICY_VARIABLE).as_deref(),
        )
    }
}

/// A pacer for each queue if this is a valid rate. Any other value limits nothing.
pub(crate) fn limiters_for(value: &OsStr, option: Option<&OsStr>) -> Option<LimiterFactory> {
    match requested_rate(value).and_then(|fps| Ok((fps, requested_policy(option)?))) {
        Ok((fps, policy)) => Some(pacers(fps, policy)),
        Err(reason) => {
            // Nothing else would tell why the variable has no effect. If there is no console to
            // write to, the application still runs on.
            _ = writeln!(
                io::stderr(),
                "RustCapX frame pacer: {FPS_VARIABLE} is ignored. {reason}"
            );
            None
        }
    }
}

/// Reads a rate the way the command line reads `--fps`.
pub(crate) fn requested_rate(value: &OsStr) -> Result<f64, String> {
    parse_rate(value.to_str().unwrap_or_default())
}

fn pacers(fps: f64, policy: Policy) -> LimiterFactory {
    Arc::new(move || {
        let pacer = Pacer::with_policy(fps, policy).ok()?;
        Some(Box::new(pacer) as Box<dyn Limiter>)
    })
}

pub(crate) fn requested_policy(option: Option<&OsStr>) -> Result<Policy, String> {
    let Some(name) = option else {
        return Ok(Policy::Cadence);
    };
    match name.to_str().map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("cadence") => Ok(Policy::Cadence),
        Some(s) if s.eq_ignore_ascii_case("strict") => Ok(Policy::Strict),
        Some(s) if s.eq_ignore_ascii_case("balanced") => Ok(Policy::Balanced),
        _ => Err(format!(
            "Choose cadence, balanced or strict for {POLICY_VARIABLE}."
        )),
    }
}

/// The limiters of a device's queues. Each queue gets its own with its first present.
pub(crate) struct QueueLimiters {
    factory: LimiterFactory,
    queues: Mutex<BTreeMap<vk::Queue, Arc<QueueLimiter>>>,
}

impl QueueLimiters {
    pub(crate) fn new(factory: LimiterFactory) -> Self {
        Self {
            factory,
            queues: Mutex::default(),
        }
    }

    /// Returns when the next present of this queue is due.
    ///
    /// The map is unlocked again before the wait, so other queues never notice it. A second thread
    /// that presents on the same queue, as `VK_KHR_internally_synchronized_queues` allows, is held
    /// back until its own turn.
    pub(crate) fn wait(&self, queue: vk::Queue) {
        let mut queues = lock(&self.queues);
        let limiter = queues
            .entry(queue)
            .or_insert_with(|| Arc::new(QueueLimiter(Mutex::new((self.factory)()))));
        let limiter = Arc::clone(limiter);
        drop(queues);
        limiter.wait();
    }
}

/// None if the queue has no limiter, or not any more.
struct QueueLimiter(Mutex<Option<Box<dyn Limiter>>>);

impl QueueLimiter {
    fn wait(&self) {
        let mut limiter = lock(&self.0);
        let Some(active) = limiter.as_mut() else {
            return;
        };
        // A panic must not reach the application, whose present has to go on. The limit ends with
        // it, because a limiter that failed once cannot be trusted with the next frame.
        if catch_unwind(AssertUnwindSafe(|| active.wait())).is_err() {
            *limiter = None;
        }
    }
}

/// A thread that panicked with the lock leaves nothing half done, so the lock stays usable.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
