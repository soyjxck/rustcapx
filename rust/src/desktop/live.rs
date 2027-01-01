#[cfg(any(windows, test))]
mod detection;
mod game_key;
mod repeat;
mod transition;
use super::cues::{self, Cue};
use super::{
    Desktop, Page,
    playback::Playback,
    records::example,
    settings::{Preferences, Source, choice, path_row},
    theme::*,
};
use crate::{
    model::{Run, SensorTrack, Session},
    obs, overlay, platform, plots,
    recording::{ActiveCapture, Readings, Sampling},
};
use anyhow::{Context, Result, ensure};
use egui::{Align, Layout, Ui};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Freeze the source, permissions and destination when the countdown starts.
#[derive(Clone, PartialEq)]
struct Plan {
    source: Source,
    path: Option<PathBuf>,
    pid: u32,
    duration: Duration,
    pc_latency: bool,
    sensors: Option<Sampling>,
    obs: bool,
    monitor_only: bool,
    directory: PathBuf,
    sounds: bool,
    allow_hud: bool,
    attach_system: bool,
    details: Option<Box<Session>>,
}

impl Plan {
    fn setup(&self, hud_requested: Option<bool>) -> super::series::Setup {
        super::series::Setup {
            source: self.source,
            pid: self.pid,
            duration: self.duration,
            sensors: self.sensors,
            pc_latency: self.source == Source::PresentMon && self.pc_latency,
            hud_requested,
            obs_requested: self.obs,
            console: if self.source == Source::PresentMon {
                self.path.clone()
            } else {
                None
            },
        }
    }
}

fn console_path(path: &Path) -> Result<()> {
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(
        path.is_absolute() && path.is_file(),
        "Select an existing PresentMon console executable"
    );
    ensure!(
        filename.ends_with(".exe")
            && (filename.starts_with("presentmon") || filename.starts_with("cx-presentmon")),
        "Select the PresentMon console executable"
    );
    #[cfg(windows)]
    ensure!(
        matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))),
        "Select a local PresentMon executable"
    );
    Ok(())
}

enum Backend {
    Live(ActiveCapture),
    Replay(Box<Run>),
}
impl Backend {
    fn start(plan: &Plan) -> Result<Self> {
        let pid = plan.pid;
        let duration = plan.duration;
        match plan.source {
            Source::Native => Ok(Self::Live(ActiveCapture::start(
                pid,
                duration,
                None,
                false,
                plan.monitor_only,
            )?)),
            Source::PresentMon => {
                let executable = plan
                    .path
                    .clone()
                    .context("Select a trusted PresentMon console executable")?;
                console_path(&executable)?;
                Ok(Self::Live(ActiveCapture::start(
                    pid,
                    duration,
                    Some(executable),
                    plan.pc_latency,
                    plan.monitor_only,
                )?))
            }
            Source::Replay => Ok(Self::Replay(Box::new(example().runs.remove(0)))),
        }
    }

    fn stop(&self) {
        match self {
            Self::Live(h) => h.stop(),
            Self::Replay(_) => {}
        }
    }
    fn revision(&self, elapsed: f64) -> u64 {
        match self {
            Self::Live(h) => h.revision(),
            Self::Replay(r) => r.frames.partition_point(|f| f.time_s <= elapsed) as u64,
        }
    }
    fn preview(&self, elapsed: f64) -> Option<Run> {
        match self {
            Self::Live(h) => h.preview(),
            Self::Replay(r) => {
                let end = r.frames.partition_point(|f| f.time_s <= elapsed);
                let frames = r.frames[end.saturating_sub(1500)..end].to_vec();
                Some(Run {
                    id: r.id.clone(),
                    frames,
                    ..Default::default()
                })
            }
        }
    }
    fn finish(&mut self, elapsed: f64, duration: f64, stopping: bool) -> Option<Result<Session>> {
        match self {
            Self::Live(h) => h.try_finish(),
            Self::Replay(r) if elapsed >= duration || stopping => {
                let mut run = std::mem::take(r.as_mut());
                let end = elapsed.min(duration);
                run.frames.retain(|f| f.time_s <= end);
                for track in &mut run.sensors {
                    track.samples.retain(|s| s.time_s <= end);
                }
                Some(Ok(Session {
                    title: "Example replay".into(),
                    runs: vec![run],
                    ..Default::default()
                }))
            }
            _ => None,
        }
    }
}

/// ETW and PresentMon deliver in batches. Reuse the decoded preview until
/// another batch arrives. A stalled source must not advertise the last FPS
/// indefinitely on the overlay or in the OBS text output.
#[derive(Default)]
struct Preview {
    revision: Option<u64>,
    changed_s: f64,
    run: Option<Run>,
}

impl Preview {
    fn current(
        &mut self,
        revision: u64,
        elapsed: f64,
        load: impl FnOnce() -> Option<Run>,
    ) -> Option<&Run> {
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            self.run = load();
            self.changed_s = elapsed;
        }
        if elapsed - self.changed_s > 3.0 {
            None
        } else {
            self.run.as_ref()
        }
    }
}

struct Recording {
    probe: Option<transition::NativeProbe>,
    plan: Plan,
    automatic: bool,
    began: Instant,
    backend: Backend,
    recorder: Option<Readings>,
    feed: Option<obs::Feed>,
    stopping: bool,
    last_preview: Option<Instant>,
    preview: Preview,
    /// On the PresentMon backend this is empty until we receive a usable frame.
    recorded_s: Option<f64>,
    preferred_gpu: Option<String>,
    started_cue: bool,
    hud_requested: Option<bool>,
    #[cfg(windows)]
    last_display_check: Option<Instant>,
    fullscreen_corner: Option<[i32; 2]>,
    warnings: Vec<String>,
}

struct ResultSet {
    data: Session,
    automatic: bool,
    sounds: bool,
    setup: super::series::Setup,
    directory: PathBuf,
    simulated: bool,
    monitor_only: bool,
}

// Monitoring only retains a rolling preview. Keep a long session's timer out
// of the next benchmark and the saved recording preferences.
const MAX_MONITOR_S: u64 = 4 * 60 * 60;

type FolderCheck = (
    Instant,
    std::thread::JoinHandle<Result<Option<Box<Session>>>>,
);

