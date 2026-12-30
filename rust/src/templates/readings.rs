//! Which values the keys of a design stand for, and how a design wants them written.

use super::design::MAX_GROUP;
use crate::analysis;
use crate::core_readings::Key;
use crate::model::{Metrics, Timing};
use crate::overlay::Readout;

/// The newest frames that count, more than any readout keeps.
const MAX_FRAMES: usize = 2048;
/// One in a hundred frames needs a hundred of them.
pub(super) const FRAMES_FOR_LOW: usize = 100;
/// How often the moving average a stutter takes, the default of CapFrameX.
pub(super) const STUTTER_FACTOR: f64 = 2.5;
/// From here on a number is no reading but the work of an absurd factor in the design.
pub(super) const LIMIT: f64 = 1e9;
const MAX_DECIMALS: usize = 6;
/// The longest time in seconds that CapFrameX averages a reading over.
const MAX_WINDOW: usize = 3600;

/// A value that the readout has, or that follows from its frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reading {
    AverageFps,
    CurrentFps,
    /// The 1 % percentile of the frame rate.
    P1,
    /// The average of the slowest 1 % of the frames, which is not the same as [`Self::P1`].
    Low1,
    AverageFrameTime,
    CurrentFrameTime,
    /// The average time from one change of the picture on the screen to the next.
    DisplayTime,
    /// The share of time that stuttering frames took.
    Stuttering,
    GpuLoad,
    GpuTemperature,
    GpuHotSpot,
    GpuPower,
    GpuFan,
    /// The speed that the fan is told to have, in percent.
    GpuFanTarget,
    CpuLoad,
    GpuClock,
    GpuMemoryClock,
    CpuClock,
    CpuTemperature,
    CpuPower,
    /// One core or thread of the CPU.
    Core(Key),
    /// The highest clock of the cores that their sensors call P-cores or E-cores.
    FastestPCore,
    FastestECore,
    Vram,
    VramTotal,
    VramUsage,
    VramTemperature,
    Ram,
    RamTotal,
    RamUsage,
    CpuBusy,
    GpuBusy,
    /// How far the time the GPU takes for a frame is from the frame time, in percent of that.
    GpuBusyDeviation,
    Latency,
    AnimationError,
    /// Like [`Self::Low1`] and [`Self::P1`], but for 0.2 % and for 0.1 % of the frames.
    Low02,
    P02,
    Low01,
    P01,
    Elapsed,
    Status,
    GpuName,
    CpuName,
}

/// What measures the times between frames. The two do not tick together: a frame that never reaches
/// the screen has a frame time but no display time, and the next display time spans it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Clock {
    /// From one frame that the game presents to the next.
    Present,
    /// From one change of the picture on the screen to the next.
    Display,
}

