//! Measurements shared by the editor, imported templates and the external HUD.
//!
//! # What a reading covers
//!
//! Every window ends with the newest row. Readings that stand beside each other or are compared
//! share one, or a change of load would show a difference that never existed.
//!
//! - **Half a second**: the frame time of the HUD, the GPU and CPU busy times below it, the display
//!   time and the animation error.
//! - **A second**: the frame rate and the PC latency.
//! - **1,500 rows**: percentiles, lows and stutters, which need many frames.
//! - **20 seconds**: [`Averages`], which only the designs of CapFrameX show. Unless somebody changes
//!   it, this is the interval of its averages: frame rate, frame time, both busy times and how far
//!   GPU busy is from the frame time.
use super::{Averages, Readout};
use crate::{
    analysis,
    model::{Frame, Metrics, Run, SensorTrack, Timing},
    sensors,
};

/// The span of the frame time and its neighbors. In a shorter one the last digit would never rest.
pub(super) const FRAME_TIME_S: f64 = 0.5;
/// The span of the frame rate and the PC latency.
const RATE_S: f64 = 1.;
/// The rows behind percentiles, lows and stutters. A live preview has no more.
const TAIL_ROWS: usize = 1500;
/// The span of [`Averages`], and the most rows of it, which are also those of CapFrameX.
const AVERAGE_S: f64 = 20.;
const AVERAGE_ROWS: usize = 30_000;
/// The most intervals that the graph and the frame time take.
const GRAPH_INTERVALS: usize = 240;

/// Frame rates of a completed run in the order of [`RATES`]. None is one that is not available.
type Rates = [Option<f64>; 3];
/// Names of the [`Rates`]. The run history of a tile design shows the same three.
pub(super) const RATES: [&str; 3] = ["Avg FPS", "P1", "1% low"];

/// Metrics hold a number for every rate, also for one that takes more frames than the run has.
fn rates(run: &Metrics) -> Rates {
    let rate = |fps: f64, frames: usize| {
        let is_available = run.valid >= frames && fps.is_finite() && fps > 0.;
        is_available.then_some(fps)
    };
    [
        rate(run.avg_fps, 1),
        rate(run.p1_fps, Metrics::INTERVALS_FOR_1_PCT),
        rate(run.low1_fps, Metrics::INTERVALS_FOR_1_PCT),
    ]
}

/// Distinguish the adapters enumerated by our collector and by FrameView.
/// The native collector uses a PCI address, e.g. /gpu-nvidia/0000:03:00.0/load/0.
fn adapter(track: &SensorTrack) -> Option<&str> {
    if track.key.starts_with("/gpu-") {
        // Device indices are local to a vendor. AMD 0 and NVIDIA 0 may
        // both exist in a single recording.
        let mut parts = track.key[1..].split('/');
        let vendor = parts.next()?;
        let device = parts.next().filter(|s| !s.is_empty())?;
        return Some(&track.key[..2 + vendor.len() + device.len()]);
    }
    let token = track.name.split_whitespace().next()?;
    let first = token.get(..3)?;
    if first.eq_ignore_ascii_case("gpu") && token[3..].bytes().all(|c| c.is_ascii_digit()) {
        Some(token)
    } else {
        None
    }
}

fn latest(track: &SensorTrack) -> Option<f64> {
    track.samples.last()?.value.filter(|v| v.is_finite())
}

/// Filter a short *copy* of the current samples. Selecting a source never
/// starts a provider or removes tracks from the stored record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg(any(test, all(windows, feature = "desktop")))]
pub(crate) enum GpuFeed {
    #[default]
    Auto,
    Nvml,
    Hwinfo,
    RustBurner,
    Windows,
}

#[cfg(any(test, all(windows, feature = "desktop")))]
impl GpuFeed {
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) const ALL: [Self; 5] = [
        Self::Auto,
        Self::Nvml,
        Self::Hwinfo,
        Self::RustBurner,
        Self::Windows,
    ];

    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Nvml => "NVIDIA",
            Self::Hwinfo => "HWiNFO",
            Self::RustBurner => "RustBurner",
            Self::Windows => "Windows",
        }
    }

    pub(crate) fn filter(self, samples: &mut Vec<SensorTrack>) {
        let prefix = match self {
            Self::Auto => return,
            Self::Nvml => "/gpu-nvidia/",
            Self::Hwinfo => "/gpu-hwinfo/",
            Self::RustBurner => "/gpu-rustburner/",
            Self::Windows => "/gpu-windows/",
        };
        samples.retain(|track| {
            if let Some(source) = adapter(track) {
                return source.starts_with(prefix);
            }
            // Unidentified imported sensors are available only in Auto. They
            // cannot supply a missing temperature for a known adapter.
            let name = track.name.to_ascii_lowercase();
            !name.contains("gpu")
                && !name.contains("vram")
                && !track.key.to_ascii_lowercase().contains("gpu")
        });
    }
}

/// Remove only the adapter label and the suffix added by recording::add_shared.
/// Keep the sensor number so Fan 2 never silently stands in for Fan 1.
fn gpu_quantity(name: &str) -> &str {
    let name = name.strip_suffix(" (hwinfo)").unwrap_or(name);
    if let Some((token, rest)) = name.split_once(' ')
        && let Some(index) = token.strip_prefix("gpu")
        && index.bytes().all(|b| b.is_ascii_digit())
    {
        return rest;
    }
    name
}

/// With less load than this, no GPU is taken for the one that renders the game.
const AT_WORK_PCT: f64 = 10.;
/// How long another GPU has to outwork the shown one, or the shown one has to be silent, before the
/// HUD changes over. A loading screen or a failed read is no reason to.
#[cfg(any(test, all(windows, feature = "desktop")))]
const CHANGE_OVER_S: f64 = 3.;

/// What one provider reports about a GPU. PCI addresses, HWiNFO ordinals and Windows LUIDs may
/// describe the same device. Never fill holes in one with another device's readings.
#[derive(Clone, Copy)]
struct Gpu<'a> {
    key: &'a str,
    /// Of two providers that read the same card, the higher one knows more about it.
    rank: u8,
    load: Option<f64>,
    /// The time of its newest reading, on the clock of its provider.
    time_s: f64,
}

impl<'a> Gpu<'a> {
    fn new(key: &'a str) -> Self {
        let rank = if key.starts_with("/gpu-hwinfo/i") {
            0
        } else if key.starts_with("/gpu-windows/") {
            1
        } else if key.starts_with("/gpu-hwinfo/") {
            2
        } else {
            3
        };
        Self {
            key,
            rank,
            load: None,
            time_s: f64::NEG_INFINITY,
        }
    }

    /// Every GPU with a current reading, in the order of the tracks.
    fn all(tracks: &'a [SensorTrack]) -> Vec<Self> {
        let mut gpus: Vec<Self> = Vec::new();
        for track in tracks {
            let (Some(key), Some(value), Some(sample)) =
                (adapter(track), latest(track), track.samples.last())
            else {
                continue;
            };
            let known = gpus.iter().position(|gpu| gpu.key == key);
            let index = known.unwrap_or_else(|| {
                gpus.push(Self::new(key));
                gpus.len() - 1
            });
            let gpu = &mut gpus[index];
            gpu.time_s = gpu.time_s.max(sample.time_s);
            if sensors::is_gpu_load(track) && (0.0..=100.).contains(&value) {
                gpu.load = Some(gpu.load.map_or(value, |load| load.max(value)));
            }
        }
        gpus
    }

    /// Whether this one works while the other one clearly rests. Two providers see the same card in
    /// their own ways and at other moments, so between them it takes a wider gap.
    fn outworks(&self, other: &Self) -> bool {
        let (factor, rest) = match other.load {
            Some(load) if self.rank == other.rank => (2., load),
            Some(load) => (4., load),
            // Windows has no load for a GPU that no program uses.
            None if self.rank == other.rank => (2., 0.),
            None => return false,
        };
        self.load
            .is_some_and(|load| load >= AT_WORK_PCT && load >= factor * rest)
    }
}

