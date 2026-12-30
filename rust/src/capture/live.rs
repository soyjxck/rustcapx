//! The running PresentMon.

use super::{
    supervisor::{Host, Losses, Signal},
    system::{self, Target},
};
use anyhow::{Context, Result};
use std::{
    io,
    process::{Child, ChildStderr, ChildStdout, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

/// PresentMon with its trace session, and the process it records. Dropping it ends PresentMon.
#[derive(Debug)]
pub(super) struct Live {
    started: Instant,
    presentmon: Child,
    session: String,
    target: Target,
    signals: Receiver<Signal>,
}

impl Live {
    /// Starts PresentMon. Its rows and its messages come back as pipes, which have to be read all
    /// the time: PresentMon would wait for a full one and lose frames.
    pub fn start(
        mut command: Command,
        session: String,
        target: Target,
        signals: Receiver<Signal>,
    ) -> Result<(Self, ChildStdout, ChildStderr)> {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        system::hide_console(&mut command);
        let presentmon = command
            .spawn()
            .with_context(|| format!("Could not start {}", command.get_program().display()))?;
        // From here on every way out ends PresentMon.
        let mut live = Self {
            started: Instant::now(),
            presentmon,
            session,
            target,
            signals,
        };
        let output = live.presentmon.stdout.take();
        let output = output.context("PresentMon has no output")?;
        let messages = live.presentmon.stderr.take();
        let messages = messages.context("PresentMon has no error output")?;
        Ok((live, output, messages))
    }
}

impl Host for Live {
    fn now(&self) -> Duration {
        self.started.elapsed()
    }

    fn wait(&mut self, timeout: Duration) -> Option<Signal> {
        match self.signals.recv_timeout(timeout) {
            Ok(signal) => Some(signal),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                // Nobody is left to send anything, which does not make the time pass any faster.
                thread::sleep(timeout);
                None
            }
        }
    }

    fn target_exited(&mut self) -> bool {
        self.target.exited()
    }

    fn exit_code(&mut self) -> Option<i32> {
        let status = self.presentmon.try_wait().ok()??;
        Some(status.code().unwrap_or(-1))
    }

    fn end_session(&mut self) -> io::Result<Option<Losses>> {
        // Whoever has to end it by hand needs the name.
        system::end_trace_session(&self.session)
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", self.session)))
    }

    fn kill(&mut self) {
        // Fails only for a PresentMon that is already on its way out.
        let _ = self.presentmon.kill();
    }
}

impl Drop for Live {
    /// The supervisor leaves nothing to do here. This is for a start that fails half-way and for a
    /// worker that panics.
    fn drop(&mut self) {
        for _ in 0..100 {
            if self.exit_code().is_some() {
                break;
            }
            self.kill();
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.end_session();
    }
}