#[derive(Default)]
pub(super) struct Live {
    pub sensors: bool,
    pub hwinfo: bool,
    pub rustburner: bool,
    pub rustburner_gpu: u32,
    pub logical_cpu: bool,
    pub obs_enabled: bool,
    pub hud: bool,
    #[cfg(windows)]
    pub follow_display: bool,
    pub minimized: bool,
    pub gpu_feed: overlay::GpuFeed,
    pub monitor_only: bool,
    pub monitor_duration_s: Option<u64>,
    native_retry: Option<transition::ApprovedConsole>,
    quick_pid: Option<u32>,
    resume_game: Option<game_key::Resume>,
    pub readout: overlay::Readout,
    pub(super) playback: Option<Playback>,
    pid: String,
    targets: Vec<platform::Target>,
    #[cfg(windows)]
    watch: Option<detection::Watch>,
    filter: String,
    countdown: Option<(Instant, Plan)>,
    repeat: Option<repeat::Repeat>,
    folder_check: Option<FolderCheck>,
    handoff: Option<(Plan, Duration)>,
    pub record_from_monitor: bool,
    active: Option<Recording>,
    idle_feed: Option<obs::Feed>,
}

impl Live {
    pub(super) fn rustburner_choice(&mut self, ui: &mut Ui, lang: super::language::Language) {
        if choice(
            ui,
            lang.text("Read RustBurner"),
            lang.text("Reuse CPU, RAM and GPU readings. Replaces the hardware and HWiNFO readers for this session."),
            &mut self.rustburner,
        ) && self.rustburner
        {
            self.sensors = false;
            self.hwinfo = false;
        }
        if self.rustburner {
            ui.horizontal_wrapped(|ui| {
                let label = ui.label(lang.text("RustBurner GPU"));
                ui.add(egui::DragValue::new(&mut self.rustburner_gpu).range(0..=31))
                    .labelled_by(label.id);
            });
            small(
                ui,
                lang.text("In RustBurner, enable sharing under Settings → Integrations."),
            );
        }
    }

    pub fn busy(&self) -> bool {
        self.recording() || self.countdown.is_some() || self.repeat.is_some()
    }
    pub fn recording(&self) -> bool {
        self.active.is_some() || self.playback.is_some()
    }
    #[cfg(windows)]
    pub(super) fn hud_target(&self) -> Option<[i32; 2]> {
        if !self.follow_display && self.quick_pid.is_none() {
            return None;
        }
        self.active.as_ref()?.fullscreen_corner
    }

    pub fn show_hud(&self) -> bool {
        self.hud
            && self.recording()
            && !self.playback.as_ref().is_some_and(Playback::ended)
            && self.active.as_ref().is_none_or(|r| r.plan.permits_hud())
    }

