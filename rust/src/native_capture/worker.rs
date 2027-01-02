//! The thread that owns a running capture, from the moment the events are switched on to the
//! finished recording.
//!
//! Everything has one owner. The thread holds the trace session, so there is one place that ends
//! it: the end of [`supervise`], by whatever way that is reached. What fails before the thread runs
//! ends the session as well, because its [`Host`] is dropped. The events belong to the recorder
//! until the capture is over and to the thread after that. The recording belongs to whoever asks
//! [`Worker::try_finish`] first.
//!
//! What the thread needs from Windows comes through the [`Host`], so that the tests can play whole
//! captures without any.

use super::calls::Runtime;
use super::events::{Layout, Providers, Recorder, Schema, Subscription};
use super::timeline::{self, End, Lost, Outcome, Signals, Span, Step};
use super::{FREE_A_SESSION, SessionsTaken, lock};
#[cfg(windows)]
use super::{
    MAX_FRAMES, MONITOR_EVENTS,
    etw::{self, Consumer, Controller, Target},
};
use crate::model::{Run, Session};
use anyhow::{Context, Result, anyhow, bail, ensure};
#[cfg(all(windows, feature = "desktop"))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// How often the worker looks for a caller that gave up while it waits for the last events.
const DELIVERY_POLL: Duration = Duration::from_millis(50);
/// How long these may take. Windows speaks of several seconds until `ProcessTrace` returns.
const DELIVERY_WAIT: Duration = Duration::from_secs(10);

/// Validate and enable each provider independently. One missing or busy provider must not
/// disable the other. Keep the historic DXGI starts-only fallback. Only enable D3D9
/// where both templates are known, since nonblocking retries can look like frames.
fn subscribe(
    schema: impl Fn(&Layout) -> Result<Schema>,
    mut enable: impl FnMut(Runtime, &[u16]) -> Result<bool>,
) -> Result<(Providers, Vec<String>)> {
    let mut warnings = Vec::new();
    let mut request = |runtime: Runtime| -> Result<Subscription> {
        let (start, stop) = runtime.layouts();
        ensure!(
            schema(&start)?.matches(&start),
            "Windows reports an unknown Present start layout"
        );
        let subscription = if schema(&stop).is_ok_and(|schema| schema.matches(&stop)) {
            Subscription::Calls
        } else if runtime == Runtime::Dxgi {
            Subscription::Starts
        } else {
            bail!("Windows did not report a known Present return layout");
        };
        if !enable(runtime, &subscription.ids(runtime))? {
            warnings.push(format!(
                "The process did not confirm in time that its {} Present events are on. \
                 The first ones may be missing.",
                runtime.name()
            ));
        }
        Ok(subscription)
    };
    let dxgi = request(Runtime::Dxgi);
    let d3d9 = request(Runtime::D3d9);
    let mut is_taken = false;
    let mut available = |runtime: Runtime, result: Result<Subscription>| {
        result.unwrap_or_else(|error| {
            is_taken |= error.is::<SessionsTaken>();
            warnings.push(format!("{} capture unavailable. {error}.", runtime.name()));
            Subscription::Disabled
        })
    };
    let providers = Providers {
        dxgi: available(Runtime::Dxgi, dxgi),
        d3d9: available(Runtime::D3d9, d3d9),
    };
    if is_taken {
        warnings.push(format!("{FREE_A_SESSION}."));
    }
    if providers.dxgi == Subscription::Disabled && providers.d3d9 == Subscription::Disabled {
        let reasons = warnings.join(" ");
        if is_taken {
            return Err(SessionsTaken(reasons).into());
        }
        bail!("{reasons}");
    }
    Ok((providers, warnings))
}

/// What the thread needs from Windows.
pub(super) trait Host {
    /// The time on the clock of the events.
    fn now(&mut self) -> i64;
    fn target_exited(&mut self) -> bool;
    /// Whether ETW delivers no more events. Waits for that, but no longer than told.
    fn delivered(&mut self, patience: Duration) -> bool;
    /// What the caller wants by now. Waits for a wish, but no longer than told.
    fn wait(&mut self, control: &Control, patience: Duration) -> Request;
    /// Ends the trace session. ETW still delivers what its buffers hold. Returns its count of
    /// losses, or nothing if the session had ended before.
    fn end_session(&mut self) -> Result<Option<Lost>>;
    /// Ends the delivery. Returns the error that ended it before, if it was one.
    fn end_delivery(&mut self) -> Option<anyhow::Error>;
}

