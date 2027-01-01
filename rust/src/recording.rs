//! Join the opt-in sensor worker's clock to the chosen presentation stream.
//! A capture can start before any frame and the largest swap chain may arrive later.
//! In particular, the wall time of the first CSV line is not the frame's timestamp.
use crate::capture::{CaptureHandle, CaptureOptions};
use crate::model::{Run, SensorTrack, Session};
use crate::native_capture::NativeCapture;
use crate::{hwinfo, telemetry};
use std::time::{Duration, Instant};

/// Live sources have the same stop and completion contract in the desktop and CLI.
/// An omitted console executable never triggers an executable search.
pub(crate) enum ActiveCapture {
    Native(NativeCapture, String),
    Console(CaptureHandle),
}

impl ActiveCapture {
    pub(crate) fn start(
        pid: u32,
        duration: Duration,
        console: Option<std::path::PathBuf>,
        pc_latency: bool,
        monitor_only: bool,
    ) -> anyhow::Result<Self> {
        match console {
            Some(executable) => CaptureHandle::start_with_mode(
                CaptureOptions {
                    executable,
                    pid,
                    duration,
                    pc_latency,
                },
                monitor_only,
            )
            .map(Self::Console),
            None => {
                anyhow::ensure!(!pc_latency, "PC latency requires PresentMon");
                let started =
                    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, false);
                NativeCapture::start_with_mode(pid, duration, monitor_only)
                    .map(|h| Self::Native(h, started))
            }
        }
    }

    pub(crate) fn stop(&self) {
        match self {
            Self::Native(h, _) => h.stop(),
            Self::Console(h) => h.stop(),
        }
    }

    pub(crate) fn preview(&self) -> Option<Run> {
        match self {
            Self::Native(h, _) => h.preview(),
            Self::Console(h) => h.preview(),
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn revision(&self) -> u64 {
        match self {
            Self::Native(h, _) => h.revision(),
            Self::Console(h) => h.revision(),
        }
    }

    pub(crate) fn try_finish(&mut self) -> Option<anyhow::Result<Session>> {
        match self {
            Self::Native(h, started) => h.try_finish().map(|result| {
                result.map(|mut data| {
                    if data.created.is_empty() {
                        data.created.clone_from(started);
                    }
                    data
                })
            }),
            Self::Console(h) => h.try_finish(),
        }
    }
}

/// Immutable provider choices made for one capture. Each source is independent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sampling {
    pub(crate) interval: Duration,
    pub(crate) system: bool,
    pub(crate) hwinfo: bool,
    pub(crate) logical_cpu: bool,
    pub(crate) rustburner: Option<u32>,
}

impl Sampling {
    pub(crate) fn selected(
        interval_ms: u64,
        system: bool,
        hwinfo: bool,
        logical_cpu: bool,
    ) -> Option<Self> {
        (system || hwinfo || logical_cpu).then(|| Self {
            interval: Duration::from_millis(interval_ms.clamp(250, 5000)),
            system,
            hwinfo,
            logical_cpu,
            rustburner: None,
        })
    }

    // The same GPU, RAM and aggregate CPU readings must not be polled
    // twice. The optional per-processor counters are independent.
    pub(crate) fn for_capture(
        interval_ms: u64,
        system: bool,
        hwinfo: bool,
        logical_cpu: bool,
        rustburner: Option<u32>,
    ) -> Option<Self> {
        match rustburner {
            None => Self::selected(interval_ms, system, hwinfo, logical_cpu),
            Some(index) => Some(Self {
                interval: Duration::from_millis(interval_ms.clamp(250, 5000)),
                system: false,
                hwinfo: false,
                logical_cpu,
                rustburner: Some(index),
            }),
        }
    }

    fn shared_options(self, origin: Instant, monitor_only: bool) -> Option<hwinfo::Options> {
        self.hwinfo.then_some(hwinfo::Options {
            origin,
            interval: self.interval,
            monitor_only,
            // Opening a worker says nothing about which sensors will answer.
            // Even a working NVML does not supply every hotspot or fan reading.
            selection: hwinfo::Selection::Hardware,
        })
    }
}

/// Keep distinct provider keys. PCI addresses, adapter LUIDs and HWiNFO's
/// ordinal numbers are unrelated, even when the two labels both say GPU 0.
/// Label the additional measurements so a chart or an export can distinguish
/// them. The HUD and the efficiency calculation each choose a single source.
fn add_shared(tracks: &mut Vec<SensorTrack>, mut shared: Vec<SensorTrack>) {
    if !tracks.is_empty() {
        for track in &mut shared {
            track.name.push_str(" (HWiNFO)");
        }
    }
    tracks.extend(shared);
}

