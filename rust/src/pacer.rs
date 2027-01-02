//! A frame limiter for a program that embeds this crate and calls it from its render loop.
//!
//! The host calls [`Pacer::wait`] once per frame, and the call returns when the loop may go on.
//! That moment is the *release*. Nothing is injected and no other program is touched, so a game
//! that does not make this call cannot be limited. The pacer sees neither the GPU nor the display.
//! It is no VSync, and even releases do not prove even frames on the screen.
//!
//! # Deadlines and misses
//!
//! Select [`Policy::Strict`] to require a full period between consecutive releases.
//! A late wake-up then delays later frames and the average runs a little below target.
//! [`Policy::Balanced`] keeps small wake-up errors on the original grid. It
//! restarts the grid when work finishes past the deadline or a wake-up is at
//! least a quarter period late. This bounds the catch-up after timer jitter.
//! The default [`Policy::Cadence`] keeps the following schedule.
//!
//! The first call returns at once and starts a grid with a slot every `1 / fps` seconds. A slot has
//! room for one release. The next one is due when the next slot begins, which is its deadline.
//!
//! - **In time**: the work is done before the deadline. The thread waits and is never released
//!   early. On a real system it goes on a moment after the deadline, so `wait_ms` and `late_ms` are
//!   both above 0. The host missed nothing.
//! - **Missed**: the work took longer. The call returns at once with a `wait_ms` of 0 and a
//!   `late_ms` above 0. The grid does not move, so the next frame has that much less time and the
//!   average rate stays on target.
//! - **Skipped**: slots that went by without a release are counted in `skipped_slots` and are not
//!   made up for. After a stall of any length the next deadline is again the next one on the grid,
//!   at most a period away, and no burst of frames follows.
//!
//! Deadlines are worked out from the start of the grid, not from the last release. Late releases
//! therefore do not add up, nor does the rounding of a fractional rate such as 60000/1001 FPS.
//!
//! # Where to call it
//!
//! Always at the same place in the loop. Everything between two calls counts as work, including a
//! `Present` that blocks. Use no second limiter beside it.
//!
//! - Before the frame reads its input, the input is fresh, but uneven work makes uneven presents.
//! - Right before `Present`, the presents are even, but the input is older by the wait.
//!
//! # Cost and precision
//!
//! The thread sleeps with [`std::thread::sleep`] until a millisecond before the deadline and watches
//! the clock for the rest. Windows ends a sleep up to about that much late, half a millisecond on
//! average, which is an eighth of a period at 240 FPS. Nothing but a look at the clock is finer.
//! So a release comes within microseconds of its deadline and costs about 0.7 ms of CPU time, a
//! millisecond at most.
//!
//! No timer resolution, priority or power setting is changed. While other threads keep all
//! processors busy, it is up to the system when this one runs again. `late_ms` shows it. On Windows
//! the standard library sleeps on a high-resolution timer from Windows 10 1803 on. Without that
//! timer, wake-ups follow the system tick of about 15 ms.

use anyhow::{Result, ensure};
use serde::Serialize;
use std::time::{Duration, Instant};
use std::{hint, thread};

#[cfg(test)]
mod tests;

/// The longest work [`simulate`] accepts for a frame: a day, which is also the longest interval of
/// the analysis.
const LONGEST_WORK_MS: f64 = 86_400_000.0;

/// How a late release affects the following deadline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// Keep deadlines on an absolute grid. A late release can shorten the next interval.
    #[default]
    Cadence,
    /// Leave a full period after every release. What a release is late lowers the average rate.
    Strict,
    /// Keep minor wake-up jitter on schedule, restarting after late work or a large oversleep.
    Balanced,
}

impl Policy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cadence => "Cadence",
            Self::Strict => "Strict",
            Self::Balanced => "Balanced",
        }
    }
}

/// How one [`Pacer::wait`] went. All of it is 0 for the first one, which starts the grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct PaceSample {
    /// Time spent in the call, 0 if its deadline had already come.
    pub wait_ms: f64,
    /// Time since the release before. Only the first release after [`Pacer::new`] or
    /// [`Pacer::reset`] has none before it. Its 0 is no interval, so leave it out of statistics.
    pub interval_ms: f64,
    /// Time from the deadline to the release, including the skipped slots. The work missed the
    /// deadline if `wait_ms` is 0. Otherwise the system woke the thread this late.
    pub late_ms: f64,
    /// Slots without a release since the one before.
    pub skipped_slots: u64,
}

/// A frame of [`simulate`], from its own release to the next one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SimulatedFrame {
    /// The work as it was given.
    pub work_ms: f64,
    /// Time in the pacer after the work.
    pub wait_ms: f64,
    /// Work and wait together, to the nanosecond. Always above 0.
    pub interval_ms: f64,
    /// How far the work went beyond the deadline, including the skipped slots.
    pub late_ms: f64,
    /// Slots that went by during the work without a release.
    pub skipped_slots: u64,
}

