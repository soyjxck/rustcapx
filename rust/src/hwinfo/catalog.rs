//! Which readings of HWiNFO are taken, and as what.
//!
//! [`known`] has them by the English label that HWiNFO gives them. The label a user can change is
//! not read. What a track is called comes from there as well and follows CapFrameX, whose rules for
//! imported records then hold here too.
//!
//! The same label means something else on another device, such as the `CPU` temperature that the
//! mainboard measures beside the socket. So a reading only counts below the device it is about.
//! Limits and distances to them are listed like temperatures and loads but measure nothing. They
//! are not taken, and neither is `Average Effective Clock`: idle cores pull it far below the clock
//! the CPU runs at, and next to a game it would pass for that.

use super::{
    Diagnostics, Selection,
    layout::{Header, Reading},
};
use crate::model::{Sample, SensorTrack};
use std::collections::BTreeMap;

/// A device with readings of its own. The order is that of the tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Device {
    Cpu(u8),
    /// Cards come before the graphics of a processor.
    Gpu {
        integrated: bool,
        number: u8,
    },
    /// The PC itself, and whatever has no name of its own here.
    Pc,
}

impl Device {
    /// The device of a sensor such as `CPU [#0]: AMD Ryzen 7 9800X3D: Enhanced`. Current versions
    /// tell a card from integrated graphics, `dGPU` from `iGPU`, and older ones call both `GPU`.
    fn of(sensor: &str) -> Self {
        let numbered = || {
            let (class, rest) = sensor.split_once(" [#")?;
            let (number, _) = rest.split_once(']')?;
            Some((class, number.parse::<u8>().ok()?))
        };
        match numbered() {
            Some(("CPU", number)) => Self::Cpu(number),
            Some(("GPU" | "dGPU", number)) => Self::Gpu {
                integrated: false,
                number,
            },
            Some(("iGPU", number)) => Self::Gpu {
                integrated: true,
                number,
            },
            _ => Self::Pc,
        }
    }

    fn part(self) -> Part {
        match self {
            Self::Cpu(_) => Part::Cpu,
            Self::Gpu { .. } => Part::Gpu,
            Self::Pc => Part::Memory,
        }
    }
}

/// What the readings of a device are about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Cpu,
    Gpu,
    Memory,
}

/// What a reading measures. The order is that of the tracks of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Temperature,
    Power,
    Clock,
    Load,
    Data,
    Fan,
}

impl Kind {
    /// The kinds that HWiNFO lists under one of its types: 1 is temperature, 3 fan, 5 power, 6
    /// clock, 7 usage and 8 anything else. Shares and sizes are found under both of the last two.
    fn of(number: u32) -> &'static [Self] {
        match number {
            1 => &[Self::Temperature],
            3 => &[Self::Fan],
            5 => &[Self::Power],
            6 => &[Self::Clock],
            7 | 8 => &[Self::Load, Self::Data],
            _ => &[],
        }
    }

    /// The kind and the unit of the tracks.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Temperature => ("Temperature", "°C"),
            Self::Power => ("Power", "W"),
            Self::Clock => ("Clock", "MHz"),
            Self::Load => ("Load", "%"),
            Self::Data => ("Data", "GB"),
            Self::Fan => ("Fan", "RPM"),
        }
    }

    /// How a value with the unit gets that of the tracks: what is subtracted from it, and by what
    /// the rest is divided then. None for a unit that is not known.
    fn scale(self, unit: &str) -> Option<(f64, f64)> {
        let unit = unit.trim();
        match self {
            // The degree sign depends on the code page of Windows. The letter behind it does not,
            // and it is what a user can change: HWiNFO also shows Fahrenheit.
            Self::Temperature => match unit.trim_start_matches(|c: char| !c.is_ascii()) {
                "C" => Some((0.0, 1.0)),
                "F" => Some((32.0, 1.8)),
                _ => None,
            },
            // A GB has 2^30 bytes in CapFrameX.
            Self::Data if unit == "MB" => Some((0.0, 1024.0)),
            _ => (unit == self.names().1).then_some((0.0, 1.0)),
        }
    }

    /// Whether a PC can have such a value. Any other comes from a sensor that failed, or it was
    /// read while HWiNFO was writing it.
    fn is_possible(self, value: f64) -> bool {
        match self {
            Self::Temperature => (-273.15..=1e3).contains(&value),
            Self::Load => (0.0..=1e3).contains(&value),
            _ => (0.0..=1e6).contains(&value),
        }
    }
}