    /// Called only after stop on the real desktop's shutdown path. Never arm a
    /// countdown, start a backend, queue a benchmark or persist monitor data.
    pub fn recover(&mut self) -> Option<(PathBuf, Session)> {
        let done = self.poll().ok()??;
        (!done.monitor_only && !done.simulated).then_some((done.directory, done.data))
    }
    pub fn needs_repaint(&self) -> bool {
        self.playback
            .as_ref()
            .map_or_else(|| self.busy(), Playback::running)
    }
    pub fn replaying(&self) -> bool {
        self.playback.is_some()
            || self.repeat.as_ref().is_some_and(|r| r.replaying())
            || self
                .active
                .as_ref()
                .is_some_and(|r| r.plan.source == Source::Replay)
            || self
                .countdown
                .as_ref()
                .is_some_and(|(_, p)| p.source == Source::Replay)
    }
    pub(super) fn switching(&self) -> bool {
        self.handoff.is_some()
    }
    pub fn monitoring(&self) -> bool {
        self.active.as_ref().is_some_and(|r| r.plan.monitor_only)
            || self.countdown.as_ref().is_some_and(|(_, p)| p.monitor_only)
    }
    pub fn status(&self) -> String {
        if self.handoff.is_some() {
            "Switching to recording…".into()
        } else if let Some(playback) = &self.playback {
            playback.status()
        } else if let Some(status) = self.repeat.as_ref().and_then(|r| r.status(self)) {
            status
        } else if self.checking_folder() {
            "Checking folder…".into()
        } else if let Some((deadline, _)) = &self.countdown {
            format!(
                "Starts in {:.1}s",
                deadline
                    .saturating_duration_since(Instant::now())
                    .as_secs_f64()
            )
        } else if let Some(current) = &self.active {
            if current.stopping {
                "Finishing…".into()
            } else if current
                .probe
                .as_ref()
                .is_some_and(transition::NativeProbe::draining)
            {
                "Checking native events…".into()
            } else if current.plan.source == Source::PresentMon && current.recorded_s.is_none() {
                "Waiting for PresentMon…".into()
            } else {
                format!(
                    "{}  ·  {:.1}s",
                    current.plan.source.name(),
                    current.recorded_s.unwrap_or_default()
                )
            }
        } else {
            "Ready".into()
        }
    }
    pub fn stop(&mut self) {
        self.clear_game_monitor();
        if self.countdown.is_some() || self.handoff.is_some() {
            self.resume_game = None;
        }
        #[cfg(windows)]
        self.disarm_detection();
        self.cancel_handoff();
        self.repeat = None;
        self.record_from_monitor = false;
        self.countdown = None;
        if self.playback.take().is_some() {
            self.readout = Default::default();
        }
        if let Some(r) = &mut self.active
            && !r.stopping
        {
            r.stopping = true;
            r.backend.stop();
        }
    }
    // Used on every repaint. Defer filesystem and process checks to Start.
    fn target_pid(&self, prefs: &Preferences) -> Result<u32, &'static str> {
        if prefs.source == Source::Replay {
            return Ok(0);
        }
        if prefs.source == Source::PresentMon && prefs.presentmon.is_none() {
            return Err("Choose a PresentMon console executable first.");
        }
        match self.pid.trim().parse::<u32>() {
            Ok(0) | Err(_) => Err("Use Find windows or enter a positive process ID."),
            Ok(pid) if pid == std::process::id() => Err("Choose a window outside RustCapX."),
            Ok(pid) => Ok(pid),
        }
    }
    fn plan(&self, prefs: &Preferences) -> Result<Plan> {
        let pid = self.target_pid(prefs).map_err(anyhow::Error::msg)?;
        if prefs.source == Source::PresentMon {
            console_path(
                prefs
                    .presentmon
                    .as_deref()
                    .context("Select the PresentMon console executable first")?,
            )?;
        }
        Ok(self.options(prefs, pid))
    }

    fn options(&self, prefs: &Preferences, pid: u32) -> Plan {
        let replay = prefs.source == Source::Replay;
        Plan {
            source: prefs.source,
            path: self.monitor_console(prefs),
            pid,
            duration: Duration::from_secs(if self.monitor_only && !replay {
                self.monitor_duration_s
                    .unwrap_or(prefs.duration_s)
                    .clamp(1, MAX_MONITOR_S)
            } else {
                prefs.duration_s.clamp(1, if replay { 60 } else { 3600 })
            }),
            pc_latency: prefs.pc_latency,
            sensors: Sampling::for_capture(
                prefs.sensor_ms,
                self.sensors && !replay,
                self.hwinfo && !replay,
                self.logical_cpu && !replay,
                (self.rustburner && !replay).then_some(self.rustburner_gpu),
            ),
            obs: self.obs_enabled && !replay,
            monitor_only: self.monitor_only && !replay,
            directory: prefs.recordings.clone(),
            sounds: prefs.capture_sounds && !replay,
            allow_hud: prefs.show_hud_recording,
            attach_system: prefs.attach_system && !replay,
            details: None,
        }
    }
    fn arm(&mut self, prefs: &Preferences) -> Result<()> {
        ensure!(!self.busy(), "A capture is already in progress");
        #[cfg(windows)]
        self.disarm_detection();
        self.schedule(self.plan(prefs)?, Duration::from_secs(prefs.delay_s))
    }

    fn schedule(&mut self, plan: Plan, delay: Duration) -> Result<()> {
        ensure!(!self.busy(), "A capture is already in progress");
        if plan.saves() {
            ensure!(
                !self
                    .folder_check
                    .as_ref()
                    .is_some_and(|(_, worker)| !worker.is_finished()),
                "The last folder check is still pending. Check the destination and try again."
            );
            let directory = plan.directory.clone();
            let attach = plan.attach_system;
            let worker = std::thread::Builder::new()
                .name("rustcapx-recording-folder".into())
                .spawn(move || {
                    crate::storage::check_recording_folder(&directory)?;
                    Ok(attach.then(transition::system_details))
                })
                .context("Cannot start folder check")?;
            self.folder_check = Some((Instant::now(), worker));
        }
        self.countdown = Some((Instant::now() + delay, plan));
        self.readout = Default::default();
        Ok(())
    }

    fn checking_folder(&self) -> bool {
        self.folder_check.is_some()
            && self
                .countdown
                .as_ref()
                .is_some_and(|(_, plan)| !plan.monitor_only && plan.source != Source::Replay)
    }

    /// A cancelled or timed-out check must never launch a capture on late completion.
    fn folder_ready(&mut self) -> Result<bool> {
        if !self.checking_folder() {
            return Ok(true);
        }
        let (start, worker) = self.folder_check.as_ref().unwrap();
        if start.elapsed() >= Duration::from_secs(10) {
            self.countdown = None;
            anyhow::bail!("Folder check timed out. Recording was cancelled.");
        }
        if !worker.is_finished() {
            return Ok(false);
        }
        let (_, worker) = self.folder_check.take().unwrap();
        match worker
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("The folder check stopped unexpectedly")))
        {
            Ok(details) => {
                if let Some((_, plan)) = self.countdown.as_mut() {
                    plan.details = details;
                }
            }
            Err(e) => {
                self.countdown = None;
                return Err(e);
            }
        }
        Ok(true)
    }

    fn begin(&mut self, plan: Plan) -> Result<()> {
        let mut warnings = Vec::new();
        let began = Instant::now();
        let probe = transition::NativeProbe::new(&plan);
        let backend = Backend::start(&plan)?;
        let recorder = plan
            .sensors
            .map(|sources| Readings::start(sources, plan.monitor_only));
        let feed = if !plan.obs {
            None
        } else if self.idle_feed.as_ref().is_some_and(|feed| {
            feed.path().parent() == Some(plan.directory.as_path()) && feed.path().is_file()
        }) {
            self.idle_feed.take()
        } else {
            self.idle_feed = None;
            match std::fs::create_dir_all(&plan.directory)
                .map_err(anyhow::Error::from)
                .and_then(|_| obs::Feed::create(&plan.directory))
            {
                Ok(s) => Some(s),
                Err(e) => {
                    warnings.push(format!("OBS text unavailable. {e}"));
                    None
                }
            }
        };
        self.active = Some(Recording {
            probe,
            automatic: self.repeat.is_some(),
            hud_requested: Some(self.hud && plan.permits_hud()),
            plan,
            began,
            backend,
            recorder,
            feed,
            stopping: false,
            last_preview: None,
            preview: Preview::default(),
            recorded_s: None,
            preferred_gpu: None,
            started_cue: false,
            #[cfg(windows)]
            last_display_check: None,
            fullscreen_corner: None,
            warnings,
        });
        Ok(())
    }

    fn poll(&mut self) -> Result<Option<ResultSet>> {
        if let Some(playback) = &mut self.playback {
            playback.set_gpu_feed(self.gpu_feed);
            playback.tick(Instant::now(), &mut self.readout);
            return Ok(None);
        }
        if !self.folder_ready()? {
            return Ok(None);
        }
        if let Some((deadline, _)) = &self.countdown
            && Instant::now() >= *deadline
        {
            let (_, mut plan) = self.countdown.take().unwrap();
            if let Some(repeat) = &self.repeat {
                let details = plan.details.take();
                repeat.check_start(&plan)?;
                plan.details = details;
            }
            self.begin(plan)?;
        }
        self.probe_native_monitor();
        let Some(r) = &mut self.active else {
            return Ok(None);
        };
        if r.plan.saves()
            && !r.stopping
            && r.hud_requested != Some(self.hud && r.plan.permits_hud())
        {
            r.hud_requested = None;
        }
        let elapsed = r.began.elapsed().as_secs_f64();
        let target = r.plan.duration.as_secs_f64();
        if let Some(result) = r.backend.finish(elapsed, target, r.stopping) {
            let mut done = self.active.take().unwrap();
            if let Some(mut feed) = done.feed.take() {
                match feed.pause() {
                    Ok(()) => self.idle_feed = Some(feed),
                    Err(e) => done
                        .warnings
                        .push(format!("Could not clear the OBS text file. {e}")),
                }
            }
            self.readout = Default::default();
            if self.retry_monitor(&mut done, &result)? {
                return Ok(None);
            }
            self.record_from_monitor = false;
            self.clear_game_monitor();
            let mut data = result?;
            ensure!(
                data.runs.iter().any(|r| !r.frames.is_empty()),
                "No frames arrived during this recording"
            );
            if !done.plan.monitor_only
                && let Some(recorder) = done.recorder.take()
            {
                recorder.finish(&mut data);
            }
            data.warnings.extend(done.warnings);
            if done.plan.saves() {
                // A requested HUD may be occluded. Do not claim it was visible.
                data.metadata
                    .entry("rustcapx_desktop".to_owned())
                    .or_insert_with(|| {
                        serde_json::json!({
                            "hud_requested": match done.hud_requested {
                                Some(true) => "on",
                                Some(false) => "off",
                                None => "changed",
                            },
                            "obs_requested": done.plan.obs,
                        })
                    });
            }
            if let Some(details) = done.plan.details.take() {
                transition::attach(&mut data, *details);
            }
            if data.created.is_empty() {
                data.created = chrono::Local::now().to_rfc3339();
            }
            return Ok(Some(ResultSet {
                data,
                automatic: done.automatic,
                sounds: done.plan.sounds,
                setup: done.plan.setup(done.hud_requested),
                directory: done.plan.directory,
                simulated: done.plan.source == Source::Replay,
                monitor_only: done.plan.monitor_only,
            }));
        }
        // Capture remains active in the worker. Avoid fetching and sorting
        // rolling samples if no visible UI or text feed needs them.
        let pending_cue = !r.started_cue && r.plan.sounds && r.plan.saves() && !r.stopping;
        if self.minimized && !(self.hud && r.plan.permits_hud()) && r.feed.is_none() && !pending_cue
        {
            return Ok(None);
        }
        if r.last_preview
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(150))
        {
            r.last_preview = Some(Instant::now());
            // The console receives batches on a delay. Its recording spans the first to
            // last accepted row, even if the active preview moves to another swap chain.
            // Keep wall time for detecting a stalled feed and scheduling future updates.
            r.recorded_s = match &r.backend {
                Backend::Live(ActiveCapture::Console(console)) => console.recorded_seconds(),
                _ => Some(elapsed),
            };
            let recorded_s = r.recorded_s.unwrap_or_default();
            let recent = r.preview.current(r.backend.revision(elapsed), elapsed, || {
                r.backend.preview(elapsed)
            });
            if pending_cue && recent.is_some_and(|run| !run.frames.is_empty()) {
                r.started_cue = true;
                cues::play(Cue::Started);
            }
            #[cfg(windows)]
            if self.hud
                && r.plan.source != Source::Replay
                && r.plan.permits_hud()
                && r.last_display_check
                    .is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
            {
                r.last_display_check = Some(Instant::now());
                r.fullscreen_corner = platform::fullscreen_corner(r.plan.pid);
            }
            let mut readings = if let Backend::Replay(run) = &r.backend {
                super::playback::preview_readings(run, elapsed)
            } else {
                r.recorder.as_ref().map(|s| s.latest()).unwrap_or_default()
            };
            self.gpu_feed.filter(&mut readings);
            self.readout = overlay::Readout::live(
                recent,
                &readings,
                recorded_s,
                r.recorded_s.is_some() && !r.plan.monitor_only && r.plan.source != Source::Replay,
                &mut r.preferred_gpu,
            );
            // A stalled feed can retain FPS for up to three seconds.
            // PC latency is only valid in its own one-second window.
            if elapsed - r.preview.changed_s > 1.0 {
                self.readout.latency_ms = None;
            }
            if let Some(feed) = &mut r.feed {
                let v = &self.readout;
                let stats = obs::Stats {
                    fps: v.fps,
                    p1: v.p1,
                    frame_ms: v.intervals_ms.last().copied(),
                    gpu_w: v.gpu_w,
                    gpu_c: v.gpu_c,
                    gpu_pct: v.gpu_pct,
                    cpu_pct: v.cpu_pct,
                    elapsed_s: recorded_s,
                };
                if let Err(e) = feed.publish_live(&stats) {
                    r.warnings.push(format!("OBS output stopped. {e}"));
                    r.feed = None;
                }
            }
        }
        Ok(None)
    }
}

