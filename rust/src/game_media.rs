//! Explicit desktop-only window screenshots and silent clips. No defaults, hooks,
//! hotkeys, preference writes or coupling to timing capture and automatic detection.
mod capture;
#[cfg(test)]
mod dummy;
mod frames;
mod mf;
mod movie;
mod output;
mod runtime;
mod stream;
mod target;
#[cfg(test)]
mod tests;
mod worker;

pub use target::{Choice, Target};
#[cfg(test)]
pub(crate) use tests::PATIENCE;

use anyhow::{Context, Result, ensure};
use capture::{Capture, Source};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub const FPS: u32 = 30;
pub const MAX_SECONDS: u32 = 60;
pub const MAX_MIB: u64 = output::MAX_BYTES / (1024 * 1024);
const FIRST_FRAME: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Screenshot,
    Video { seconds: u32 },
}

impl Action {
    fn validate(self) -> Result<()> {
        if let Self::Video { seconds } = self {
            ensure!(
                (1..=MAX_SECONDS).contains(&seconds),
                "Choose a clip length from 1 to 60 seconds."
            );
        }
        Ok(())
    }

    fn limit(self) -> Duration {
        match self {
            Self::Screenshot => FIRST_FRAME,
            Self::Video { seconds } => Duration::from_secs(seconds.into()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Waiting,
    Recording,
    Finishing,
    Discarding,
    Publishing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub action: Action,
    pub phase: Phase,
    pub elapsed: Duration,
    pub frames: u32,
}

pub struct Saved {
    pub path: PathBuf,
    pub frames: u32,
    pub dimensions: [usize; 2],
}

struct Progress {
    phase: Phase,
    started: Option<Instant>,
    stopped: Option<Instant>,
    frames: u32,
}

struct Control {
    action: Action,
    state: Mutex<Progress>,
}

impl Control {
    fn new(action: Action) -> Self {
        Self {
            action,
            state: Mutex::new(Progress {
                phase: Phase::Preparing,
                started: None,
                stopped: None,
                frames: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Progress> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn status(&self) -> Status {
        let s = self.lock();
        let elapsed = s.started.map_or(Duration::ZERO, |start| {
            s.stopped
                .unwrap_or_else(Instant::now)
                .saturating_duration_since(start)
        });
        Status {
            action: self.action,
            phase: s.phase,
            elapsed: elapsed.min(self.action.limit()),
            frames: s.frames,
        }
    }

    fn begin(&self, now: Instant) -> bool {
        let mut s = self.lock();
        if s.stopped.is_some() {
            return false;
        }
        s.started = Some(now);
        s.phase = Phase::Waiting;
        true
    }

    fn frame(&self) {
        let mut s = self.lock();
        s.frames += 1;
        if s.stopped.is_none() {
            s.phase = match self.action {
                Action::Screenshot => Phase::Finishing,
                Action::Video { .. } => Phase::Recording,
            };
        }
    }

    fn finish(&self) {
        let mut s = self.lock();
        if s.stopped.is_none() {
            s.stopped = Some(Instant::now());
            s.phase = Phase::Finishing;
        }
    }

    fn discard(&self) {
        let mut s = self.lock();
        if s.phase != Phase::Publishing {
            s.stopped.get_or_insert_with(Instant::now);
            s.phase = Phase::Discarding;
        }
    }

    fn discarded(&self) -> bool {
        self.lock().phase == Phase::Discarding
    }

    // The last cancellable point is after the data has been flushed and just
    // before the single no-clobber rename. Do no file I/O with the lock held.
    fn publish(&self) -> bool {
        let mut s = self.lock();
        if s.phase != Phase::Finishing {
            return false;
        }
        s.phase = Phase::Publishing;
        true
    }
}

type Completion = Result<Option<Saved>>;

/// One user action. Dropping a pending job discards unpublished data and joins
/// both workers. Normal updates poll without blocking the desktop.
pub struct Job {
    control: Arc<Control>,
    worker: Option<JoinHandle<Completion>>,
}

impl Job {
    pub fn start(target: &Target, folder: &Path, action: Action) -> Result<Self> {
        target.before_start()?;
        let binding = target.binding.clone();
        Self::spawn(folder, action, move || Capture::prepare(binding))
    }

    fn spawn<S: Source>(
        folder: &Path,
        action: Action,
        prepare: impl FnOnce() -> Result<S> + Send + 'static,
    ) -> Result<Self> {
        action.validate()?;
        let folder = folder.to_owned();
        let control = Arc::new(Control::new(action));
        let signal = control.clone();
        let worker = thread::Builder::new()
            .name("window-capture".into())
            .spawn(move || {
                let result = worker::run(&folder, &signal, prepare);
                if signal.discarded() { Ok(None) } else { result }
            })
            .context("Cannot start the capture worker.")?;
        Ok(Self {
            control,
            worker: Some(worker),
        })
    }

    pub fn status(&self) -> Status {
        self.control.status()
    }

    /// End a clip at the time of this call. Before the first frame there is
    /// nothing to save. A pending still can only be cancelled.
    pub fn stop(&self) {
        match self.control.action {
            Action::Screenshot => self.discard(),
            Action::Video { .. } => self.control.finish(),
        }
    }

    pub fn discard(&self) {
        self.control.discard();
    }

    /// A completed job reports exactly once. Ok(None) means nothing was saved.
    pub fn poll(&mut self) -> Option<Completion> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.worker.take()?.join().unwrap_or_else(|_| {
                Err(anyhow::anyhow!("The capture worker stopped unexpectedly."))
            }),
        )
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.discard();
            let _ = worker.join();
        }
    }
}