/// The caller's side of a capture.
pub(super) struct Worker {
    application: String,
    pid: u32,
    /// The whole window, which a stop makes shorter.
    span: Span,
    /// The clock of the events.
    clock: fn() -> i64,
    recorder: Arc<Mutex<Recorder>>,
    control: Arc<Control>,
    thread: Option<JoinHandle<Result<Session>>>,
}

impl Worker {
    #[cfg(windows)]
    pub(super) fn start(pid: u32, duration: Duration, monitor_only: bool) -> Result<Self> {
        let target = Target::open(pid)?;
        let application = target.name().unwrap_or_else(|| format!("Process {pid}"));

        let mut recorder = Recorder::new(pid, MAX_FRAMES, Providers::default());
        if monitor_only {
            recorder.ledger.keep_recent(MONITOR_EVENTS);
        }
        let recorder = Arc::new(Mutex::new(recorder));
        // The receiving end comes before the events, so that ETW never has to keep any for later.
        let controller = Controller::start()?;
        let consumer = Consumer::attach(&controller, Arc::clone(&recorder))?;
        let live = Live {
            controller,
            consumer,
            target,
            #[cfg(feature = "desktop")]
            preview: PreviewDelivery::default(),
        };
        let (providers, warnings) = subscribe(etw::registered_schema, |runtime, ids| {
            live.controller.enable(pid, runtime, ids)
        })?;
        lock(&recorder).providers = providers;
        let span = Span::new(etw::now(), duration, live.consumer.frequency)?;
        let job = Job {
            application,
            pid,
            duration,
            span,
            warnings,
        };
        Self::run(live, etw::now, recorder, job)
    }

    #[cfg(not(windows))]
    pub(super) fn start(_pid: u32, _duration: Duration, _monitor_only: bool) -> Result<Self> {
        bail!("The native collector needs Windows")
    }

    /// Records from the start of the span on. The clock is that of the host.
    pub(super) fn run(
        mut host: impl Host + Send + 'static,
        clock: fn() -> i64,
        recorder: Arc<Mutex<Recorder>>,
        job: Job,
    ) -> Result<Self> {
        let (application, pid, span) = (job.application.clone(), job.pid, job.span);
        lock(&recorder).begin(span.start, span.end);
        let control = Arc::new(Control::default());
        let thread = thread::Builder::new()
            .name("native-capture".to_owned())
            .spawn({
                let (recorder, control) = (Arc::clone(&recorder), Arc::clone(&control));
                move || supervise(&mut host, job, &recorder, &control)
            })
            .context("Could not start the thread of the capture")?;
        Ok(Self {
            application,
            pid,
            span,
            clock,
            recorder,
            control,
            thread: Some(thread),
        })
    }

    pub(super) fn stop(&self) {
        let now = (self.clock)();
        // The preview ends here, too. Of several stops the first one counts.
        lock(&self.recorder).cut(now);
        self.control.change(|request| {
            request.stopped.get_or_insert(now);
        });
    }

    pub(super) fn try_finish(&mut self) -> Option<Result<Session>> {
        if !self.thread.as_ref()?.is_finished() {
            return None;
        }
        let result = self.thread.take()?.join();
        Some(result.unwrap_or_else(|_| Err(anyhow!("The capture failed unexpectedly"))))
    }

    #[cfg(feature = "desktop")]
    pub(super) fn revision(&self) -> u64 {
        // Only the desktop polls the revision. Coalesce its requests even when the
        // current revision is cached and there are no fresh rows to paint yet.
        #[cfg(windows)]
        self.control.preview_wanted.store(true, Ordering::Relaxed);
        lock(&self.recorder).received
    }

    pub(super) fn preview(&self) -> Option<Run> {
        // A capture that failed leaves its events behind, but there is nothing to follow any more.
        if self.thread.as_ref()?.is_finished() {
            return None;
        }
        // Only a copy: the thread that receives the events waits meanwhile.
        let latest = lock(&self.recorder).preview.clone();
        timeline::preview(latest, &self.span, &self.application, self.pid)
    }

    /// Count tests, refusals and returns too. A blank preview alone cannot
    /// tell whether a process uses a supported runtime.
    pub(super) fn has_events(&self) -> bool {
        lock(&self.recorder).ledger.newest().is_some()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.control.change(|request| request.abandoned = true);
            // Without this wait, a program that exits now would leave the session behind.
            let _ = thread.join();
        }
    }
}