fn readout(
    run: Option<&Run>,
    readings: &[SensorTrack],
    elapsed: f64,
    recording: bool,
) -> overlay::Readout {
    overlay::Readout::recent(run, readings, elapsed, recording)
}

fn timer_label(seconds: u64) -> String {
    if seconds >= 3600 && seconds.is_multiple_of(3600) {
        format!("{}h", seconds / 3600)
    } else if seconds >= 300 && seconds.is_multiple_of(60) {
        format!("{}m", seconds / 60)
    } else {
        format!("{seconds}s")
    }
}

/// Show the effective duration without rewriting a longer live setting when
/// switching to a replay. Only an explicit edit or preset changes the value.
fn seconds_control(
    ui: &mut Ui,
    label: &str,
    value: &mut u64,
    range: std::ops::RangeInclusive<u64>,
    presets: &[u64],
) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(81., 28.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_width(81.);
                ui.label(label);
            },
        );
        ui.spacing_mut().item_spacing.x = 5.;
        ui.horizontal_wrapped(|ui| {
            let mut display = (*value).clamp(*range.start(), *range.end());
            if ui
                .add_sized(
                    egui::vec2(68., 28.),
                    egui::DragValue::new(&mut display)
                        .range(range.clone())
                        .suffix(" s"),
                )
                .changed()
            {
                *value = display;
            }
            for &t in presets.iter().filter(|t| range.contains(t)) {
                if option(ui, &timer_label(t), t == display).clicked() {
                    *value = t;
                }
            }
        });
    });
}

impl Desktop {
    fn overlay_toggle(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        if self.opaque {
            small(
                ui,
                lang.text(
                    "The external overlay is unavailable in opaque mode. The editor still works.",
                ),
            );
        } else {
            choice(
                ui,
                lang.text("External overlay"),
                lang.text("A separate, click-through window for capture, monitoring or replay. Exclusive fullscreen may hide it."),
                &mut self.live.hud,
            );
            if !self.live.hud {
                self.live.stop_game_monitor();
            }
            #[cfg(windows)]
            if self.live.hud && !self.live.replaying() && self.prefs.source != Source::Replay {
                ui.checkbox(&mut self.live.follow_display, lang.text("Follow a borderless game across displays"))
                    .on_hover_text("While the selected window has focus and fills a display, use that display. Otherwise use the monitor selected in the editor.");
            }
        }
    }

    pub(super) fn toggle_capture(&mut self) {
        self.toggle_for_target(false);
    }

    fn toggle_for_target(&mut self, foreground: bool) {
        if self.live.handoff.is_some() {
            self.live.cancel_handoff();
            self.inform("Recording cancelled. Finishing monitoring without saving.");
            return;
        }
        if self.live.busy() {
            if self.live.active.as_ref().is_some_and(|r| r.stopping) {
                self.inform(
                    "Still finishing the previous capture. Start again once it has been saved.",
                );
                return;
            }
            self.live.stop();
            return;
        }
        if self.pacer.timer_active() {
            self.inform("Wait for the two-second timer check to finish before starting a capture.");
            return;
        }
        if let Err(e) = self.arm_benchmark(foreground) {
            self.capture_failure(
                e,
                self.prefs.capture_sounds && self.prefs.source != Source::Replay,
            );
        }
    }

