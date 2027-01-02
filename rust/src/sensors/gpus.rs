//! Which of several GPUs rendered a game, as far as their loads tell.
//!
//! Every GPU of a PC has readings, also an idle one. What a game did is only in those of the GPU that
//! rendered it, and no reading says which one that was. The loads can at least rule a GPU out:
//!
//! - **An idle GPU** did not render a game that kept another one busy. A few percent can be a video
//!   or the desktop.
//! - **Two cards** can both have work, when one of them generates the frames that the other one did
//!   not render. The one with half the load of the other did not render. This needs two sources that
//!   never read the same card. NVML and the counters of Windows are such, while HWiNFO has all GPUs
//!   once more, and its load of a card is a bit different.
//! - **The graphics of a processor** show the picture that a card has rendered, and that can take
//!   them more of their time than the card needs. So they only rule out a card that is idle.

use super::is_gpu_load;
use crate::model::SensorTrack;
use std::collections::BTreeMap;

/// A GPU with a lower load may have been idle. One with a higher load was not.
const IDLE_PCT: f64 = 10.0;

/// The GPU that a track is about, as the source of its readings names it: `/gpu-nvidia/0000:01:00.0`
/// in a key such as `/gpu-nvidia/0000:01:00.0/load/0`, or `GPU1` where only the name of the track
/// has it. None for a track that tells no GPU.
pub(super) fn gpu(track: &SensorTrack) -> Option<&str> {
    // The third slash is behind the class and the number of the device.
    let mut slashes = track.key.match_indices('/');
    if track.key.starts_with('/')
        && let Some((end, _)) = slashes.nth(2)
    {
        return track.key.get(..end);
    }
    let name = track.name.split_whitespace().next()?;
    let (class, number) = name.split_at_checked(3)?;
    let is_gpu = class.eq_ignore_ascii_case("gpu") && number.bytes().all(|n| n.is_ascii_digit());
    is_gpu.then_some(name)
}

/// The load of every GPU in some tracks, in percent.
pub(crate) struct Loads<'a>(BTreeMap<&'a str, f64>);

impl<'a> Loads<'a> {
    /// `read` tells the load in a track, be it the average of a run or what was read last.
    pub fn new(tracks: &'a [SensorTrack], read: impl Fn(&SensorTrack) -> Option<f64>) -> Self {
        let mut loads = BTreeMap::new();
        for track in tracks.iter().filter(|track| is_gpu_load(track)) {
            let load = read(track).filter(|load| (0.0..=100.0).contains(load));
            if let Some((gpu, load)) = gpu(track).zip(load) {
                // HWiNFO has two loads of a GPU, as its driver and as Windows count it.
                let known = loads.entry(gpu).or_insert(load);
                *known = load.max(*known);
            }
        }
        Self(loads)
    }

    pub fn of(&self, gpu: &str) -> Option<f64> {
        self.0.get(gpu).copied()
    }

    /// Whether another GPU was so much busier that this one cannot have rendered the game.
    pub fn rule_out(&self, gpu: &str) -> bool {
        let Some(load) = self.of(gpu) else {
            return false;
        };
        let is_nvml = gpu.starts_with("/gpu-nvidia/");
        let is_other_card = |other: &str| {
            other.starts_with("/gpu-windows/") && !other.starts_with("/gpu-windows/i")
        };
        self.0.iter().any(|(other, &busy)| {
            let is_clear = if is_nvml && is_other_card(other) {
                busy >= 2.0 * load
            } else {
                load < IDLE_PCT && busy >= 4.0 * load
            };
            is_clear && busy >= IDLE_PCT
        })
    }
}