/// The GPU to show if none was shown before: that of the best provider, unless it rests while the
/// one of another provider works. Of several from one provider the busiest counts, then the first.
fn choose_gpu<'a>(gpus: &[Gpu<'a>]) -> Option<Gpu<'a>> {
    let load = |gpu: &Gpu<'_>| gpu.load.unwrap_or(-1.);
    gpus.iter()
        .rev()
        .filter(|gpu| {
            !gpus
                .iter()
                .any(|other| other.rank < gpu.rank && other.outworks(gpu))
        })
        .max_by(|a, b| (a.rank.cmp(&b.rank)).then_with(|| load(a).total_cmp(&load(b))))
        .copied()
}

/// The GPU that a live HUD follows. None is chosen before one has told its load, which the first
/// read of the Windows counters cannot.
#[derive(Default)]
#[cfg(any(test, all(windows, feature = "desktop")))]
struct GpuChoice {
    key: Option<String>,
    /// The best provider there was to choose from. A better one only began to answer later.
    rank: u8,
    /// Who is about to take over, and since when.
    rival: Option<(String, f64)>,
}

#[cfg(any(test, all(windows, feature = "desktop")))]
impl GpuChoice {
    fn follow<'a>(&mut self, tracks: &'a [SensorTrack]) -> Option<&'a str> {
        let gpus = Gpu::all(tracks);
        let best = choose_gpu(&gpus)?;
        let rank = gpus.iter().map(|gpu| gpu.rank).max()?;
        if self.key.is_none() || best.rank > self.rank {
            if best.load.is_some() {
                self.take(best, rank);
            }
            return Some(best.key);
        }
        self.rank = self.rank.max(rank);

        // Another GPU stands in for a silent one at once. Only if that lasts, the choice changes.
        let is_chosen = |gpu: &&Gpu<'_>| Some(gpu.key) == self.key.as_deref();
        let chosen = gpus.iter().find(is_chosen).copied();
        let rival = match chosen {
            Some(chosen) => {
                let mut busier = gpus;
                busier.retain(|gpu| gpu.outworks(&chosen));
                choose_gpu(&busier)
            }
            None => Some(best),
        };
        let since_s = match (&self.rival, rival) {
            (Some((key, since_s)), Some(rival)) if key == rival.key => *since_s,
            _ => {
                self.rival = rival.map(|rival| (rival.key.to_owned(), rival.time_s));
                f64::INFINITY
            }
        };
        match rival {
            Some(rival) if rival.load.is_some() && rival.time_s - since_s >= CHANGE_OVER_S => {
                self.take(rival, rank);
                Some(rival.key)
            }
            _ => Some(chosen.unwrap_or(best).key),
        }
    }

    fn take(&mut self, gpu: Gpu<'_>, rank: u8) {
        *self = Self {
            key: Some(gpu.key.to_owned()),
            rank,
            rival: None,
        };
    }
}

/// The times of a row that are averaged. What cannot be one is missing.
#[derive(Clone, Copy)]
struct Times {
    time_s: f64,
    present_ms: Option<f64>,
    cpu_busy_ms: Option<f64>,
    gpu_busy_ms: Option<f64>,
}