/// What a key stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Reading(Reading),
    /// Something the readout does not have, by the name a user knows.
    Absent(&'static str),
    /// One sensor of a group, which has no value in a readout: singular and plural for the user.
    Member([&'static str; 2]),
}

const CORE: Source = Source::Member(["CPU core reading", "CPU core readings"]);
const GROUPED: Source = Source::Member(["sensor group reading", "sensor group readings"]);

/// How designs that were saved on a PC end the keys of its sensors: type and name, escaped. The
/// device in front of them does not matter, because a readout has one GPU and one CPU. CapFrameX
/// takes the same sensors for these readings.
const SENSORS: [(&str, Reading); 39] = [
    ("%2Fload%2FGPU%20Core", Reading::GpuLoad),
    ("%2Ftemperature%2FGPU%20Core", Reading::GpuTemperature),
    ("%2Ftemperature%2FGPU%20Hot%20Spot", Reading::GpuHotSpot),
    ("%2Fpower%2FGPU%20TBP", Reading::GpuPower),
    ("%2Fpower%2FGPU%20Power", Reading::GpuPower),
    ("%2Fpower%2FGPU%20Total", Reading::GpuPower),
    ("%2Fpower%2FGPU%20TDP", Reading::GpuPower),
    ("%2Fclock%2FGPU%20Core", Reading::GpuClock),
    ("%2Fclock%2FGPU%20Memory", Reading::GpuMemoryClock),
    ("%2Ffan%2FGPU%20Fan", Reading::GpuFan),
    ("%2Ffan%2FGPU%20Fan%201", Reading::GpuFan),
    ("%2Ffan%2FGPU", Reading::GpuFan),
    ("%2Fcontrol%2FGPU%20Fan", Reading::GpuFanTarget),
    ("%2Fcontrol%2FGPU%20Fan%201", Reading::GpuFanTarget),
    ("%2Fcontrol%2FGPU", Reading::GpuFanTarget),
    ("%2Fdata%2FGPU%20Memory%20Dedicated", Reading::Vram),
    ("%2Fdata%2FGPU%20Memory%20Used", Reading::Vram),
    ("%2Fdata%2FGPU%20Memory%20Allocated", Reading::Vram),
    ("%2Fdata%2FGPU%20Memory%20Total", Reading::VramTotal),
    ("%2Fload%2FGPU%20Memory", Reading::VramUsage),
    (
        "%2Ftemperature%2FGPU%20Memory%20Junction",
        Reading::VramTemperature,
    ),
    ("%2Ftemperature%2FGPU%20Memory", Reading::VramTemperature),
    ("%2Fload%2FCPU%20Total", Reading::CpuLoad),
    (
        "%2Ftemperature%2FCPU%20Package%20%28Tctl%2FTdie%29",
        Reading::CpuTemperature,
    ),
    ("%2Ftemperature%2FCPU%20Package", Reading::CpuTemperature),
    (
        "%2Ftemperature%2FCPU%20Max%20Core%20Temp",
        Reading::CpuTemperature,
    ),
    ("%2Fpower%2FCPU%20Package", Reading::CpuPower),
    ("%2Fclock%2FCPU%20Clock", Reading::CpuClock),
    ("%2Fclock%2FCPU%20Max", Reading::CpuClock),
    ("%2Fclock%2FCPU%20Max%20Clock", Reading::CpuClock),
    ("%2Fclock%2FCPU%20P%20Max", Reading::FastestPCore),
    ("%2Fclock%2FCPU%20E%20Max", Reading::FastestECore),
    ("%2Fdata%2FRAM%20Used", Reading::Ram),
    ("%2Fdata%2FMemory%20Used", Reading::Ram),
    ("%2Fdata%2FRAM%20Total", Reading::RamTotal),
    ("%2Fdata%2FMemory%20Total", Reading::RamTotal),
    ("%2Fload%2FRAM%20Usage", Reading::RamUsage),
    ("%2Fload%2FRAM", Reading::RamUsage),
    ("%2Fload%2FMemory", Reading::RamUsage),
];

/// The types of cores that sensors and roles tell apart, in the order of CapFrameX, and their names
/// for the user.
pub(super) const CORE_TYPES: [(&str, &str); 5] = [
    ("P", "P-Cores"),
    ("E", "E-Cores"),
    ("LPE", "LP-E Cores"),
    ("D", "D-Cores"),
    ("LP", "LP-Cores"),
];

/// The key inside one such as `avg:10:cpuLoad`, which is its average over the last 10 seconds. None
/// for any other key.
pub(super) fn averaged(key: &str) -> Option<&str> {
    let (window, source) = key.strip_prefix("avg:")?.split_once(':')?;
    let is_window = (1..=MAX_WINDOW).contains(&plain(window)?);
    (is_window && !source.is_empty()).then_some(source)
}

/// The role in a key such as `role:cpu-loads|P/3`, and which of its readings the key means. They
/// count from 1.
pub(super) fn placeholder(key: &str) -> Option<(&str, usize)> {
    let (role, place) = key.rsplit_once('/')?;
    let place = plain(place)?;
    role.starts_with("role:cpu-").then_some((role, place))
}

/// A number that consists of digits alone. Others can be parsed as well, such as "+1".
fn plain(text: &str) -> Option<usize> {
    let is_plain = text.bytes().all(|byte| byte.is_ascii_digit());
    text.parse().ok().filter(|_| is_plain)
}

/// The role of a group that stands for as many cores as the CPU has. A design cannot know them and
/// holds a few placeholders instead, which count the readings of one role from 1. CapFrameX puts
/// all sensors that there are in their place. None for a group of anything else.
pub(super) fn role<'a>(keys: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut role = None;
    for (key, expected) in keys.zip(1..) {
        let (name, place) = placeholder(averaged(key).unwrap_or(key))?;
        if place != expected || *role.get_or_insert(name) != name {
            return None;
        }
    }
    role
}

/// All readings that a role may stand for, as many as a group can have. Which of them there are
/// depends on the CPU.
pub(super) fn members(role: &str) -> Vec<Key> {
    let member = |place: usize| Key::parse(&format!("{role}/{place}"));
    (1..=MAX_GROUP).map_while(member).collect()
}

/// How many members of a group show: as many as the CPU has, which is all up to the last one with a
/// value. While there is none, the placeholders of the design stay.
pub(super) fn shown(values: &[Option<f64>], placeholders: usize) -> usize {
    let last = values.iter().rposition(Option::is_some);
    last.map_or(placeholders, |last| last + 1)
}

/// Looks a key up. It is compared with known ones and goes nowhere else.
pub(super) fn find(key: &str) -> Source {
    // A role such as "role:cpu-loads|P/1" or a sensor such as "Core #1 P".
    if let Some(core) = Key::parse(key) {
        return Source::Reading(Reading::Core(core));
    }
    if let Some(sensor) = key.strip_prefix("sensor:") {
        let known = SENSORS.iter().find(|(end, _)| sensor.ends_with(*end));
        return match known {
            Some(&(_, reading)) => Source::Reading(reading),
            // Another reading of "Core #1", and not the "Core" in the name of a processor.
            None if sensor.contains("Core%20%23") => CORE,
            None => Source::Absent("other sensors"),
        };
    }
    if key.starts_with("role:cpu-") {
        return CORE;
    }
    if key.starts_with("role:") {
        return GROUPED;
    }
    // Designs name a value by its meaning. Saved on a PC they name the source of CapFrameX.
    Source::Reading(match key {
        "fps" | "metric/OnlineAverage" => Reading::AverageFps,
        "fpsCurrent" | "metric/Framerate" => Reading::CurrentFps,
        "fpsP1" | "metric/OnlineP1" => Reading::P1,
        "fps1pctLow" | "metric/Online1PercentLow" => Reading::Low1,
        "frametime" | "metric/OnlineFrameTimeAverage" => Reading::AverageFrameTime,
        "frametimeCurrent" | "metric/Frametime" => Reading::CurrentFrameTime,
        "displayTime" | "metric/DisplayTime" => Reading::DisplayTime,
        "stuttering" | "metric/OnlineStutteringPercentage" => Reading::Stuttering,
        "gpuLoad" => Reading::GpuLoad,
        "gpuTemp" => Reading::GpuTemperature,
        "gpuHotSpot" => Reading::GpuHotSpot,
        "gpuPower" => Reading::GpuPower,
        "gpuFan" => Reading::GpuFan,
        "gpuFanPercent" => Reading::GpuFanTarget,
        "cpuLoad" => Reading::CpuLoad,
        "gpuClock" => Reading::GpuClock,
        "gpuMemoryClock" => Reading::GpuMemoryClock,
        "cpuClock" => Reading::CpuClock,
        "cpuTemp" => Reading::CpuTemperature,
        "cpuPower" => Reading::CpuPower,
        "cpuPCoreClock" => Reading::FastestPCore,
        "cpuECoreClock" => Reading::FastestECore,
        "vramUsed" => Reading::Vram,
        "vramTotal" => Reading::VramTotal,
        "vramLoad" => Reading::VramUsage,
        "vramTemp" => Reading::VramTemperature,
        "ramUsed" => Reading::Ram,
        "ramTotal" => Reading::RamTotal,
        "ramLoad" => Reading::RamUsage,
        "cpuActiveTime" | "metric/OnlineCpuActiveTimeAverage" => Reading::CpuBusy,
        "gpuActiveTime" | "metric/OnlineGpuActiveTimeAverage" => Reading::GpuBusy,
        "gpuActiveDeviation" | "metric/OnlineGpuActiveTimePercentageDeviation" => {
            Reading::GpuBusyDeviation
        }
        "pcLatency" | "metric/OnlinePcLatency" => Reading::Latency,
        "animationError" | "metric/OnlineAnimationError" => Reading::AnimationError,
        "fps0dot2pctLow" | "metric/Online0dot2PercentLow" => Reading::Low02,
        "fpsP0dot2" | "metric/OnlineP0dot2" => Reading::P02,
        "fps0dot1pctLow" | "metric/Online0dot1PercentLow" => Reading::Low01,
        "fpsP0dot1" | "metric/OnlineP0dot1" => Reading::P01,
        "captureTimer" | "metric/CaptureTimer" => Reading::Elapsed,
        "captureStatus" | "metric/CaptureServiceStatus" => Reading::Status,
        "gpuName" | "gpuNameShort" | "metric/CustomGPU" | "metric/CustomGPUShort" => {
            Reading::GpuName
        }
        "cpuName" | "cpuNameShort" | "metric/CustomCPU" | "metric/CustomCPUShort" => {
            Reading::CpuName
        }
        _ => return Source::Absent(absent(key)),
    })
}

/// What to call a reading that is not available. An unknown key is not repeated.
fn absent(key: &str) -> &'static str {
    match key {
        "gpuDriver" => "GPU driver",
        "processName" => "application name",
        "graphicsApi" => "graphics API",
        "presentMode" => "present mode",
        "upscalerVersion" => "upscaler",
        "frameGenerationTechnology"
        | "frameGenerationStatus"
        | "frameGenerationVersion"
        | "frameGenerationFactor" => "frame generation",
        // The spread is how far the hottest of them is from the coolest.
        _ if key.starts_with("vramChipTemp") || key == "vramTempSpread" => "single VRAM chips",
        _ => "other readings",
    }
}