/// Limits a render loop to a frame rate. The [module](self) tells what becomes of late frames.
///
/// Keep it on the thread of the loop, because `wait` blocks and needs the pacer to itself.
///
/// ```
/// # let is_running = || false;
/// # let render_and_present = || ();
/// let mut pacer = rustcapx::pacer::Pacer::new(60_000.0 / 1001.0)?;
/// while is_running() {
///     pacer.wait();
///     render_and_present();
/// }
/// # Ok::<(), anyhow::Error>(())
/// ```
#[derive(Debug)]
pub struct Pacer {
    schedule: Schedule,
    clock: SystemClock,
}

impl Pacer {
    /// A limiter for 1 to 1000 FPS. Any other rate is an error.
    ///
    /// No time counts before the first [`wait`](Self::wait), so a host may create it long before
    /// its loop starts.
    pub fn new(fps: f64) -> Result<Self> {
        Self::with_policy(fps, Policy::Cadence)
    }

    /// Create a limiter with an explicit policy for late releases.
    pub fn with_policy(fps: f64, policy: Policy) -> Result<Self> {
        let mut schedule = Schedule::new(fps)?;
        schedule.policy = policy;
        Ok(Self {
            schedule,
            clock: SystemClock(Instant::now()),
        })
    }

    /// Blocks the thread until the next release. That takes one period at most, plus the time the
    /// system needs to wake the thread.
    pub fn wait(&mut self) -> PaceSample {
        self.schedule.wait(&mut self.clock)
    }

    /// Forgets the grid, not the rate. The next [`wait`](Self::wait) returns at once and starts a
    /// new grid.
    ///
    /// Call it after a break such as a loading screen or a minimized window. Without it the break
    /// counts as a stall.
    pub fn reset(&mut self) {
        self.schedule.reset();
    }

    /// Changes the rate, also in the middle of a frame. The next release is due one new period
    /// after the last one, and the grid continues from there.
    ///
    /// Setting the same rate again changes nothing, so a host may do that every frame. A rate that
    /// [`new`](Self::new) refuses is an error and changes nothing either. Late wake-ups only add up
    /// if the rate is a different one every frame, because each change starts from a release.
    pub fn set_rate(&mut self, fps: f64) -> Result<()> {
        self.schedule.set_rate(fps)
    }

    /// Change the next deadline relative to the most recent actual release.
    /// Selecting the same policy preserves the current schedule.
    pub fn set_policy(&mut self, policy: Policy) {
        if self.schedule.policy != policy {
            self.schedule.policy = policy;
            if let Some(last) = &mut self.schedule.last {
                last.origin = last.at;
                last.slot = 0;
            }
        }
    }
}

/// Runs the pacer in virtual time over frames of the given work, with one result for each.
///
/// The first frame is released at time 0. Each frame does its work and then waits for the next
/// release. Sleeps end exactly at the deadline and nothing else takes time, so a real loop is later
/// than this by its wake-ups. It shows what the pacer does with given work. It does not predict a
/// game, whose work can change with the limit.
///
/// A rate that [`Pacer::new`] refuses is an error, and so is work outside 0 ms to one day.
///
/// ```
/// // A frame has 10 ms. The second one works for 25, is 15 late and skips a slot.
/// let frames = rustcapx::pacer::simulate(100.0, &[4.0, 25.0, 4.0, 4.0])?;
/// let intervals: Vec<f64> = frames.iter().map(|frame| frame.interval_ms).collect();
/// assert_eq!(intervals, [10.0, 25.0, 5.0, 10.0]);
/// assert_eq!((frames[1].late_ms, frames[1].skipped_slots), (15.0, 1));
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn simulate(fps: f64, work_ms: &[f64]) -> Result<Vec<SimulatedFrame>> {
    simulate_with_policy(fps, work_ms, Policy::Cadence)
}

/// Simulate the release policy used by a host with [`Pacer::with_policy`].
pub fn simulate_with_policy(
    fps: f64,
    work_ms: &[f64],
    policy: Policy,
) -> Result<Vec<SimulatedFrame>> {
    let mut schedule = Schedule::new(fps)?;
    schedule.policy = policy;
    let mut clock = VirtualClock(Duration::ZERO);
    schedule.wait(&mut clock);
    let frames = work_ms.iter().enumerate().map(|(index, &work_ms)| {
        ensure!(
            (0.0..=LONGEST_WORK_MS).contains(&work_ms),
            "Frame {} has {work_ms} ms of work. Choose 0 to {LONGEST_WORK_MS} ms",
            index + 1
        );
        clock.sleep(Duration::from_secs_f64(work_ms / 1e3));
        let sample = schedule.wait(&mut clock);
        Ok(SimulatedFrame {
            work_ms,
            wait_ms: sample.wait_ms,
            interval_ms: sample.interval_ms,
            late_ms: sample.late_ms,
            skipped_slots: sample.skipped_slots,
        })
    });
    frames.collect()
}