/// The labels of the readings that are taken and what their tracks are called behind the name of
/// the device. The best reading comes first, because a display with room for one shows that. Of two
/// labels with one name the first is taken, if there are both.
///
/// Most labels are from published logs of Ryzen, Core and GeForce systems. There was none of a
/// Radeon: `Total Board Power`, `GPU ASIC Power` and `GPU Utilization` are what other programs look
/// for, and a card that calls them something else lacks the track.
fn known(part: Part, kind: Kind) -> &'static [(&'static str, &'static str)] {
    match (part, kind) {
        (Part::Cpu, Kind::Temperature) => &[
            ("CPU Package", "Package"),
            ("CPU (Tctl/Tdie)", "Package (Tctl/Tdie)"),
            // Two readings where Tctl has an offset that only steers the fans.
            ("CPU (Tdie)", "(Tdie)"),
            ("CPU (Tctl)", "(Tctl)"),
            ("CPU Die (average)", "Average"),
            ("CPU CCD1 (Tdie)", "CCD1 (Tdie)"),
            ("CPU CCD2 (Tdie)", "CCD2 (Tdie)"),
            ("Core Max", "Core Max"),
        ],
        (Part::Cpu, Kind::Power) => &[
            ("CPU Package Power", "Package"),
            ("CPU PPT", "PPT"),
            ("IA Cores Power", "Cores"),
            ("CPU Core Power (SVI3 TFN)", "Core (SVI3 TFN)"),
            ("CPU Core Power (SVI2 TFN)", "Core (SVI2 TFN)"),
            ("CPU SoC Power (SVI3 TFN)", "SoC (SVI3 TFN)"),
            ("CPU SoC Power (SVI2 TFN)", "SoC (SVI2 TFN)"),
            ("GT Cores Power", "Graphics"),
        ],
        (Part::Cpu, Kind::Clock) => &[("Core Clocks (avg)", "Clock"), ("Core Clocks", "Clock")],
        (Part::Cpu, Kind::Load) => &[
            ("Total CPU Usage", "Total"),
            ("Max CPU/Thread Usage", "Max"),
        ],
        (Part::Gpu, Kind::Temperature) => &[
            ("GPU Temperature", "Core"),
            ("GPU Hot Spot Temperature", "Hot Spot"),
            ("GPU Memory Junction Temperature", "Memory Junction"),
        ],
        (Part::Gpu, Kind::Power) => &[
            // The whole card. A GeForce has that as its GPU power.
            ("Total Board Power (TBP)", "TBP"),
            ("Total Board Power", "TBP"),
            ("GPU Power", "Power"),
            ("GPU ASIC Power", "Power"),
        ],
        (Part::Gpu, Kind::Clock) => &[
            ("GPU Clock", "Core"),
            ("GPU Memory Clock", "Memory"),
            ("GPU Effective Clock", "Effective"),
        ],
        (Part::Gpu, Kind::Load) => &[
            ("GPU Core Load", "Core"),
            ("GPU Utilization", "Core"),
            ("GPU D3D Usage", "3D Engine"),
        ],
        (Part::Gpu, Kind::Data) => &[
            ("GPU Memory Allocated", "Memory Used"),
            ("GPU D3D Memory Dedicated", "Dedicated Memory Used"),
        ],
        (Part::Gpu, Kind::Fan) => &[
            ("GPU Fan1", "Fan 1"),
            ("GPU Fan2", "Fan 2"),
            ("GPU Fan", "Fan"),
        ],
        (Part::Memory, Kind::Load) => &[("Physical Memory Load", "Usage")],
        (Part::Memory, Kind::Data) => &[("Physical Memory Used", "Used")],
        _ => &[],
    }
}

/// A reading that was taken.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Taken {
    device: Device,
    kind: Kind,
    /// Its place in [`known`].
    place: usize,
    /// None if the value is impossible.
    value: Option<f64>,
}

impl Taken {
    fn name(&self) -> &'static str {
        known(self.device.part(), self.kind)[self.place].1
    }
}