/// A sensor failure cannot discard a successful frame recording.
pub(crate) struct Readings {
    clock: SensorClock,
    began: Instant,
    system: Option<anyhow::Result<telemetry::Recorder>>,
    shared: Option<anyhow::Result<hwinfo::Recorder>>,
    logical: Option<anyhow::Result<crate::logical_cpu::Recorder>>,
    rustburner: Option<anyhow::Result<crate::rustburner::Recorder>>,
}

impl Readings {
    pub(crate) fn start(sources: Sampling, monitor_only: bool) -> Self {
        let began = Instant::now();
        let clock = SensorClock::start();
        let system = sources
            .system
            .then(|| telemetry::Recorder::start_at(began, sources.interval, monitor_only));
        let shared = sources
            .shared_options(began, monitor_only)
            .map(hwinfo::Recorder::start);
        let logical = sources
            .logical_cpu
            .then(|| crate::logical_cpu::Recorder::start(began, sources.interval, monitor_only));
        let rustburner = sources.rustburner.map(|index| {
            crate::rustburner::Recorder::start(began, sources.interval, monitor_only, index)
        });
        Self {
            began,
            clock,
            system,
            shared,
            logical,
            rustburner,
        }
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn latest(&self) -> Vec<SensorTrack> {
        let mut tracks = Vec::new();
        if let Some(Ok(recorder)) = &self.system {
            tracks.extend(recorder.latest());
        }
        if let Some(Ok(recorder)) = &self.shared {
            add_shared(&mut tracks, recorder.latest());
        }
        if let Some(Ok(recorder)) = &self.logical {
            tracks.extend(recorder.latest());
        }
        if let Some(Ok(recorder)) = &self.rustburner {
            tracks.extend(recorder.latest());
        }
        tracks
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn status(&self) -> Vec<String> {
        let mut notes = Vec::new();
        match &self.system {
            Some(Ok(recorder)) => notes.extend(recorder.status()),
            Some(Err(e)) => notes.push(format!("System sensors unavailable. {e}")),
            None => {}
        }
        match &self.logical {
            Some(Ok(recorder)) => notes.extend(recorder.status()),
            Some(Err(e)) => notes.push(format!("Logical CPU loads unavailable. {e}")),
            None => {}
        }
        match &self.rustburner {
            Some(Ok(recorder)) => notes.extend(recorder.status()),
            Some(Err(e)) => notes.push(format!("RustBurner unavailable. {e}")),
            None => {}
        }
        match &self.shared {
            Some(Err(e)) => notes.push(format!("HWiNFO unavailable. {e}")),
            Some(Ok(worker)) => {
                if let Some(problem) = worker.diagnostics().problem {
                    notes.push(format!("HWiNFO unavailable. {problem}."));
                }
            }
            None => {}
        }
        notes
    }
    pub(crate) fn finish(self, session: &mut Session) {
        let elapsed = self.began.elapsed();
        if let Some(Ok(recorder)) = &self.shared {
            recorder.request_stop();
        }
        if let Some(Ok(recorder)) = &self.logical {
            recorder.request_stop();
        }
        if let Some(Ok(recorder)) = &self.rustburner {
            recorder.request_stop();
        }
        let mut tracks = Vec::new();
        if let Some(source) = self.system {
            match source {
                Ok(recorder) => {
                    let (system, warnings) = recorder.finish_with_warnings();
                    if system.is_empty() && warnings.is_empty() {
                        session
                            .warnings
                            .push("System sensors returned no readings.".into());
                    }
                    session.warnings.extend(warnings);
                    tracks.extend(system);
                }
                Err(error) => session
                    .warnings
                    .push(format!("System sensors unavailable. {error}")),
            }
        }
        if let Some(shared) = self.shared {
            match shared {
                Ok(recorder) => {
                    let finished = recorder.finish();
                    session.warnings.extend(finished.warnings);
                    add_shared(&mut tracks, finished.tracks);
                }
                Err(error) => session
                    .warnings
                    .push(format!("HWiNFO unavailable. {error}")),
            }
        }
        if let Some(logical) = self.logical {
            match logical {
                Ok(recorder) => {
                    let (channels, warnings) = recorder.finish();
                    tracks.extend(channels);
                    session.warnings.extend(warnings);
                }
                Err(error) => session
                    .warnings
                    .push(format!("Logical CPU loads unavailable. {error}")),
            }
        }
        if let Some(source) = self.rustburner {
            match source {
                Ok(recorder) => {
                    let (channels, warnings) = recorder.finish();
                    tracks.extend(channels);
                    session.warnings.extend(warnings);
                }
                Err(error) => session
                    .warnings
                    .push(format!("RustBurner unavailable. {error}")),
            }
        }
        self.clock.attach(session, tracks, elapsed);
    }
}

/// Sensor time zero in performance-counter milliseconds. Absent on unsupported systems.
#[derive(Clone, Copy, Debug, Default)]
pub struct SensorClock(Option<f64>);

impl SensorClock {
    /// Call immediately before starting the sensor worker, only for an opted-in live capture.
    pub fn start() -> Self {
        Self(crate::capture::performance_clock_ms())
    }

    fn offset(self, run: &Run, elapsed: Duration) -> Option<f64> {
        let epoch = self.0?;
        let (t, qpc) = run
            .frames
            .iter()
            .find_map(|f| Some((f.time_s, f.qpc_ms.filter(|n| n.is_finite())?)))?;
        let offset = t + (epoch - qpc) / 1000.;
        // Reject an unrelated clock or unit instead of silently moving every sample out of range.
        (offset.is_finite() && offset.abs() <= elapsed.as_secs_f64() + 1.).then_some(offset)
    }
}

mod alignment;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, Sample};