/// A readout, and the frames of it that can be used.
pub(super) struct Live<'a> {
    readout: &'a Readout,
    /// The times of [`Clock::Present`].
    intervals: Vec<f64>,
    /// Those of [`Clock::Display`]. Empty while the source of the frames does not measure them.
    displayed: Vec<f64>,
}

impl<'a> Live<'a> {
    pub fn new(readout: &'a Readout) -> Self {
        Self {
            readout,
            intervals: newest(&readout.intervals_ms),
            displayed: newest(&readout.display_intervals_ms),
        }
    }

    /// The newest times of a clock in milliseconds, oldest first. All of them pass
    /// [`analysis::is_interval`]. A clock without any does not get those of the other one.
    pub fn times(&self, clock: Clock) -> &[f64] {
        match clock {
            Clock::Present => &self.intervals,
            Clock::Display => &self.displayed,
        }
    }

    pub fn age_ms(&self, clock: Clock) -> f64 {
        let age = self.readout.display_age_ms;
        if clock == Clock::Display && (0.0..=500.).contains(&age) {
            age
        } else {
            0.0
        }
    }

    /// The completed runs of the benchmark, oldest first.
    pub fn history(&self) -> &'a [Metrics] {
        &self.readout.history
    }

    /// A reading in its own unit, None while it is missing.
    pub fn number(&self, reading: Reading) -> Option<f64> {
        let readout = self.readout;
        match reading {
            Reading::AverageFps => readout.fps,
            Reading::CurrentFps => self.current_fps().or(readout.fps),
            Reading::P1 => readout.p1,
            // A short display sample cannot borrow a low from the Present
            // graph, even when that graph contains enough intervals.
            Reading::Low1
                if readout.low1_fps.is_some() || readout.stats_timing == Timing::Display =>
            {
                readout.low1_fps
            }
            Reading::Low1 if self.intervals.len() < FRAMES_FOR_LOW => None,
            Reading::Low1 => analysis::low_average_fps(&self.intervals, 0.01),
            Reading::AverageFrameTime => readout.fps.map(|fps| 1000.0 / fps),
            Reading::CurrentFrameTime => self.intervals.last().copied(),
            Reading::DisplayTime => readout.display_ms,
            Reading::Stuttering if readout.stats_timing == Timing::Display => readout.stutter_pct,
            Reading::Stuttering => readout.stutter_pct.or_else(|| self.stuttering()),
            Reading::GpuLoad => readout.gpu_pct,
            Reading::GpuTemperature => readout.gpu_c,
            Reading::GpuHotSpot => readout.gpu_hotspot_c,
            Reading::GpuPower => readout.gpu_w,
            Reading::GpuFan => readout.gpu_fan_rpm,
            Reading::GpuFanTarget => readout.gpu_fan_pct,
            Reading::CpuLoad => readout.cpu_pct,
            Reading::CpuClock => readout.cpu_mhz,
            Reading::CpuPower => readout.cpu_w,
            Reading::CpuTemperature => readout.cpu_c,
            Reading::Core(core) => readout.cores.get(core),
            Reading::FastestPCore => self.fastest_core("P"),
            Reading::FastestECore => self.fastest_core("E"),
            Reading::GpuClock => readout.gpu_mhz,
            Reading::GpuMemoryClock => readout.gpu_memory_mhz,
            Reading::Vram => readout.vram_gb,
            Reading::VramTotal => readout.vram_total_gb,
            Reading::VramUsage => readout.vram_pct,
            Reading::VramTemperature => readout.vram_c,
            Reading::Ram => readout.ram_gb,
            Reading::RamTotal => readout.ram_total_gb,
            Reading::RamUsage => readout.ram_pct,
            Reading::CpuBusy => readout.cpu_busy_ms,
            Reading::GpuBusy => readout.gpu_busy_ms,
            Reading::GpuBusyDeviation => self.gpu_busy_deviation(),
            Reading::Latency => readout.latency_ms,
            Reading::AnimationError => readout.animation_ms,
            Reading::Low02 => readout.low02_fps,
            Reading::P02 => readout.p02_fps,
            Reading::Low01 => readout.low01_fps,
            Reading::P01 => readout.p01_fps,
            Reading::Elapsed => Some(readout.elapsed_s),
            Reading::Status | Reading::GpuName | Reading::CpuName => None,
        }
    }

    /// Readings that are words. A readout names no hardware, so its kind has to do.
    fn word(&self, reading: Reading) -> Option<&'static str> {
        match reading {
            Reading::Status if self.readout.recording => Some("Recording"),
            Reading::Status => Some("Ready"),
            Reading::GpuName => Some("GPU"),
            Reading::CpuName => Some("CPU"),
            _ => None,
        }
    }

    /// The frames of the last second, or of what there is of it, per second.
    fn current_fps(&self) -> Option<f64> {
        let (mut frames, mut span_ms) = (0_u32, 0.0);
        for ms in self.intervals.iter().rev() {
            frames += 1;
            span_ms += ms;
            if span_ms >= 1000.0 {
                break;
            }
        }
        (frames > 0).then(|| 1000.0 * f64::from(frames) / span_ms)
    }

    /// The highest clock of a core type, like the sensor that CapFrameX has for it. None if no
    /// sensor tells which cores are of this type.
    fn fastest_core(&self, core_type: &str) -> Option<f64> {
        members(&format!("role:cpu-clocks|{core_type}"))
            .into_iter()
            .filter_map(|core| self.readout.cores.get(core))
            .filter(|mhz| mhz.is_finite())
            .reduce(f64::max)
    }

    fn gpu_busy_deviation(&self) -> Option<f64> {
        let frame_ms = 1000.0 / self.readout.fps?;
        let busy_ms = self.readout.gpu_busy_ms?;
        Some(100.0 * (busy_ms - frame_ms).abs() / frame_ms)
    }

    /// Percent of the time that frames above their stutter limit took.
    fn stuttering(&self) -> Option<f64> {
        if self.intervals.is_empty() {
            return None;
        }
        let limits = analysis::stutter_limits(&self.intervals, STUTTER_FACTOR);
        let stutters = self.intervals.iter().zip(&limits);
        // An empty sum of f64 is negative zero, which displays as "-0.0%".
        let stuttered_ms: f64 = stutters
            .filter(|(ms, limit)| ms > limit)
            .fold(0.0, |sum, (ms, _)| sum + ms);
        Some(100.0 * stuttered_ms / self.intervals.iter().sum::<f64>())
    }
}

