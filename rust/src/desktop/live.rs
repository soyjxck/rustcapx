mod alert;
mod controls;
#[cfg(any(windows, test))]
mod detection;
mod game_key;
mod repeat;
mod transition;
use super::cues::Cue;
use super::{
    Desktop, Page,
    playback::Playback,
    records::{Id, example},
    settings::{Preferences, Source},
};
use crate::{
    model::{Run, SensorTrack, Session},
    obs, overlay, platform, plots,
    recording::{ActiveCapture, Readings, Sampling},
};
use anyhow::{Context, Result, ensure};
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
    /// Opened with the game shortcut, also the recording behind such a monitor.
    from_shortcut: bool,
    /// The console is not the selected source. It runs on the approval of the fallback.
    on_approval: bool,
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

/// A recording that hears nothing from its game says so long before it ends empty.
#[derive(Clone, Copy, PartialEq)]
enum Silence {
    Waiting,
    Reported,
    Over,
}

/// How long the first frame may take. PresentMon delivers its first batch late.
fn first_frame_wait(source: Source) -> Duration {
    Duration::from_secs(if source == Source::PresentMon { 10 } else { 4 })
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
    hud_state: Option<overlay::LiveState>,
    started_cue: bool,
    hud_requested: Option<bool>,
    #[cfg(windows)]
    last_display_check: Option<Instant>,
    fullscreen_corner: Option<[i32; 2]>,
    warnings: Vec<String>,
    silence: Silence,
}

impl Recording {
    /// What decides whether the runs of the benchmark series belong on its HUD.
    fn viewer(&self) -> super::series::Viewer<'_> {
        super::series::Viewer {
            setup: self.plan.setup(self.hud_requested),
            monitor: self.plan.monitor_only,
            stream: self.preview.run.as_ref(),
        }
    }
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
    /// The user has used the switch. Until then `follow_by_default` sets it.
    #[cfg(windows)]
    follow_chosen: bool,
    pub minimized: bool,
    pub gpu_feed: overlay::GpuFeed,
    pub monitor_only: bool,
    pub monitor_duration_s: Option<u64>,
    native_retry: Option<transition::ApprovedConsole>,
    #[cfg(windows)]
    show_fallback: bool,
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
    handoff: Option<transition::Handoff>,
    pub record_from_monitor: bool,
    active: Option<Recording>,
    idle_feed: Option<obs::Feed>,
    /// The last recording until its file is written.
    saving: Option<Id>,
    alert: Option<alert::Alert>,
}