    pub(super) fn advance_capture(&mut self) {
        self.advance_repetitions();
        let sounds = self.live.sound_enabled();
        self.live.revoke_unselected(&self.prefs);
        match self.live.poll() {
            Ok(None) => {
                if let Some(r) = &self.live.active
                    && !r.plan.monitor_only
                {
                    self.live.readout.history =
                        self.series.history(Some(&r.plan.setup(r.hud_requested)));
                }
            }
            Ok(Some(done)) if done.monitor_only && self.live.handoff.is_some() => {
                if self.modal() {
                    self.live.cancel_handoff();
                    self.inform("Recording cancelled while a dialog was open.");
                } else if let Err(e) = self.live.start_handoff() {
                    self.capture_failure(e, sounds);
                }
            }
            Ok(Some(done)) if done.monitor_only => {
                let warnings = done.data.warnings;
                if warnings.is_empty() {
                    self.inform("Monitoring finished. No record was saved.");
                } else {
                    self.inform(format!(
                        "Monitoring finished without saving a record. {}",
                        warnings.join(" ")
                    ));
                }
            }
            Ok(Some(done)) => {
                let id = self.insert(done.data, None, !done.simulated, done.simulated);
                if done.simulated {
                    self.inform("Example replay finished. No recording was written.");
                } else {
                    let save = if done.sounds {
                        super::records::Job::SaveWithCue
                    } else {
                        super::records::Job::Save
                    };
                    self.jobs
                        .push(save(id, done.directory, self.selected().data.clone()));
                    self.inform("Recording finished. Saving a new file…");
                }
                // A stopped automatic capture still belongs in the library, but
                // must not bypass its cancelled review as a manual measurement.
                if !done.automatic || self.live.repeat.is_some() {
                    self.queue_series(done.setup);
                }
                self.return_to_game();
            }
            Err(e) => {
                self.live.resume_game = None;
                self.live.clear_game_monitor();
                self.capture_failure(e, sounds)
            }
        }
    }

