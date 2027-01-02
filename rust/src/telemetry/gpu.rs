//! NVIDIA cards, read through an NVML session.
//!
//! Every card is read on its own and keeps its tracks for the whole recording, even when the driver
//! restarts in between. Which card is which never follows from the order in which NVML lists them.
//!
//! All readings of a card have the time of their read, also those that NVML has averaged itself. An
//! average is about the time before, but how long that was depends on the card, and NVML does not
//! tell it. To move it by a guess would make the time of other cards wrong.
//!
//! A card answers if it tells anything that is measured. The size of its memory never changes, and
//! the target of its fan is a decision of the driver, which could know both without the card. So
//! these two alone are no answer: the driver is opened again as if it had told nothing, and until
//! then they are gaps like everything else.
//!
//! When no card answers, the session is given up at once. If only some cards fall silent, a new
//! session is tried after a few seconds. It must still be able to read every card that was working.
//! A card that needs a full restart of NVML may stay missing while the others answer.

use super::{Cause, GB, Log, Source, device_name, gpu_name, is_in_time, track};
use crate::model::SensorTrack;
use std::fmt;

/// How long the driver is left alone after a card has not answered. Every further attempt waits
/// twice as long as the one before, until it answers again.
const RETRY_S: f64 = 5.0;

/// Lets NVIDIA's loader in the system directory take the real NVML from any other folder. A
/// variable of the user must not choose what an elevated program loads.
pub(super) const LOADER_REDIRECT: &str = "NVML_LOADER_ALT_PATH";

/// Why there is no NVML session. As text it is a sentence for the user, without its period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// There is no NVML.
    NotInstalled,
    /// The driver is not loaded, as after its card was removed or switched off.
    NotRunning,
    /// NVML works and lists none.
    NoCard,
    /// Somebody has set [`LOADER_REDIRECT`].
    Redirected,
    /// NVML cannot be loaded or lacks functions.
    Unusable,
    /// NVML could not be initialized, with this error.
    Failed(i32),
    /// There are cards, but nothing can be measured on any of them.
    Silent,
}

impl Refusal {
    /// Whether something is wrong with an NVIDIA card. The other reasons are those of a PC that has
    /// none at work.
    pub fn is_fault(self) -> bool {
        match self {
            Self::NotInstalled | Self::NotRunning | Self::NoCard => false,
            Self::Redirected | Self::Unusable | Self::Failed(_) | Self::Silent => true,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("No NVIDIA driver is installed"),
            Self::NotRunning => f.write_str("The NVIDIA driver is not running"),
            Self::NoCard => f.write_str("The NVIDIA driver has no card"),
            Self::Redirected => write!(
                f,
                "NVML is not used while the environment variable {LOADER_REDIRECT} is set"
            ),
            Self::Unusable => f.write_str("The NVIDIA driver is too old or damaged"),
            Self::Failed(error) => write!(f, "NVML failed with error {error}"),
            Self::Silent => f.write_str("No NVIDIA card answers NVML"),
        }
    }
}

/// What is recorded of every card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Metric {
    /// The time in which the card had work, in percent. NVML averages it over a sixth of a second
    /// to a second.
    Load,
    /// Of the chip, in °C.
    Temperature,
    /// Of the board, in W. On an RTX 30 and later that is the average of the last second, on most
    /// older cards the power of the moment.
    Power,
    /// With the part that the driver reserves, in GB.
    MemoryUsed,
    /// In MHz.
    CoreClock,
    /// In MHz as NVML counts it, 10501 for the 21 Gbps of an RTX 4090.
    MemoryClock,
    /// All memory of the card, in GB.
    MemoryTotal,
    /// How fast the driver wants the first fan to run, in percent of the highest speed at which
    /// NVIDIA finds its noise tolerable. It can be above 100. A fan that is blocked has the same
    /// target.
    FanTarget,
}

impl Metric {
    /// Whether it tells how the card is doing, and so that it works.
    fn is_measured(self) -> bool {
        !matches!(self, Self::MemoryTotal | Self::FanTarget)
    }
}

/// In the order of their tracks.
const METRICS: [Metric; 8] = [
    Metric::Load,
    Metric::Temperature,
    Metric::Power,
    Metric::MemoryUsed,
    Metric::CoreClock,
    Metric::MemoryClock,
    Metric::MemoryTotal,
    Metric::FanTarget,
];

/// What a card is asked, one after the other. An answer is about one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Query {
    Load,
    Temperature,
    Power,
    /// Tells [`Metric::MemoryUsed`] and [`Metric::MemoryTotal`], so the two always belong together.
    Memory,
    CoreClock,
    MemoryClock,
    FanTarget,
}

