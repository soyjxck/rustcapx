//! Decides when a recording is over and then ends PresentMon.
//!
//! PresentMon ends by itself once its trace session has ended, and first writes the rows it still
//! holds. A terminated PresentMon loses them and leaves its session running until Windows restarts.
//! So it is asked first, terminated only when it does not react, and its session is ended by name
//! in both cases.

use std::{io, time::Duration};

/// How often PresentMon and the recorded process are checked while no signal arrives.
const POLL: Duration = Duration::from_millis(50);
/// How long to wait for a usable frame from PresentMon. Startup and batch delivery can
/// take several seconds even when the target is already submitting frames.
pub(super) const FIRST_FRAME_WAIT: Duration = Duration::from_secs(15);
/// How long the last rows may take. They come in waves, most of them within two seconds of their
/// present and the latest after about four. Whatever PresentMon still holds follows when its
/// session is ended.
const LATE_ROWS_WAIT: Duration = Duration::from_secs(4);
/// How long PresentMon may take to exit after its trace session has ended.
const EXIT_WAIT: Duration = Duration::from_secs(5);
/// How long a terminated PresentMon may take to disappear.
const KILL_WAIT: Duration = Duration::from_secs(2);

/// The longest a capture of this duration takes. PresentMon gets it as its own time limit, so that
/// it also ends, and closes its trace session, when this program is no longer there to do it.
///
/// A recording can begin anew once, up to the moment in which it would have ended without another
/// frame. Its duration counts twice, or PresentMon would cut the second one short.
pub(super) fn time_limit(duration: Duration) -> Duration {
    FIRST_FRAME_WAIT + 2 * (duration + LATE_ROWS_WAIT) + EXIT_WAIT
}

/// News for the supervisor, from the readers of PresentMon's pipes and from the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Signal {
    /// The recording begins with this frame. Sent again when it had to begin anew.
    FirstFrame,
    /// Rows from after the end of the recording arrive.
    Full,
    /// The recording holds as many frames as it may.
    FrameLimit,
    /// PresentMon's rows were read to the end, or given up for the reason in the error.
    OutputClosed(Result<(), String>),
    /// PresentMon's messages were read to the end.
    MessagesClosed,
    /// The user ends the recording and wants the result.
    Stop,
    /// Nobody waits for the result any more.
    Abort,
}

/// Why a recording ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// It covers the whole duration.
    Full,
    FrameLimit,
    Stopped,
    Aborted,
    /// The process did not present at all.
    NoFrame,
    /// The process presented, but no longer when the duration was over.
    Quiet,
    TargetExited,
    PresentMonExited,
    OutputFailed,
}

/// What Windows could not record, as counted by the trace session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Losses {
    pub events: u32,
    pub buffers: u32,
}

impl Losses {
    pub fn any(&self) -> bool {
        self.events > 0 || self.buffers > 0
    }
}

/// How a capture went, apart from its frames.
#[derive(Debug)]
pub(super) struct Outcome {
    pub end: End,
    /// PresentMon's exit code; `None` if it is still running although it was terminated.
    pub exit_code: Option<i32>,
    /// PresentMon did not end when asked to.
    pub terminated: bool,
    /// All rows PresentMon wrote were read.
    pub output_closed: bool,
    pub output_error: Option<String>,
    /// `None` if PresentMon closed its trace session itself. It then reports losses as a message.
    pub losses: Option<Losses>,
    /// Why PresentMon's trace session may still be running.
    pub session_error: Option<io::Error>,
}

/// The running capture. The tests replace it with a script.
pub(super) trait Host {
    /// Time since the start of the capture.
    fn now(&self) -> Duration;
    /// The next signal, or `None` when none arrived within `timeout`.
    fn wait(&mut self, timeout: Duration) -> Option<Signal>;
    fn target_exited(&mut self) -> bool;
    /// PresentMon's exit code, `None` while it runs.
    fn exit_code(&mut self) -> Option<i32>;
    /// Ends PresentMon's trace session. `None` if there is no such session.
    fn end_session(&mut self) -> io::Result<Option<Losses>>;
    fn kill(&mut self);
}

/// Follows a capture to its end. When this returns, PresentMon and its trace session are gone, or
/// the outcome says what is left of them.
pub(super) fn supervise(host: &mut impl Host, duration: Duration) -> Outcome {
    let mut pipes = Pipes::default();
    let end = wait_for_end(host, duration, &mut pipes);
    end_presentmon(host, end, pipes)
}

/// Which of PresentMon's pipes are done.
#[derive(Default)]
struct Pipes {
    output_closed: bool,
    output_error: Option<String>,
    messages_closed: bool,
}

impl Pipes {
    fn note(&mut self, signal: Signal) {
        match signal {
            Signal::OutputClosed(result) => {
                self.output_closed = true;
                self.output_error = result.err();
            }
            Signal::MessagesClosed => self.messages_closed = true,
            _ => {}
        }
    }

