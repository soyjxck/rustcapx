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
    cores::Core,
    layout::{Header, Reading},
};
use crate::model::{Sample, SensorTrack};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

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
    Voltage,
    Current,
}

impl Kind {
    /// HWiNFO types 1–6 cover temperature, voltage, fan, current, power and clock.
    /// Shares and sizes can appear as either usage (7) or other (8).
    fn of(number: u32) -> &'static [Self] {
        match number {
            1 => &[Self::Temperature],
            2 => &[Self::Voltage],
            3 => &[Self::Fan],
            4 => &[Self::Current],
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
            Self::Voltage => ("Voltage", "V"),
            Self::Current => ("Current", "A"),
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
            Self::Data if matches!(unit, "MB" | "MiB") => Some((0.0, 1024.0)),
            Self::Data if unit == "GiB" => Some((0.0, 1.0)),
            Self::Voltage if unit == "mV" => Some((0.0, 1000.0)),
            Self::Current if unit == "mA" => Some((0.0, 1000.0)),
            _ => (unit == self.names().1).then_some((0.0, 1.0)),
        }
    }

    /// Whether a PC can have such a value. Any other comes from a sensor that failed, or it was
    /// read while HWiNFO was writing it.
    fn is_possible(self, value: f64) -> bool {
        match self {
            Self::Temperature => (-273.15..=1e3).contains(&value),
            Self::Load => (0.0..=100.0).contains(&value),
            Self::Voltage => (0.0..=10.0).contains(&value),
            Self::Current => (0.0..=1e4).contains(&value),
            _ => (0.0..=1e6).contains(&value),
        }
    }
}