const QUERIES: [Query; 7] = [
    Query::Load,
    Query::Temperature,
    Query::Power,
    Query::Memory,
    Query::CoreClock,
    Query::MemoryClock,
    Query::FanTarget,
];

/// What one read tells about a card. None is what it does not know or did not answer.
#[derive(Default)]
pub(super) struct Reading([Option<f64>; METRICS.len()]);

impl Reading {
    pub fn set(&mut self, metric: Metric, value: Option<f64>) {
        self.0[metric as usize] = value;
    }

    pub fn get(&self, metric: Metric) -> Option<f64> {
        self.0[metric as usize]
    }

    /// Whether there is anything in it that was measured.
    fn is_answer(&self) -> bool {
        let mut measured = METRICS.into_iter().filter(|metric| metric.is_measured());
        measured.any(|metric| self.get(metric).is_some())
    }

    /// The values in the order of the tracks. There are none without an answer.
    fn values(&self) -> [Option<f64>; METRICS.len()] {
        let is_answer = self.is_answer();
        METRICS.map(|metric| self.get(metric).filter(|_| is_answer))
    }
}

/// A number of NVML, which writes -1 for what is not available. Without a sign that is the largest
/// one. Every other one is taken as it is.
pub(super) fn available(number: u32) -> Option<f64> {
    (number != u32::MAX).then_some(f64::from(number))
}

/// The memory in use and all of it in GB, from the bytes in one answer of NVML. A size that cannot
/// be true is left out. The part of it that is in use is not calculated: as the load of a memory it
/// would pass for how busy that is.
pub(super) fn memory_gb(used: u64, total: u64) -> [Option<f64>; 2] {
    let known = |bytes: u64| (bytes != u64::MAX).then_some(bytes);
    let used = known(used);
    let total = known(total).filter(|&total| total > 0 && used.is_none_or(|used| used <= total));
    [used, total].map(|bytes| bytes.map(|bytes| bytes as f64 / GB))
}

/// Tells one card from all others. Two are the same card if everything here is the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Identity {
    /// Where it is on the PCI bus, such as `0000:01:00.0`.
    pub address: String,
    /// Unique in the world and never changed. It is only compared: a record can be shared, and must
    /// not identify the card of its owner.
    pub uuid: Option<String>,
    pub model: Option<String>,
}

/// An open NVML session. Dropping it closes it.
pub(super) trait Nvml {
    /// The cards. The place of a card in this list stands for it during this session.
    fn cards(&self) -> Vec<Identity>;

    /// Asks a card once and adds what it tells. Whatever it does not answer or know stays missing.
    fn query(&self, place: usize, query: Query, reading: &mut Reading);
}

/// All cards that were seen during the recording.
pub(super) struct Gpus<N, F> {
    open: F,
    session: Option<N>,
    cards: Vec<Card>,
    /// When the next session may be opened, if there is none.
    retry: Retry,
    /// The same for a session that replaces the current one. None as long as no card is lost.
    renewal: Option<Retry>,
}

struct Card {
    identity: Identity,
    tracks: usize,
    /// Its place among the devices of the log.
    device: usize,
    /// Its place in the current session, None if that one does not have it.
    place: Option<usize>,
    /// Whether it has ever told anything.
    has_answered: bool,
    /// Whether it had and did not when it was asked last.
    is_lost: bool,
}

/// Attempts to open a session, with a longer pause after each one.
struct Retry {
    /// When the next one may be made.
    next_s: f64,
    /// The pause after that.
    pause_s: f64,
}

impl Retry {
    fn new() -> Self {
        Self {
            next_s: 0.0,
            pause_s: RETRY_S,
        }
    }

    /// Nobody tries again until the next pause is over.
    fn wait(&mut self, now_s: f64) {
        self.next_s = now_s + self.pause_s;
        self.pause_s *= 2.0;
    }
}

/// NVML may list a card whose driver has stopped reporting measurements.
fn answers(session: &impl Nvml, place: usize) -> bool {
    QUERIES.iter().any(|&query| {
        let mut reading = Reading::default();
        session.query(place, query, &mut reading);
        reading.is_answer()
    })
}

impl<N: Nvml, F: FnMut() -> Result<N, Refusal>> Gpus<N, F> {
    /// Fails if there is no NVIDIA card, no driver for it or no card that answers.
    pub fn open(log: &Log, open: F) -> Result<Self, Refusal> {
        let mut gpus = Self {
            open,
            session: None,
            cards: Vec::new(),
            retry: Retry::new(),
            renewal: None,
        };
        gpus.connect(log)?;
        if gpus.cards.is_empty() {
            return Err(Refusal::NoCard);
        }
        if !gpus.answers() {
            return Err(Refusal::Silent);
        }
        Ok(gpus)
    }