    fn closed(&self) -> bool {
        self.output_closed && self.messages_closed
    }
}

fn wait_for_end(host: &mut impl Host, duration: Duration, pipes: &mut Pipes) -> End {
    let mut first_frame = None;
    let mut target_exit = None;
    loop {
        match host.wait(POLL) {
            Some(Signal::Full) => return End::Full,
            Some(Signal::FrameLimit) => return End::FrameLimit,
            Some(Signal::Stop) => return End::Stopped,
            Some(Signal::Abort) => return End::Aborted,
            Some(Signal::FirstFrame) => first_frame = Some(host.now()),
            Some(signal) => pipes.note(signal),
            None => {}
        }
        if pipes.output_error.is_some() {
            return End::OutputFailed;
        }
        let now = host.now();
        if target_exit.is_none() && host.target_exited() {
            target_exit = Some(now);
        }
        // PresentMon follows the recorded process by itself, once the last events have arrived.
        if pipes.output_closed || host.exit_code().is_some() {
            return if host.target_exited() {
                End::TargetExited
            } else {
                End::PresentMonExited
            };
        }
        if target_exit.is_some_and(|exit| now >= exit + LATE_ROWS_WAIT) {
            return End::TargetExited;
        }
        match first_frame {
            None if now >= FIRST_FRAME_WAIT => return End::NoFrame,
            Some(start) if now >= start + duration + LATE_ROWS_WAIT => return End::Quiet,
            _ => {}
        }
    }
}