/// What the caller wants from the worker.
#[derive(Default)]
pub(super) struct Control {
    request: Mutex<Request>,
    changed: Condvar,
    #[cfg(all(windows, feature = "desktop"))]
    preview_wanted: AtomicBool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Request {
    /// When the caller asked to stop, on the clock of the events.
    pub stopped: Option<i64>,
    /// Nobody is left to take the recording.
    pub abandoned: bool,
}

impl Control {
    pub(super) fn change(&self, change: impl FnOnce(&mut Request)) {
        change(&mut lock(&self.request));
        self.changed.notify_all();
    }

    /// What the caller wants by now. Waits for a wish, but no longer than told.
    pub(super) fn wait(&self, patience: Duration) -> Request {
        let (request, _) = self
            .changed
            .wait_timeout_while(lock(&self.request), patience, |request| {
                *request == Request::default()
            })
            .unwrap_or_else(PoisonError::into_inner);
        *request
    }
}

/// What a capture is to become.
#[derive(Debug, Clone)]
pub(super) struct Job {
    pub application: String,
    pub pid: u32,
    /// What the caller asked for.
    pub duration: Duration,
    pub span: Span,
    /// What went wrong so far, in whole sentences.
    pub warnings: Vec<String>,
}

/// Follows a capture to its end and makes the recording. If this gives up before it has ended the
/// session, the drop of the host does.
pub(super) fn supervise(
    host: &mut impl Host,
    mut job: Job,
    recorder: &Mutex<Recorder>,
    control: &Control,
) -> Result<Session> {
    let mut request = Request::default();
    // `None` if there will be no recording. The recorder knows why.
    let ended: Option<(End, Span)> = loop {
        if request.abandoned {
            bail!("The capture was discarded");
        }
        let (fault, full) = {
            let recorder = lock(recorder);
            (recorder.fault.is_some(), recorder.ledger.full_at())
        };
        let session_ended = host.delivered(Duration::ZERO);
        let target_exited = host.target_exited();
        let signals = Signals {
            // Only now: what the process did until it exited was before this.
            now: host.now(),
            stopped: request.stopped,
            fault,
            full,
            session_ended,
            target_exited,
        };
        match job.span.step(&signals) {
            Step::Wait(patience) => request = host.wait(control, patience),
            Step::End(end) => break Some((end, job.span.cut(end, &signals))),
            Step::GiveUp => break None,
        }
    };
    if let Some((_, span)) = &ended {
        lock(recorder).cut(span.end);
    }

    // Whatever comes next, the session is not needed any longer.
    let mut lost = host.end_session().unwrap_or_else(|error| {
        job.warnings.push(format!("{error}."));
        None
    });
    let Some((end, span)) = ended else {
        bail!("{}", fault(recorder));
    };

    // The end of the session made ETW hand over what its buffers still held.
    let deadline = span.after(host.now(), DELIVERY_WAIT);
    while !host.delivered(DELIVERY_POLL) {
        if lock(&control.request).abandoned {
            bail!("The capture was discarded");
        }
        if host.now() >= deadline {
            // Windows' session counters cannot certify delivery to this
            // consumer. Preserve any positive loss evidence.
            lost = lost.filter(|counts| counts.events != 0 || counts.buffers != 0);
            job.warnings.push(
                "Windows did not deliver the last events in time. The last frames may be missing."
                    .to_owned(),
            );
            break;
        }
    }
    if let Some(error) = host.end_delivery() {
        job.warnings.push(format!("{error}."));
    }

    // One of the last events may have been the first that cannot be trusted.
    if lock(recorder).fault.is_some() {
        bail!("{}", fault(recorder));
    }
    let (ledger, notices, unreadable, providers) = {
        let mut recorder = lock(recorder);
        (
            recorder.take_ledger(),
            recorder.losses,
            recorder.unreadable,
            recorder.providers,
        )
    };
    // Only the drained ledger can confirm that the trace stayed silent. A
    // frame arriving with the final buffers always wins over a source switch.
    let silent = matches!(end, End::Complete | End::Stopped)
        && ledger.newest().is_none()
        && notices == 0
        && unreadable == 0
        && lost == Some(Lost::default())
        && job.warnings.is_empty();
    let result = timeline::session(
        ledger.close(),
        Outcome {
            application: job.application,
            pid: job.pid,
            duration: job.duration,
            span,
            end,
            lost,
            notices,
            providers,
            unreadable,
            warnings: job.warnings,
        },
    );
    if silent {
        return result.map_err(|error| {
            super::NoNativeEvents {
                covered_s: (span.end - span.start) as f64 / span.frequency as f64,
                reason: error.to_string(),
            }
            .into()
        });
    }
    result
}

/// Why there is no recording.
fn fault(recorder: &Mutex<Recorder>) -> &'static str {
    lock(recorder).fault.unwrap_or("The capture failed")
}

