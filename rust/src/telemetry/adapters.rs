//! The GPUs of any make, as Windows itself counts their work and their memory. It stands in for
//! [`gpu`](super::gpu) on a PC where no card answers NVML, such as one with an AMD or Intel GPU.
//! Where one does, it has the GPUs beside those of NVIDIA.
//!
//! Windows has both counters since Windows 10 1709, for drivers of WDDM 2.0 and later:
//!
//! - **The load** comes from `\GPU Engine(*)\Utilization Percentage`, the part of the time for
//!   which one engine of a GPU worked for one process. The processes of an engine are added up,
//!   because they take turns on it. Engines never are: they work at the same time, some of them on
//!   the same cores, so their sum means nothing. Each track is the busiest engine of its class.
//!   Only 3D counts as graphics load. Compute, copy and video come from the same counter array
//!   and can be busy independently. Unknown classes are ignored. AMD has one engine that decodes as
//!   well as encodes, so that one has a class of its own.
//! - **The memory** is `\GPU Adapter Memory(*)\Dedicated Usage`, what is in use of the memory that
//!   only the GPU has. That is the one on a card. A GPU inside the processor has what the firmware
//!   sets aside for it, which can be nothing. The RAM that such a GPU shares with the processor is
//!   left out.
//!
//! What to know about the tracks:
//!
//! - They are about a whole GPU and all programs on it, like those of NVML, and not about the
//!   recorded game alone. NVML calls something else the load, the time in which a card had any
//!   work, so this one is named "3D Engine" and not "Core".
//! - A load is the average since the read before, so it has the middle of that time, and the first
//!   one comes with the second read. The memory has the time of its read. A process counts from the
//!   second read that has it, so the load can be too low for one sample while a program starts or
//!   ends.
//! - Windows tells adapters apart by their LUID, a number that is valid until the PC or the driver
//!   starts again. The counters tell neither maker nor model, so keys begin with `/gpu-windows/`. An
//!   `i` before the LUID marks the graphics of a processor, as in the keys of HWiNFO. Linked cards
//!   are parts of one adapter, and each part has tracks of its own.
//! - Not every adapter is a GPU: the software renderer of Windows has engines for 3D that do
//!   nothing, and a neural processor (NPU) has none for 3D. So an adapter gets its tracks as soon
//!   as it has a 3D engine and either any engine works or dedicated memory is in use. A program that
//!   does render in software makes its renderer look like one more GPU.
//! - Of several GPUs that are found at once, cards come before the graphics of a processor and those
//!   with more memory before others. LUIDs have another order after every start of the PC.

use super::{Cause, GB, Log, Source, device_name, gpu_name, is_in_time, track};
use crate::{model::SensorTrack, system_info::gpus::Gpu};
use std::{cmp::Reverse, collections::BTreeMap};

/// More GPUs than any PC has. One whose driver starts again during the recording gets another LUID
/// and counts as another GPU, because nobody can tell that it is the same.
const MAX_GPUS: usize = 32;

/// What drivers call the engines of a class, and its display name. The index is also the stable
/// /load/ index.
const ENGINE_CLASSES: [(&[&str], &str); 7] = [
    (&["3D"], "3D"),
    (&["Compute", "High Priority Compute"], "Compute"),
    (&["Copy"], "Copy"),
    (&["VideoDecode"], "Video Decode"),
    (&["VideoEncode"], "Video Encode"),
    (&["VideoProcessing"], "Video Processing"),
    (&["Video Codec"], "Video Codec"),
];

/// The class of an engine. Other drivers number theirs as in `Compute_0`, and AMD's also has spaces
/// in the names: `Compute 1`, `Video Decode 1`.
fn engine_class(kind: &str) -> Option<usize> {
    fn letters(name: &str) -> impl Iterator<Item = u8> {
        let letters = name.bytes().filter(|letter| !matches!(letter, b' ' | b'_'));
        letters.map(|letter| letter.to_ascii_lowercase())
    }
    let kind = kind.trim_end_matches(|letter: char| letter.is_ascii_digit());
    ENGINE_CLASSES
        .iter()
        .position(|(names, _)| names.iter().any(|name| letters(name).eq(letters(kind))))
}

/// The two counters. A read covers all processes and GPUs at once, and only the name of a value
/// tells what it is about.
pub(super) trait Counters {
    /// For how long an engine had worked for a process by the time of a read.
    type Busy: Copy;