/// The labels of the readings that are taken and what their tracks are called behind the name of
/// the device. The best reading comes first, because a display with room for one shows that. Of two
/// labels with one name the first is taken, if there are both.
///
/// Match exact English labels across vendors. Keep voltage requests (VID) separate from
/// measured supply rails, memory occupancy separate from controller load, and shared
/// system memory separate from local VRAM. No absent quantity is inferred from another.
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
            ("CPU IOD Hotspot", "IOD Hot Spot"),
            ("CPU IOD Average", "IOD Average"),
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
            ("CPU VDDCR_VDD Power (SVI3 TFN)", "VDDCR_VDD (SVI3 TFN)"),
            ("CPU VDDCR_SOC Power (SVI3 TFN)", "VDDCR_SOC (SVI3 TFN)"),
        ],
        (Part::Cpu, Kind::Voltage) => &[
            ("CPU Core Voltage (SVI2 TFN)", "Core (SVI2 TFN)"),
            ("CPU SoC Voltage (SVI2 TFN)", "SoC (SVI2 TFN)"),
            ("CPU Core Voltage (SVI3 TFN)", "Core (SVI3 TFN)"),
            ("CPU SoC Voltage (SVI3 TFN)", "SoC (SVI3 TFN)"),
            ("CPU VDDCR_VDD Voltage (SVI3 TFN)", "VDDCR_VDD (SVI3 TFN)"),
            ("CPU VDDCR_SOC Voltage (SVI3 TFN)", "VDDCR_SOC (SVI3 TFN)"),
            ("Core VIDs (avg)", "Average Core VID"),
        ],
        (Part::Cpu, Kind::Current) => &[
            ("CPU Core Current (SVI2 TFN)", "Core (SVI2 TFN)"),
            ("CPU SoC Current (SVI2 TFN)", "SoC (SVI2 TFN)"),
            ("CPU Core Current (SVI3 TFN)", "Core (SVI3 TFN)"),
            ("CPU SoC Current (SVI3 TFN)", "SoC (SVI3 TFN)"),
            ("CPU VDDCR_VDD Current (SVI3 TFN)", "VDDCR_VDD (SVI3 TFN)"),
            ("CPU VDDCR_SOC Current (SVI3 TFN)", "VDDCR_SOC (SVI3 TFN)"),
        ],
        (Part::Cpu, Kind::Clock) => &[("Core Clocks (avg)", "Clock"), ("Core Clocks", "Clock")],
        (Part::Cpu, Kind::Load) => &[
            ("Total CPU Usage", "Total"),
            ("Max CPU/Thread Usage", "Max"),
        ],
        (Part::Gpu, Kind::Temperature) => &[
            ("GPU Temperature", "Core"),
            ("GPU Core Temperature", "Core"),
            ("GPU Hot Spot Temperature", "Hot Spot"),
            ("GPU Hotspot Temperature", "Hot Spot"),
            ("GPU Junction Temperature", "Hot Spot"),
            ("GPU Memory Junction Temperature", "Memory Junction"),
            ("GPU Memory Temperature", "Memory"),
        ],
        (Part::Gpu, Kind::Voltage) => &[
            ("GPU Core Voltage", "Core"),
            ("GPU Memory Voltage", "Memory"),
            ("GPU SoC Voltage", "SoC"),
        ],
        (Part::Gpu, Kind::Power) => &[
            // The whole card. A GeForce has that as its GPU power.
            ("Total Board Power (TBP)", "TBP"),
            ("Total Board Power", "TBP"),
            ("GPU Total Board Power", "TBP"),
            ("GPU Board Power", "TBP"),
            ("GPU Power", "Power"),
            ("GPU ASIC Power", "Power"),
            ("GPU Chip Power", "Chip"),
            ("GPU Memory Power", "Memory"),
            ("GPU SoC Power", "SoC"),
        ],
        (Part::Gpu, Kind::Clock) => &[
            ("GPU Clock", "Core"),
            ("GPU Core Clock", "Core"),
            ("GPU Memory Clock", "Memory"),
            ("GPU Effective Clock", "Effective"),
            ("GPU SoC Clock", "SoC"),
            ("GPU Video Clock", "Video"),
            ("GPU Shader Clock", "Shader"),
        ],
        (Part::Gpu, Kind::Load) => &[
            ("GPU Core Load", "Core"),
            ("GPU Utilization", "Core"),
            ("GPU D3D Usage", "3D Engine"),
            ("GPU Memory Usage", "Memory"),
            ("GPU Memory Controller Load", "Memory Controller"),
            ("GPU Memory Controller Utilization", "Memory Controller"),
            ("GPU Video Engine Load", "Video Engine"),
            ("GPU Video Decode Usage", "Video Decode Engine"),
            ("GPU Video Encode Usage", "Video Encode Engine"),
            ("GPU Bus Load", "Bus"),
        ],
        (Part::Gpu, Kind::Data) => &[
            ("GPU Memory Allocated", "Memory Used"),
            ("GPU D3D Memory Dedicated", "Dedicated Memory Used"),
            ("GPU D3D Memory Dynamic", "Dynamic Memory"),
            ("GPU D3D Memory Shared", "Shared Memory"),
            ("GPU Memory Total", "Memory Total"),
        ],
        (Part::Gpu, Kind::Fan) => &[
            ("GPU Fan1", "Fan 1"),
            ("GPU Fan2", "Fan 2"),
            ("GPU Fan", "Fan"),
            ("GPU Fan 1", "Fan 1"),
            ("GPU Fan 2", "Fan 2"),
        ],
        (Part::Memory, Kind::Load) => &[("Physical Memory Load", "Usage")],
        (Part::Memory, Kind::Data) => &[("Physical Memory Used", "Used")],
        _ => &[],
    }
}

/// Aggregate readings precede those of individual cores. The latter keep their
/// type, thread and quantity even if a different subset appears on the next poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Label {
    Listed(usize),
    PerCore(Core, &'static str),
}

impl Label {
    fn find(part: Part, kind: Kind, label: &str) -> Option<Self> {
        if let Some(place) = known(part, kind)
            .iter()
            .position(|(listed, _)| listed.eq_ignore_ascii_case(label))
        {
            return Some(Self::Listed(place));
        }
        if part != Part::Cpu {
            return None;
        }
        let (core, suffix) = Core::parse(label)?;
        // Match the kind as well as the complete suffix. In particular, ignore
        // utility, thermal limits and distance to TjMax.
        let quantity = match (kind, suffix) {
            (Kind::Temperature, "") => "",
            (Kind::Clock, "Clock") => "Clock",
            (Kind::Clock, "Effective Clock") => "Effective Clock",
            (Kind::Power, "Power") => "Power",
            (Kind::Load, "Usage") => "Usage",
            (Kind::Voltage, "VID") => "VID",
            _ => return None,
        };
        Some(Self::PerCore(core, quantity))
    }
}

