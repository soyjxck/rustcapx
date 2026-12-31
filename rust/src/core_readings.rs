//! Readings of single CPU cores for the core groups of overlay designs.
//!
//! A design asks for a place in a group, such as `role:cpu-loads/3`, or `role:cpu-clocks|P/3` for
//! the third P-core. One that was saved on a PC names the sensor instead, escaped and behind the
//! CPU: `sensor:Intel%20Core%20Ultra%20X7%20358H%2Fload%2FCore%20%231%20P`. [`Key`] reads both, and
//! [`Values`] finds the latest reading for it in the sensor tracks of a run or of a live source.
//!
//! # Which tracks count
//!
//! - **Names** tell the core. `label` has those of CapFrameX, HWiNFO and FrameView.
//! - **Units** are never converted or mixed. Kind and unit of a track have to be those of the
//!   group, so a clock in GHz is left out.
//! - **One source** fills a group. Two CPUs both have a core 1, and two programs can number the
//!   same CPU differently. A group with readings from more than one stays empty, as it does in the
//!   original. When both built-in collectors supply CPU load, the explicitly enabled Windows
//!   logical-processor tracks take precedence over HWiNFO for the entire group.
//! - **The latest sample** counts alone. If it has no value, there is none, whatever was read
//!   before. Two tracks for one reading have to agree.
//!
//! # Places
//!
//! Readings are in the order of the original, by the number of the core and then by that of the
//! thread. The order of the tracks does not matter. Behind `|P` only cores count that are named so.
//!
//! A core keeps its place while it has no value. If it has no track at all, because a record holds
//! only some of the sensors, the other names tell what is missing:
//!
//! - Core numbers begin at 1 and leave none out.
//! - A name without a thread says that the core has only one. In a group with such names, a core
//!   with a numbered thread has two at least. In any other it has as many as the cores behind it,
//!   because hybrid CPUs number the cores with two threads first.
//! - One number missing between two cores of a type is a core of that type. Several can belong to
//!   another type that nobody recorded, since P- and E-cores can take turns. The places of a type
//!   do not count them.
#![forbid(unsafe_code)]

use crate::model::SensorTrack;
use label::{Core, CoreType, Label, Naming, decimal};
use std::collections::{BTreeMap, HashMap};

mod label;
#[cfg(test)]
mod tests;

/// The original has no larger groups.
const MAX_PLACE: u32 = 128;

/// Longer than any key of a design. The name of a CPU has up to 150 bytes when it is escaped.
const MAX_KEY: usize = 512;

/// What the readings of a group are about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Family {
    Loads,
    Clocks,
    EffectiveClocks,
    Temperatures,
    /// How many degrees are left until the core slows down.
    Headroom,
    Power,
    Vid,
}

/// What a family is called.
struct Names {
    /// In a design, behind `role:`.
    role: &'static str,
    /// The kind and the unit of its tracks.
    kind: &'static str,
    unit: &'static str,
    /// What stands behind the core in the names of CapFrameX, and in those of HWiNFO.
    endings: [&'static str; 2],
}

impl Family {
    const ALL: [Self; 7] = [
        Self::Loads,
        Self::Clocks,
        Self::EffectiveClocks,
        Self::Temperatures,
        Self::Headroom,
        Self::Power,
        Self::Vid,
    ];

    fn names(self) -> Names {
        let (role, kind, unit, endings) = match self {
            Self::Loads => ("cpu-loads", "Load", "%", ["", "Usage"]),
            Self::Clocks => ("cpu-clocks", "Clock", "MHz", ["", "Clock"]),
            Self::EffectiveClocks => (
                "cpu-effective-clocks",
                "Clock",
                "MHz",
                ["(Effective)", "Effective Clock"],
            ),
            Self::Temperatures => ("cpu-temperatures", "Temperature", "°C", ["", ""]),
            Self::Headroom => (
                "cpu-thermal-headroom",
                "Temperature",
                "°C",
                ["Distance to TjMax"; 2],
            ),
            Self::Power => ("cpu-core-power", "Power", "W", ["(SMU)", "Power"]),
            Self::Vid => ("cpu-core-vid", "Voltage", "V", ["VID"; 2]),
        };
        Names {
            role,
            kind,
            unit,
            endings,
        }
    }