    /// Reads the engines and hands over every value with its name. False if Windows does not
    /// answer.
    fn engines(&mut self, each: impl FnMut(&str, Self::Busy)) -> bool;

    /// The part of the time between two reads for which an engine worked for a process, in percent.
    /// None if the two values do not fit together.
    fn percent(&self, before: Self::Busy, now: Self::Busy) -> Option<f64>;

    /// Reads the dedicated memory in use and hands over the bytes of every GPU with its name. There
    /// are none if Windows does not answer.
    fn memory(&mut self, each: impl FnMut(&str, f64));

    /// What Windows knows about the GPUs apart from the counters. There are none if it does not
    /// tell.
    fn gpus(&self) -> Vec<Gpu> {
        Vec::new()
    }
}

/// A GPU, or something else that Windows treats like one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Adapter {
    luid: u64,
    /// Which one of several linked cards, 0 for a single one.
    part: u32,
}

/// The part of a GPU that does one thing at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Engine {
    adapter: Adapter,
    number: u32,
    class: usize,
}

/// What an engine does for one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Work {
    engine: Engine,
    process: u32,
}

impl Adapter {
    /// Reads the name of a memory value, such as `luid_0x00000000_0x0000D1A3_phys_0`.
    fn from_name(name: &str) -> Option<Self> {
        let (adapter, rest) = Self::take(name)?;
        rest.is_empty().then_some(adapter)
    }

    /// Takes an adapter off the start of a name and returns it with the rest.
    fn take(name: &str) -> Option<(Self, &str)> {
        let (high, rest) = take_number(name, "luid_0x", 16)?;
        let (low, rest) = take_number(rest, "_0x", 16)?;
        let (part, rest) = take_number(rest, "_phys_", 10)?;
        let luid = (u64::from(high) << 32) | u64::from(low);
        Some((Self { luid, part }, rest))
    }
}

impl Work {
    /// Reads the name of an engine value, such as
    /// `pid_4242_luid_0x00000000_0x0000D1A3_phys_0_eng_0_engtype_3D`.
    fn from_name(name: &str) -> Option<Self> {
        let (process, rest) = take_number(name, "pid_", 10)?;
        let (adapter, rest) = Adapter::take(rest.strip_prefix('_')?)?;
        let (number, kind) = take_number(rest, "_eng_", 10)?;
        let (prefix, kind) = kind.split_at_checked("_engtype_".len())?;
        if !prefix.eq_ignore_ascii_case("_engtype_") {
            return None;
        }
        // Engines of one class still have different numbers when the processes on each are added.
        let engine = Engine {
            adapter,
            number,
            class: engine_class(kind)?,
        };
        Some(Self { engine, process })
    }
}

/// Takes a label and the number behind it off the start of a name and returns the number with the
/// rest. Letters may have either case, as hexadecimal digits do.
fn take_number<'a>(name: &'a str, label: &str, radix: u32) -> Option<(u32, &'a str)> {
    let (start, rest) = name.split_at_checked(label.len())?;
    let end = rest.find(|letter: char| !letter.is_digit(radix));
    let (digits, rest) = rest.split_at(end.unwrap_or(rest.len()));
    let number = u32::from_str_radix(digits, radix).ok()?;
    let is_label = start.eq_ignore_ascii_case(label);
    is_label.then_some((number, rest))
}

/// All GPUs that were in use during the recording.
pub(super) struct Adapters<C: Counters> {
    counters: C,
    /// Whether NVML reads the cards of NVIDIA, which must not show up twice.
    beside_nvml: bool,
    /// What Windows knows about them, by LUID. None is an adapter that it does not list as a GPU.
    gpus: BTreeMap<u64, Option<Gpu>>,
    /// The last answer about the engines, which is where the time of the next loads begins. None if
    /// nobody knows when that was.
    before: Option<Answer<C::Busy>>,
    cards: Vec<Card>,
}

/// How long the engines had worked for every process by the time of a read.
struct Answer<B> {
    time_s: f64,
    busy: BTreeMap<Work, B>,
}

struct Card {
    adapter: Adapter,
    tracks: usize,
    /// Its place among the devices of the log.
    device: usize,
    /// Whether dedicated memory was ever in use. Until then 0 is no reading, because Windows also
    /// reports it for a GPU without such memory.
    has_memory: bool,
}