impl From<&Frame> for Times {
    fn from(frame: &Frame) -> Self {
        let busy = |ms: Option<f64>| ms.filter(|ms| ms.is_finite() && *ms >= 0.);
        Self {
            time_s: frame.time_s,
            present_ms: frame.present_ms.filter(|&ms| analysis::is_interval(ms)),
            cpu_busy_ms: busy(frame.cpu_busy_ms),
            gpu_busy_ms: busy(frame.gpu_busy_ms),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Mean {
    sum: f64,
    count: u32,
}

impl Mean {
    fn add(&mut self, value: Option<f64>) {
        if let Some(value) = value {
            self.sum += value;
            self.count += 1;
        }
    }

    fn get(self) -> Option<f64> {
        (self.count > 0).then(|| self.sum / f64::from(self.count))
    }
}

impl Averages {
    /// Takes the rows from the newest one back. Only frame times count, never display times, as in
    /// CapFrameX.
    fn of(rows: impl Iterator<Item = Times>) -> Self {
        let [mut frame, mut cpu, mut gpu] = [Mean::default(); 3];
        // Only the rows that have both can be compared.
        let (mut frames_ms, mut busy_ms) = (0., 0.);
        let mut newest_s = None;
        for row in rows.take(AVERAGE_ROWS) {
            if *newest_s.get_or_insert(row.time_s) - row.time_s > AVERAGE_S {
                break;
            }
            frame.add(row.present_ms);
            cpu.add(row.cpu_busy_ms);
            gpu.add(row.gpu_busy_ms);
            if let (Some(frame), Some(busy)) = (row.present_ms, row.gpu_busy_ms) {
                frames_ms += frame;
                busy_ms += busy;
            }
        }
        // Some capture sources fill unsupported busy-time columns with zeroes.
        let busy = |mean: Mean| mean.get().filter(|ms| *ms > 0.);
        Self {
            fps: frame.get().map(|ms| 1000. / ms),
            cpu_busy_ms: busy(cpu),
            gpu_busy_ms: busy(gpu),
            gpu_busy_deviation_pct: (busy_ms > 0.)
                .then(|| 100. * (busy_ms - frames_ms).abs() / frames_ms),
        }
    }
}

/// The rows of the last [`AVERAGE_S`] seconds of a live session. Its preview ends after
/// [`TAIL_ROWS`], which is six seconds at 240 FPS.
#[derive(Default)]
#[cfg(any(test, all(windows, feature = "desktop")))]
struct Recent {
    stream: crate::model::StreamId,
    rows: std::collections::VecDeque<Times>,
}

#[cfg(any(test, all(windows, feature = "desktop")))]
impl Recent {
    /// Takes over what a preview has. It repeats most of the one before it.
    fn extend(&mut self, run: &Run) {
        let (Some(first), Some(last)) = (run.frames.first(), run.frames.last()) else {
            return;
        };
        if self.stream != run.id {
            self.stream.clone_from(&run.id);
            self.rows.clear();
        }
        // A generated frame can have the time of the next one. If the preview begins among such
        // frames, it has the last of them.
        let is_first = |time_s: f64| time_s == first.time_s;
        let start = self.rows.partition_point(|row| row.time_s < first.time_s);
        let known = self
            .rows
            .range(start..)
            .take_while(|row| is_first(row.time_s));
        let repeated = run.frames.iter().take_while(|row| is_first(row.time_s));
        let kept = start + known.count().saturating_sub(repeated.count());
        self.rows.truncate(kept);
        self.rows.extend(run.frames.iter().map(Times::from));
        let is_old = |row: &Times| last.time_s - row.time_s > AVERAGE_S;
        while self.rows.len() > AVERAGE_ROWS || self.rows.front().is_some_and(is_old) {
            self.rows.pop_front();
        }
    }
}

/// What a live session keeps from one readout to the next.
#[derive(Default)]
#[cfg(any(test, all(windows, feature = "desktop")))]
pub(crate) struct LiveState {
    gpu: GpuChoice,
    recent: Recent,
}

#[cfg(all(windows, feature = "desktop"))]
impl LiveState {
    /// For a change of [`GpuFeed`].
    pub(crate) fn forget_gpu(&mut self) {
        self.gpu = GpuChoice::default();
    }
}

/// The rows behind the frame time that the HUD shows. Busy times stand right below it, so they
/// come from the same ones.
fn frame_time_rows(frames: &[Frame]) -> &[Frame] {
    let (mut elapsed_ms, mut count) = (0., 0);
    let start = frames.iter().rposition(|frame| {
        if let Some(ms) = frame.present_ms.filter(|&ms| analysis::is_interval(ms)) {
            elapsed_ms += ms;
            count += 1;
        }
        elapsed_ms >= 1000. * FRAME_TIME_S || count == GRAPH_INTERVALS
    });
    &frames[start.unwrap_or_default()..]
}

/// Keep the headline rate responsive while leaving the longer sample available
/// to the percentile and stutter metrics. Include the whole crossing interval,
/// so a single hitch of a second or longer cannot disappear from the rate.
fn recent_fps(intervals: &[f64]) -> Option<f64> {
    let mut elapsed_ms = 0.;
    let mut count = 0;
    for &interval in intervals.iter().rev() {
        elapsed_ms += interval;
        count += 1;
        if elapsed_ms >= 1000. * RATE_S {
            break;
        }
    }
    (count > 0).then(|| 1000. * f64::from(count) / elapsed_ms)
}

/// Prefer measured display changes for smoothness. This decision does not
/// infer frame generation from a multiplier, bursts or a game name. Never
/// splice a Present interval into a hole in the display series.
fn smoothness(
    out: &mut Readout,
    frames: &[Frame],
    present: &[f64],
) -> Option<analysis::HudMetrics> {
    let now = frames.last()?.time_s;
    let mut displayed = Vec::new();
    let mut half_second_ms = 0.;
    let mut half_second_rows = 0_u32;
    let mut recent_rows = 0;
    let mut recent_display = 0;
    let mut latency_ms = 0.;
    let mut instrumented = 0;
    for frame in frames {
        let age = now - frame.time_s;
        if !age.is_finite() || age < 0. {
            continue;
        }
        if age <= RATE_S {
            recent_rows += 1;
            if let Some(value) = frame.latency_ms.filter(|v| v.is_finite() && *v > 0.) {
                latency_ms += value;
                instrumented += 1;
            }
        }
        let Some(ms) = frame.display_ms.filter(|&ms| analysis::is_interval(ms)) else {
            continue;
        };
        if frame.dropped == Some(true) {
            continue;
        }
        displayed.push(ms);
        if age <= RATE_S {
            recent_display += 1;
        }
        if age <= FRAME_TIME_S {
            out.display_age_ms = age * 1000.;
            half_second_ms += ms;
            half_second_rows += 1;
        }
    }
    // Instrumentation often covers only part of the stream. Missing,
    // zero and non-finite values count against coverage, never as zero ms.
    if instrumented > 0 && 5 * instrumented >= 2 * recent_rows && latency_ms.is_finite() {
        out.latency_ms = Some(latency_ms / f64::from(instrumented));
    }
    let fresh = half_second_rows != 0;
    if fresh {
        out.display_ms = Some(half_second_ms / f64::from(half_second_rows));
        out.display_intervals_ms =
            displayed[displayed.len().saturating_sub(GRAPH_INTERVALS)..].to_vec();
    }
    // Require 95% coverage both over the rolling window and in the latest
    // second. A mostly complete history must not hide a new reporting gap.
    if fresh
        && displayed.len() >= 8
        && displayed.len() * 20 >= frames.len() * 19
        && recent_display * 20 >= recent_rows * 19
    {
        out.stats_timing = Timing::Display;
        analysis::hud_metrics(&displayed)
    } else {
        analysis::hud_metrics(present)
    }
}

/// OnlineMetricService uses the signed sample farthest from zero in the last
/// half second. A tie goes to the newer sample, even if the sign has changed.
fn peak_animation_error(frames: &[Frame]) -> Option<f64> {
    let now = frames.last()?.time_s;
    frames
        .iter()
        .filter(|frame| (0.0..=FRAME_TIME_S).contains(&(now - frame.time_s)))
        .filter_map(|frame| frame.animation_ms.filter(|v| v.is_finite()))
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
        .map(|value| value.clamp(-1000., 1000.))
}

impl Readout {
    /// The latest `count` completed runs, oldest first, each with its number and rates. If there are
    /// fewer, the runs still to come fill the rest, without a rate.
    pub(super) fn latest_runs(&self, count: usize) -> Vec<(usize, Rates)> {
        let first = self.history.len().saturating_sub(count);
        (first..first + count)
            .map(|index| (index + 1, self.history.get(index).map_or([None; 3], rates)))
            .collect()
    }

    /// The caller supplies recent frames and latest samples. No system APIs are involved. The
    /// history stays empty: only the caller knows which runs belong together. Frames beyond the
    /// windows of this module are allowed and cost nothing.
    pub fn recent(
        run: Option<&Run>,
        tracks: &[SensorTrack],
        elapsed_s: f64,
        recording: bool,
    ) -> Self {
        Self::recent_frames(
            run.map_or(&[], |r| r.frames.as_slice()),
            tracks,
            elapsed_s,
            recording,
        )
    }

    pub(crate) fn recent_frames(
        rows: &[Frame],
        tracks: &[SensorTrack],
        elapsed_s: f64,
        recording: bool,
    ) -> Self {
        let selected = choose_gpu(&Gpu::all(tracks)).map(|gpu| gpu.key);
        Self {
            average: Averages::of(rows.iter().rev().map(Times::from)),
            ..Self::collect(rows, tracks, elapsed_s, recording, selected)
        }
    }

    /// Whether two readouts make the same picture. The clock runs on while a game is paused or
    /// loads, so it only counts where it shows.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn looks_like(&self, other: &Self, shows_clock: bool) -> bool {
        if shows_clock {
            return self == other;
        }
        *self
            == Self {
                elapsed_s: self.elapsed_s,
                ..other.clone()
            }
    }

    /// Goes on from the readout before, whose state the caller keeps. `None` begins a session.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn live(
        run: Option<&Run>,
        tracks: &[SensorTrack],
        elapsed_s: f64,
        recording: bool,
        state: &mut Option<LiveState>,
    ) -> Self {
        let state = state.get_or_insert_default();
        let average = run.map_or_else(Averages::default, |run| {
            state.recent.extend(run);
            Averages::of(state.recent.rows.iter().rev().copied())
        });
        let selected = state.gpu.follow(tracks);
        let rows = run.map_or(&[][..], |run| &run.frames);
        Self {
            average,
            ..Self::collect(rows, tracks, elapsed_s, recording, selected)
        }
    }

    fn collect(
        rows: &[Frame],
        tracks: &[SensorTrack],
        elapsed_s: f64,
        recording: bool,
        selected: Option<&str>,
    ) -> Self {
        let mut out = Self {
            cores: crate::core_readings::Values::from_tracks(tracks),
            elapsed_s,
            recording,
            ..Default::default()
        };
        if !rows.is_empty() {
            let frames = &rows[rows.len().saturating_sub(TAIL_ROWS)..];
            let mut intervals: Vec<_> = frames
                .iter()
                .filter_map(|f| f.present_ms)
                .filter(|&x| analysis::is_interval(x))
                .collect();
            out.fps = recent_fps(&intervals);
            if let Some(stats) = smoothness(&mut out, frames, &intervals) {
                let m = stats.metrics;
                out.stutter_pct = Some(m.stutter_pct.abs());
                if m.valid >= Metrics::INTERVALS_FOR_1_PCT {
                    out.p1 = Some(m.p1_fps);
                    out.low1_fps = Some(m.low1_fps);
                }
                out.p02_fps = stats.p02_fps;
                out.low02_fps = stats.low02_fps;
                if m.valid >= Metrics::INTERVALS_FOR_01_PCT {
                    out.low01_fps = Some(m.low01_fps);
                    out.p01_fps = Some(m.p01_fps);
                }
            }
            let [mut cpu, mut gpu] = [Mean::default(); 2];
            for row in frame_time_rows(frames).iter().map(Times::from) {
                cpu.add(row.cpu_busy_ms);
                gpu.add(row.gpu_busy_ms);
            }
            // Some capture sources fill unsupported busy-time columns with zeroes.
            // Count genuine idle intervals when the provider has any activity.
            let is_measured =
                |read: fn(&Frame) -> Option<f64>| frames.iter().filter_map(read).any(|ms| ms > 0.);
            out.cpu_busy_ms = cpu.get().filter(|_| is_measured(|f| f.cpu_busy_ms));
            out.gpu_busy_ms = gpu.get().filter(|_| is_measured(|f| f.gpu_busy_ms));
            out.animation_ms = peak_animation_error(frames);
            if intervals.len() > GRAPH_INTERVALS {
                intervals.drain(..intervals.len() - GRAPH_INTERVALS);
            }
            out.intervals_ms = intervals;
        }

        for t in tracks {
            if let Some(key) = adapter(t)
                && Some(key) != selected
            {
                continue;
            }
            let Some(val) = latest(t) else {
                continue;
            };
            let name = t.name.to_ascii_lowercase();
            let key = t.key.to_ascii_lowercase();
            let gpu = adapter(t).is_some()
                || key.contains("gpu")
                || name.contains("gpu")
                || name.contains("vram");
            if gpu && selected.is_some() && adapter(t).is_none() {
                continue;
            }
            let cpu = name.contains("cpu")
                && !name.contains("logical")
                && !name.contains('#')
                && !key.starts_with("/cpu-logical/");
            let memory = name.contains("memory") || name.contains("ram");
            let unit = t.unit.to_ascii_lowercase();
            let gigabytes = match unit.as_str() {
                "gb" | "gib" => Some(val),
                "mb" | "mib" => Some(val / 1024.),
                _ => None,
            };
            if gpu {
                let quantity = gpu_quantity(&name);
                if sensors::is_gpu_load(t) && (0.0..=100.).contains(&val) {
                    out.gpu_pct = out.gpu_pct.or(Some(val));
                } else if unit == "w" && sensors::is_gpu_power(t) && val >= 0. {
                    out.gpu_w = out.gpu_w.or(Some(val));
                } else if unit == "°c" {
                    let slot = match quantity {
                        "hot spot" | "hotspot" | "hot spot temperature" | "hotspot temperature" => {
                            &mut out.gpu_hotspot_c
                        }
                        "memory"
                        | "memory junction"
                        | "memory temperature"
                        | "memory junction temperature"
                        | "vram" => &mut out.vram_c,
                        "core" | "temperature" | "core temperature" | "gpu" | "temp" => {
                            &mut out.gpu_c
                        }
                        _ => continue,
                    };
                    slot.get_or_insert(val);
                } else if matches!(
                    quantity,
                    "fan" | "fan 1" | "fan1" | "fan speed" | "fan target"
                ) && val >= 0.
                {
                    if unit == "rpm" && quantity != "fan target" {
                        out.gpu_fan_rpm.get_or_insert(val);
                    } else if unit == "%"
                        && (!key.starts_with("/gpu-rustburner/") || quantity == "fan target")
                    {
                        out.gpu_fan_pct.get_or_insert(val);
                    }
                } else if unit == "mhz" && val >= 0. {
                    if memory {
                        out.gpu_memory_mhz = out.gpu_memory_mhz.or(Some(val));
                    } else if name.contains("core") || name.contains("clock") {
                        out.gpu_mhz = out.gpu_mhz.or(Some(val));
                    }
                } else if matches!(quantity, "memory total" | "vram total") && val > 0. {
                    out.vram_total_gb = out.vram_total_gb.or(gigabytes);
                } else if matches!(quantity, "memory" | "memory load" | "vram load")
                    && unit == "%"
                    && (0.0..=100.).contains(&val)
                {
                    out.vram_pct.get_or_insert(val);
                } else if memory
                    && !quantity.contains("shared")
                    && (name.contains("used")
                        || matches!(quantity, "memory allocated" | "memory dedicated"))
                    && val >= 0.
                {
                    out.vram_gb = out.vram_gb.or(gigabytes);
                }
            } else if cpu {
                match unit.as_str() {
                    "%" if (0.0..=100.).contains(&val)
                        && !name.contains("core")
                        && !name.contains("max") =>
                    {
                        out.cpu_pct = out.cpu_pct.or(Some(val))
                    }
                    "w" if val >= 0. && !name.contains("limit") => {
                        out.cpu_w = out.cpu_w.or(Some(val))
                    }
                    "°c" => out.cpu_c = out.cpu_c.or(Some(val)),
                    "mhz" if val >= 0. => out.cpu_mhz = out.cpu_mhz.or(Some(val)),
                    _ => (),
                }
            } else if memory && !name.contains("swap") {
                if name.contains("total") && val > 0. {
                    out.ram_total_gb = out.ram_total_gb.or(gigabytes);
                }
                if name.contains("used") && val >= 0. {
                    out.ram_gb = out.ram_gb.or(gigabytes);
                }
                if unit == "%" && (0.0..=100.).contains(&val) {
                    out.ram_pct = out.ram_pct.or(Some(val));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sample;
    fn sensor(device: &str, name: &str, kind: &str, unit: &str, value: Option<f64>) -> SensorTrack {
        SensorTrack {
            key: format!("/gpu-nvidia/{device}/{kind}/0"),
            name: name.into(),
            unit: unit.into(),
            kind: kind.into(),
            samples: vec![Sample { time_s: 0., value }],
        }
    }
    #[test]
    fn animation_uses_the_latest_signed_peak_in_half_a_second() {
        let row = |time_s, animation_ms| Frame {
            time_s,
            animation_ms,
            ..Default::default()
        };
        let frames = [
            row(0., Some(100.)),
            row(0.5, Some(4.)),
            row(0.7, Some(-4.)),
            row(0.8, Some(f64::NAN)),
            row(1., Some(2.)),
            row(2., None),
            row(3., Some(-1800.)),
        ];
        assert_eq!(peak_animation_error(&frames[..2]), Some(100.));
        let out = Readout::recent_frames(&frames[..5], &[], 1., true);
        assert_eq!(out.animation_ms, Some(-4.));
        assert_eq!(peak_animation_error(&frames[..6]), None);
        assert_eq!(peak_animation_error(&frames), Some(-1000.));
        assert_eq!(peak_animation_error(&[]), None);
    }

    #[test]
    fn windows_3d_utilization_selects_one_adapter_for_load_and_dedicated_memory() {
        let reading = |luid: u32, metric: &str, name: &str, unit: &str, value: f64| SensorTrack {
            key: format!("/gpu-windows/luid_0x00000000_0x{luid:08x}_phys_0/{metric}/0"),
            name: name.into(),
            unit: unit.into(),
            kind: metric.into(),
            samples: vec![Sample {
                time_s: 0.,
                value: Some(value),
            }],
        };
        let mut tracks = vec![
            reading(1, "load", "GPU 3D Engine", "%", 5.),
            reading(1, "data", "GPU Dedicated Memory Used", "GB", 1.),
            reading(7, "load", "GPU1 3D Engine", "%", 92.),
            reading(7, "data", "GPU1 Dedicated Memory Used", "GB", 17.),
        ];
        let out = Readout::recent(None, &tracks, 0., true);
        assert_eq!(
            (out.gpu_pct, out.vram_gb, out.gpu_w),
            (Some(92.), Some(17.), None)
        );
        tracks[3].samples[0].value = None;
        let out = Readout::recent(None, &tracks, 0., true);
        assert_eq!((out.gpu_pct, out.vram_gb), (Some(92.), None));
    }

    #[test]
    fn the_first_poll_without_loads_does_not_decide_the_adapter() {
        let reading = |luid: u32, kind: &str, name: &str, unit: &str, value: f64| SensorTrack {
            key: format!("/gpu-windows/luid_0x00000000_0x{luid:08x}_phys_0/{kind}/0"),
            name: name.into(),
            unit: unit.into(),
            kind: kind.into(),
            samples: vec![Sample {
                time_s: 0.,
                value: Some(value),
            }],
        };
        let memory = [
            reading(1, "data", "GPU Dedicated Memory Used", "GB", 0.4),
            reading(7, "data", "GPU1 Dedicated Memory Used", "GB", 9.),
        ];
        let mut preferred = None;
        // telemetry::adapters has no load before its second read.
        Readout::live(None, &memory, 0.2, true, &mut preferred);
        let tracks = [
            reading(1, "load", "GPU 3D Engine", "%", 2.),
            memory[0].clone(),
            reading(7, "load", "GPU1 3D Engine", "%", 97.),
            memory[1].clone(),
        ];
        let out = Readout::live(None, &tracks, 1.5, true, &mut preferred);
        assert_eq!((out.gpu_pct, out.vram_gb), (Some(97.), Some(9.)));
    }

    /// The GPU that a live HUD shows at each of these times. Every GPU has its loads by its key, one
    /// for each time. None is a read that failed.
    fn shown<const N: usize>(times: [f64; N], gpus: &[(&str, [Option<f64>; N])]) -> [String; N] {
        let mut choice = GpuChoice::default();
        std::array::from_fn(|moment| {
            let tracks: Vec<_> = gpus
                .iter()
                .map(|(device, loads)| SensorTrack {
                    key: format!("/gpu-{device}/load/0"),
                    name: "GPU Core".into(),
                    unit: "%".into(),
                    kind: "Load".into(),
                    samples: vec![Sample {
                        time_s: times[moment],
                        value: loads[moment],
                    }],
                })
                .collect();
            let key = choice.follow(&tracks).unwrap_or_default();
            key.trim_start_matches("/gpu-").to_owned()
        })
    }

    #[test]
    fn the_gpu_that_begins_to_work_takes_over_after_a_few_seconds() {
        let times = [0., 1., 2., 3., 4., 5., 6., 7., 8.];
        // The game loads, draws for a moment, loads on and then plays.
        let idle = [6., 5., 6., 4., 6., 7., 5., 6., 5.].map(Some);
        let game = [0., 1., 97., 2., 97., 98., 96., 99., 97.].map(Some);
        let [a, b] = ["windows/a", "windows/b"];
        let expected = [a, a, a, a, a, a, a, b, b];
        assert_eq!(shown(times, &[(a, idle), (b, game)]), expected);
        // Two cards that share the work do not take turns.
        let less = [60., 45., 50., 55., 45., 50., 45., 50., 60.].map(Some);
        let more = [50., 80., 70., 85., 80., 75., 85., 80., 70.].map(Some);
        assert_eq!(shown(times, &[(a, less), (b, more)]), [a; 9]);
    }

    #[test]
    fn a_gpu_that_no_program_uses_makes_way_although_it_goes_on_to_report() {
        // Windows then has no load for it, but still its memory.
        let mut choice = GpuChoice::default();
        let mut shown = |time_s, old_load, new_load| {
            let track = |device: &str, name: &str, unit: &str, value| SensorTrack {
                key: format!("/gpu-windows/{device}/{unit}/0"),
                name: name.into(),
                unit: unit.into(),
                samples: vec![Sample { time_s, value }],
                ..Default::default()
            };
            let tracks = [
                track("old", "GPU 3D Engine", "%", old_load),
                track("old", "GPU Dedicated Memory Used", "GB", Some(0.4)),
                track("new", "GPU1 3D Engine", "%", new_load),
                track("new", "GPU1 Dedicated Memory Used", "GB", Some(9.)),
            ];
            choice.follow(&tracks) == Some("/gpu-windows/new")
        };
        assert!(!shown(0., Some(30.), None));
        assert!(!shown(1., None, Some(95.)) && !shown(3., None, Some(96.)));
        assert!(shown(4., None, Some(97.)));
        // A load that is missing once changes nothing, and neither does one of the old GPU.
        assert!(shown(5., None, None) && shown(6., Some(40.), None) && shown(7., None, Some(90.)));
    }

    #[test]
    fn a_gap_does_not_leave_the_hud_on_another_card() {
        let [a, b] = ["nvidia/a", "nvidia/b"];
        let times = [0., 1., 2., 3., 4., 10., 20., 30., 31., 32., 33.];
        let (on, off) = (Some(97.), None);
        let game = [on, off, off, on, off, off, off, on, on, on, on];
        // A short gap ends with the card that had it. After a long one, its load has to tell.
        let expected = [a, b, b, a, b, b, b, b, b, b, a];
        assert_eq!(shown(times, &[(a, game), (b, [Some(5.); 11])]), expected);
    }

    #[test]
    fn an_idle_card_does_not_hide_the_one_that_renders_whoever_reads_them() {
        let [geforce, radeon] = ["nvidia/0", "windows/luid"];
        let times = [0., 1., 2., 3., 4., 5., 6., 7., 8., 9.];
        // The game runs on the Radeon, pauses, goes on and moves to the GeForce.
        let first = [1., 2., 3., 1., 4., 0., 70., 75., 80., 80.].map(Some);
        let second = [97., 95., 2., 3., 90., 95., 3., 2., 1., 2.].map(Some);
        let mut expected = [radeon; 10];
        expected[9] = geforce;
        let gpus = [(geforce, first), (radeon, second)];
        assert_eq!(shown(times, &gpus), expected);

        // If both work, NVML knows more about its card. That card may be the other one as well.
        let half = [(geforce, [Some(40.)]), (radeon, [Some(78.)])];
        assert_eq!(shown([0.], &half), [geforce]);
        // A provider that only answers later can read the same card better.
        let late = [
            ("hwinfo/0", [50., 52.].map(Some)),
            (geforce, [None, Some(48.)]),
        ];
        assert_eq!(shown([0., 1.], &late), ["hwinfo/0", geforce]);
        let idle = [
            ("hwinfo/1", [97., 97., 3.].map(Some)),
            (geforce, [None, Some(1.), Some(2.)]),
        ];
        assert_eq!(shown([0., 1., 2.], &idle), ["hwinfo/1"; 3]);
    }

    #[test]
    fn a_discrete_card_keeps_its_own_power_even_when_the_igpu_or_windows_is_busier() {
        let gpu = |id: &str, load: f64, watts: f64| {
            let mut pct = sensor(id, "GPU Core", "Load", "%", Some(load));
            let mut power = sensor(id, "GPU Power", "Power", "W", Some(watts));
            pct.key = format!("/gpu-hwinfo/{id}/load/core");
            power.key = format!("/gpu-hwinfo/{id}/power/power");
            [pct, power]
        };
        let mut windows = sensor("0", "GPU 3D Engine", "Load", "%", Some(78.));
        windows.key = "/gpu-windows/luid_1/load/0".into();
        let mut tracks = vec![windows];
        tracks.extend(gpu("i0", 38., 12.));
        tracks.extend(gpu("1", 22., 140.));
        let mut selected = None;
        let out = Readout::live(None, &tracks, 0., true, &mut selected);
        assert_eq!((out.gpu_pct, out.gpu_w), (Some(22.), Some(140.)));
        tracks.extend(gpu("2", 39., 90.));
        tracks[3].samples[0].value = None;
        let out = Readout::live(None, &tracks, 1., true, &mut selected);
        assert_eq!((out.gpu_pct, out.gpu_w), (None, Some(140.)));
        tracks.push(sensor("0", "GPU Core", "Load", "%", Some(20.)));
        let out = Readout::live(None, &tracks, 2., true, &mut selected);
        assert_eq!((out.gpu_pct, out.gpu_w), (Some(20.), None));
        tracks.last_mut().unwrap().samples[0].value = None;
        let out = Readout::live(None, &tracks, 3., true, &mut selected);
        assert_eq!((out.gpu_pct, out.gpu_w), (Some(39.), Some(90.)));
    }

    #[test]
    fn different_vendors_can_both_call_their_first_card_zero() {
        let mut other = sensor("0", "GPU Core", "Temperature", "°C", Some(80.));
        other.key = "/gpu-amd/0/temperature/0".into();
        let tracks = [
            other,
            sensor("0", "GPU Core", "Load", "%", Some(82.)),
            sensor("0", "GPU Power", "Power", "W", Some(285.)),
        ];
        let out = Readout::recent(None, &tracks, 1., true);
        assert_eq!(
            (out.gpu_pct, out.gpu_w, out.gpu_c),
            (Some(82.), Some(285.), None)
        );
    }

    #[test]
    fn readings_belong_to_one_card_and_exclude_limits_and_fans() {
        let tracks = [
            sensor("i", "GPU Core", "Load", "%", Some(10.)),
            sensor("i", "GPU Core", "Temperature", "°C", Some(85.)),
            sensor("i", "GPU Power", "Power", "W", Some(16.)),
            sensor("d", "GPU1 Fan", "Control", "%", Some(99.)),
            sensor("d", "GPU1 Power Limit", "Power", "W", Some(450.)),
            sensor("d", "GPU1 Core", "Load", "%", Some(85.)),
            sensor("d", "GPU1 Power", "Power", "W", Some(280.)),
            sensor("d", "GPU1 Core", "Temperature", "°C", None),
            sensor("d", "GPU1 Core", "Clock", "MHz", Some(2580.)),
            sensor("d", "GPU1 Memory", "Clock", "MHz", Some(10100.)),
            sensor("d", "GPU1 Memory Used", "Data", "MiB", Some(7168.)),
        ];
        let out = Readout::recent(None, &tracks, 3., true);
        assert_eq!(
            (out.gpu_pct, out.gpu_w, out.gpu_c),
            (Some(85.), Some(280.), None)
        );
        assert_eq!(
            (out.vram_gb, out.gpu_mhz, out.gpu_memory_mhz),
            (Some(7.), Some(2580.), Some(10100.))
        );
    }
    #[test]
    fn rustburner_fan_speed_and_shared_memory_never_fill_target_or_vram() {
        let track = |name: &str, kind: &str, unit: &str, val: f64| {
            let mut t = sensor("0", name, kind, unit, Some(val));
            t.key = format!("/gpu-rustburner/amd-1-0/{kind}/0");
            t
        };
        let mut readings = vec![
            sensor("0", "GPU Power", "Power", "W", Some(320.)),
            track("GPU Fan Speed", "Fan", "%", 48.),
            track("GPU Shared Memory Used", "Data", "GB", 3.),
            track("GPU Hot Spot", "Temperature", "°C", 74.),
            track("GPU Fan", "Fan", "RPM", 1200.),
        ];
        GpuFeed::RustBurner.filter(&mut readings);
        let shown = Readout::recent(None, &readings, 1., false);
        assert_eq!(
            (shown.gpu_fan_pct, shown.vram_gb, shown.gpu_w),
            (None, None, None)
        );
        assert_eq!(
            (shown.gpu_hotspot_c, shown.gpu_fan_rpm),
            (Some(74.), Some(1200.))
        );
        readings.push(track("GPU Fan Target", "Control", "%", 55.));
        let shown = Readout::recent(None, &readings, 1., false);
        assert_eq!(shown.gpu_fan_pct, Some(55.));
    }

    #[test]
    fn an_explicit_gpu_feed_keeps_cpu_and_can_leave_gpu_values_missing() {
        let nvml = sensor("7", "GPU Fan Target", "Control", "%", Some(103.));
        let mut other = sensor("3", "GPU Hot Spot (HWiNFO)", "Temperature", "°C", Some(81.));
        other.key = "/gpu-hwinfo/3/temperature/1".into();
        let mut cpu = sensor("0", "CPU Total", "Load", "%", Some(42.));
        cpu.key = "/cpu/0/load/0".into();
        let sources = vec![nvml, other, cpu];
        for (feed, target, hotspot) in [
            (GpuFeed::Auto, Some(103.), None),
            (GpuFeed::Nvml, Some(103.), None),
            (GpuFeed::Hwinfo, None, Some(81.)),
            (GpuFeed::Windows, None, None),
        ] {
            let mut tracks = sources.clone();
            feed.filter(&mut tracks);
            let shown = Readout::recent(None, &tracks, 1., false);
            assert_eq!((shown.gpu_fan_pct, shown.gpu_hotspot_c), (target, hotspot));
            assert_eq!((shown.cpu_pct, shown.gpu_fan_rpm), (Some(42.), None));
        }
    }

    #[test]
    fn memory_temperature_and_fans_do_not_replace_core_readings() {
        let mut tracks = vec![
            sensor(
                "d",
                "GPU1 Memory Junction (HWiNFO)",
                "Temperature",
                "°C",
                Some(70.),
            ),
            sensor(
                "d",
                "GPU1 Hot Spot (HWiNFO)",
                "Temperature",
                "°C",
                Some(78.),
            ),
            sensor("d", "GPU1 Memory Controller", "Load", "%", Some(91.)),
            sensor("d", "GPU1 Fan 2", "Fan", "RPM", Some(1750.)),
            sensor("d", "GPU1 Fan 1", "Fan", "RPM", Some(0.)),
            sensor("d", "GPU1 Fan", "Control", "%", Some(0.)),
            sensor("d", "GPU1 Memory Total", "Data", "MiB", Some(24576.)),
            sensor("d", "GPU1 Memory", "Load", "%", Some(31.)),
            sensor("i", "GPU Core", "Temperature", "°C", Some(48.)),
        ];
        let mut system = sensor("d", "RAM Total", "Data", "GB", Some(64.));
        system.key = "/ram/data/1".into();
        tracks.push(system);
        let reading = Readout::recent(None, &tracks, 0., true);
        assert_eq!((reading.gpu_c, reading.gpu_pct), (None, None));
        assert_eq!(
            (reading.vram_c, reading.gpu_hotspot_c),
            (Some(70.), Some(78.))
        );
        assert_eq!(
            (reading.gpu_fan_rpm, reading.gpu_fan_pct),
            (Some(0.), Some(0.))
        );
        assert_eq!(
            (reading.vram_total_gb, reading.vram_pct),
            (Some(24.), Some(31.))
        );
        assert_eq!((reading.ram_total_gb, reading.ram_gb), (Some(64.), None));
        tracks[4].samples[0].value = None;
        let stale = Readout::recent(None, &tracks, 0., true);
        assert_eq!(stale.gpu_fan_rpm, None);
    }

    #[test]
    fn short_samples_have_no_false_low_and_sparse_latency_is_unavailable() {
        let run = Run {
            frames: vec![
                Frame {
                    present_ms: Some(10.),
                    latency_ms: Some(15.),
                    gpu_busy_ms: Some(6.),
                    ..Default::default()
                },
                Frame {
                    present_ms: Some(10.),
                    latency_ms: None,
                    gpu_busy_ms: Some(8.),
                    ..Default::default()
                },
                Frame {
                    present_ms: None,
                    latency_ms: Some(0.),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let out = Readout::recent(Some(&run), &[], 3., true);
        assert_eq!(out.fps, Some(100.));
        assert_eq!(out.p1, None);
        assert_eq!(
            (out.low1_fps, out.low01_fps, out.p01_fps),
            (None, None, None)
        );
        assert_eq!(
            (out.latency_ms, out.gpu_busy_ms, out.cpu_busy_ms),
            (None, Some(7.), None)
        );
        assert!(out.history.is_empty());
    }

    #[test]
    fn pc_latency_uses_the_latest_second_and_includes_exactly_forty_percent() {
        let mut rows: Vec<_> = [
            (0., Some(500.)),
            (1., Some(14.)),
            (1.1, Some(0.)),
            (1.3, Some(f64::NAN)),
            (1.5, None),
            (2., Some(20.)),
        ]
        .into_iter()
        .map(|(time_s, latency_ms)| Frame {
            time_s,
            latency_ms,
            ..Default::default()
        })
        .collect();
        let read = |frames: &[Frame]| Readout::recent_frames(frames, &[], 500., false).latency_ms;
        assert_eq!(read(&rows), Some(17.));
        rows[1].latency_ms = Some(f64::INFINITY);
        assert_eq!(read(&rows), None);
        rows.push(Frame {
            time_s: 3.1,
            ..Default::default()
        });
        assert_eq!(read(&rows), None);
    }

    #[test]
    fn display_stats_keep_the_present_rate_and_graph_independent() {
        let frames: Vec<_> = (0..1000)
            .map(|index| Frame {
                time_s: f64::from(index) / 100.,
                present_ms: Some(if index % 2 == 0 { 1. } else { 19. }),
                display_ms: Some(8.),
                ..Default::default()
            })
            .collect();
        let out = Readout::recent_frames(&frames, &[], 10., true);
        assert_eq!(out.stats_timing, Timing::Display);
        assert_eq!(out.fps, Some(100.));
        assert_eq!(out.intervals_ms.last(), Some(&19.));
        assert_eq!(out.display_intervals_ms, vec![8.; 240]);
        assert_eq!(out.stutter_pct, Some(0.));
        for value in [
            out.p1,
            out.low1_fps,
            out.p02_fps,
            out.low02_fps,
            out.p01_fps,
            out.low01_fps,
        ] {
            assert_eq!(value, Some(125.));
        }
    }

    #[test]
    fn display_coverage_checks_the_whole_window_and_current_second_without_imputation() {
        let mut rows: Vec<_> = (0..1000)
            .map(|index| Frame {
                time_s: f64::from(index) / 100.,
                present_ms: Some(10.),
                display_ms: Some(8.),
                ..Default::default()
            })
            .collect();
        let read = |frames: &[Frame]| Readout::recent_frames(frames, &[], 10., true);
        assert_eq!(read(&rows[..7]).stats_timing, Timing::Present);
        assert_eq!(read(&rows[..8]).stats_timing, Timing::Display);
        for frame in &mut rows[..50] {
            frame.dropped = Some(true);
        }
        let boundary = read(&rows);
        assert_eq!(boundary.stats_timing, Timing::Display);
        assert_eq!(boundary.p1, Some(125.));
        assert_eq!(boundary.low01_fps, None);
        rows[50].display_ms = Some(f64::NAN);
        assert_eq!(read(&rows).stats_timing, Timing::Present);
        for frame in &mut rows[..51] {
            frame.dropped = None;
            frame.display_ms = Some(8.);
        }
        for frame in &mut rows[990..] {
            frame.display_ms = None;
        }
        let incomplete = read(&rows);
        assert_eq!(incomplete.stats_timing, Timing::Present);
        assert_eq!(incomplete.p1, Some(100.));
        assert_eq!(incomplete.display_ms, Some(8.));
        assert_eq!(incomplete.low01_fps, Some(100.));
        // The last row after a time jump has no display change.
        rows[999].time_s = 10.5;
        let stale = read(&rows);
        assert_eq!(stale.display_ms, None);
        assert_eq!(stale.stats_timing, Timing::Present);
    }

    #[test]
    fn percentile_and_low_use_the_full_sample_even_when_the_graph_is_shorter() {
        let mut rows = vec![
            Frame {
                present_ms: Some(8.),
                ..Default::default()
            };
            501
        ];
        rows[0].present_ms = Some(87.);
        rows[1].present_ms = None;
        let small = Readout::recent_frames(&rows[..500], &[], 3., false);
        assert_eq!((small.p02_fps, small.low02_fps), (None, None));
        let out = Readout::recent_frames(&rows, &[], 4., false);
        let intervals = rows.iter().filter_map(|f| f.present_ms).collect::<Vec<_>>();
        assert_eq!(
            out.p02_fps,
            Some(analysis::percentiles_fps(&intervals, &[0.002]).unwrap()[0])
        );
        assert_eq!(out.low02_fps, analysis::low_average_fps(&intervals, 0.002));
        assert_ne!(out.p02_fps, out.low02_fps);
        assert_eq!((out.p01_fps, out.low01_fps), (None, None));
        assert_eq!(out.intervals_ms, vec![8.; 240]);
    }

    #[test]
    fn display_readings_have_their_own_clock_and_never_fill_gaps_with_present() {
        let mut rows = vec![
            Frame {
                present_ms: Some(16.),
                ..Default::default()
            };
            1501
        ];
        rows[0].display_ms = Some(500.);
        rows[1].display_ms = Some(8.);
        rows[1].dropped = Some(true);
        rows[2].display_ms = Some(0.);
        rows[3].display_ms = Some(f64::NAN);
        let native = Readout::recent_frames(&rows, &[], 1., true);
        assert_eq!(native.display_ms, None);
        assert!(native.display_intervals_ms.is_empty());
        for row in &mut rows[4..244] {
            row.display_ms = Some(10.);
        }
        rows[1500].display_ms = Some(24.);
        let out = Readout::recent_frames(&rows, &[], 20., false);
        assert_eq!(out.display_ms, Some(2424. / 241.));
        assert_eq!(out.display_intervals_ms.len(), 240);
        assert_eq!(out.display_intervals_ms[239], 24.);
        assert_eq!(out.intervals_ms, vec![16.; 240]);
    }

    #[test]
    fn stale_display_values_expire_even_if_present_keeps_advancing() {
        let rows: Vec<_> = [
            (0., Some(70.)),
            (1., Some(8.)),
            (1.2, Some(10.)),
            (1.5, None),
            (1.8, None),
        ]
        .into_iter()
        .map(|(time_s, display_ms)| Frame {
            time_s,
            display_ms,
            present_ms: Some(12.),
            ..Default::default()
        })
        .collect();
        let out = Readout::recent_frames(&rows[..4], &[], 1.5, false);
        assert_eq!(out.display_ms, Some(9.));
        assert!((out.display_age_ms - 300.).abs() < 1e-6);
        assert_eq!(out.display_intervals_ms, [70., 8., 10.]);
        let stale = Readout::recent_frames(&rows, &[], 1.8, false);
        assert!(stale.display_ms.is_none() && stale.display_intervals_ms.is_empty());
        assert!(stale.fps.is_some());
    }

    #[test]
    fn headline_fps_tracks_a_change_without_shortening_the_lows_window() {
        let rows: Vec<_> = (0..1500)
            .map(|i| Frame {
                present_ms: Some(if i < 1440 { 1000. / 120. } else { 25. }),
                ..Default::default()
            })
            .collect();
        let out = Readout::recent_frames(&rows, &[], 13.5, true);
        assert_eq!(out.fps, Some(40.));
        assert_eq!(out.p1, Some(40.));
        assert_eq!(out.low01_fps, Some(40.));
        assert_eq!(out.intervals_ms.len(), 240);
        assert_eq!(recent_fps(&[]), None);
        assert_eq!(recent_fps(&[10., 2000.]), Some(0.5));
    }

    /// Rows of so many frames, each with its frame time and how long the GPU was busy.
    fn load(parts: &[(usize, f64, f64)]) -> Vec<Frame> {
        let mut time_s = 0.;
        let mut rows = Vec::new();
        for &(count, ms, busy_ms) in parts {
            for _ in 0..count {
                time_s += ms / 1000.;
                rows.push(Frame {
                    time_s,
                    present_ms: Some(ms),
                    gpu_busy_ms: Some(busy_ms),
                    cpu_busy_ms: Some(0.5 * busy_ms),
                    ..Default::default()
                });
            }
        }
        rows
    }

    fn assert_near(value: Option<f64>, expected: f64) {
        let is_near = value.is_some_and(|value| (value - expected).abs() < 1e-6 * expected.abs());
        assert!(is_near, "{value:?} instead of {expected}");
    }

    #[test]
    fn busy_times_cover_the_frames_of_the_rate_beside_them() {
        let mut time_s = 0.;
        let rows: Vec<_> = (0..1800)
            .map(|i| {
                let (ms, busy) = if i < 1500 {
                    (1000. / 120., 8.2)
                } else {
                    (1000. / 60., 16.4)
                };
                time_s += ms / 1000.;
                Frame {
                    time_s,
                    present_ms: Some(ms),
                    gpu_busy_ms: Some(busy),
                    ..Default::default()
                }
            })
            .collect();
        let out = Readout::recent_frames(&rows, &[], time_s, false);
        assert!((out.fps.unwrap() - 60.).abs() < 0.01);
        assert!(
            (out.gpu_busy_ms.unwrap() - 16.4).abs() < 0.1,
            "{:?}",
            out.gpu_busy_ms
        );
    }

    #[test]
    fn busy_times_come_from_the_rows_of_the_frame_time() {
        // 22 rows make up the newest half second. The HUD takes no more than 240 for a frame time.
        let slow = load(&[(20, 20., 15.), (20, 20., 19.), (2, 50., 48.)]);
        let out = Readout::recent_frames(&slow, &[], 1., false);
        assert_near(out.gpu_busy_ms, (20. * 19. + 2. * 48.) / 22.);
        assert_near(out.cpu_busy_ms, (20. * 19. + 2. * 48.) / 44.);
        let fast = load(&[(200, 1., 0.9), (240, 1., 0.6)]);
        let out = Readout::recent_frames(&fast, &[], 1., false);
        assert_near(out.gpu_busy_ms, 0.6);

        // A GPU that rests is not one that nobody measures.
        let mut resting = load(&[(100, 10., 8.), (100, 10., 0.)]);
        let busy = |rows: &[Frame]| Readout::recent_frames(rows, &[], 2., false).gpu_busy_ms;
        assert_eq!(busy(&resting), Some(0.));
        for row in &mut resting[100..] {
            row.gpu_busy_ms = None;
        }
        assert_eq!(busy(&resting), None);
    }

    #[test]
    fn averages_cover_twenty_seconds_of_present_times_and_compare_the_same_frames() {
        // A GPU limit throughout: 12.5 s at 120 FPS, then 5 s at 60.
        let parts = [(1500, 1000. / 120., 8.2), (300, 1000. / 60., 16.4)];
        let mut rows = load(&parts);
        let out = Readout::recent_frames(&rows, &[], 17.5, false);
        assert_near(out.average.fps, 1800. / 17.5);
        assert_near(out.average.gpu_busy_ms, (1500. * 8.2 + 300. * 16.4) / 1800.);
        assert_near(out.average.cpu_busy_ms, (1500. * 4.1 + 300. * 8.2) / 1800.);
        assert_near(out.average.gpu_busy_deviation_pct, 1.6);
        assert_near(out.fps, 60.);

        // Display times decide about lows, and never about an average.
        for row in &mut rows {
            row.display_ms = Some(5.);
        }
        let display = Readout::recent_frames(&rows, &[], 17.5, false);
        assert_eq!(display.stats_timing, Timing::Display);
        assert_eq!(display.average, out.average);

        // A frame without a busy time is not compared, and one in front of the window not at all.
        rows[1700].gpu_busy_ms = None;
        rows[1700].present_ms = Some(900.);
        let out = Readout::recent_frames(&rows, &[], 17.5, false);
        assert_near(out.average.gpu_busy_deviation_pct, 1.6);
        let longer = load(&[&[(3000, 20., 1.)][..], &parts].concat());
        let out = Readout::recent_frames(&longer, &[], 77.5, false);
        // 2.5 s of it count, with the frame right at the edge or without.
        let fps = out.average.fps.unwrap();
        assert!((fps - (1800. + 125.) / 20.).abs() < 0.06, "{fps}");

        // Nobody measures busy times here.
        let zeroes = load(&[(300, 10., 0.)]);
        let out = Readout::recent_frames(&zeroes, &[], 3., false);
        assert_eq!(out.average.fps, Some(100.));
        assert_eq!(out.average.gpu_busy_ms, None);
        assert_eq!(out.average.gpu_busy_deviation_pct, None);
        let empty = Readout::recent_frames(&[], &[], 3., false);
        assert_eq!(empty.average, Averages::default());
    }

    #[test]
    fn a_live_average_reaches_further_back_than_its_preview() {
        // 240 FPS and then 120, where two frames at a time share theirs, as with frame generation.
        // A preview holds 6 to 12 s of that.
        let mut rows = load(&[(4800, 1000. / 240., 4.), (1200, 1000. / 120., 8.)]);
        for pair in rows.chunks_mut(2) {
            pair[1].time_s = pair[0].time_s;
        }
        let run = |end: usize| Run {
            frames: rows[end.saturating_sub(TAIL_ROWS)..end].to_vec(),
            ..Default::default()
        };
        let mut state = None;
        let mut live = |run: Option<&Run>| Readout::live(run, &[], 1., false, &mut state).average;
        // Some previews begin or end within a pair, and each comes twice.
        for end in (301..rows.len()).step_by(61).chain([rows.len()]) {
            for _ in 0..2 {
                let whole = Readout::recent_frames(&rows[..end], &[], 1., false);
                assert_eq!(live(Some(&run(end))), whole.average, "{end}");
            }
        }
        let all = live(Some(&run(rows.len())));
        let fps = all.fps.unwrap();
        assert!((fps - 3600. / 20.).abs() < 0.1, "{fps}");

        // Without current frames there is no average. The window is still there when they go on.
        assert_eq!(live(None), Averages::default());
        assert_eq!(live(Some(&run(rows.len()))), all);
        // Another swap chain starts over.
        let mut other = run(rows.len());
        other.id.swap_chain = "0x2".into();
        other.frames.drain(..1000);
        assert_near(live(Some(&other)).fps, 120.);
    }

    #[test]
    fn idle_frames_contribute_only_to_busy_columns_with_a_signal() {
        let mut rows = vec![
            Frame {
                present_ms: Some(10.),
                cpu_busy_ms: Some(0.),
                gpu_busy_ms: Some(0.),
                ..Default::default()
            };
            3
        ];
        let out = Readout::recent_frames(&rows, &[], 0.03, true);
        assert_eq!((out.cpu_busy_ms, out.gpu_busy_ms), (None, None));
        rows[1].gpu_busy_ms = Some(5.);
        let out = Readout::recent_frames(&rows, &[], 0.03, true);
        assert_eq!((out.cpu_busy_ms, out.gpu_busy_ms), (None, Some(5. / 3.)));
    }
    fn completed(valid: usize) -> Metrics {
        Metrics {
            valid,
            avg_fps: 120.,
            p1_fps: 90.,
            low1_fps: 80.,
            ..Default::default()
        }
    }
    #[test]
    fn a_completed_run_only_has_the_rates_its_frames_can_tell() {
        for (frames, expected) in [
            (0, [None, None, None]),
            (1, [Some(120.), None, None]),
            (99, [Some(120.), None, None]),
            (100, [Some(120.), Some(90.), Some(80.)]),
        ] {
            assert_eq!(rates(&completed(frames)), expected, "{frames}");
        }
        let broken = Metrics {
            avg_fps: f64::NAN,
            p1_fps: 0.,
            low1_fps: f64::INFINITY,
            ..completed(5000)
        };
        assert_eq!(rates(&broken), [None, None, None]);
    }
    #[test]
    fn the_latest_runs_keep_their_numbers_and_runs_to_come_have_no_rates() {
        let runs = |completed_runs: usize| {
            let out = Readout {
                history: vec![completed(1000); completed_runs],
                ..Default::default()
            };
            out.latest_runs(3)
                .into_iter()
                .map(|(number, rates)| (number, rates[0].is_some()))
                .collect::<Vec<_>>()
        };
        assert_eq!(runs(0), [(1, false), (2, false), (3, false)]);
        assert_eq!(runs(2), [(1, true), (2, true), (3, false)]);
        assert_eq!(runs(5), [(3, true), (4, true), (5, true)]);
    }
}