    /// Whether any card answers. NVML can list one that a broken or virtual driver cannot read.
    fn answers(&self) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        let mut places = self.cards.iter().filter_map(|card| card.place);
        places.any(|place| answers(session, place))
    }

    /// Opens a session and finds the cards of the last one in it. The last one stays if this fails.
    fn connect(&mut self, log: &Log) -> Result<(), Refusal> {
        let session = (self.open)()?;
        let mut found: Vec<(usize, Identity)> = session.cards().into_iter().enumerate().collect();
        found.sort_by(|(_, a), (_, b)| a.address.cmp(&b.address));
        if self.session.is_some() {
            // Keep the working handles and their indices until the new session proves usable.
            // Even a successful open can return an incomplete list or silent handles.
            for card in self
                .cards
                .iter()
                .filter(|card| card.has_answered && !card.is_lost)
            {
                if !found
                    .iter()
                    .any(|(place, id)| *id == card.identity && answers(&session, *place))
                {
                    return Err(Refusal::Silent);
                }
            }
        }
        self.session = Some(session);
        for card in &mut self.cards {
            card.place = None;
        }

        for (place, identity) in found {
            let mut cards = self.cards.iter_mut();
            match cards.find(|card| card.identity.address == identity.address) {
                Some(card) if card.identity == identity => card.place = Some(place),
                // Another card took its slot. That one must not go on with these tracks.
                Some(_) => {}
                None => {
                    let number = log.next_gpu();
                    self.cards.push(Card {
                        tracks: log.add(sensors(number, &identity.address)),
                        device: log.add_device(device_name(number)),
                        identity,
                        place: Some(place),
                        has_answered: false,
                        is_lost: false,
                    });
                }
            }
        }
        Ok(())
    }
}

impl<N: Nvml, F: FnMut() -> Result<N, Refusal>> Source for Gpus<N, F> {
    fn poll(&mut self, log: &Log) {
        let polled_s = log.now();
        let is_paused = self.session.is_none() && polled_s < self.retry.next_s;
        let renew = self
            .renewal
            .as_ref()
            .is_some_and(|retry| polled_s >= retry.next_s);
        if (self.session.is_none() && !is_paused) || renew {
            let _ = self.connect(log);
        }
        let mut answered = false;
        let mut heard = Vec::with_capacity(self.cards.len());
        for card in &mut self.cards {
            let asked_s = log.now();
            let known = self.session.as_ref().zip(card.place);
            let answers = log.record(card.tracks, || {
                let mut reading = Reading::default();
                if let Some((session, place)) = known {
                    // Every query can take a while, and nobody needs the rest after the end.
                    for query in QUERIES.into_iter().take_while(|_| !log.stopping()) {
                        session.query(place, query, &mut reading);
                    }
                }
                reading.values()
            });
            answered |= answers;
            card.has_answered |= answers;
            card.is_lost = card.has_answered && !answers;
            let silence = if !answers {
                Some(Cause::Failed)
            } else {
                (!is_in_time(asked_s, log.now())).then_some(Cause::Late)
            };
            heard.push((card.device, silence));
        }
        if log.stopping() {
            // Not every card was asked everything.
            return;
        }
        if !answered {
            // Not one answer from any card: the driver was restarted or removed, and what it handed
            // out to this session is worthless now.
            self.session = None;
            self.renewal = None;
            if !is_paused {
                self.retry.wait(log.now());
            }
            return;
        }
        self.retry = Retry::new();
        log.hear(polled_s, heard);
        if !self.cards.iter().any(|card| card.is_lost) {
            self.renewal = None;
            return;
        }
        let renewal = self.renewal.get_or_insert_with(Retry::new);
        if polled_s >= renewal.next_s {
            // The card was lost just now, or the last session has not helped.
            renewal.wait(log.now());
        }
    }
}

/// The sensors of a card.
fn sensors(number: usize, address: &str) -> [SensorTrack; METRICS.len()] {
    let card = gpu_name(number);
    METRICS.map(|metric| {
        let (name, kind, index, unit) = match metric {
            Metric::Load => ("Core", "Load", 0, "%"),
            Metric::Temperature => ("Core", "Temperature", 0, "°C"),
            Metric::Power => ("Power", "Power", 0, "W"),
            Metric::MemoryUsed => ("Memory Used", "Data", 0, "GB"),
            Metric::CoreClock => ("Core", "Clock", 0, "MHz"),
            Metric::MemoryClock => ("Memory", "Clock", 1, "MHz"),
            Metric::MemoryTotal => ("Memory Total", "Data", 1, "GB"),
            Metric::FanTarget => ("Fan Target", "Control", 0, "%"),
        };
        let kind_key = kind.to_ascii_lowercase();
        let key = format!("/gpu-nvidia/{address}/{kind_key}/{index}");
        track(key, format!("{card} {name}"), kind, unit)
    })
}