/// A reading that was taken.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Taken {
    device: Device,
    kind: Kind,
    label: Label,
    /// None if the value is impossible.
    value: Option<f64>,
}

impl Taken {
    fn name(&self) -> Cow<'static, str> {
        match self.label {
            Label::Listed(place) => Cow::Borrowed(known(self.device.part(), self.kind)[place].1),
            Label::PerCore(core, suffix) => Cow::Owned(core.name(suffix)),
        }
    }
}

/// Finds the known readings in a copy of the shared memory.
pub(super) struct Catalog {
    selection: Selection,
    /// All GPUs so far. One is called by its place, and keeps it when another one comes or goes.
    /// NVIDIA cards come first, then the others, as in [`telemetry`](crate::telemetry): the number
    /// of HWiNFO is in the keys, but a reader looks at the names.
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
        let names: Vec<_> = header.sensor_names(copy).collect();
        let devices: Vec<Device> = names.iter().map(|name| Device::of(name)).collect();
        let is_nvidia = names.iter().map(|name| name.contains("NVIDIA"));
        self.meet(devices.iter().copied().zip(is_nvidia));
        counts.sensors = devices.len();
        counts.readings = 0;
        counts.orphans = 0;
        counts.unknown_units = 0;

        let mut found: BTreeMap<(Device, Kind, Label), Option<f64>> = BTreeMap::new();
        for reading in header.readings(copy) {
            counts.readings += 1;
            let Some(&device) = devices.get(reading.sensor) else {
                counts.orphans += 1;
                continue;
            };
            let Some((kind, label)) = self.find(device.part(), &reading) else {
                continue;
            };
            let Some((zero, divisor)) = kind.scale(&reading.unit) else {
                // A Radeon has its "GPU Memory Usage" in MB, a GeForce in percent. A size is no
                // load, but there is nothing wrong with its unit.
                let mut kinds = Kind::of(reading.kind).iter();
                let is_known = kinds.any(|kind| kind.scale(&reading.unit).is_some());
                counts.unknown_units += usize::from(!is_known);
                continue;
            };
            let value = (reading.value - zero) / divisor;
            let value = kind.is_possible(value).then_some(value);
            // HWiNFO lists the package of a Core processor below two of its sensors.
            let first = found.entry((device, kind, label)).or_default();
            *first = first.or(value);
        }

        let mut taken: Vec<Taken> = Vec::with_capacity(found.len());
        let mut listed = BTreeSet::new();
        for ((device, kind, label), value) in found {
            if let Label::Listed(place) = label
                && !listed.insert((device, kind, known(device.part(), kind)[place].1))
            {
                continue;
            }
            taken.push(Taken {
                device,
                kind,
                label,
                value,
            });
        }
        counts.taken = taken.len();
        taken
    }

    /// Gives every new GPU its place. The devices come with whether they are NVIDIA's.
    fn meet(&mut self, devices: impl Iterator<Item = (Device, bool)>) {
        let mut new: Vec<(bool, Device)> = devices
            .filter(|(device, _)| device.part() == Part::Gpu && !self.gpus.contains(device))
            .map(|(device, is_nvidia)| (!is_nvidia, device))
            .collect();
        new.sort_unstable();
        new.dedup();
        self.gpus.extend(new.into_iter().map(|(_, device)| device));
    }

    /// The kind and normalized label of a reading. None if it is not taken.
    fn find(&self, part: Part, reading: &Reading<'_>) -> Option<(Kind, Label)> {
        let label = reading.label.trim();
        Kind::of(reading.kind)
            .iter()
            .copied()
            .filter(|kind| self.wants(part, *kind))
            .find_map(|kind| Some((kind, Label::find(part, kind, label)?)))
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
                key: format!("{device_key}/{kind_key}/{}", slug(&name)),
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
    const KINDS: [Kind; 8] = [
        Kind::Temperature,
        Kind::Power,
        Kind::Clock,
        Kind::Load,
        Kind::Data,
        Kind::Fan,
        Kind::Voltage,
        Kind::Current,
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