/// The newest values, as far as they can be times between frames.
fn newest(intervals_ms: &[f64]) -> Vec<f64> {
    let first = intervals_ms.len().saturating_sub(MAX_FRAMES);
    let values = intervals_ms[first..].iter().copied();
    values.filter(|&ms| analysis::is_interval(ms)).collect()
}

/// How a number is written.
#[derive(Debug, Clone, Copy)]
pub(super) struct Format {
    /// Turns the unit of the reading into that of the design.
    factor: Option<f64>,
    decimals: usize,
    is_clock: bool,
}

impl Format {
    /// A format string of a design is `%.0f` to `%.6f`. It is only compared with that pattern and
    /// never formats anything itself. With any other the `digits` count.
    pub fn new(
        format: Option<&str>,
        digits: Option<f64>,
        factor: Option<f64>,
        is_clock: bool,
    ) -> Self {
        let named = format
            .and_then(|format| format.strip_prefix("%.")?.strip_suffix('f'))
            .and_then(|digits| digits.parse::<usize>().ok());
        // The cast turns a negative number into 0 and a huge one into the largest.
        let decimals = named.or(digits.map(|digits| digits as usize));
        Self {
            factor,
            decimals: decimals.unwrap_or(0).min(MAX_DECIMALS),
            is_clock,
        }
    }