    #[test]
    fn rustburner_is_opt_in_and_replaces_duplicate_hardware_queries() {
        assert_eq!(Sampling::for_capture(500, false, false, false, None), None);
        let rb = Sampling::for_capture(100, true, true, true, Some(2)).unwrap();
        assert_eq!(rb.rustburner, Some(2));
        assert_eq!(rb.interval, Duration::from_millis(250));
        assert!(rb.logical_cpu && !rb.system && !rb.hwinfo);
        let normal = Sampling::for_capture(500, true, true, false, None).unwrap();
        assert!(normal.system && normal.hwinfo && normal.rustburner.is_none());
    }

    fn run(base: f64, qpc_ms: f64) -> Run {
        Run {
            id: crate::model::StreamId {
                application: "Game.exe".into(),
                pid: 7,
                ..Default::default()
            },
            frames: (0..3)
                .map(|i| Frame {
                    time_s: base + i as f64 * 0.5,
                    qpc_ms: Some(qpc_ms + 500. * i as f64),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn samples() -> Vec<SensorTrack> {
        vec![SensorTrack {
            samples: (0..6)
                .map(|i| Sample {
                    time_s: i as f64 * 0.5,
                    value: Some(i as f64),
                })
                .collect(),
            ..Default::default()
        }]
    }

    #[test]
    fn csv_delay_and_trailing_buffer_drain_stay_out_of_the_measurements() {
        let mut session = Session {
            runs: vec![run(0., 11000.)],
            ..Default::default()
        };
        SensorClock(Some(10000.)).attach(&mut session, samples(), Duration::from_secs(4));
        let track = &session.runs[0].sensors[0];
        assert_eq!(track.samples.len(), 3);
        assert_eq!(
            track.samples[0],
            Sample {
                time_s: 0.,
                value: Some(2.)
            }
        );
        assert_eq!(
            track.samples[2],
            Sample {
                time_s: 1.,
                value: Some(4.)
            }
        );
        assert!(session.warnings.is_empty());
    }

    #[test]
    fn a_native_stream_uses_capture_origin_and_only_the_primary_gets_device_samples() {
        let mut first = run(0., 10000.);
        first.frames.truncate(1);
        let mut session = Session {
            runs: vec![first, run(0.5, 10500.)],
            ..Default::default()
        };
        SensorClock(Some(10000.)).attach(&mut session, samples(), Duration::from_secs(4));
        assert!(session.runs[0].sensors.is_empty());
        let track = &session.runs[1].sensors[0];
        assert_eq!(
            track.samples[0],
            Sample {
                time_s: 0.5,
                value: Some(1.)
            }
        );
        assert_eq!(track.samples.len(), 3);
    }

    #[test]
    fn a_swap_chain_change_keeps_both_histories_with_independent_local_clocks() {
        let mut second = run(0., 11_500.);
        second.id.swap_chain = "0x2".into();
        let mut session = Session {
            runs: vec![run(0., 10_000.), second],
            ..Default::default()
        };
        SensorClock(Some(10_000.)).attach(&mut session, samples(), Duration::from_secs(3));
        assert_eq!(session.runs[0].sensors[0].samples.len(), 3);
        let later = &session.runs[1].sensors[0].samples;
        assert_eq!(later.len(), 3);
        assert_eq!(
            later[0],
            Sample {
                time_s: 0.,
                value: Some(3.)
            }
        );
        assert_eq!(
            later[2],
            Sample {
                time_s: 1.,
                value: Some(5.)
            }
        );
        assert_eq!(session.runs[1].extras["sensor_offset_s"], -1.5);
        assert!(session.warnings.is_empty());
    }

    #[test]
    fn a_brief_overlap_preserves_the_second_stream_without_duplicating_readings() {
        let chain = |start: f64, interval: f64, frames: usize| {
            let mut stream = run(0., start);
            stream.frames = (0..frames)
                .map(|i| {
                    let ms = i as f64 * interval;
                    Frame {
                        time_s: ms / 1000.,
                        qpc_ms: Some(start + ms),
                        ..Default::default()
                    }
                })
                .collect();
            stream
        };
        let mut session = Session {
            runs: vec![chain(10_000., 10., 1001), chain(19_950., 50., 602)],
            ..Default::default()
        };
        let track = SensorTrack {
            samples: (0..=90)
                .map(|i| Sample {
                    time_s: i as f64 / 2.,
                    value: Some(i as f64),
                })
                .collect(),
            ..Default::default()
        };
        SensorClock(Some(10_000.)).attach(&mut session, vec![track], Duration::from_secs(45));
        let (a, b) = (
            &session.runs[0].sensors[0].samples,
            &session.runs[1].sensors[0].samples,
        );
        assert_eq!((a.len(), b.len()), (21, 60));
        assert_eq!(a.last().unwrap().value, Some(20.));
        assert!((b[0].time_s - 0.55).abs() < 1e-9);
        assert_eq!(b.last().unwrap().value, Some(80.));
        assert_eq!(
            a.iter().chain(b).map(|s| s.value).collect::<Vec<_>>(),
            (0..=80).map(|i| Some(i as f64)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_late_present_keeps_the_stall_but_yields_to_an_active_sibling() {
        let mut main = run(0., 10_000.);
        main.frames.push(Frame {
            time_s: 8.,
            qpc_ms: Some(18_000.),
            ..Default::default()
        });
        let mut session = Session {
            runs: vec![main, run(0., 13_000.)],
            ..Default::default()
        };
        let track = SensorTrack {
            samples: (0..=8)
                .map(|i| Sample {
                    time_s: i as f64,
                    value: Some(i as f64),
                })
                .collect(),
            ..Default::default()
        };
        SensorClock(Some(10_000.)).attach(&mut session, vec![track], Duration::from_secs(9));
        let times = |i: usize| {
            assert_eq!(session.runs[i].sensors.len(), 1);
            session.runs[i].sensors[0]
                .samples
                .iter()
                .map(|s| s.time_s)
                .collect::<Vec<_>>()
        };
        assert_eq!(times(0), [0., 1., 2., 5., 6., 7., 8.]);
        assert_eq!(times(1), [0., 1.]);
    }

    #[test]
    fn concurrent_or_unrelated_streams_never_claim_a_second_history() {
        let mut foreign = run(1.5, 11_500.);
        foreign.id.pid = 8;
        let mut session = Session {
            runs: vec![run(0., 10_000.), run(0., 10_300.), foreign, run(0., 1e12)],
            ..Default::default()
        };
        SensorClock(Some(10_000.)).attach(&mut session, samples(), Duration::from_secs(3));
        assert_eq!(session.runs[0].sensors[0].samples.len(), 3);
        assert!(session.runs[1].sensors.is_empty());
        assert!(session.runs[2..].iter().all(|r| r.sensors.is_empty()));
        assert!(
            session
                .warnings
                .iter()
                .any(|s| s.contains("3 of 6 sensor samples"))
        );
    }

    #[test]
    fn nonchronological_streams_keep_each_sample_at_most_once() {
        let mut session = Session {
            runs: vec![run(0., 11_500.), run(0., 10_000.), run(0., 10_000.)],
            ..Default::default()
        };
        SensorClock(Some(10_000.)).attach(&mut session, samples(), Duration::from_secs(3));
        assert_eq!(session.runs[0].sensors[0].samples[0].value, Some(3.));
        assert_eq!(session.runs[1].sensors[0].samples[0].value, Some(0.));
        assert!(session.runs[2].sensors.is_empty());
        assert_eq!(
            session
                .runs
                .iter()
                .flat_map(|r| &r.sensors)
                .map(|s| s.samples.len())
                .sum::<usize>(),
            6
        );
    }

    #[test]
    fn sensor_providers_are_selected_independently_and_only_on_request() {
        assert_eq!(Sampling::selected(500, false, false, false), None);
        let cores = Sampling::selected(500, false, false, true).unwrap();
        assert!(cores.logical_cpu && !cores.system && !cores.hwinfo);
        let shared = Sampling::selected(0, false, true, false).unwrap();
        assert!(shared.hwinfo && !shared.system);
        assert_eq!(shared.interval, Duration::from_millis(250));
        let local = Sampling::selected(u64::MAX, true, false, false).unwrap();
        assert!(local.system && !local.hwinfo);
        assert_eq!(local.interval, Duration::from_secs(5));
        let now = Instant::now();
        assert!(local.shared_options(now, false).is_none());
        let hw = shared.shared_options(now, true).unwrap();
        assert_eq!(hw.selection, hwinfo::Selection::Hardware);
        assert!(hw.monitor_only);
        let both = Sampling::selected(700, true, true, false).unwrap();
        assert!(!both.logical_cpu);
        let hw = both.shared_options(now, false).unwrap();
        assert_eq!(
            (hw.selection, hw.origin, hw.interval),
            (hwinfo::Selection::Hardware, now, Duration::from_millis(700))
        );
    }

    #[test]
    fn a_second_sensor_source_keeps_its_own_identity_and_never_doubles_power() {
        let power = |key: &str, watts: f64| SensorTrack {
            key: key.into(),
            name: "GPU Power".into(),
            unit: "W".into(),
            kind: "Power".into(),
            samples: vec![Sample {
                time_s: 0.,
                value: Some(watts),
            }],
        };
        let primary = power("/gpu-nvidia/0000:01:00.0/power/0", 240.);
        let shared = power("/gpu-hwinfo/0/power/power", 250.);
        let mut run = Run {
            sensors: vec![primary],
            ..Default::default()
        };
        add_shared(&mut run.sensors, vec![shared.clone()]);
        assert_eq!(run.sensors.len(), 2);
        assert_eq!(run.sensors[1].key, shared.key);
        assert_eq!(run.sensors[1].name, "GPU Power (HWiNFO)");
        assert_eq!(crate::sensors::gpu_power(&run), Some(&run.sensors[0]));
        run.sensors[0].samples[0].value = None;
        assert_eq!(crate::sensors::gpu_power(&run), Some(&run.sensors[1]));
        let mut alone = Vec::new();
        add_shared(&mut alone, vec![shared.clone()]);
        assert_eq!(alone, [shared]);
    }

    #[test]
    fn sensor_start_failures_never_erase_measured_frames() {
        let mut session = Session {
            runs: vec![run(0., 10_000.)],
            ..Default::default()
        };
        let original = session.runs.clone();
        let readings = Readings {
            began: Instant::now(),
            clock: SensorClock(Some(10_000.)),
            system: Some(Err(anyhow::anyhow!("system worker"))),
            shared: Some(Err(anyhow::anyhow!("shared worker"))),
            logical: Some(Err(anyhow::anyhow!("processor counters"))),
            rustburner: Some(Err(anyhow::anyhow!("RustBurner feed"))),
        };
        #[cfg(feature = "desktop")]
        {
            assert_eq!(readings.status().len(), 4);
            assert!(readings.latest().is_empty());
        }
        readings.finish(&mut session);
        assert_eq!(session.runs, original);
        assert_eq!(session.warnings.len(), 4);
        assert!(
            session
                .warnings
                .iter()
                .any(|w| w.contains("RustBurner feed"))
        );
    }

    #[test]
    fn wrong_clock_units_raise_a_warning_instead_of_erasing_the_whole_track() {
        let mut session = Session {
            runs: vec![run(0., 1e12)],
            ..Default::default()
        };
        SensorClock(Some(10000.)).attach(&mut session, samples(), Duration::from_secs(4));
        assert!(!session.warnings.is_empty());
        assert_eq!(session.runs[0].sensors[0].samples.len(), 3);
    }
}