/// A capture on this PC. Its parts are dropped in this order: once the session has ended, the
/// receiving end is done by itself, and the ID of the process stays with it to the end.
#[cfg(windows)]
struct Live {
    controller: Controller,
    consumer: Consumer,
    target: Target,
    #[cfg(feature = "desktop")]
    preview: PreviewDelivery,
}

/// ETW's automatic one-second timer can leave a live readout several batches behind.
/// Only ask for a flush while a desktop is observing the recording. At most four a
/// second, on the owning worker, with no separate wakeup and no retry after failure.
#[cfg(all(windows, feature = "desktop"))]
#[derive(Default)]
struct PreviewDelivery {
    last: Option<std::time::Instant>,
    disabled: bool,
}

#[cfg(all(windows, feature = "desktop"))]
impl PreviewDelivery {
    fn due(&self, control: &Control, request: Request, now: std::time::Instant) -> bool {
        !self.disabled
            && request == Request::default()
            && self.last.is_none_or(|last| {
                now.saturating_duration_since(last) >= Duration::from_millis(250)
            })
            && control.preview_wanted.swap(false, Ordering::Relaxed)
    }

    fn finished(&mut self, start: std::time::Instant, end: std::time::Instant, success: bool) {
        self.last = Some(end);
        // Fall back to normal delivery if the system spends too long in this call.
        self.disabled =
            !success || end.saturating_duration_since(start) > Duration::from_millis(12);
    }
}

#[cfg(windows)]
impl Host for Live {
    fn now(&mut self) -> i64 {
        etw::now()
    }

    fn target_exited(&mut self) -> bool {
        self.target.exited()
    }

    fn delivered(&mut self, patience: Duration) -> bool {
        self.consumer.ended(patience)
    }

    fn wait(&mut self, control: &Control, patience: Duration) -> Request {
        let request = control.wait(patience);
        #[cfg(feature = "desktop")]
        {
            let now = std::time::Instant::now();
            if self.preview.due(control, request, now) {
                let ok = self.controller.flush_preview();
                self.preview.finished(now, std::time::Instant::now(), ok);
            }
        }
        request
    }

    fn end_session(&mut self) -> Result<Option<Lost>> {
        self.controller.stop()
    }

    fn end_delivery(&mut self) -> Option<anyhow::Error> {
        self.consumer.close();
        self.consumer.error()
    }
}

/// How a whole capture goes is tested in `super::tests`.
#[cfg(test)]
mod tests {
    use super::super::events::{D3D9, DXGI, described};
    use super::*;