    fn target_selector(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.text("Process ID"));
            ui.add(
                field(&mut self.live.pid)
                    .hint_text("PID")
                    .desired_width(95.)
                    .char_limit(10),
            );
            if ui.button(lang.text("Find windows")).clicked() {
                match platform::targets() {
                    Ok(targets) => {
                        if targets.is_empty() {
                            self.inform(
                                "No application windows found. You can enter a process ID.",
                            );
                        }
                        self.live.targets = targets;
                    }
                    Err(e) => self.fail(e),
                }
            }
            if !self.live.targets.is_empty() {
                ui.add(
                    field(&mut self.live.filter)
                        .hint_text(lang.text("Filter windows"))
                        .desired_width(165.),
                );
                if ui.small_button(lang.text("Clear list")).clicked() {
                    self.live.targets.clear();
                    self.live.filter.clear();
                }
            }
        });
        if !self.live.targets.is_empty() {
            let term = self.live.filter.trim().to_lowercase();
            egui::ScrollArea::vertical()
                .id_salt("windows")
                .max_height(138.)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for t in &self.live.targets {
                        let name = format!("{}   ·   {}   ·   {}", t.pid, t.name, t.title);
                        if !term.is_empty() && !name.to_lowercase().contains(&term) {
                            continue;
                        }
                        let pid = t.pid.to_string();
                        if ui
                            .add(egui::Button::selectable(self.live.pid == pid, name).truncate())
                            .clicked()
                        {
                            self.live.pid = pid;
                        }
                    }
                });
        }
    }

    pub(super) fn capture_page(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let pal = colors(ui);
        let busy = self.live.busy();
        #[cfg(windows)]
        {
            let browse = panel(ui)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.game_media.show(ui, !busy, &|s| lang.text(s))
                })
                .inner;
            if browse {
                let result = self.picker(platform::select_folder);
                self.game_media.folder_picked(result);
            }
        }
        if busy {
            let v = &self.live.readout;
            metric_row(
                ui,
                &[
                    (
                        lang.text("Present FPS"),
                        number(v.fps, 1),
                        "fps",
                        lang.text("Recent valid presentation intervals"),
                    ),
                    (
                        if v.stats_timing == crate::model::Timing::Display {
                            lang.text("Display P1")
                        } else {
                            lang.text("Present P1")
                        },
                        number(v.p1, 1),
                        "fps",
                        lang.text("First percentile of recent rates"),
                    ),
                    (
                        lang.text("GPU power"),
                        number(v.gpu_w, 1),
                        "W",
                        lang.text("Latest available power"),
                    ),
                    (
                        lang.text("Elapsed"),
                        format!("{:.1}", v.elapsed_s),
                        "s",
                        lang.text("Recording duration"),
                    ),
                ],
            );
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section(ui, lang.text("Recent Present intervals"));
                if self.live.active.as_ref().is_some_and(|r| r.plan.source == Source::PresentMon
                    && r.recorded_s.is_none() && !r.stopping) {
                    ui.colored_label(pal.gold, "Waiting for PresentMon. The first batch can take several seconds. Stopping now may leave no frames to save.");
                } else if v.intervals_ms.is_empty() {
                    small(ui, lang.text("Waiting for frame events…"));
                } else {
                    let mut x = 0.;
                    let intervals = v
                        .intervals_ms
                        .iter()
                        .map(|&ms| {
                            x += ms / 1000.;
                            (x, ms)
                        })
                        .collect::<Vec<_>>();
                    plots::timeline(ui, "live", &intervals, "ms", pal.trace, 155., &mut None);
                }
                if let Some(record) = &self.live.active {
                    let percent = record.recorded_s.unwrap_or_default() as f32 / record.plan.duration.as_secs_f32();
                    ui.add(
                        egui::ProgressBar::new(percent.clamp(0., 1.))
                            .fill(pal.trace)
                            .desired_height(5.),
                    );
                    for warning in &record.warnings {
                        ui.colored_label(pal.gold, warning);
                    }
                    if let Some(readings) = &record.recorder {
                        for warning in readings.status() {
                            ui.colored_label(pal.gold, warning);
                        }
                    }
                }
            });
        }
        if self.live.playback.is_some() {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.playback_controls(ui);
                self.overlay_toggle(ui);
            });
            return;
        }
        if ui.available_width() >= 950. && !busy {
            ui.columns(2, |cols| {
                self.capture_source(&mut cols[0], false);
                self.capture_options(&mut cols[1]);
            });
            if !self.live.busy() {
                self.replay_panel(ui);
            }
        } else {
            self.capture_source(ui, busy);
            if !self.live.busy() {
                self.replay_panel(ui);
            }
            self.capture_options(ui);
        }
        self.series_panel(
            ui,
            self.prefs.source != Source::Replay && self.live.monitor_only,
        );
    }

    fn replay_panel(&mut self, ui: &mut Ui) {
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.playback_controls(ui);
        });
    }

    fn capture_source(&mut self, ui: &mut Ui, busy: bool) {
        let lang = self.prefs.language;
        let pal = colors(ui);
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if busy {
                // Keep Stop close to the live plot and show the frozen plan.
                // Editing preferences elsewhere never changes a running backend.
                ui.horizontal_wrapped(|ui| {
                    badge(ui, &self.live.status(), if self.live.replaying() { pal.alternate } else { pal.red });
                    let plan = self.live.active.as_ref().map(|r| &r.plan)
                        .or_else(|| self.live.countdown.as_ref().map(|(_, plan)| plan));
                    if let Some(plan) = plan {
                        if plan.source != Source::Replay {
                            small(ui, format!("PID {}", plan.pid));
                        }
                        small(ui, format!("{} planned", timer_label(plan.duration.as_secs())));
                        if plan.monitor_only {
                            badge(ui, lang.text("Monitor only"), pal.neutral);
                            #[cfg(windows)]
                            if self.live.watch.is_some() {
                                small(ui, "Auto · Stop disables auto-monitoring");
                            }
                        }
                    }
                });
            } else {
                section(ui, lang.text("Frame source"));
                ui.horizontal_wrapped(|ui| {
                    for mode in [Source::Native, Source::PresentMon, Source::Replay] {
                        if option(ui, lang.text(mode.name()), mode == self.prefs.source).clicked() {
                            self.prefs.source = mode;
                        }
                    }
                });
                match self.prefs.source {
                    Source::Native => {
                        small(ui, lang.text("DXGI and Direct3D 9 Present calls. Requires Windows trace access. For display timing, try a compatible PresentMon console."));
                    }
                    Source::PresentMon => {
                        small(ui, lang.text("Choose a trusted PresentMon console. It runs when you start a capture and needs Windows trace access."));
                        if path_row(ui, lang.text("Console executable"), self.prefs.presentmon.as_deref(), lang.text("Choose file")) {
                            self.choose_exe();
                        }
                        ui.checkbox(&mut self.prefs.pc_latency, lang.text("Request instrumented PC latency when available"));
                    }
                    Source::Replay => {
                        small(ui, lang.text("Practice with a synthetic trace for up to 60 seconds. No target, sensor readings or output files."));
                    }
                }
                if self.prefs.source != Source::Replay {
                    ui.separator();
                    self.target_selector(ui);
                    ui.horizontal_wrapped(|ui| {
                        if option(ui, lang.text("Record"), !self.live.monitor_only).clicked() {
                            self.live.monitor_only = false;
                        }
                        if option(ui, lang.text("Monitor only"), self.live.monitor_only).clicked() {
                            self.live.monitor_only = true;
                        }
                        small(ui, if self.live.monitor_only {
                            lang.text("Discard readings on stop.")
                        } else {
                            lang.text("Save after capture.")
                        });
                    });
                }
                #[cfg(windows)]
                if self.prefs.source == Source::Native && self.live.monitor_only {
                    self.automatic_control(ui);
                    self.monitor_retry_control(ui);
                } else {
                    self.live.disarm_detection();
                }
                ui.separator();
                if self.prefs.source != Source::Replay && self.live.monitor_only {
                    let duration = self.live.monitor_duration_s.get_or_insert(self.prefs.duration_s);
                    seconds_control(ui, lang.text("Monitor for"), duration, 1..=MAX_MONITOR_S, &[300, 1800, 3600, MAX_MONITOR_S]);
                } else {
                    let limit = if self.prefs.source == Source::Replay { 60 } else { 3600 };
                    seconds_control(ui, lang.text("Duration"), &mut self.prefs.duration_s, 1..=limit, &[15, 30, 60, 120]);
                }
                seconds_control(ui, lang.text("Start delay"), &mut self.prefs.delay_s, 0..=60, &[0, 3, 5, 10]);
                ui.separator();
            }
            ui.horizontal_wrapped(|ui| {
                let replay = self.prefs.source == Source::Replay;
                let automatic = self.series.repetitions().filter(|_| replay || !self.live.monitor_only);
                let text = if busy {
                    if self.live.handoff.is_some() {
                        lang.text("Cancel recording")
                    } else if self.live.repeat.is_some() {
                        lang.text("Stop series")
                    } else if self.live.countdown.is_some() {
                        lang.text("Cancel countdown")
                    } else if self.live.replaying() {
                        lang.text("Stop replay")
                    } else if self.live.monitoring() {
                        lang.text("Stop monitoring")
                    } else {
                        lang.text("Stop capture")
                    }
                } else if automatic.is_some() {
                    if replay { "Start replay series" } else { "Start series" }
                } else if replay {
                    lang.text("Start replay")
                } else if self.live.monitor_only {
                    lang.text("Start monitoring")
                } else {
                    lang.text("Start capture")
                };
                let needs_input = if busy { None } else { self.live.target_pid(&self.prefs).err() };
                let button = if busy { action(ui, text).fill(pal.red) } else { action(ui, text) };
                if ui.add_enabled(needs_input.is_none(), button).clicked() {
                    self.toggle_capture();
                }
                if !busy && let Some(runs) = automatic {
                    let left = runs.total - runs.completed;
                    if left == 1 {
                        small(ui, "Final run");
                    } else {
                        small(ui, format!("{left} runs left · {} s pause", runs.pause.as_secs()));
                    }
                }
                if self.live.can_record_monitor()
                    && ui.add(action(ui, lang.text("Start recording"))).on_hover_text(
                        lang.text("Discard the monitoring preview, then record the same PID using the recording timer and start delay.")
                    ).clicked() {
                    self.record_monitor();
                }
                if let Some(hint) = needs_input {
                    small(ui, hint);
                }
                if self.hotkeys.is_some() {
                    small(ui, self.prefs.shortcuts.capture.to_string());
                }
                if !replay && self.live.monitor_only
                    && self.live.active.as_ref().map_or(self.live.obs_enabled, |r| r.plan.obs)
                {
                    small(ui, lang.text("OBS text output remains enabled."));
                }
            });
            if self.hotkeys.is_some() && !busy && self.prefs.auto_target && self.prefs.source != Source::Replay {
                small(ui, lang.text("The shortcut targets the foreground window. The Start button uses the selected PID."));
            }
            if self.hotkeys.is_some() && self.live.can_record_monitor() {
                ui.checkbox(&mut self.live.record_from_monitor, format!(
                    "Use the capture shortcut to record this PID for {} instead of stopping monitoring",
                    timer_label(self.prefs.duration_s.clamp(1, 3600))
                ));
            }
        });
    }

    fn capture_options(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        let replay = self.prefs.source == Source::Replay;
        let busy = self.live.busy();
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(
                ui,
                if replay {
                    lang.text("Replay options")
                } else if self.live.monitor_only {
                    lang.text("Monitoring options")
                } else {
                    lang.text("Recording options")
                },
            );
            self.overlay_toggle(ui);
            if !replay {
                if self.live.hud {
                    let plan = self.live.active.as_ref().map(|r| &r.plan)
                        .or_else(|| self.live.countdown.as_ref().map(|(_, plan)| plan));
                    if !plan.map_or(self.live.monitor_only || self.prefs.show_hud_recording, Plan::permits_hud) {
                        small(ui, lang.text("The overlay pauses during recordings. Enable it in Settings to keep it visible."));
                    } else if self.live.active.as_ref().is_some_and(|r| r.fullscreen_corner.is_some()) {
                        small(ui, "The window fills its display. If the HUD is hidden, try borderless or windowed mode.");
                    }
                }
                ui.add_enabled_ui(!busy, |ui| {
                    if choice(
                        ui,
                        lang.text("Read hardware sensors"),
                        lang.text("Include available CPU, memory and GPU data."),
                        &mut self.live.sensors,
                    ) && self.live.sensors {
                        self.live.rustburner = false;
                    }
                    if choice(
                        ui,
                        lang.text("Read HWiNFO"),
                        lang.text("Requires shared memory enabled in HWiNFO."),
                        &mut self.live.hwinfo,
                    ) && self.live.hwinfo {
                        self.live.rustburner = false;
                    }
                    self.live.rustburner_choice(ui, lang);
                    choice(
                        ui,
                        lang.text("Logical CPU loads"),
                        lang.text("Up to 128 processors at one-second intervals or slower."),
                        &mut self.live.logical_cpu,
                    );
                    choice(
                        ui,
                        lang.text("OBS text output"),
                        lang.text("Write to a local folder outside cloud sync."),
                        &mut self.live.obs_enabled,
                    );
                    ui.separator();
                    if path_row(
                        ui,
                        lang.text("Recordings folder"),
                        Some(&self.prefs.recordings),
                        lang.text("Change folder"),
                    ) {
                        self.choose_folder();
                    }
                });
                if self.live.obs_enabled
                    && let Some(feed) = self
                        .live
                        .active
                        .as_ref()
                        .and_then(|r| r.feed.as_ref())
                        .or(self.live.idle_feed.as_ref())
                    && path_row(ui, lang.text("OBS file"), Some(feed.path()), lang.text("Copy path"))
                {
                    ui.ctx()
                        .copy_text(feed.path().to_string_lossy().into_owned());
                }
            }
        });
    }

    pub(super) fn overlay_page(&mut self, ui: &mut Ui) {
        let lang = self.prefs.language;
        #[cfg(windows)]
        if !self.opaque {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.game_key_control(ui);
                if !self.live.busy() {
                    self.monitor_retry_control(ui);
                }
            });
        }
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.overlay_toggle(ui);
            ui.horizontal_wrapped(|ui| {
                badge(
                    ui,
                    if self.live.replaying() {
                        lang.text("Replay")
                    } else if self.live.recording() {
                        lang.text("Live preview")
                    } else {
                        lang.text("Record preview")
                    },
                    colors(ui).trace,
                );
                small(ui, lang.text("GPU source"));
                let previous = self.live.gpu_feed;
                egui::ComboBox::from_id_salt("gpu_feed")
                    .width(116.)
                    .selected_text(previous.label())
                    .show_ui(ui, |ui| {
                        for feed in overlay::GpuFeed::ALL {
                            ui.selectable_value(&mut self.live.gpu_feed, feed, feed.label());
                        }
                    })
                    .response
                    .on_hover_text("Filter the HUD and OBS readings for this session. A missing feed shows dashes. This never starts a sensor or changes the saved recording.");
                if self.live.gpu_feed != previous {
                    if let Some(active) = &mut self.live.active {
                        active.preferred_gpu = None;
                        active.last_preview = None;
                    }
                    if let Some(playback) = &mut self.live.playback {
                        playback.set_gpu_feed(self.live.gpu_feed);
                        playback.tick(Instant::now(), &mut self.live.readout);
                    }
                    ui.ctx().request_repaint();
                }
                if !self.opaque && !self.live.busy()
                    && ui.add(secondary(lang.text("Set up game HUD")))
                    .on_hover_text("Enable the external overlay and choose Monitor only. Choose a game and press Start monitoring on the next page. No capture starts here.")
                    .clicked()
                {
                    self.setup_game_hud();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(lang.text("Save layout")).clicked() {
                        match self.profile.save_layout(&self.prefs.layout) {
                            Ok(()) => self.inform("Editor settings saved. Imported designs and visibility reset on exit."),
                            Err(e) => self.fail(e),
                        }
                    }
                });
            });
            self.playback_controls(ui);
        });
        let v = if self.live.recording() {
            self.live.readout.clone()
        } else {
            let r = &self.selected().data.runs[self.current.run];
            let end = r.frames.last().map_or(0., |f| f.time_s);
            let mut sensors = super::playback::preview_readings(r, end);
            self.live.gpu_feed.filter(&mut sensors);
            let mut preview = readout(Some(r), &sensors, end, false);
            preview.history = self.series.history(None);
            preview
        };
        self.design_editor(ui, &v);
    }

    fn setup_game_hud(&mut self) {
        if self.opaque || self.live.busy() {
            return;
        }
        if self.prefs.source == Source::Replay {
            self.prefs.source = Source::Native;
        }
        self.live.hud = true;
        self.live.monitor_only = true;
        self.navigate(Page::Capture);
        self.inform("Use a windowed or borderless game. Choose its window or process ID, then start monitoring. The HUD appears on the selected display.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn game_hud_setup_selects_monitoring_without_starting_a_source_or_consenting_to_io() {
        let mut app = Desktop::default();
        app.prefs.source = Source::Replay;
        app.opaque = true;
        app.setup_game_hud();
        assert!(!app.live.hud && !app.live.monitor_only);
        app.opaque = false;
        app.setup_game_hud();
        assert!(app.live.hud && app.live.monitor_only);
        assert_eq!(app.page, Page::Capture);
        assert_eq!(app.prefs.source, Source::Native);
        assert!(!app.live.busy() && !app.live.show_hud() && !app.jobs.busy());
        assert!(app.live.target_pid(&app.prefs).is_err());
        assert!(
            !app.live.sensors && !app.live.hwinfo && !app.live.obs_enabled && !app.live.logical_cpu
        );
        app.prefs.source = Source::PresentMon;
        app.setup_game_hud();
        assert_eq!(app.prefs.source, Source::PresentMon);
    }
    #[test]
    fn invalid_folder_cancels_before_any_capture_can_start() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("occupied");
        std::fs::write(&file, b"keep").unwrap();
        let mut live = Live {
            pid: "100001".into(),
            ..Default::default()
        };
        let prefs = Preferences {
            source: Source::Native,
            delay_s: 60,
            recordings: file.clone(),
            ..Default::default()
        };
        live.arm(&prefs).unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while live
            .folder_check
            .as_ref()
            .is_some_and(|(_, job)| !job.is_finished())
            && Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(live.folder_ready().is_err());
        assert!(!live.busy());
        assert_eq!(std::fs::read(file).unwrap(), b"keep");
    }

    #[test]
    fn a_long_monitor_timer_is_bounded_and_never_becomes_a_recording_timer() {
        let mut live = Live {
            pid: "314159".into(),
            monitor_only: true,
            ..Default::default()
        };
        let mut prefs = Preferences {
            source: Source::Native,
            duration_s: 30,
            ..Default::default()
        };
        assert_eq!(live.plan(&prefs).unwrap().duration.as_secs(), 30);
        live.monitor_duration_s = Some(u64::MAX);
        let monitor = live.plan(&prefs).unwrap();
        assert_eq!(monitor.duration.as_secs(), 4 * 3600);
        assert!(monitor.monitor_only);
        prefs.source = Source::Replay;
        let replay = live.plan(&prefs).unwrap();
        assert!(!replay.monitor_only);
        assert_eq!(replay.duration.as_secs(), 30);
        prefs.source = Source::Native;
        live.monitor_only = false;
        assert_eq!(live.plan(&prefs).unwrap().duration.as_secs(), 30);
        assert_eq!(timer_label(0), "0s");
        assert_eq!(timer_label(300), "5m");
        assert_eq!(timer_label(3601), "3601s");
        assert_eq!(timer_label(4 * 3600), "4h");
    }

    #[test]
    fn replay_does_not_shorten_the_next_live_capture() {
        let mut app = Desktop::default();
        app.select_page(Page::Capture);
        app.prefs.source = Source::Replay;
        app.prefs.duration_s = 600;
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.draw(ctx));
        assert_eq!(app.prefs.duration_s, 600);
        assert_eq!(
            app.live.plan(&app.prefs).unwrap().duration,
            Duration::from_secs(60)
        );
        assert!(app.live.folder_check.is_none());
    }

    #[test]
    fn successful_preflight_leaves_only_the_users_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("mine.json"), b"keep").unwrap();
        crate::storage::check_recording_folder(d.path()).unwrap();
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
        assert_eq!(std::fs::read(d.path().join("mine.json")).unwrap(), b"keep");
    }
    #[test]
    fn a_stalled_stream_stops_reporting_old_fps_to_the_hud_and_obs() {
        let mut cache = Preview::default();
        let run = || {
            Some(Run {
                frames: vec![crate::model::Frame {
                    present_ms: Some(10.),
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        assert_eq!(
            readout(cache.current(42, 1., run), &[], 1., true).fps,
            Some(100.)
        );
        assert!(cache.current(42, 2., || panic!("no new batch")).is_some());
        let stalled = readout(
            cache.current(42, 4.1, || panic!("no new batch")),
            &[],
            4.1,
            true,
        );
        assert_eq!(stalled.fps, None);
        assert!(stalled.intervals_ms.is_empty());
        assert_eq!(
            readout(cache.current(43, 5., run), &[], 5., true).fps,
            Some(100.)
        );
    }

    #[test]
    fn no_pid_means_no_live_backend() {
        let l = Live::default();
        assert!(l.plan(&Preferences::default()).is_err());
    }

    #[test]
    fn capture_button_and_hotkey_require_the_same_target() {
        let mut prefs = Preferences::default();
        let mut live = Live::default();
        for pid in [
            "",
            "0",
            "9999999999",
            "-1",
            "abc",
            &std::process::id().to_string(),
        ] {
            live.pid = pid.into();
            assert!(live.target_pid(&prefs).is_err());
            assert!(live.plan(&prefs).is_err());
        }
        live.pid = " 12345 ".to_string();
        assert_eq!(live.target_pid(&prefs), Ok(12345));
        prefs.source = Source::PresentMon;
        assert!(live.target_pid(&prefs).is_err());
        assert!(live.plan(&prefs).is_err());
        prefs.source = Source::Replay;
        live.pid.clear();
        assert_eq!(live.target_pid(&prefs), Ok(0));
        assert!(live.plan(&prefs).is_ok());
    }
    #[test]
    fn cancellation_during_countdown_does_not_start_any_backend() {
        let prefs = Preferences {
            source: Source::Replay,
            delay_s: 5,
            ..Default::default()
        };
        let mut live = Live::default();
        live.arm(&prefs).unwrap();
        assert!(live.busy());
        assert!(live.arm(&prefs).is_err());
        live.stop();
        assert!(!live.busy());
        assert!(live.poll().unwrap().is_none());
    }
    #[test]
    fn offline_replay_has_a_frozen_plan_and_keeps_all_io_disabled() {
        let mut live = Live {
            sensors: true,
            hwinfo: true,
            rustburner: true,
            rustburner_gpu: 2,
            logical_cpu: true,
            obs_enabled: true,
            monitor_only: true,
            ..Default::default()
        };
        let mut prefs = Preferences {
            source: Source::Replay,
            duration_s: 15,
            ..Default::default()
        };
        live.arm(&prefs).unwrap();
        prefs.source = Source::Native;
        assert!(live.poll().unwrap().is_none());
        let r = live.active.as_mut().unwrap();
        assert_ne!(r.plan.source, prefs.source);
        assert!(r.feed.is_none() && r.recorder.is_none());
        r.began = Instant::now() - Duration::from_secs(3);
        live.stop();
        let result = live.poll().unwrap().unwrap();
        assert!(result.simulated);
        assert!(!result.monitor_only);
        assert!(result.data.runs[0].frames.len() > 200);
        assert!(result.data.runs[0].frames.last().unwrap().time_s <= 3.5);
        assert!(!live.busy());
    }
}