/// Time as the pacer sees it, so that a simulation and the tests run the code of a render loop.
trait Clock {
    /// How late a sleep can end. The pacer asks for that much less and watches the clock for the
    /// rest.
    const SLACK: Duration = Duration::ZERO;
    /// Time since a fixed moment. It never goes back.
    fn now(&self) -> Duration;
    /// Blocks for about this long. The pacer looks at the clock again afterwards.
    fn sleep(&mut self, duration: Duration);
}

/// Counts from the moment it holds.
#[derive(Debug)]
struct SystemClock(Instant);

impl Clock for SystemClock {
    /// The high-resolution timer of Windows fires every half a millisecond, and the thread has to
    /// wake up after that. With a free processor that took 0.07 to 0.9 ms.
    const SLACK: Duration = Duration::from_millis(1);

    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&mut self, duration: Duration) {
        thread::sleep(duration);
    }
}

/// Moves only when somebody sleeps, and then by exactly as much.
struct VirtualClock(Duration);

impl Clock for VirtualClock {
    fn now(&self) -> Duration {
        self.0
    }

    fn sleep(&mut self, duration: Duration) {
        self.0 += duration;
    }
}

/// The grid and the place of the last release on it.
#[derive(Debug)]
struct Schedule {
    fps: f64,
    policy: Policy,
    /// None until a release starts the grid.
    last: Option<Release>,
}

#[derive(Debug, Clone, Copy)]
struct Release {
    at: Duration,
    slot: u64,
    /// When slot 0 began.
    origin: Duration,
}

impl Schedule {
    fn new(fps: f64) -> Result<Self> {
        Ok(Self {
            fps: checked(fps)?,
            policy: Policy::Cadence,
            last: None,
        })
    }

    fn reset(&mut self) {
        self.last = None;
    }

    fn set_rate(&mut self, fps: f64) -> Result<()> {
        let fps = checked(fps)?;
        // Moving the grid to the last release at every call would add up the late ones.
        if fps != self.fps {
            self.fps = fps;
            if let Some(last) = &mut self.last {
                last.origin = last.at;
                last.slot = 0;
            }
        }
        Ok(())
    }

    fn wait<C: Clock>(&mut self, clock: &mut C) -> PaceSample {
        let asked = clock.now();
        let Some(last) = self.last else {
            self.last = Some(Release {
                at: asked,
                slot: 0,
                origin: asked,
            });
            return PaceSample::default();
        };
        // Strict mode rounds the minimum interval up, so a release never
        // precedes the requested period even when it is a fraction of a ns.
        let strict_period = if self.policy == Policy::Strict {
            Some(Duration::from_nanos(
                (1_000_000_000.0 / self.fps).ceil() as u64
            ))
        } else {
            None
        };
        let begin = |slot| last.origin + deadline(self.fps, slot);
        let mut slot = last.slot + 1;
        let due = strict_period.map_or_else(|| begin(slot), |period| last.at + period);
        let mut now = asked;
        // Usually one sleep. Another one follows only if the system ended it early.
        while now < due {
            let nap = (due - now).saturating_sub(C::SLACK);
            if nap.is_zero() {
                hint::spin_loop();
            } else {
                clock.sleep(nap);
            }
            now = clock.now();
        }
        let late = now - due;
        // On to the slot that `now` is in. Rounding can put the quotient on the wrong side of a
        // boundary, so the last step compares deadlines.
        slot += ((late.as_secs_f64() * self.fps) as u64).saturating_sub(1);
        while begin(slot + 1) <= now {
            slot += 1;
        }
        let recover = self.policy == Policy::Balanced
            && (asked > due
                || late >= Duration::from_nanos((250_000_000.0 / self.fps).ceil() as u64));
        self.last = Some(if strict_period.is_some() || recover {
            // Count elapsed periods on the nominal grid before resetting it.
            // Repeating the rounded-up minimum would lose one at 50 ms / 60 FPS.
            Release {
                at: now,
                origin: now,
                slot: 0,
            }
        } else {
            Release {
                at: now,
                slot,
                ..last
            }
        });
        PaceSample {
            wait_ms: millis(now.saturating_sub(asked)),
            interval_ms: millis(now.saturating_sub(last.at)),
            late_ms: millis(late),
            skipped_slots: slot - last.slot - 1,
        }
    }
}

/// From the start of a grid to the beginning of a slot, to the nanosecond. It comes from the number
/// of the slot, because a rounded period would add up its error.
fn deadline(fps: f64, slot: u64) -> Duration {
    Duration::from_secs_f64(slot as f64 / fps)
}

/// The rates that the analysis takes as a reference, so a recording of any paced loop can be
/// checked against its limit.
fn checked(fps: f64) -> Result<f64> {
    ensure!((1.0..=1000.0).contains(&fps), "Choose 1 to 1000 FPS");
    Ok(fps)
}

fn millis(duration: Duration) -> f64 {
    duration.as_nanos() as f64 / 1e6
}