    #[test]
    fn each_provider_gets_its_own_present_filter() {
        let mut requests = Vec::new();
        let (providers, warnings) = subscribe(
            |layout| Ok(described(layout)),
            |runtime, ids| {
                requests.push((runtime.provider(), ids.to_vec()));
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(requests, [(DXGI, vec![42, 43]), (D3D9, vec![1, 2])]);
        assert_eq!(providers.dxgi, Subscription::Calls);
        assert_eq!(providers.d3d9, Subscription::Calls);
        assert!(warnings.is_empty());
    }

    #[test]
    fn an_unknown_return_template_only_allows_the_dxgi_starts_fallback() {
        let mut requests = Vec::new();
        let (providers, warnings) = subscribe(
            |layout| {
                let mut schema = described(layout);
                if layout.identity.opcode == 2 {
                    schema.fields.clear();
                }
                Ok(schema)
            },
            |runtime, ids| {
                requests.push((runtime.provider(), ids.to_vec()));
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(requests, [(DXGI, vec![42])]);
        assert_eq!(providers.dxgi, Subscription::Starts);
        assert_eq!(providers.d3d9, Subscription::Disabled);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("D3D9 capture unavailable"));
    }

    #[test]
    fn an_unavailable_provider_never_disables_a_working_provider() {
        for unavailable in [Runtime::Dxgi, Runtime::D3d9] {
            let (providers, warnings) = subscribe(
                |layout| Ok(described(layout)),
                |runtime, _| {
                    ensure!(runtime != unavailable, "provider busy");
                    Ok(false)
                },
            )
            .unwrap();
            assert_eq!(providers.subscription(unavailable), Subscription::Disabled);
            assert_eq!(warnings.len(), 2);
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("provider busy"))
            );
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("did not confirm"))
            );
        }
        let error = subscribe(
            |layout| {
                let mut schema = described(layout);
                schema.identity.version += 1;
                Ok(schema)
            },
            |_, _| panic!("must never enable an unknown layout"),
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("DXGI capture unavailable"));
        assert!(message.contains("D3D9 capture unavailable"));
        assert!(!error.is::<SessionsTaken>());
    }

    #[test]
    fn taken_sessions_are_named_with_a_way_to_end_them() {
        let taken = || -> Result<bool> { Err(SessionsTaken("No place is left".into()).into()) };
        let error = subscribe(|layout| Ok(described(layout)), |_, _| taken()).unwrap_err();
        let message = error.to_string();
        assert!(error.is::<SessionsTaken>(), "{message}");
        assert_eq!(message.matches("No place is left.").count(), 2);
        for help in ["logman query -ets", "logman stop <name> -ets", "RustCapX-"] {
            assert_eq!(message.matches(help).count(), 1, "{message}");
            assert!(crate::native_capture::start_advice(&error).contains(help));
        }
        // One runtime that works is enough for a recording, which says the same.
        let (providers, warnings) = subscribe(
            |layout| Ok(described(layout)),
            |runtime, _| match runtime {
                Runtime::Dxgi => taken(),
                Runtime::D3d9 => Ok(true),
            },
        )
        .unwrap();
        assert_eq!(providers.dxgi, Subscription::Disabled);
        assert!(
            warnings[1].contains("logman stop <name> -ets"),
            "{warnings:?}"
        );

        let other = crate::native_capture::start_advice(&anyhow!("game.exe is protected"));
        assert!(other.contains("ETW access") && !other.contains("logman"));
        assert!(!other.contains("game.exe"));
    }

    #[cfg(all(windows, feature = "desktop"))]
    #[test]
    fn a_desktop_request_is_coalesced_throttled_and_never_flushes_on_stop() {
        let mut delivery = PreviewDelivery::default();
        let control = Control::default();
        let now = std::time::Instant::now();
        let active = Request::default();
        assert!(!delivery.due(&control, active, now));
        for _ in 0..10 {
            control.preview_wanted.store(true, Ordering::Relaxed);
        }
        assert!(delivery.due(&control, active, now));
        delivery.finished(now, now, true);
        let later = now + Duration::from_millis(250);
        assert!(!delivery.due(&control, active, later));
        control.preview_wanted.store(true, Ordering::Relaxed);
        assert!(!delivery.due(&control, active, now + Duration::from_millis(249)));
        assert!(!delivery.due(
            &control,
            Request {
                stopped: Some(1),
                ..active
            },
            later
        ));
        assert!(!delivery.due(
            &control,
            Request {
                abandoned: true,
                ..active
            },
            later
        ));
        assert!(delivery.due(&control, active, later));
    }

    #[cfg(all(windows, feature = "desktop"))]
    #[test]
    fn a_slow_or_failed_flush_leaves_delivery_to_the_windows_timer() {
        let now = std::time::Instant::now();
        for (cost, ok) in [(0, false), (13, true)] {
            let mut delivery = PreviewDelivery::default();
            delivery.finished(now, now + Duration::from_millis(cost), ok);
            let control = Control::default();
            control.preview_wanted.store(true, Ordering::Relaxed);
            assert!(!delivery.due(&control, Request::default(), now + FOREVER));
        }
    }

    /// Longer than any test may take.
    const FOREVER: Duration = Duration::from_secs(60);

    #[test]
    fn the_first_stop_counts() {
        let control = Control::default();
        for at in [500, 900] {
            control.change(|request| {
                request.stopped.get_or_insert(at);
            });
        }
        let request = control.wait(FOREVER);
        assert_eq!(request.stopped, Some(500));
        assert!(!request.abandoned);
    }

    #[test]
    fn a_request_wakes_the_worker() {
        let control = Control::default();
        let request = thread::scope(|scope| {
            let worker = scope.spawn(|| control.wait(FOREVER));
            control.change(|request| request.abandoned = true);
            worker.join().unwrap()
        });
        assert!(request.abandoned);
    }

    #[test]
    fn without_a_request_the_worker_goes_on() {
        let control = Control::default();
        assert_eq!(control.wait(Duration::ZERO), Request::default());
        assert_eq!(control.wait(Duration::from_millis(1)), Request::default());
    }
}