impl Live {
    pub fn busy(&self) -> bool {
        self.recording() || self.countdown.is_some() || self.repeat.is_some()
    }
    pub fn recording(&self) -> bool {
        self.active.is_some() || self.playback.is_some()
    }
    #[cfg(windows)]
    pub(super) fn hud_target(&self) -> Option<[i32; 2]> {
        if !self.follow_display {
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
        self.status_in(super::language::Language::English)
    }
    pub(super) fn status_in(&self, lang: super::language::Language) -> String {
        if self.handoff.is_some() {
            lang.text("Switching to recording…").into()
        } else if let Some(playback) = &self.playback {
            playback.status(lang)
        } else if let Some(status) = self.repeat.as_ref().and_then(|r| r.status(self, lang)) {
            status
        } else if self.checking_folder() {
            lang.text("Checking folder…").into()
        } else if let Some((deadline, _)) = &self.countdown {
            let seconds = deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f64();
            lang.message("Starts in {}s", [format!("{seconds:.1}")])
        } else if let Some(current) = &self.active {
            if current.stopping {
                lang.text("Finishing…").into()
            } else if current
                .probe
                .as_ref()
                .is_some_and(transition::NativeProbe::draining)
            {
                lang.text("Checking native events…").into()
            } else if current.plan.source == Source::PresentMon && current.recorded_s.is_none() {
                lang.text("Waiting for PresentMon…").into()
            } else {
                format!(
                    "{}  ·  {:.1}s",
                    lang.text(current.plan.source.name()),
                    current.recorded_s.unwrap_or_default()
                )
            }
        } else {
            lang.text("Ready").into()
        }
    }
    pub fn stop(&mut self) {
        self.clear_game_monitor();
        if self.countdown.is_some() || self.handoff.is_some() {
            self.forget_game();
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

    /// Switching to a shorter replay never overwrites the live recording timer.
    /// The editor and the frozen capture plan must show the same duration.
    fn duration_seconds(&self, prefs: &Preferences) -> u64 {
        match prefs.source {
            Source::Replay => prefs.duration_s.clamp(1, 60),
            _ if self.monitor_only => self
                .monitor_duration_s
                .unwrap_or(prefs.duration_s)
                .clamp(1, MAX_MONITOR_S),
            _ => prefs.duration_s.clamp(1, 3600),
        }
    }

    /// The sensors switched on for this session, whatever source the form shows.
    fn sampling(&self, prefs: &Preferences) -> Option<Sampling> {
        Sampling::for_capture(
            prefs.sensor_ms,
            self.sensors,
            self.hwinfo,
            self.logical_cpu,
            self.rustburner.then_some(self.rustburner_gpu),
        )
    }

    fn options(&self, prefs: &Preferences, pid: u32) -> Plan {
        let replay = prefs.source == Source::Replay;
        Plan {
            source: prefs.source,
            path: self.monitor_console(prefs),
            pid,
            duration: Duration::from_secs(self.duration_seconds(prefs)),
            pc_latency: prefs.pc_latency,
            sensors: self.sampling(prefs).filter(|_| !replay),
            obs: self.obs_enabled && !replay,
            monitor_only: self.monitor_only && !replay,
            directory: prefs.recordings.clone(),
            sounds: prefs.capture_sounds && !replay,
            allow_hud: prefs.show_hud_recording,
            attach_system: prefs.attach_system && !replay,
            details: None,
            from_shortcut: false,
            on_approval: false,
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
        if plan.saves() {
            self.alert = None;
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
        if plan.saves() {
            // Nothing may cover the frames that are measured from here on.
            self.alert = None;
        }
        let mut warnings = Vec::new();
        // Backend::start performs the standard console option checks before
        // launching. Keep the checked file read-locked through that call.
        let _console = plan
            .on_approval
            .then(|| self.approved_console())
            .transpose()?;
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
            hud_state: None,
            started_cue: false,
            #[cfg(windows)]
            last_display_check: None,
            fullscreen_corner: None,
            warnings,
            silence: Silence::Waiting,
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
                alert::play(Cue::Started);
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
                &mut r.hud_state,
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

impl Desktop {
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
            if self.live.finishing() {
                self.refuse_capture(
                    "Still finishing the previous capture. Start again once it has been saved.",
                );
                return;
            }
            self.live.stop();
            return;
        }
        if self.picking() {
            self.inform(self.dialog_hint());
            return;
        }
        if self.pacer.timer_active() {
            self.refuse_capture(
                "Wait for the two-second timer check to finish before starting a capture.",
            );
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
        #[cfg(windows)]
        self.live.follow_by_default(&self.prefs.layout);
        let sounds = self.live.sound_enabled();
        let monitoring = self.live.monitoring();
        self.live.revoke_unselected(&self.prefs);
        match self.live.poll() {
            Ok(None) => self.watch_session(),
            // The trace of the monitor had to end first. Nothing that it saw or
            // missed matters to the recording, which gets a trace of its own.
            ended if self.live.switching() => self.finish_handoff(ended, sounds),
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
                    self.live.saving = Some(id);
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
                self.live.clear_game_monitor();
                if monitoring {
                    self.session_failure("Monitoring stopped", e, sounds);
                } else {
                    self.capture_failure(e, sounds);
                }
            }
        }
        self.watch_save();
        self.advance_alert();
    }

    /// Follow a running session between its batches of frames.
    fn watch_session(&mut self) {
        let Some(active) = &mut self.live.active else {
            return;
        };
        self.live.readout.history = self.series.history(Some(&active.viewer()));
        if !active.plan.saves() || active.stopping || active.silence == Silence::Over {
            return;
        }
        let elapsed = active.began.elapsed();
        if active.backend.revision(elapsed.as_secs_f64()) > 0 {
            if active.silence == Silence::Reported {
                self.live.alert = None;
            }
            active.silence = Silence::Over;
        } else if active.silence == Silence::Waiting
            && elapsed >= first_frame_wait(active.plan.source)
        {
            active.silence = Silence::Reported;
            let (sounds, native) = (active.plan.sounds, active.plan.source == Source::Native);
            let lang = self.prefs.language;
            let mut advice = lang
                .text("No frames have arrived since the recording started. If the game was still loading, stop and record again.")
                .to_owned();
            if native {
                advice.push(' ');
                advice.push_str(lang.text("Vulkan and OpenGL games need PresentMon."));
            }
            self.tell_player("No frames yet", advice, sounds);
        }
    }

    /// A finished capture is a recording only once its file is written. The player
    /// is back in the game by then and has to hear there that it was not.
    fn watch_save(&mut self) {
        let Some(id) = self.live.saving.filter(|&id| !self.jobs.saving(id)) else {
            return;
        };
        self.live.saving = None;
        if self.find(id).is_some_and(|record| record.unsaved)
            && let Some(notice) = self.notice.as_ref().filter(|notice| notice.error)
        {
            let reason = notice.text.clone();
            // The save job has played its own cue.
            self.tell_player("Recording not saved", reason, false);
        }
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
        let until = Instant::now() + crate::game_media::PATIENCE;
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
        assert_eq!(app.live.duration_seconds(&app.prefs), 60);
        assert_eq!(app.prefs.duration_s, 600);
        assert_eq!(
            app.live.plan(&app.prefs).unwrap().duration,
            Duration::from_secs(60)
        );
        assert!(app.live.folder_check.is_none());
        app.prefs.source = Source::Native;
        assert_eq!(app.live.duration_seconds(&app.prefs), 600);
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