/// Finds the known readings in a copy of the shared memory.
pub(super) struct Catalog {
    selection: Selection,
    /// All GPUs so far. One is called by its place, and keeps it when another one comes or goes.
    gpus: Vec<Device>,
}

impl Catalog {
    pub fn new(selection: Selection) -> Self {
        Self {
            selection,
            gpus: Vec::new(),
        }
    }

    /// Takes the known readings in the order of the tracks, and counts the others.
    pub fn take(&mut self, header: &Header, copy: &[u8], counts: &mut Diagnostics) -> Vec<Taken> {
        let names = header.sensor_names(copy);
        let devices: Vec<Device> = names.map(|name| Device::of(&name)).collect();
        self.meet(&devices);
        counts.sensors = devices.len();
        counts.readings = 0;
        counts.orphans = 0;
        counts.unknown_units = 0;

        let mut found: BTreeMap<(Device, Kind, usize), Option<f64>> = BTreeMap::new();
        for reading in header.readings(copy) {
            counts.readings += 1;
            let Some(&device) = devices.get(reading.sensor) else {
                counts.orphans += 1;
                continue;
            };
            let Some((kind, place)) = self.find(device.part(), &reading) else {
                continue;
            };
            let Some((zero, divisor)) = kind.scale(&reading.unit) else {
                counts.unknown_units += 1;
                continue;
            };
            let value = (reading.value - zero) / divisor;
            let value = kind.is_possible(value).then_some(value);
            // HWiNFO lists the package of a Core processor below two of its sensors.
            let first = found.entry((device, kind, place)).or_default();
            *first = first.or(value);
        }

        let mut taken: Vec<Taken> = Vec::with_capacity(found.len());
        for ((device, kind, place), value) in found {
            let new = Taken {
                device,
                kind,
                place,
                value,
            };
            let has_better = taken.iter().any(|better| {
                better.device == device && better.kind == kind && better.name() == new.name()
            });
            if !has_better {
                taken.push(new);
            }
        }
        counts.taken = taken.len();
        taken
    }

    /// Gives every new GPU its place.
    fn meet(&mut self, devices: &[Device]) {
        let mut new: Vec<Device> = devices
            .iter()
            .copied()
            .filter(|device| device.part() == Part::Gpu && !self.gpus.contains(device))
            .collect();
        new.sort_unstable();
        new.dedup();
        self.gpus.extend(new);
    }

    /// The kind of a reading and its place in [`known`]. None if it is not taken.
    fn find(&self, part: Part, reading: &Reading<'_>) -> Option<(Kind, usize)> {
        let label = reading.label.trim();
        let mut kinds = Kind::of(reading.kind).iter().copied();
        kinds.find_map(|kind| {
            let mut labels = known(part, kind).iter();
            let place = labels.position(|(listed, _)| listed.eq_ignore_ascii_case(label))?;
            self.wants(part, kind).then_some((kind, place))
        })
    }

    fn wants(&self, part: Part, kind: Kind) -> bool {
        match self.selection {
            Selection::Cpu => part == Part::Cpu && kind != Kind::Load,
            Selection::Hardware => true,
        }
    }

    /// A track with one sample for every reading.
    pub fn tracks(&self, taken: &[Taken], time_s: f64) -> Vec<SensorTrack> {
        let track = |taken: &Taken| {
            let (device_key, device_name) = self.device(taken.device);
            let (kind, unit) = taken.kind.names();
            let (kind_key, name) = (kind.to_ascii_lowercase(), taken.name());
            SensorTrack {
                key: format!("{device_key}/{kind_key}/{}", slug(name)),
                name: format!("{device_name} {name}"),
                kind: kind.to_owned(),
                unit: unit.to_owned(),
                samples: vec![Sample {
                    time_s,
                    value: taken.value,
                }],
            }
        };
        taken.iter().map(track).collect()
    }

    /// What the keys and what the names of a device begin with.
    fn device(&self, device: Device) -> (String, String) {
        let name = |class: &str, place: usize| match place {
            0 => class.to_owned(),
            _ => format!("{class}{place}"),
        };
        match device {
            Device::Cpu(number) => (
                format!("/cpu-hwinfo/{number}"),
                name("CPU", usize::from(number)),
            ),
            Device::Gpu { integrated, number } => {
                let mark = if integrated { "i" } else { "" };
                let place = self.gpus.iter().position(|gpu| *gpu == device);
                (
                    format!("/gpu-hwinfo/{mark}{number}"),
                    name("GPU", place.unwrap_or_default()),
                )
            }
            Device::Pc => ("/ram-hwinfo".to_owned(), "RAM".to_owned()),
        }
    }
}