    /// The family of a reading. Kind and unit have to fit, as far as they are there. A log can lack
    /// the kind, but one of the two is needed.
    fn of(label: &Label<'_>, kind: &str, unit: &str) -> Option<Self> {
        if kind.is_empty() && unit.is_empty() {
            return None;
        }
        Self::ALL.into_iter().find(|family| {
            let names = family.names();
            let ending = names.endings[usize::from(label.naming == Naming::Hwinfo)];
            let fits = |text: &str, name: &str| text.is_empty() || text.eq_ignore_ascii_case(name);
            fits(kind, names.kind)
                && fits(unit, names.unit)
                && label.ending.eq_ignore_ascii_case(ending)
        })
    }
}

/// What a design asks for: a place in a group, or a certain core.
///
/// It holds numbers and nothing else. The name of the CPU in a saved key is dropped, so it cannot
/// get into a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    family: Family,
    member: Member,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Member {
    /// Counts from 1, among all cores or among those of one type.
    Place(Option<CoreType>, u32),
    /// A core and its thread. None if the name has no thread.
    Thread(Core, Option<u32>),
}

impl Key {
    /// Reads the key of a design. None for anything but one reading of a CPU core.
    ///
    /// That includes `avg:10:role:cpu-loads/1`. Whoever keeps older readings for the average takes
    /// `avg:10:` off first.
    pub fn parse(key: &str) -> Option<Self> {
        if key.len() > MAX_KEY {
            return None;
        }
        match key.strip_prefix("role:") {
            Some(member) => Self::of_group(member),
            None => Self::of_sensor(key.strip_prefix("sensor:")?),
        }
    }

    /// The unit of the values that [`Values::get`] has for this key.
    pub fn unit(self) -> &'static str {
        self.family.names().unit
    }

    /// Reads `cpu-loads/3` or `cpu-loads|P/3`.
    fn of_group(member: &str) -> Option<Self> {
        let (group, place) = member.split_once('/')?;
        let (role, kind) = match group.split_once('|') {
            Some((role, kind)) => (role, Some(CoreType::parse(kind)?)),
            None => (group, None),
        };
        let mut families = Family::ALL.into_iter();
        let family = families.find(|family| family.names().role == role)?;
        let place = decimal(place, MAX_PLACE).filter(|place| *place > 0)?;
        Some(Self {
            family,
            member: Member::Place(kind, place),
        })
    }

    /// Reads `<CPU>/load/Core #1 P`, which is escaped.
    fn of_sensor(id: &str) -> Option<Self> {
        // Where several CPUs have one name, the original adds which of them is meant. A group with
        // readings of two CPUs stays empty here, so there is nothing to find.
        if id.contains(":runtime:") {
            return None;
        }
        let id = unescape(id);
        // The name of a CPU can have a slash as well: "w/ Radeon 890M". The first kind ends it.
        let is_kind = |text: &str| {
            let mut families = Family::ALL.into_iter();
            families.any(|family| family.names().kind.eq_ignore_ascii_case(text))
        };
        let (kind, name) = id
            .match_indices('/')
            .filter_map(|(slash, _)| id[slash + 1..].split_once('/'))
            .find(|(kind, _)| is_kind(kind))?;
        let label = Label::parse(name).filter(|label| label.naming == Naming::CapFrameX)?;
        Some(Self {
            family: Family::of(&label, kind, "")?,
            member: Member::Thread(label.core, label.thread),
        })
    }
}

/// The latest readings of the CPU cores in a set of tracks.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Values(HashMap<Key, f64>);

impl Values {
    /// Takes the readings of cores from the tracks of one run, or of a live source. The tracks can
    /// have any order.
    pub fn from_tracks(tracks: &[SensorTrack]) -> Self {
        let readings: Vec<Reading<'_>> = tracks.iter().filter_map(Reading::new).collect();
        let mut values = Self::default();
        for family in Family::ALL {
            let mut group: Vec<&Reading<'_>> = readings
                .iter()
                .filter(|reading| reading.family == family)
                .collect();
            if family == Family::Loads && group.iter().any(|r| r.source.0 == "cpu-logical") {
                group.retain(|r| !r.source.0.starts_with("cpu-hwinfo/"));
            }
            // With two sources nobody can tell whose core 1 a design means.
            if group
                .windows(2)
                .all(|pair| pair[0].source == pair[1].source)
            {
                values.add(family, &group);
            }
        }
        values
    }

    /// The latest value, in the unit of the key. None if there is none, or none that is certain.
    pub fn get(&self, key: Key) -> Option<f64> {
        self.0.get(&key).copied()
    }