    /// Whether a number is still in the unit of its reading when it is written.
    pub fn keeps_unit(self) -> bool {
        self.factor.is_none() && !self.is_clock
    }

    /// A reading in the unit of the design. None for what is no reading.
    pub fn convert(self, value: f64) -> Option<f64> {
        let value = value * self.factor.unwrap_or(1.0);
        // False for NaN as well.
        (value.abs() < LIMIT).then_some(value)
    }

    pub fn write(self, value: f64) -> String {
        if self.is_clock {
            let seconds = value.max(0.0) as u64;
            let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
            return format!("{hours}:{minutes:02}:{:02}", seconds % 60);
        }
        let decimals = self.decimals;
        format!("{value:.decimals$}")
    }
}

#[test]
fn a_missing_display_low_never_comes_from_the_present_graph() {
    let mut readout = Readout {
        stats_timing: Timing::Display,
        intervals_ms: vec![10.; 100],
        ..Default::default()
    };
    let live = Live::new(&readout);
    assert_eq!(live.number(Reading::Low1), None);
    assert_eq!(live.number(Reading::Stuttering), None);
    readout.stats_timing = Timing::Present;
    assert_eq!(Live::new(&readout).number(Reading::Low1), Some(100.));
}

/// A value in a design.
#[derive(Debug, Clone)]
pub(super) struct Quantity {
    /// None for what a readout does not have.
    pub reading: Option<Reading>,
    pub unit: String,
    pub format: Format,
}

impl Quantity {
    /// The number in the unit of the design, None while it is missing.
    pub fn number(&self, live: &Live<'_>) -> Option<f64> {
        self.format.convert(live.number(self.reading?)?)
    }

    /// The value as the design writes it, without its unit. None while it is missing.
    pub fn text(&self, live: &Live<'_>) -> Option<String> {
        let word = live.word(self.reading?).map(str::to_owned);
        word.or_else(|| self.number(live).map(|value| self.format.write(value)))
    }
}