fn end_presentmon(host: &mut impl Host, mut end: End, mut pipes: Pipes) -> Outcome {
    let mut losses = None;
    let mut session_error = None;
    let mut terminated = false;
    let mut deadline = host.now() + EXIT_WAIT;
    let exit_code = loop {
        if end == End::Aborted && !terminated {
            terminated = true;
            host.kill();
            deadline = host.now() + KILL_WAIT;
        }
        let exit_code = host.exit_code();
        // PresentMon may not have opened its session yet, or be terminated later and leave it
        // behind. So this goes on until a session was ended or PresentMon is gone.
        if losses.is_none() {
            match host.end_session() {
                Ok(ended) => {
                    losses = ended;
                    session_error = None;
                }
                Err(error) => session_error = Some(error),
            }
        }
        if exit_code.is_some() && pipes.closed() {
            break exit_code;
        }
        if host.now() >= deadline {
            // Pipes can only outlive PresentMon in the hands of another process. Its rows are read.
            if terminated || exit_code.is_some() {
                break exit_code;
            }
            terminated = true;
            host.kill();
            deadline = host.now() + KILL_WAIT;
        }
        match host.wait(POLL) {
            Some(Signal::Abort) => end = End::Aborted,
            Some(signal) => pipes.note(signal),
            None => {}
        }
    };
    Outcome {
        end,
        exit_code,
        terminated,
        output_closed: pipes.output_closed,
        output_error: pipes.output_error,
        losses,
        session_error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const DURATION: Duration = Duration::from_secs(20);

    fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    /// A capture that only exists on paper. Its clock moves when the supervisor waits.
    #[derive(Default)]
    struct Script {
        now: Duration,
        /// What the readers and the user report, and when.
        signals: VecDeque<(Duration, Signal)>,
        target_exits: Option<Duration>,
        /// When PresentMon opens its trace session.
        opens_session: Duration,
        /// PresentMon opens it just before it is terminated instead.
        opens_session_too_late: bool,
        /// How long after the end of its session PresentMon exits; `None` if it hangs.
        reacts_after: Option<Duration>,
        /// When PresentMon exits by itself, closing its session.
        exits: Option<Duration>,
        /// Another process holds PresentMon's pipes.
        pipes_stay_open: bool,
        denies_session: bool,
        session_ended: Option<Duration>,
        killed: Option<Duration>,
        pipes_closed: u8,
    }

    impl Script {
        fn new(signals: impl IntoIterator<Item = (Duration, Signal)>) -> Self {
            Self {
                signals: signals.into_iter().collect(),
                opens_session: ms(300),
                reacts_after: Some(ms(400)),
                ..Default::default()
            }
        }

        fn gone(&self) -> bool {
            let reacted = self
                .session_ended
                .zip(self.reacts_after)
                .map(|(ended, delay)| ended + delay);
            [self.exits, reacted, self.killed]
                .into_iter()
                .flatten()
                .any(|time| time <= self.now)
        }

        /// The trace session exists: it was opened, and neither ended nor closed by PresentMon.
        fn session_runs(&self) -> bool {
            let opened = self.opens_session <= self.killed.unwrap_or(self.now).min(self.now);
            let closed = self.exits.is_some_and(|time| time <= self.now);
            opened && !closed && self.session_ended.is_none()
        }
    }

    impl Host for Script {
        fn now(&self) -> Duration {
            self.now
        }

        fn wait(&mut self, timeout: Duration) -> Option<Signal> {
            assert!(self.now < DURATION * 10, "the supervisor never ends");
            if self.gone() && !self.pipes_stay_open && self.pipes_closed < 2 {
                self.pipes_closed += 1;
                return Some(match self.pipes_closed {
                    1 => Signal::OutputClosed(Ok(())),
                    _ => Signal::MessagesClosed,
                });
            }
            let until = self.now + timeout;
            if self.signals.front().is_some_and(|(time, _)| *time <= until) {
                let (time, signal) = self.signals.pop_front()?;
                self.now = self.now.max(time);
                return Some(signal);
            }
            self.now = until;
            None
        }

        fn target_exited(&mut self) -> bool {
            self.target_exits.is_some_and(|time| time <= self.now)
        }

        fn exit_code(&mut self) -> Option<i32> {
            self.gone().then_some(i32::from(self.killed.is_some()))
        }

        fn end_session(&mut self) -> io::Result<Option<Losses>> {
            if self.denies_session {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if !self.session_runs() {
                return Ok(None);
            }
            self.session_ended = Some(self.now);
            Ok(Some(Losses {
                events: 7,
                buffers: 0,
            }))
        }

        fn kill(&mut self) {
            if self.opens_session_too_late {
                self.opens_session = self.now;
            }
            self.killed.get_or_insert(self.now);
        }
    }

    /// Runs a script and checks what has to hold however the capture ends.
    fn run(script: &mut Script) -> Outcome {
        let outcome = supervise(script, DURATION);
        assert!(script.gone(), "PresentMon still runs");
        assert_eq!(outcome.terminated, script.killed.is_some());
        assert_eq!(outcome.session_error.is_some(), script.denies_session);
        assert!(
            !script.session_runs() || script.denies_session,
            "the trace session still runs"
        );
        outcome
    }

    #[test]
    fn a_full_recording_ends_presentmon_through_its_session() {
        let mut script = Script::new([(ms(1500), Signal::FirstFrame), (ms(22_000), Signal::Full)]);
        let outcome = run(&mut script);
        assert_eq!(outcome.end, End::Full);
        assert_eq!(outcome.exit_code, Some(0));
        assert!(outcome.losses.is_some_and(|losses| losses.events == 7));
        assert!(outcome.output_closed);
        assert_eq!(script.session_ended, Some(ms(22_000)));
        assert!(script.now < ms(22_600));
    }

    #[test]
    fn a_stop_ends_the_recording_at_once() {
        let mut script = Script::new([(ms(1500), Signal::FirstFrame), (ms(5000), Signal::Stop)]);
        assert_eq!(run(&mut script).end, End::Stopped);
        assert_eq!(script.session_ended, Some(ms(5000)));
    }

    #[test]
    fn a_stop_before_presentmon_opened_its_session_still_ends_it() {
        let mut script = Script::new([(ms(100), Signal::Stop)]);
        script.opens_session = ms(2000);
        let outcome = run(&mut script);
        assert_eq!(outcome.end, End::Stopped);
        assert!(!outcome.terminated);
        assert!(script.session_ended.is_some_and(|time| time >= ms(2000)));
    }

    #[test]
    fn a_presentmon_that_hangs_is_terminated_without_losing_its_session() {
        let mut script = Script::new([(ms(1500), Signal::FirstFrame), (ms(5000), Signal::Stop)]);
        script.reacts_after = None;
        let outcome = run(&mut script);
        assert_eq!(outcome.end, End::Stopped);
        assert_eq!(outcome.exit_code, Some(1));
        assert!(
            script
                .killed
                .is_some_and(|time| time >= ms(5000) + EXIT_WAIT)
        );

        // The session appears between the last request to end it and the termination.
        let mut script = Script::new([(ms(100), Signal::Stop)]);
        script.opens_session = Duration::MAX;
        script.opens_session_too_late = true;
        assert!(run(&mut script).terminated);
        assert!(script.session_ended.is_some() && script.session_ended >= script.killed);
    }

    #[test]
    fn a_presentmon_that_never_records_is_terminated() {
        // It waits for a message box, for example, and does not get as far as its trace session.
        let mut script = Script::new([]);
        script.opens_session = Duration::MAX;
        let outcome = run(&mut script);
        assert_eq!(outcome.end, End::NoFrame);
        assert!(outcome.terminated);
        assert_eq!(outcome.losses, None);
        assert!(script.now < FIRST_FRAME_WAIT + EXIT_WAIT + KILL_WAIT);
    }

    #[test]
    fn a_session_that_cannot_be_ended_is_reported() {
        let mut script = Script::new([(ms(1500), Signal::FirstFrame), (ms(5000), Signal::Stop)]);
        script.denies_session = true;
        let outcome = run(&mut script);
        assert!(outcome.terminated);
        assert_eq!(outcome.losses, None);
    }

    #[test]
    fn a_process_that_never_presents_ends_the_capture() {
        let mut script = Script::new([]);
        assert_eq!(run(&mut script).end, End::NoFrame);
        assert!(script.now >= FIRST_FRAME_WAIT && script.now < FIRST_FRAME_WAIT + ms(1000));
    }

    #[test]
    fn a_process_that_stops_presenting_ends_the_capture_after_the_duration() {
        let mut script = Script::new([(ms(1500), Signal::FirstFrame)]);
        assert_eq!(run(&mut script).end, End::Quiet);
        assert!(
            script
                .session_ended
                .is_some_and(|time| time >= ms(1500) + DURATION)
        );
        assert!(script.now < time_limit(DURATION));
    }

    #[test]
    fn a_recording_that_begins_anew_gets_its_whole_duration() {
        let mut script = Script::new([
            (ms(1500), Signal::FirstFrame),
            (ms(20_000), Signal::FirstFrame),
            (ms(41_000), Signal::Full),
        ]);
        assert_eq!(run(&mut script).end, End::Full);

        // A single frame, a loading screen without one, and the game at the last moment.
        let first = FIRST_FRAME_WAIT - ms(100);
        let anew = first + DURATION + LATE_ROWS_WAIT - ms(100);
        let mut script = Script::new([(first, Signal::FirstFrame), (anew, Signal::FirstFrame)]);
        script.reacts_after = Some(EXIT_WAIT - ms(100));
        assert_eq!(run(&mut script).end, End::Quiet);
        assert!(script.session_ended >= Some(anew + DURATION));
        // PresentMon's own limit does not come before that.
        assert!(script.now < time_limit(DURATION));
    }

    #[test]
    fn the_exit_of_the_process_ends_the_capture_after_its_last_rows() {
        // PresentMon follows by itself.
        let mut script = Script::new([(ms(1500), Signal::FirstFrame)]);
        script.target_exits = Some(ms(6000));
        script.exits = Some(ms(7500));
        let outcome = run(&mut script);
        assert_eq!(outcome.end, End::TargetExited);
        assert_eq!(outcome.exit_code, Some(0));
        assert!(script.now >= ms(7500));

        // PresentMon does not notice.
        let mut script = Script::new([(ms(1500), Signal::FirstFrame)]);
        script.target_exits = Some(ms(6000));
        assert_eq!(run(&mut script).end, End::TargetExited);
        assert!(
            script
                .session_ended
                .is_some_and(|time| time >= ms(6000) + LATE_ROWS_WAIT)
        );
    }

    #[test]
    fn a_presentmon_that_exits_by_itself_ends_the_capture() {
        let mut script = Script::new([]);
        script.opens_session = ms(60_000);
        script.exits = Some(ms(120));
        let outcome = run(&mut script);
        assert_eq!(outcome.end, End::PresentMonExited);
        assert_eq!(outcome.losses, None);
        assert!(script.now < ms(1000));
    }

    #[test]
    fn unusable_output_ends_the_capture() {
        let failure = Signal::OutputClosed(Err("no header".into()));
        let mut script = Script::new([(ms(700), failure)]);
        script.pipes_closed = 1; // the one the failure reported
        let outcome = run(&mut script);
        assert_eq!(outcome.end, End::OutputFailed);
        assert_eq!(outcome.output_error.as_deref(), Some("no header"));
        assert!(!outcome.terminated);
        assert!(script.now < ms(2000));
    }

    #[test]
    fn an_abort_does_not_wait_for_presentmon() {
        let mut script = Script::new([(ms(1500), Signal::FirstFrame), (ms(5000), Signal::Abort)]);
        assert_eq!(run(&mut script).end, End::Aborted);
        assert_eq!(script.killed, Some(ms(5000)));
        assert!(script.now < ms(5200));

        // The same while PresentMon is already asked to end.
        let mut script = Script::new([(ms(5000), Signal::Stop), (ms(6000), Signal::Abort)]);
        script.reacts_after = None;
        assert_eq!(run(&mut script).end, End::Aborted);
        assert_eq!(script.killed, Some(ms(6000)));
    }

    #[test]
    fn pipes_held_by_another_process_do_not_hold_the_result_back() {
        let mut script = Script::new([(ms(1500), Signal::FirstFrame), (ms(5000), Signal::Stop)]);
        script.pipes_stay_open = true;
        let outcome = run(&mut script);
        assert!(!outcome.output_closed && !outcome.terminated);
        assert_eq!(outcome.exit_code, Some(0));
        assert!(script.now < ms(5000) + EXIT_WAIT + ms(200));
    }
}