/// What one read tells about an adapter.
#[derive(Clone, Copy, Default)]
struct Reading {
    /// Whether it has an engine for 3D that a process can use.
    has_3d: bool,
    loads: [Option<f64>; ENGINE_CLASSES.len()],
    memory_gb: Option<f64>,
}

impl<C: Counters> Adapters<C> {
    /// The GPUs get their tracks when a read finds them.
    pub fn new(counters: C) -> Self {
        Self {
            counters,
            beside_nvml: false,
            gpus: BTreeMap::new(),
            before: None,
            cards: Vec::new(),
        }
    }

    /// The same without the cards of NVIDIA.
    pub fn beside_nvml(counters: C) -> Self {
        Self {
            beside_nvml: true,
            ..Self::new(counters)
        }
    }

    /// Reads the engines and fills in the loads. Returns when Windows answered, None if it did not.
    fn read_engines(
        &mut self,
        log: &Log,
        began_s: f64,
        readings: &mut BTreeMap<Adapter, Reading>,
    ) -> Option<f64> {
        let mut busy = BTreeMap::new();
        let answered = self.counters.engines(|name, time| {
            if let Some(work) = Work::from_name(name) {
                busy.insert(work, time);
            }
        });
        if !answered {
            // The next answer is compared with the last one, however many reads failed in between.
            return None;
        }

        let time_s = log.now();
        let now = Answer { time_s, busy };
        for work in now.busy.keys() {
            if work.engine.class == 0 {
                readings.entry(work.engine.adapter).or_default().has_3d = true;
            }
        }
        for (engine, percent) in self.loads(log, &now) {
            let reading = readings.entry(engine.adapter).or_default();
            let load = &mut reading.loads[engine.class];
            if *load < Some(percent) {
                *load = Some(percent);
            }
        }
        // Nobody knows when a slow answer was true, so no load can begin with it.
        self.before = is_in_time(began_s, time_s).then_some(now);
        Some(time_s)
    }

    /// For which part of the time since the last answer every engine worked, in percent. One whose
    /// processes are all new is missing.
    fn loads(&self, log: &Log, now: &Answer<C::Busy>) -> BTreeMap<Engine, f64> {
        let mut loads = BTreeMap::new();
        let Some(before) = &self.before else {
            return loads;
        };
        // The time in which the PC slept passes for the counter, but not as work.
        if !log.is_current(now.time_s - before.time_s) {
            return loads;
        }
        for (work, &busy) in &now.busy {
            let Some(&earlier) = before.busy.get(work) else {
                continue;
            };
            let percent = self.counters.percent(earlier, busy);
            if let Some(percent) = percent.filter(|part| part.is_finite() && *part >= 0.0) {
                *loads.entry(work.engine).or_insert(0.0) += percent;
            }
        }
        for load in loads.values_mut() {
            // The processes are not read at exactly the same moment, so the sum can be a bit off.
            *load = f64::min(*load, 100.0);
        }
        loads
    }

    /// Reads the memory and fills it in.
    fn read_memory(&mut self, readings: &mut BTreeMap<Adapter, Reading>) {
        self.counters.memory(|name, bytes| {
            let adapter = Adapter::from_name(name).filter(|_| bytes.is_finite() && bytes >= 0.0);
            if let Some(adapter) = adapter {
                readings.entry(adapter).or_default().memory_gb = Some(bytes / GB);
            }
        });
    }

    /// What Windows knows about an adapter. Only one that has come since is worth another question.
    fn gpu(&mut self, luid: u64) -> Option<&Gpu> {
        if !self.gpus.contains_key(&luid) {
            let gpus = self.counters.gpus();
            self.gpus
                .extend(gpus.into_iter().map(|gpu| (gpu.luid, Some(gpu))));
        }
        self.gpus.entry(luid).or_default().as_ref()
    }