/// The words of a name as the last part of a key: `core-svi3-tfn` for `Core (SVI3 TFN)`.
fn slug(name: &str) -> String {
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    words.join("-").to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const PARTS: [Part; 3] = [Part::Cpu, Part::Gpu, Part::Memory];
    const KINDS: [Kind; 6] = [
        Kind::Temperature,
        Kind::Power,
        Kind::Clock,
        Kind::Load,
        Kind::Data,
        Kind::Fan,
    ];

    #[test]
    fn a_label_is_listed_once_and_a_key_stands_for_one_name() {
        for part in PARTS {
            for kind in KINDS {
                let list = known(part, kind);
                let labels: BTreeSet<_> = list.iter().map(|(label, _)| label).collect();
                assert_eq!(labels.len(), list.len(), "{part:?} {kind:?}");
                let names: BTreeSet<_> = list.iter().map(|(_, name)| name).collect();
                let keys: BTreeSet<_> = list.iter().map(|(_, name)| slug(name)).collect();
                assert_eq!(keys.len(), names.len(), "{part:?} {kind:?}");
                assert!(keys.iter().all(|key| !key.is_empty()));
            }
        }
    }

    #[test]
    fn no_limit_is_taken_for_a_measurement() {
        for part in PARTS {
            for kind in KINDS {
                for (label, _) in known(part, kind) {
                    let label = label.to_ascii_lowercase();
                    for word in ["limit", "distance", "tjmax", "average effective"] {
                        assert!(!label.contains(word), "{label}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_sensor_belongs_to_the_device_in_its_name() {
        let gpu = |integrated, number| Device::Gpu { integrated, number };
        for (name, device) in [
            ("CPU [#0]: AMD Ryzen 5 5600X", Device::Cpu(0)),
            ("CPU [#1]: AMD EPYC 9684X: Enhanced", Device::Cpu(1)),
            ("GPU [#0]: NVIDIA GeForce RTX 3070 Ti: ", gpu(false, 0)),
            ("dGPU [#1]: NVIDIA GeForce RTX 4090: ", gpu(false, 1)),
            ("iGPU [#0]: AMD Radeon", gpu(true, 0)),
            ("System: ASUS ", Device::Pc),
            ("ASUS ROG STRIX X870E-E (Nuvoton NCT6701D)", Device::Pc),
            ("CPU", Device::Pc),
            ("CPU [#", Device::Pc),
            ("CPU [#0", Device::Pc),
            ("CPU [#256]: ", Device::Pc),
            ("My CPU [#0]: ", Device::Pc),
            ("", Device::Pc),
        ] {
            assert_eq!(Device::of(name), device, "{name}");
        }
    }

    #[test]
    fn only_known_units_are_converted() {
        let convert = |kind: Kind, value: f64, unit: &str| {
            let (zero, divisor) = kind.scale(unit)?;
            Some((value - zero) / divisor)
        };
        for unit in ["°C", "C", " °C ", "\u{fffd}C", "¡ãC"] {
            assert_eq!(convert(Kind::Temperature, 71.5, unit), Some(71.5), "{unit}");
        }
        assert_eq!(convert(Kind::Temperature, 212.0, "°F"), Some(100.0));
        assert_eq!(convert(Kind::Temperature, 32.0, "F"), Some(0.0));
        assert_eq!(convert(Kind::Data, 16384.0, "MB"), Some(16.0));
        assert_eq!(convert(Kind::Data, 16.0, "GB"), Some(16.0));
        assert_eq!(convert(Kind::Power, 88.0, "W"), Some(88.0));
        for (kind, unit) in [
            (Kind::Temperature, ""),
            (Kind::Temperature, "K"),
            (Kind::Temperature, "%"),
            (Kind::Power, "mW"),
            (Kind::Power, "% of TDP"),
            (Kind::Load, "Yes/No"),
            (Kind::Load, "MB"),
            (Kind::Data, "%"),
            (Kind::Fan, "%"),
        ] {
            assert_eq!(kind.scale(unit), None, "{kind:?} {unit}");
        }
    }
}