    /// Adds a group whose readings have one source.
    fn add(&mut self, family: Family, group: &[&Reading<'_>]) {
        let tells_cores = group
            .iter()
            .all(|reading| reading.source.1 != Naming::Processors);
        let cores = cores(group);

        // A core can have more threads than tracks: as many as any core behind it, and at least two
        // where other cores have no number for their only one.
        let has_single = cores.values().any(|threads| threads.is_single);
        let mut most = 1;
        let mut expected: Vec<u32> = cores
            .values()
            .rev()
            .map(|threads| {
                let least = if has_single && !threads.is_single {
                    2
                } else {
                    1
                };
                most = threads.count().max(least).max(most);
                most
            })
            .collect();
        expected.reverse();

        let mut next = 1;
        let mut next_of_type: HashMap<CoreType, u32> = HashMap::new();
        // The first core of a hybrid CPU is a P-core, so one that is missing in front is one too.
        let mut last = Core {
            number: 0,
            kind: Some(CoreType::P),
        };
        for ((&core, threads), expected) in cores.iter().zip(expected) {
            let width = if threads.is_single {
                threads.count()
            } else {
                expected
            };
            let missing = core.number.saturating_sub(last.number + 1);

            let place = next + missing * expected;
            next = place + width;
            let place_of_type = core.kind.map(|kind| {
                let next = next_of_type.entry(kind).or_insert(1);
                if missing == 1 && last.kind == core.kind {
                    *next += expected;
                }
                let place = *next;
                *next += width;
                (kind, place)
            });
            last = core;

            for (&thread, &value) in &threads.values {
                let Some(value) = value else { continue };
                let mut set = |member| {
                    self.0.insert(Key { family, member }, value);
                };
                set(Member::Place(None, place + thread - 1));
                if let Some((kind, place)) = place_of_type {
                    set(Member::Place(Some(kind), place + thread - 1));
                }
                if tells_cores {
                    set(Member::Thread(core, Some(thread)));
                    // The only thread of a core has a number in some names and none in others.
                    if width == 1 {
                        set(Member::Thread(core, None));
                    }
                }
            }
        }
    }
}

/// A track that is about a core.
struct Reading<'a> {
    family: Family,
    /// The CPU, and whose names it has.
    source: (&'a str, Naming),
    core: Core,
    thread: Option<u32>,
    value: Option<f64>,
}

impl<'a> Reading<'a> {
    fn new(track: &'a SensorTrack) -> Option<Self> {
        let cpu = cpu(&track.key)?;
        let label = if cpu.starts_with("cpu-hwinfo/") {
            // The live catalog writes one-based core numbers and HWiNFO quantity
            // names. recording::add_shared can add the provider to the name.
            let name = track.name.strip_suffix(" (HWiNFO)").unwrap_or(&track.name);
            let (device, core) = name.split_once(' ')?;
            if !device
                .strip_prefix("CPU")?
                .bytes()
                .all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let mut label = Label::parse(core).filter(|label| label.naming == Naming::CapFrameX)?;
            label.naming = Naming::Hwinfo;
            label
        } else {
            Label::parse(&track.name)?
        };
        Some(Self {
            family: Family::of(&label, track.kind.trim(), track.unit.trim())?,
            source: (cpu, label.naming),
            core: label.core,
            thread: label.thread,
            value: latest(track),
        })
    }
}

/// The readings of one core by thread, counted from 1.
#[derive(Default)]
struct Threads {
    values: BTreeMap<u32, Option<f64>>,
    /// Whether a name without a thread says that there is only one.
    is_single: bool,
}

impl Threads {
    fn add(&mut self, thread: Option<u32>, value: Option<f64>) {
        self.is_single |= thread.is_none();
        let known = self.values.entry(thread.unwrap_or(1)).or_insert(value);
        // Nobody can tell which of two tracks is right.
        if *known != value {
            *known = None;
        }
    }

    /// How many threads the names tell of.
    fn count(&self) -> u32 {
        let last = self.values.last_key_value();
        last.map_or(1, |(thread, _)| *thread)
    }
}

/// Sorts a group by core and by thread.
fn cores(group: &[&Reading<'_>]) -> BTreeMap<Core, Threads> {
    // Where there is a "Core #0", "Core #1" is the second one.
    let offset = u32::from(group.iter().any(|reading| reading.core.number == 0));
    let mut cores: BTreeMap<Core, Threads> = BTreeMap::new();
    for reading in group {
        let core = Core {
            number: reading.core.number + offset,
            kind: reading.core.kind,
        };
        let threads = cores.entry(core).or_default();
        threads.add(reading.thread, reading.value);
    }
    cores
}

/// The value of the latest sample. A sample without a time does not count.
fn latest(track: &SensorTrack) -> Option<f64> {
    let samples = track.samples.iter();
    let last = samples
        .filter(|sample| sample.time_s.is_finite())
        .max_by(|a, b| a.time_s.total_cmp(&b.time_s))?;
    last.value.filter(|value| value.is_finite())
}

/// The CPU in the key of a track. None if the key names another device.
///
/// Most keys are paths, and `/intelcpu/1/load/2` belongs to the second CPU of a PC. The number
/// behind `cpu-logical` is that of a processor, and one numbering goes through all CPUs. Logs have
/// keys of their own that tell no device, so all of them count as one.
fn cpu(key: &str) -> Option<&str> {
    let Some(path) = key.strip_prefix('/') else {
        return Some("");
    };
    let mut slashes = path.match_indices('/').map(|(slash, _)| slash);
    let class = &path[..slashes.next().unwrap_or(path.len())];
    if class == "cpu-logical" {
        return Some(class);
    }
    let device = &path[..slashes.next().unwrap_or(path.len())];
    class.contains("cpu").then_some(device)
}

/// Resolves escapes such as `%23`. Anything else stays as it is.
fn unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [byte, behind @ ..] = rest {
        rest = behind;
        if *byte == b'%'
            && let [high, low, behind @ ..] = behind
            && let (Some(high), Some(low)) = (hex(*high), hex(*low))
        {
            bytes.push(16 * high + low);
            rest = behind;
        } else {
            bytes.push(*byte);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn hex(digit: u8) -> Option<u8> {
    char::from(digit).to_digit(16).map(|value| value as u8)
}