    /// Gives the GPUs among these adapters their tracks if they have none yet.
    fn add(&mut self, log: &Log, adapters: impl Iterator<Item = Adapter>) {
        let mut new = Vec::new();
        for adapter in adapters {
            if self.cards.iter().any(|card| card.adapter == adapter) {
                continue;
            }
            let beside_nvml = self.beside_nvml;
            let gpu = self.gpu(adapter.luid);
            // Nobody may take a card of NVIDIA for another GPU, so its maker has to be known.
            if beside_nvml && gpu.is_none_or(|gpu| gpu.vendor == 0 || gpu.is_nvidia()) {
                continue;
            }
            let (integrated, memory) = gpu.map_or((false, 0), |gpu| (gpu.integrated, gpu.memory));
            new.push((integrated, Reverse(memory), adapter));
        }
        new.sort_unstable();
        for (integrated, _, adapter) in new {
            if self.cards.len() >= MAX_GPUS {
                return;
            }
            let number = log.next_gpu();
            self.cards.push(Card {
                adapter,
                tracks: log.add(sensors(number, adapter, integrated)),
                device: log.add_device(device_name(number)),
                has_memory: false,
            });
        }
    }
}

impl<C: Counters> Source for Adapters<C> {
    fn poll(&mut self, log: &Log) {
        let since_s = self.before.as_ref().map(|before| before.time_s);
        let began_s = log.begin_read();
        let mut readings = BTreeMap::new();
        let answered_s = self.read_engines(log, began_s, &mut readings);
        let knows_engines = answered_s.is_some();
        // The next loads begin with this answer, so these have to end with it and not any later.
        let engines_s = answered_s.unwrap_or_else(|| log.now());
        self.read_memory(&mut readings);
        let memory_s = log.now();

        let used = readings.iter().filter(|(_, reading)| {
            // Without an answer about the engines, the memory in use has to be enough.
            let can_be_gpu = reading.has_3d || !knows_engines;
            let is_in_use = reading.loads.iter().flatten().any(|&load| load > 0.0)
                || reading.memory_gb > Some(0.0);
            can_be_gpu && is_in_use
        });
        self.add(log, used.map(|(&adapter, _)| adapter));
        let mut has_values = false;
        for card in &mut self.cards {
            let reading = readings.get(&card.adapter).copied().unwrap_or_default();
            card.has_memory |= reading.memory_gb > Some(0.0);
            let memory_gb = reading.memory_gb.filter(|_| card.has_memory);
            // The memory is about this moment, the load about the time since the last answer.
            log.write(
                card.tracks + ENGINE_CLASSES.len(),
                engines_s..memory_s,
                None,
                [memory_gb],
            );
            log.write(card.tracks, began_s..engines_s, since_s, reading.loads);
            has_values |= reading.loads.iter().any(Option::is_some) || memory_gb.is_some();
        }

        // Windows lists a GPU as long as it is there, also while nothing uses it.
        let is_listed = |card: &Card| readings.contains_key(&card.adapter);
        if has_values {
            let silence = |card: &Card| (!is_listed(card)).then_some(Cause::Failed);
            log.hear(
                began_s,
                self.cards.iter().map(|card| (card.device, silence(card))),
            );
            return;
        }
        // Without a GPU nothing was written, so nothing tells yet why there are no values.
        if !knows_engines {
            log.blame(Cause::Failed);
        } else if self.before.is_none() {
            log.blame(Cause::Late);
        } else if since_s.is_some() {
            // The first answer alone cannot tell this, because a load takes two.
            if self.beside_nvml && self.cards.iter().all(is_listed) {
                // The graphics of a processor have nothing to do beside a card that drives the
                // displays. Nobody misses their readings.
                log.excuse();
            } else {
                log.blame(Cause::NoGpu);
            }
        }
    }
}

/// The engine classes followed by dedicated memory. Unanswered tracks stay hidden.
fn sensors(number: usize, adapter: Adapter, integrated: bool) -> impl Iterator<Item = SensorTrack> {
    let Adapter { luid, part } = adapter;
    let (high, low) = (luid >> 32, luid & 0xffff_ffff);
    let mark = if integrated { "i" } else { "" };
    let device = format!("/gpu-windows/{mark}luid_0x{high:08x}_0x{low:08x}_phys_{part}");
    let gpu = gpu_name(number);
    let memory = track(
        format!("{device}/data/0"),
        format!("{gpu} Dedicated Memory Used"),
        "Data",
        "GB",
    );
    ENGINE_CLASSES
        .into_iter()
        .enumerate()
        .map(move |(index, (_, name))| {
            track(
                format!("{device}/load/{index}"),
                format!("{gpu} {name} Engine"),
                "Load",
                "%",
            )
        })
        .chain([memory])
}
