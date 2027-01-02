//! Which tracks measure power, and which of them is the power of the GPU that rendered the run.

use super::gpus::{Loads, gpu};
use crate::model::{Run, SensorTrack};

/// A track that reads less than this many watts on average did not see a game rendered. It is the
/// input of a meter without a cable or a sensor that the card does not have.
const IDLE_W: f64 = 1.0;

/// Neither did a GPU with a lower average load, whether another one is known or not.
const UNUSED_PCT: f64 = 3.0;

/// What names a track of a graphics card.
const GPU: [&str; 7] = [
    "gpu", "graphics", "nvidia", "nvml", "geforce", "radeon", "pcat",
];

/// What names a part of the card or a limit in watts instead of its power.
const NOT_THE_POWER: [&str; 13] = [
    "core", "memory", "vram", "soc", "ppt", "pcie", "slot", "pin", "rail", "usb", "fan", "limit",
    "budget",
];

/// Where the power of the graphics card comes from, best first.
///
/// They can be a hundred watts apart on one card, so no function mixes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    /// A meter between the power supply and the card: PCAT, a PMD or an attached log.
    Meter,
    /// The total board power of the driver.
    Board,
    /// "GPU Power" of the driver: the board on NVIDIA cards, less than it on AMD cards.
    Driver,
    /// The chip alone.
    Chip,
    /// A board power that was calculated from other readings.
    Estimate,
}

struct Candidate<'run> {
    track: &'run SensorTrack,
    source: Source,
    device: Option<&'run str>,
    mean_w: f64,
}

/// What the user should know about a recording without [`gpu_power`], although it has the power of
/// a GPU.
const POWER_OF_ANOTHER_GPU: &str = "FPS per 10 W is missing. The GPU that rendered the game \
     reports no power here, only another one does. HWiNFO can add the reading.";

/// The track with the power of the GPU that rendered the run. None if only other GPUs have one.
///
/// Of several kinds of reading that is the first in this list: a meter at the card, the total board
/// power, "GPU Power", the chip alone, a simulated board power. The rails, the memory and the limits
/// of a card do not count, and neither does "GPU Power" in percent. Prefer a working
/// driver feed to a secondary HWiNFO feed. Within one source prefer the card that
/// drew the most. An idle or missing reading only counts without another.
///
/// Before all that, the loads of the GPUs rule out those that did not render (see `gpus`). A meter
/// counts whatever they say, because somebody connected it to the card under test.
///
/// The name of the track tells which reading it is. Another one can be passed to
/// [`efficiency`](super::efficiency).
pub fn gpu_power(run: &Run) -> Option<&SensorTrack> {
    let loads = Loads::new(&run.sensors, average);
    let mut candidates: Vec<Candidate> = run.sensors.iter().filter_map(Candidate::new).collect();
    candidates.retain(|candidate| !candidate.is_ruled_out(&loads));
    let mut draws = std::collections::BTreeMap::new();
    for candidate in &candidates {
        let peak = draws.entry(candidate.device).or_insert(0_f64);
        *peak = peak.max(candidate.mean_w);
    }
    let provider = |candidate: &Candidate| {
        // The numbering of HWiNFO's devices cannot be compared to PCI IDs.
        // Do not let a second provider win simply by reading a few watts higher.
        if candidate.track.key.starts_with("/gpu-hwinfo/i") {
            2
        } else if candidate.track.key.starts_with("/gpu-hwinfo/") {
            1
        } else {
            0
        }
    };
    let best = candidates.iter().min_by(|a, b| {
        let works = |candidate: &Candidate| candidate.mean_w >= IDLE_W;
        let is_meter = |candidate: &Candidate| candidate.source == Source::Meter;
        (works(b).cmp(&works(a)))
            .then_with(|| is_meter(b).cmp(&is_meter(a)))
            .then_with(|| provider(a).cmp(&provider(b)))
            .then_with(|| draws[&b.device].total_cmp(&draws[&a.device]))
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| b.mean_w.total_cmp(&a.mean_w))
    })?;
    Some(best.track)
}

/// A sentence for a recording whose readings have the power of a GPU, but not of the busy one.
pub(crate) fn note(tracks: &[SensorTrack]) -> Option<&'static str> {
    let loads = Loads::new(tracks, average);
    let candidates = tracks.iter().filter_map(Candidate::new);
    let mut working = candidates
        .filter(|candidate| candidate.mean_w >= IDLE_W)
        .peekable();
    let is_missing = working.peek().is_some()
        && working.all(|candidate| {
            candidate.source != Source::Meter
                && candidate.device.is_some_and(|gpu| loads.rule_out(gpu))
        });
    is_missing.then_some(POWER_OF_ANOTHER_GPU)
}

/// The plain average of the readings in a track. None without one.
fn average(track: &SensorTrack) -> Option<f64> {
    let readings = track.samples.iter().filter_map(|sample| sample.value);
    let (sum, count) = readings
        .filter(|value| value.is_finite())
        .fold((0.0, 0_u32), |(sum, count), value| (sum + value, count + 1));
    (count > 0).then(|| sum / f64::from(count))
}

impl<'run> Candidate<'run> {
    /// None for a track that is not the power of a graphics card.
    fn new(track: &'run SensorTrack) -> Option<Self> {
        let watts_per_unit = watts_per_unit(track)?;
        let source = source(track)?;
        Some(Self {
            track,
            source,
            device: gpu(track),
            mean_w: watts_per_unit * average(track).unwrap_or_default(),
        })
    }

    /// Whether the loads say that this GPU did not render the run.
    fn is_ruled_out(&self, loads: &Loads) -> bool {
        self.source != Source::Meter
            && self.device.is_some_and(|gpu| {
                loads.of(gpu).is_some_and(|load| load < UNUSED_PCT) || loads.rule_out(gpu)
            })
    }
}

/// How many watts the unit of a track is. None for a track that does not measure power.
///
/// The unit decides, because NVIDIA cards also have a "GPU Power" in percent of their limit. Only a
/// track without a unit goes by its kind, which stands for watts.
pub(super) fn watts_per_unit(track: &SensorTrack) -> Option<f64> {
    match track.unit.trim() {
        "W" | "w" => Some(1.0),
        "mW" => Some(1e-3),
        "kW" => Some(1e3),
        "" => track.kind.eq_ignore_ascii_case("power").then_some(1.0),
        _ => None,
    }
}

#[cfg(feature = "hud")]
pub(crate) fn is_gpu_power(track: &SensorTrack) -> bool {
    watts_per_unit(track).is_some() && source(track).is_some()
}

fn source(track: &SensorTrack) -> Option<Source> {
    let name = track.name.to_lowercase();
    let label = format!("{name} {}", track.key.to_lowercase());
    let named = |words: &[&str]| words.iter().any(|word| name.contains(word));
    let labelled = |words: &[&str]| words.iter().any(|word| label.contains(word));
    // "CPU Graphics" is a part of the processor's power.
    if !labelled(&GPU) || labelled(&["cpu"]) || named(&NOT_THE_POWER) {
        return None;
    }
    Some(if named(&["sim", "estimate"]) {
        Source::Estimate
    } else if labelled(&["pcat", "pmd", "(log", "w]"]) {
        // An attached log keeps its headers as keys, as in `GPU Power [W]`.
        Source::Meter
    } else if named(&["tbp", "board"]) {
        Source::Board
    } else if named(&["tdp", "chip"]) {
        Source::Chip
    } else {
        Source::Driver
    })
}
