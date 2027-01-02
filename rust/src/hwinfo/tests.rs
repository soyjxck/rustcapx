//! The tests build the memory of HWiNFO themselves. None of them opens the real one or looks
//! whether there is one.

use super::recorder::Log;
use super::*;
use crate::model::{Run, Sample};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    thread,
};

// The types of readings.
const TEMPERATURE: u32 = 1;
const VOLTAGE: u32 = 2;
const FAN: u32 = 3;
const CURRENT: u32 = 4;
const POWER: u32 = 5;
const CLOCK: u32 = 6;
const USAGE: u32 = 7;
const OTHER: u32 = 8;

/// When HWiNFO read the sensors of a [`Pc`], in Unix time.
const POLLED_S: i64 = 1_800_000_000;

/// For threads that have to answer, on a PC that is busy with something else.
const PATIENCE: Duration = Duration::from_secs(20);

/// A reading: its type, the place of its sensor, its label, unit and value.
type Row = (u32, u32, &'static str, &'static str, f64);

/// What HWiNFO shares at the moment, or why it does not.
type Source = Arc<Mutex<Result<Vec<u8>, Unavailable>>>;

/// A PC with HWiNFO.
#[derive(Clone)]
struct Pc {
    version: u32,
    polled_s: i64,
    /// Old versions do not have it.
    period_ms: Option<u32>,
    /// How many bytes more than in version 1 an element has.
    extra: usize,
    sensors: Vec<&'static str>,
    readings: Vec<Row>,
}

impl Pc {
    fn new(sensors: &[&'static str], readings: &[Row]) -> Self {
        Self {
            version: 2,
            polled_s: POLLED_S,
            period_ms: Some(2000),
            extra: 144,
            sensors: sensors.to_vec(),
            readings: readings.to_vec(),
        }
    }

    /// The same PC when HWiNFO has read its sensors again.
    fn later(&self, seconds: i64) -> Self {
        Self {
            polled_s: self.polled_s + seconds,
            ..self.clone()
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let sensors_at = if self.period_ms.is_some() { 48 } else { 44 };
        let sensor_size = 264 + self.extra;
        let reading_size = 316 + self.extra;
        let readings_at = sensors_at + sensor_size * self.sensors.len();

        let mut bytes = b"HWiS".to_vec();
        bytes.extend(self.version.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(self.polled_s.to_le_bytes());
        for number in [
            sensors_at,
            sensor_size,
            self.sensors.len(),
            readings_at,
            reading_size,
            self.readings.len(),
        ] {
            bytes.extend((number as u32).to_le_bytes());
        }
        if let Some(period_ms) = self.period_ms {
            bytes.extend(period_ms.to_le_bytes());
        }
        for name in &self.sensors {
            let mut sensor = vec![0; sensor_size];
            put(&mut sensor, 8, name.as_bytes());
            bytes.extend(sensor);
        }
        for (kind, sensor, label, unit, value) in &self.readings {
            let mut reading = vec![0; reading_size];
            put(&mut reading, 0, &kind.to_le_bytes());
            put(&mut reading, 4, &sensor.to_le_bytes());
            put(&mut reading, 12, label.as_bytes());
            put(&mut reading, 268, unit.as_bytes());
            put(&mut reading, 284, &value.to_le_bytes());
            bytes.extend(reading);
        }
        bytes
    }
}

fn put(bytes: &mut [u8], at: usize, new: &[u8]) {
    bytes[at..at + new.len()].copy_from_slice(new);
}

fn intel() -> Pc {
    Pc::new(
        &[
            "System: ASUS ROG STRIX Z790-E GAMING WIFI",
            "CPU [#0]: Intel Core i9-14900K",
            "CPU [#0]: Intel Core i9-14900K: DTS",
            "CPU [#0]: Intel Core i9-14900K: Enhanced",
        ],
        &[
            (TEMPERATURE, 2, "CPU Package", "°C", 71.0),
            (TEMPERATURE, 2, "Core Max", "°C", 74.0),
            (TEMPERATURE, 3, "CPU Package", "°C", 72.0),
            (POWER, 3, "IA Cores Power", "W", 118.25),
            (POWER, 3, "CPU Package Power", "W", 125.5),
            (CLOCK, 1, "Core Clocks (avg)", "MHz", 5500.0),
            (CLOCK, 1, "Average Effective Clock", "MHz", 900.0),
            (USAGE, 1, "Total CPU Usage", "%", 37.5),
            (OTHER, 0, "Physical Memory Used", "MB", 16384.0),
            (OTHER, 0, "Physical Memory Load", "%", 25.0),
        ],
    )
}

/// The place of the first temperature in [`intel`].
const PACKAGE: usize = 0;

fn amd() -> Pc {
    Pc::new(
        &[
            "CPU [#0]: AMD Ryzen 7 9800X3D: Enhanced",
            "iGPU [#0]: AMD Radeon",
            "dGPU [#1]: NVIDIA GeForce RTX 4090: ",
        ],
        &[
            (TEMPERATURE, 0, "CPU (Tctl/Tdie)", "°C", 65.5),
            (TEMPERATURE, 0, "CPU CCD1 (Tdie)", "°C", 61.0),
            (TEMPERATURE, 0, "CPU Die (average)", "°C", 60.25),
            (POWER, 0, "CPU PPT", "W", 96.0),
            (POWER, 0, "CPU Package Power", "W", 88.0),
            (TEMPERATURE, 1, "GPU Temperature", "°C", 45.0),
            (POWER, 1, "GPU ASIC Power", "W", 12.0),
            (USAGE, 1, "GPU Utilization", "%", 2.0),
            (TEMPERATURE, 2, "GPU Temperature", "°C", 58.0),
            (TEMPERATURE, 2, "GPU Hot Spot Temperature", "°C", 68.5),
            (FAN, 2, "GPU Fan1", "RPM", 1250.0),
            (USAGE, 2, "GPU Fan1", "%", 40.0),
            (POWER, 2, "GPU Power", "W", 310.0),
            (CLOCK, 2, "GPU Clock", "MHz", 2700.0),
            (CLOCK, 2, "GPU Memory Clock", "MHz", 2625.0),
            (USAGE, 2, "GPU Core Load", "%", 97.0),
            (OTHER, 2, "GPU Memory Allocated", "MB", 8192.0),
        ],
    )
}

/// Memory that can change between two looks. Every look gets the next state, and the last one
/// stays.
struct Memory {
    states: RefCell<VecDeque<Vec<u8>>>,
    is_locked: bool,
}

impl Memory {
    fn new(states: &[&[u8]]) -> Self {
        let states = states.iter().map(|state| state.to_vec());
        Self {
            states: RefCell::new(states.collect()),
            is_locked: true,
        }
    }

    /// The same for a reader without HWiNFO's mutex.
    fn unlocked(states: &[&[u8]]) -> Self {
        Self {
            is_locked: false,
            ..Self::new(states)
        }
    }

    fn look<T>(&self, look: impl FnOnce(&[u8]) -> T) -> T {
        let mut states = self.states.borrow_mut();
        let found = look(&states[0]);
        if states.len() > 1 {
            states.pop_front();
        }
        found
    }
}

impl Shared for Memory {
    fn size(&self) -> usize {
        self.states.borrow()[0].len()
    }

    fn is_locked(&self) -> bool {
        self.is_locked
    }

    fn copy(&self, length: usize, into: &mut Vec<u8>) {
        self.look(|state| {
            into.clear();
            into.extend_from_slice(&state[..length]);
        });
    }

    fn begins_with(&self, copy: &[u8]) -> bool {
        self.look(|state| state.starts_with(copy))
    }
}

/// The header of a memory that does not change.
fn header(bytes: &[u8]) -> Result<layout::Header, Unavailable> {
    layout::copy(&Memory::new(&[bytes]), &mut Vec::new())
}

fn source(pc: &Pc) -> Source {
    Arc::new(Mutex::new(Ok(pc.bytes())))
}

fn share(source: &Source, now: Result<Vec<u8>, Unavailable>) {
    *source.lock().unwrap() = now;
}

fn reader(
    selection: Selection,
    source: &Source,
) -> Reader<impl FnMut() -> Result<Memory, Unavailable> + Send + use<>> {
    let source = Arc::clone(source);
    Reader::new(selection, move || {
        let bytes = source.lock().unwrap().clone()?;
        Ok(Memory::new(&[&bytes]))
    })
}

/// So many seconds after HWiNFO has read the sensors of a new [`Pc`], which was at the beginning of
/// a second.
fn at(seconds: u64) -> Now {
    at_s(seconds as f64)
}

/// The same with a fraction.
fn at_s(seconds: f64) -> Now {
    Now {
        steady: Duration::from_secs_f64(seconds),
        unix_s: POLLED_S as f64 + seconds,
    }
}

/// The time that all tracks of an update share.
fn time(tracks: &[SensorTrack]) -> f64 {
    let mut times = tracks.iter().map(|track| track.samples[0].time_s);
    let first = times.next().unwrap();
    assert!(times.all(|time_s| time_s == first));
    first
}

/// The tracks of a sample that found something new.
fn news(result: Result<Update, Unavailable>) -> Vec<SensorTrack> {
    match result {
        Ok(Update::New(tracks)) => tracks,
        other => panic!("There is nothing new: {other:?}"),
    }
}

/// What the first sample on a PC finds.
fn tracks(pc: &Pc, selection: Selection) -> Vec<SensorTrack> {
    news(reader(selection, &source(pc)).sample_at(at(0), 0.0))
}

/// The names, units and last values of tracks.
fn values(tracks: &[SensorTrack]) -> Vec<(&str, &str, Option<f64>)> {
    let value = |track: &SensorTrack| track.samples.last().unwrap().value;
    tracks
        .iter()
        .map(|track| (&*track.name, &*track.unit, value(track)))
        .collect()
}

#[test]
fn a_reason_is_a_sentence_without_its_period() {
    for reason in [
        Unavailable::Unsupported,
        Unavailable::NotShared,
        Unavailable::Ended,
        Unavailable::Denied,
        Unavailable::Busy,
        Unavailable::Stale,
        Unavailable::Late,
        Unavailable::Crashed,
        Unavailable::NothingKnown,
        Unavailable::UnknownVersion(3),
        Unavailable::Damaged("it is too small"),
        Unavailable::Failed(1450),
    ] {
        let text = reason.to_string();
        assert!(text.contains("HWiNFO") && !text.ends_with('.'), "{text}");
    }
}

mod memory {
    use super::*;

    #[test]
    fn every_known_layout_is_read() {
        for (version, period_ms, extra) in [
            (1, None, 0),
            (1, Some(2000), 0),
            (2, Some(500), 144),
            // A later one may have more fields.
            (2, Some(3_600_000), 1024),
        ] {
            let pc = Pc {
                version,
                period_ms,
                extra,
                ..intel()
            };
            let bytes = pc.bytes();
            let header = header(&bytes).unwrap();
            assert_eq!((header.version, header.revision), (version, 1));
            assert_eq!(header.polled_s, POLLED_S);
            let period = period_ms.map(|period_ms| Duration::from_millis(period_ms.into()));
            assert_eq!(header.period, period);

            let names: Vec<_> = header.sensor_names(&bytes).collect();
            assert_eq!(names, pc.sensors);
            assert_eq!(header.readings(&bytes).count(), pc.readings.len());
            for (reading, row) in header.readings(&bytes).zip(&pc.readings) {
                let &(kind, sensor, label, unit, value) = row;
                assert_eq!((reading.kind, reading.sensor), (kind, sensor as usize));
                assert_eq!((&*reading.label, &*reading.unit), (label, unit));
                assert_eq!(reading.value, value);
            }
        }
    }

    #[test]
    fn a_header_that_lies_is_refused() {
        let bytes = intel().bytes();
        let count = intel().readings.len() as u32;
        let with = |at: usize, number: u32| {
            let mut bytes = bytes.clone();
            put(&mut bytes, at, &number.to_le_bytes());
            header(&bytes)
        };
        for (at, number) in [
            (0, 0x1234_5678),
            // Tables that begin in the header, in each other or behind the end.
            (20, 0),
            (20, 43),
            (20, u32::MAX),
            (32, 0),
            (32, 100),
            (32, u32::MAX),
            // Elements that are too small or too large.
            (24, 0),
            (24, 263),
            (24, 4097),
            (24, u32::MAX),
            (36, 0),
            (36, 315),
            (36, 4097),
            (36, u32::MAX),
            // More elements than there is room for, or than any PC has.
            (28, 4096),
            (28, 4097),
            (28, u32::MAX),
            (40, count + 1),
            (40, 32_769),
            (40, u32::MAX),
        ] {
            let result = with(at, number);
            assert!(
                matches!(result, Err(Unavailable::Damaged(_))),
                "{number} at {at}: {result:?}"
            );
        }
        for version in [0, 3, u32::MAX] {
            assert_eq!(with(4, version), Err(Unavailable::UnknownVersion(version)));
        }
        // HWiNFO counts from zero again while it replaces its readings.
        assert_eq!(with(28, 0), Err(Unavailable::Busy));
        assert_eq!(with(40, 0), Err(Unavailable::Busy));
        // The readings are as good without a time between two polls that makes sense.
        for period_ms in [0, 3_600_001, u32::MAX] {
            assert_eq!(with(44, period_ms).unwrap().period, None);
        }
    }

    #[test]
    fn a_memory_that_ends_too_early_is_refused() {
        let bytes = intel().bytes();
        for size in 0..bytes.len() {
            let result = header(&bytes[..size]);
            assert!(
                matches!(result, Err(Unavailable::Damaged(_))),
                "{size}: {result:?}"
            );
        }
        // There can be more of it than HWiNFO uses.
        assert!(header(&[bytes, vec![0xff; 4096]].concat()).is_ok());
    }

    #[test]
    fn the_signature_tells_whether_anything_is_shared() {
        for (signature, reason) in [
            (*b"DEAD", Unavailable::Ended),
            (*b"DAED", Unavailable::Ended),
            ([0; 4], Unavailable::Busy),
        ] {
            let mut bytes = intel().bytes();
            put(&mut bytes, 0, &signature);
            assert_eq!(header(&bytes), Err(reason));
        }
    }

    #[test]
    fn a_change_during_the_copy_is_noticed() {
        let before = intel().bytes();
        let after = intel().later(2).bytes();
        let mut refilled = before.clone();
        put(&mut refilled, 40, &3_u32.to_le_bytes());
        // The header is copied, then everything, then the header again.
        let changes: [&[&[u8]]; 4] = [
            &[&before, &after],
            &[&before, &after, &before],
            &[&before, &before, &after],
            &[&before, &refilled],
        ];
        for states in changes {
            let result = layout::copy(&Memory::new(states), &mut Vec::new());
            assert_eq!(result, Err(Unavailable::Busy));
        }
        assert!(header(&before).is_ok());
    }

    #[test]
    fn a_value_that_changes_without_the_lock_is_noticed() {
        let with = |value: f64| {
            let mut pc = intel();
            pc.readings[PACKAGE].4 = value;
            pc.bytes()
        };
        let (old, new) = (with(71.3), with(72.6));
        assert_eq!(old[..48], new[..48], "The header tells nothing");
        // Its eight bytes need not change at once.
        let at = (0..old.len()).find(|&at| old[at] != new[at]).unwrap();
        let mut torn = old.clone();
        put(&mut torn, at, &new[at..at + 4]);

        // The header is copied, then everything, and then everything is compared.
        let copy = |states: [&[u8]; 3]| {
            let mut copy = Vec::new();
            let result = layout::copy(&Memory::unlocked(&states), &mut copy);
            result.map(|_| copy)
        };
        assert_eq!(copy([&old, &old, &new]), Err(Unavailable::Busy));
        assert_eq!(copy([&old, &torn, &new]), Err(Unavailable::Busy));
        assert_eq!(copy([&old, &torn, &old]), Err(Unavailable::Busy));
        // Before that it makes no difference.
        assert_eq!(copy([&old, &new, &new]), Ok(new.clone()));
        // Nothing behind the tables matters.
        let with_rest = |byte: u8| [&old[..], &[byte; 64]].concat();
        let (rest, other_rest) = (with_rest(0x00), with_rest(0xff));
        assert_eq!(copy([&rest, &rest, &other_rest]), Ok(old.clone()));

        // Nobody writes while HWiNFO's mutex is held, so only the header is read again then.
        let locked = Memory::new(&[&old, &old, &new]);
        assert!(layout::copy(&locked, &mut Vec::new()).is_ok());
    }

    #[test]
    fn no_wrong_byte_breaks_the_reader_or_gets_into_a_name() {
        let row = (TEMPERATURE, 0, "CPU Package", "°C", 71.0);
        let pc = Pc {
            extra: 0,
            ..Pc::new(&["CPU [#0]: AMD"], &[row])
        };
        let bytes = pc.bytes();
        let mut catalog = Catalog::new(Selection::Hardware);
        for at in 0..bytes.len() {
            for byte in [0x00, 0x01, 0x7f, 0x80, 0xff] {
                let mut wrong = bytes.clone();
                wrong[at] = byte;
                let mut copy = Vec::new();
                let Ok(header) = layout::copy(&Memory::new(&[&wrong]), &mut copy) else {
                    continue;
                };
                let taken = catalog.take(&header, &copy, &mut Diagnostics::default());
                for (name, unit, _) in values(&catalog.tracks(&taken, 0.0)) {
                    assert_eq!((name, unit), ("CPU Package", "°C"), "{byte} at {at}");
                }
            }
        }
    }
}

mod readings {
    use super::*;

    #[test]
    fn rails_and_auxiliary_gpu_fields_keep_their_scope_and_units() {
        let pc = Pc::new(
            &[
                "CPU [#0]: AMD Ryzen",
                "dGPU [#1]: Intel Arc",
                "iGPU [#0]: Radeon",
            ],
            &[
                (VOLTAGE, 0, "CPU VDDCR_VDD Voltage (SVI3 TFN)", "mV", 1125.),
                (CURRENT, 0, "CPU Core Current (SVI2 TFN)", "mA", 76500.),
                (TEMPERATURE, 1, "GPU Memory Temperature", "°F", 158.),
                (POWER, 1, "GPU Memory Power", "W", 18.),
                (CLOCK, 1, "GPU Core Clock", "MHz", 2300.),
                (USAGE, 1, "GPU Memory Usage", "%", 85.),
                (USAGE, 1, "GPU Memory Controller Load", "%", 100.),
                (USAGE, 1, "GPU Video Engine Load", "%", 97.),
                (USAGE, 1, "GPU Bus Load", "%", 50.),
                (OTHER, 1, "GPU Memory Total", "MiB", 12288.),
                (VOLTAGE, 1, "GPU Core Voltage", "V", 0.875),
                (OTHER, 2, "GPU D3D Memory Dynamic", "MB", 1280.),
                (VOLTAGE, 2, "GPU Core Voltage", "mV", 750.),
                (POWER, 2, "GPU Power Limit", "W", 100.),
                (VOLTAGE, 1, "GPU Memory Voltage", "A", 99.),
                (CURRENT, 1, "CPU Core Current (SVI2 TFN)", "A", 99.),
            ],
        );
        let mut reader = reader(Selection::Hardware, &source(&pc));
        let all = news(reader.sample_at(at(0), 0.));
        assert_eq!(reader.diagnostics.unknown_units, 1);
        assert_eq!(
            values(&all),
            [
                ("CPU VDDCR_VDD (SVI3 TFN)", "V", Some(1.125)),
                ("CPU Core (SVI2 TFN)", "A", Some(76.5)),
                ("GPU Memory", "°C", Some(70.)),
                ("GPU Memory", "W", Some(18.)),
                ("GPU Core", "MHz", Some(2300.)),
                ("GPU Memory", "%", Some(85.)),
                ("GPU Memory Controller", "%", Some(100.)),
                ("GPU Video Engine", "%", Some(97.)),
                ("GPU Bus", "%", Some(50.)),
                ("GPU Memory Total", "GB", Some(12.)),
                ("GPU Core", "V", Some(0.875)),
                ("GPU1 Dynamic Memory", "GB", Some(1.25)),
                ("GPU1 Core", "V", Some(0.75)),
            ]
        );
        assert_eq!(all[10].key, "/gpu-hwinfo/1/voltage/core");
        assert_eq!(all[12].key, "/gpu-hwinfo/i0/voltage/core");
        assert!(all.iter().all(|track| !crate::sensors::is_gpu_load(track)));
        let run = Run {
            sensors: all,
            ..Default::default()
        };
        assert!(crate::sensors::gpu_power(&run).is_none());
    }

    #[test]
    fn the_memory_usage_of_a_radeon_is_no_unknown_unit() {
        let pc = |unit, value| {
            let usage = (OTHER, 0, "GPU Memory Usage", unit, value);
            Pc::new(
                &["dGPU [#0]: AMD Radeon RX 9070 XT"],
                &[
                    (USAGE, 0, "GPU Utilization", "%", 99.0),
                    usage,
                    (OTHER, 0, "GPU D3D Memory Dedicated", "MB", 5120.0),
                ],
            )
        };
        let load = ("GPU Core", "%", Some(99.0));
        let used = ("GPU Dedicated Memory Used", "GB", Some(5.0));
        let share = ("GPU Memory", "%", Some(35.0));
        for (unit, value, expected, unknown) in [
            // The size is known from a better reading, and this one is no load.
            ("MB", 5524.0, vec![load, used], 0),
            ("%", 35.0, vec![load, share, used], 0),
            ("pages", 7.0, vec![load, used], 1),
        ] {
            let mut reader = reader(Selection::Hardware, &source(&pc(unit, value)));
            let tracks = news(reader.sample_at(at(0), 0.0));
            assert_eq!(values(&tracks), expected, "{unit}");
            assert_eq!(reader.diagnostics.unknown_units, unknown, "{unit}");
        }
    }

    fn cores() -> Pc {
        Pc::new(
            &["CPU [#0]: hybrid"],
            &[
                (TEMPERATURE, 0, "P-core 0", "°C", 69.),
                (POWER, 0, "P-core 0 Power", "W", 13.),
                (CLOCK, 0, "P-core 0 Clock (perf #1/8)", "MHz", 5100.),
                (CLOCK, 0, "P-core 0 T1 Effective Clock", "MHz", 3750.),
                (CLOCK, 0, "E-core 1 Clock", "MHz", 3000.),
                (USAGE, 0, "P-core 0 T0 Usage", "%", 33.),
                (VOLTAGE, 0, "P-core 0 VID", "mV", 1250.),
                (USAGE, 0, "P-core 0 T1 Utility", "%", 50.),
                (CLOCK, 0, "Core 0 Ratio", "MHz", 50.),
                (CLOCK, 0, "Core 1024 Clock", "MHz", 50.),
                (CLOCK, 0, "Core 1 T8 Effective Clock", "MHz", 50.),
                (CLOCK, 0, "Core 1 Power", "MHz", 50.),
            ],
        )
    }

    #[test]
    fn ryzen_core_annotations_are_not_part_of_the_record_and_limits_stay_out() {
        let pc = Pc::new(
            &["CPU [#1]: AMD"],
            &[
                (TEMPERATURE, 0, "Core0 (CCD1)", "°C", 64.),
                (CLOCK, 0, "Core 0 Clock (perf #1/8)", "MHz", 5000.),
                (CLOCK, 0, "Core 0 Effective Clock", "MHz", 4100.),
                (CLOCK, 0, "Core 0Clock", "MHz", 9999.),
                (TEMPERATURE, 0, "Core 0 (CCD1 limit)", "°C", 95.),
                (TEMPERATURE, 0, "Core 1 Distance to TjMAX", "°C", 35.),
                (USAGE, 0, "Core 0 T0 Usage", "%", 85.),
            ],
        );
        let cpu = tracks(&pc, Selection::Cpu);
        assert_eq!(
            values(&cpu),
            [
                ("CPU1 Core #1", "°C", Some(64.)),
                ("CPU1 Core #1 Clock", "MHz", Some(5000.)),
                ("CPU1 Core #1 Effective Clock", "MHz", Some(4100.)),
            ]
        );
        assert!(cpu.iter().all(|t| t.key.starts_with("/cpu-hwinfo/1/")));
    }

    #[test]
    fn core_tracks_have_stable_keys_and_gaps_when_missing_or_invalid() {
        let mut pc = cores();
        let shared = source(&pc);
        let mut reader = reader(Selection::Hardware, &shared);
        let mut log = Log::new(false);
        log.add(0., reader.sample_at(at(0), 0.), reader.diagnostics);
        pc.readings.reverse();
        pc.readings.retain(|row| row.2 != "P-core 0 VID");
        for row in &mut pc.readings {
            if row.0 == USAGE {
                row.4 = 101.;
            }
            if row.0 == POWER {
                row.4 = f64::NAN;
            }
        }
        share(&shared, Ok(pc.later(2).bytes()));
        log.add(2., reader.sample_at(at(2), 2.), reader.diagnostics);
        let tracks = log.finish().tracks;
        assert_eq!(tracks.len(), 7);
        assert_eq!(
            tracks[3].key,
            "/cpu-hwinfo/0/clock/core-1-p-thread-2-effective-clock"
        );
        for (i, track) in tracks.iter().enumerate() {
            assert_eq!(track.samples.len(), 2);
            assert_eq!(track.samples[1].value.is_none(), matches!(i, 1 | 5 | 6));
        }
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn live_core_readings_fill_design_groups_without_replacing_package_values() {
        use crate::core_readings::{Key, Values};
        let mut tracks = tracks(&cores(), Selection::Hardware);
        for track in &mut tracks {
            track.name.push_str(" (HWiNFO)");
        }
        let values = Values::from_tracks(&tracks);
        for (key, expected) in [
            ("role:cpu-temperatures|P/1", 69.),
            ("role:cpu-core-power/1", 13.),
            ("role:cpu-clocks|P/1", 5100.),
            ("role:cpu-clocks|E/1", 3000.),
            ("role:cpu-effective-clocks|P/2", 3750.),
            ("role:cpu-loads/1", 33.),
            ("role:cpu-core-vid/1", 1.25),
        ] {
            assert_eq!(
                values.get(Key::parse(key).unwrap()),
                Some(expected),
                "{key}"
            );
        }
        let hud = crate::overlay::Readout::recent(None, &tracks, 1., true);
        assert_eq!(
            (hud.cpu_c, hud.cpu_w, hud.cpu_pct, hud.cpu_mhz),
            (None, None, None, None)
        );
        tracks.push(SensorTrack {
            key: "/cpu-logical/0/load/0".into(),
            name: "CPU Core #1 Thread #1".into(),
            kind: "Load".into(),
            unit: "%".into(),
            samples: vec![Sample {
                time_s: 0.,
                value: Some(17.),
            }],
        });
        let group = Values::from_tracks(&tracks);
        assert_eq!(
            group.get(Key::parse("role:cpu-loads/1").unwrap()),
            Some(17.)
        );
    }

    #[test]
    fn a_core_processor_has_its_package_first() {
        let cpu = [
            ("CPU Package", "°C", Some(71.0)),
            ("CPU Core Max", "°C", Some(74.0)),
            ("CPU Package", "W", Some(125.5)),
            ("CPU Cores", "W", Some(118.25)),
            ("CPU Clock", "MHz", Some(5500.0)),
        ];
        assert_eq!(values(&tracks(&intel(), Selection::Cpu)), cpu);

        let more = [
            ("CPU Total", "%", Some(37.5)),
            ("RAM Usage", "%", Some(25.0)),
            ("RAM Used", "GB", Some(16.0)),
        ];
        let tracks = tracks(&intel(), Selection::Hardware);
        assert_eq!(values(&tracks), [&cpu[..], &more].concat());
        let keys: Vec<&str> = tracks.iter().map(|track| &*track.key).collect();
        assert_eq!(
            keys,
            [
                "/cpu-hwinfo/0/temperature/package",
                "/cpu-hwinfo/0/temperature/core-max",
                "/cpu-hwinfo/0/power/package",
                "/cpu-hwinfo/0/power/cores",
                "/cpu-hwinfo/0/clock/clock",
                "/cpu-hwinfo/0/load/total",
                "/ram-hwinfo/load/usage",
                "/ram-hwinfo/data/used",
            ]
        );
        assert_eq!(tracks[0].kind, "Temperature");
        // They were read together.
        assert!(tracks.iter().all(|track| track.samples.len() == 1));
    }

    #[test]
    fn a_ryzen_and_every_gpu_have_their_own_names() {
        let cpu = [
            ("CPU Package (Tctl/Tdie)", "°C", Some(65.5)),
            ("CPU Average", "°C", Some(60.25)),
            ("CPU CCD1 (Tdie)", "°C", Some(61.0)),
            ("CPU Package", "W", Some(88.0)),
            ("CPU PPT", "W", Some(96.0)),
        ];
        assert_eq!(values(&tracks(&amd(), Selection::Cpu)), cpu);

        // The card comes first, although HWiNFO lists the graphics of the processor before it.
        let gpus = [
            ("GPU Core", "°C", Some(58.0)),
            ("GPU Hot Spot", "°C", Some(68.5)),
            ("GPU Power", "W", Some(310.0)),
            ("GPU Core", "MHz", Some(2700.0)),
            ("GPU Memory", "MHz", Some(2625.0)),
            ("GPU Core", "%", Some(97.0)),
            ("GPU Memory Used", "GB", Some(8.0)),
            ("GPU Fan 1", "RPM", Some(1250.0)),
            ("GPU1 Core", "°C", Some(45.0)),
            ("GPU1 Power", "W", Some(12.0)),
            ("GPU1 Core", "%", Some(2.0)),
        ];
        let tracks = tracks(&amd(), Selection::Hardware);
        assert_eq!(values(&tracks), [&cpu[..], &gpus].concat());
        assert_eq!(tracks[0].key, "/cpu-hwinfo/0/temperature/package-tctl-tdie");
        assert_eq!(tracks[5].key, "/gpu-hwinfo/1/temperature/core");
        assert_eq!(tracks[13].key, "/gpu-hwinfo/i0/temperature/core");
    }

    #[test]
    fn cards_of_nvidia_have_the_first_numbers_as_in_the_other_readings() {
        let pc = Pc::new(
            &[
                "dGPU [#0]: AMD Radeon RX 9070 XT",
                "iGPU [#0]: AMD Radeon",
                "dGPU [#1]: NVIDIA GeForce RTX 3060: ",
            ],
            &[
                (POWER, 0, "GPU Power", "W", 290.0),
                (POWER, 1, "GPU Power", "W", 15.0),
                (POWER, 2, "GPU Power", "W", 11.5),
            ],
        );
        let tracks = tracks(&pc, Selection::Hardware);
        let found: Vec<_> = tracks
            .iter()
            .map(|track| (&*track.name, &*track.key, track.samples[0].value))
            .collect();
        assert_eq!(
            found,
            [
                ("GPU1 Power", "/gpu-hwinfo/0/power/power", Some(290.0)),
                ("GPU Power", "/gpu-hwinfo/1/power/power", Some(11.5)),
                ("GPU2 Power", "/gpu-hwinfo/i0/power/power", Some(15.0)),
            ]
        );
    }

    #[test]
    fn a_gpu_keeps_its_name_when_another_one_comes() {
        let mut pc = Pc::new(
            &["iGPU [#0]: AMD Radeon"],
            &[(TEMPERATURE, 0, "GPU Temperature", "°C", 45.0)],
        );
        let source = source(&pc);
        let mut reader = reader(Selection::Hardware, &source);
        let first = news(reader.sample_at(at(0), 0.0));
        assert_eq!(values(&first), [("GPU Core", "°C", Some(45.0))]);

        pc.sensors.push("dGPU [#1]: NVIDIA GeForce RTX 4090: ");
        pc.readings
            .push((TEMPERATURE, 1, "GPU Temperature", "°C", 58.0));
        share(&source, Ok(pc.later(2).bytes()));
        let second = news(reader.sample_at(at(2), 2.0));
        assert_eq!(
            values(&second),
            [
                ("GPU1 Core", "°C", Some(58.0)),
                ("GPU Core", "°C", Some(45.0)),
            ]
        );
        assert_eq!(first[0].key, second[1].key);
    }

    #[test]
    fn the_better_of_two_labels_is_taken() {
        let mut pc = Pc::new(
            &["GPU [#0]: AMD Radeon RX 9070 XT"],
            &[
                (POWER, 0, "GPU ASIC Power", "W", 240.0),
                (POWER, 0, "Total Board Power (TBP)", "W", 304.0),
                (USAGE, 0, "GPU D3D Usage", "%", 98.0),
                (USAGE, 0, "GPU Utilization", "%", 99.0),
            ],
        );
        let sensors = tracks(&pc, Selection::Hardware);
        assert_eq!(
            values(&sensors),
            [
                ("GPU TBP", "W", Some(304.0)),
                ("GPU Power", "W", Some(240.0)),
                ("GPU Core", "%", Some(99.0)),
                ("GPU 3D Engine", "%", Some(98.0)),
            ]
        );
        // The efficiency of a run is about the whole card.
        let run = Run {
            sensors,
            ..Default::default()
        };
        assert_eq!(crate::sensors::gpu_power(&run).unwrap().name, "GPU TBP");

        pc.readings.push((POWER, 0, "GPU Power", "W", 250.0));
        let tracks = tracks(&pc, Selection::Hardware);
        assert_eq!(tracks.len(), 4);
        assert_eq!(values(&tracks)[1], ("GPU Power", "W", Some(250.0)));
    }

    #[test]
    fn nothing_else_gets_into_a_record() {
        let pc = Pc::new(
            &[
                "CPU [#0]: AMD Ryzen 7 9800X3D: Enhanced",
                "ASUS ROG STRIX X870E-E (Nuvoton NCT6701D)",
                "Drive: Samsung SSD 990 PRO 2TB (S6Z1NX0T123456)",
                "Jane's water loop",
                "dGPU [#0]: NVIDIA GeForce RTX 4090: ",
            ],
            &[
                (POWER, 0, "CPU Package Power", "W", 88.0),
                // Limits and what is left to them.
                (USAGE, 0, "CPU PPT Limit", "%", 59.0),
                (TEMPERATURE, 0, "Core 0 Distance to TjMAX", "°C", 40.0),
                (TEMPERATURE, 4, "GPU Thermal Limit", "°C", 83.0),
                // What the mainboard measures beside the socket.
                (TEMPERATURE, 1, "CPU", "°C", 55.0),
                (TEMPERATURE, 1, "CPU Package", "°C", 56.0),
                (TEMPERATURE, 2, "Drive Temperature", "°C", 48.0),
                (TEMPERATURE, 3, "Coolant", "°C", 35.0),
                // A label that is known, but as something else.
                (OTHER, 0, "CPU Package", "Yes/No", 1.0),
                // Nobody knows whose this is.
                (TEMPERATURE, 99, "CPU Package", "°C", 99.0),
            ],
        );
        let mut reader = reader(Selection::Hardware, &source(&pc));
        let tracks = news(reader.sample_at(at(0), 0.0));
        assert_eq!(values(&tracks), [("CPU Package", "W", Some(88.0))]);
        assert_eq!(
            reader.diagnostics,
            Diagnostics {
                layout: Some((2, 1)),
                period: Some(Duration::from_secs(2)),
                sensors: 5,
                readings: 10,
                taken: 1,
                orphans: 1,
                samples: 1,
                updates: 1,
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_temperature_is_in_celsius_whatever_hwinfo_shows() {
        let read = |bytes: Vec<u8>| {
            let source = Arc::new(Mutex::new(Ok(bytes)));
            news(reader(Selection::Cpu, &source).sample_at(at(0), 0.0))
        };
        let pc = |unit, value| {
            let row = (TEMPERATURE, 0, "CPU Package", unit, value);
            Pc::new(&["CPU [#0]: AMD"], &[row])
        };
        let tracks = read(pc("°F", 158.0).bytes());
        assert_eq!(values(&tracks), [("CPU Package", "°C", Some(70.0))]);

        // The degree sign in the code page of a western Windows and of a Chinese one.
        for unit in [&b"\xb0C\0\0"[..], b"\xa1\xe3C\0"] {
            let mut bytes = pc("°C", 71.0).bytes();
            put(&mut bytes, 48 + 264 + 144 + 268, unit);
            let tracks = read(bytes);
            assert_eq!(values(&tracks), [("CPU Package", "°C", Some(71.0))]);
        }
    }

    #[test]
    fn an_unknown_unit_is_left_out_and_counted() {
        let kelvin = (TEMPERATURE, 0, "CPU Package", "K", 344.0);
        let power = (POWER, 0, "CPU Package Power", "W", 88.0);
        let sample = |rows: &[Row]| {
            let pc = Pc::new(&["CPU [#0]: AMD"], rows);
            let mut reader = reader(Selection::Cpu, &source(&pc));
            let result = reader.sample_at(at(0), 0.0);
            assert_eq!(reader.diagnostics.unknown_units, 1);
            result
        };
        let tracks = news(sample(&[kelvin, power]));
        assert_eq!(values(&tracks), [("CPU Package", "W", Some(88.0))]);
        assert_eq!(sample(&[kelvin]), Err(Unavailable::NothingKnown));
    }

    #[test]
    fn a_value_that_cannot_be_is_a_gap() {
        for value in [f64::NAN, f64::INFINITY, -300.0, 1e300] {
            let mut pc = intel();
            // The package is below another sensor too, whose reading stands in.
            pc.readings[PACKAGE].4 = value;
            let one = tracks(&pc, Selection::Cpu);
            assert_eq!(values(&one)[0], ("CPU Package", "°C", Some(72.0)));
            pc.readings[PACKAGE + 2].4 = value;
            let both = tracks(&pc, Selection::Cpu);
            assert_eq!(values(&both)[0], ("CPU Package", "°C", None));
        }
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn the_hud_finds_its_values() {
        let readout = |pc: &Pc| {
            let tracks = tracks(pc, Selection::Hardware);
            crate::overlay::Readout::recent(None, &tracks, 1.0, true)
        };
        let out = readout(&intel());
        assert_eq!((out.cpu_c, out.cpu_w), (Some(71.0), Some(125.5)));
        assert_eq!((out.cpu_mhz, out.cpu_pct), (Some(5500.0), Some(37.5)));
        assert_eq!((out.ram_gb, out.ram_pct), (Some(16.0), Some(25.0)));

        let out = readout(&amd());
        assert_eq!((out.cpu_c, out.cpu_w), (Some(65.5), Some(88.0)));
        assert_eq!((out.gpu_c, out.gpu_w), (Some(58.0), Some(310.0)));
        assert_eq!((out.gpu_pct, out.gpu_mhz), (Some(97.0), Some(2700.0)));
        assert_eq!((out.gpu_memory_mhz, out.vram_gb), (Some(2625.0), Some(8.0)));
    }
}

mod age {
    use super::*;

    #[test]
    fn nothing_is_opened_before_the_first_sample() {
        let opened = Cell::new(0);
        let mut reader = Reader::new(Selection::Cpu, || {
            opened.set(opened.get() + 1);
            Err::<Memory, _>(Unavailable::NotShared)
        });
        assert_eq!(opened.get(), 0);
        assert_eq!(reader.sample(0.0), Err(Unavailable::NotShared));
        assert_eq!(opened.get(), 1);
    }

    #[test]
    fn a_poll_is_news_once_and_holds_for_three_periods() {
        let source = source(&intel());
        let mut reader = reader(Selection::Cpu, &source);
        let tracks = news(reader.sample_at(at(0), 12.5));
        assert!(tracks.iter().all(|track| track.samples[0].time_s == 12.5));
        for seconds in [0, 1, 6] {
            assert_eq!(reader.sample_at(at(seconds), 0.0), Ok(Update::Unchanged));
        }
        for seconds in [7, 8, 60] {
            assert_eq!(reader.sample_at(at(seconds), 0.0), Err(Unavailable::Stale));
        }
        // The same values are news as well when they were read again.
        share(&source, Ok(intel().later(61).bytes()));
        news(reader.sample_at(at(61), 0.0));
        assert_eq!(reader.sample_at(at(62), 0.0), Ok(Update::Unchanged));
    }

    #[test]
    fn an_old_first_poll_keeps_its_time_and_holds_for_the_rest_of_it() {
        // The time of the first readings, and the first second at which they do not hold any more.
        let first = |pc: &Pc| {
            let mut reader = reader(Selection::Cpu, &source(pc));
            let tracks = news(reader.sample_at(at(0), 20.0));
            let end = (0..).find(|&seconds| reader.sample_at(at(seconds), 20.0).is_err());
            (time(&tracks), end.unwrap())
        };
        // Three polls take six seconds.
        assert_eq!(first(&intel()), (20.0, 7));
        // They were read less than a second after the time that HWiNFO tells, so if that was five
        // seconds ago, they are out of date in two.
        assert_eq!(first(&intel().later(-1)), (19.0, 6));
        assert_eq!(first(&intel().later(-5)), (15.0, 2));
        assert_eq!(first(&intel().later(-7)), (13.0, 0));

        let old_version = Pc {
            version: 1,
            period_ms: None,
            extra: 0,
            ..intel()
        };
        assert_eq!(first(&old_version.later(-5)), (15.0, 11));
        assert_eq!(first(&old_version.later(-16)), (4.0, 0));
    }

    #[test]
    fn the_first_poll_is_as_old_as_the_second_that_hwinfo_tells() {
        let first = |now: Now| {
            let mut reader = reader(Selection::Cpu, &source(&intel()));
            time(&news(reader.sample_at(now, 10.0)))
        };
        // It can have been at any time in that second, but nobody can say that it was later.
        assert_eq!(first(at_s(0.25)), 9.75);
        assert_eq!(first(at_s(1.75)), 8.25);
        // If its time was rounded up, it is ahead of the clock.
        let ahead = Now {
            unix_s: POLLED_S as f64 - 0.5,
            ..at(0)
        };
        assert_eq!(first(ahead), 10.0);
    }

    #[test]
    fn every_normal_poll_is_new_once_and_has_the_time_of_its_look() {
        let times = |looks: u32, interval_s: f64| {
            let source = source(&intel());
            let mut reader = reader(Selection::Cpu, &source);
            let mut times = Vec::new();
            for look in 0..looks {
                let seconds = interval_s * f64::from(look);
                // HWiNFO reads its sensors at second -1, 1, 3 and so on.
                let polled = 2 * ((seconds + 1.0) / 2.0).floor() as i64 - 1;
                share(&source, Ok(intel().later(polled).bytes()));
                match reader.sample_at(at_s(seconds), seconds) {
                    Ok(Update::New(tracks)) => times.push(time(&tracks)),
                    other => assert_eq!(other, Ok(Update::Unchanged), "{seconds}"),
                }
            }
            times
        };
        // The first one was there before.
        assert_eq!(times(16, 0.5), [-1.0, 1.0, 3.0, 5.0, 7.0]);
        assert_eq!(times(4, 5.0), [-1.0, 5.0, 10.0, 15.0]);
    }

    #[test]
    fn a_clock_that_is_set_changes_nothing_after_the_first_sample() {
        let source = source(&intel());
        let mut reader = reader(Selection::Cpu, &source);
        let set = |seconds: u64, by_s: i64| Now {
            unix_s: at(seconds).unix_s + by_s as f64,
            ..at(seconds)
        };
        news(reader.sample_at(at(0), 0.0));
        for by_s in [3600, -3600] {
            assert_eq!(
                reader.sample_at(set(6, by_s), 6.0),
                Ok(Update::Unchanged),
                "{by_s}"
            );
            assert_eq!(
                reader.sample_at(set(7, by_s), 7.0),
                Err(Unavailable::Stale),
                "{by_s}"
            );
        }
        // HWiNFO goes by the same clock. What it reads next is new, even if it seems to be from
        // before the last readings, and holds as long as ever.
        for (seconds, by_s) in [(10, 3600), (20, -3600), (30, 0)] {
            share(&source, Ok(intel().later(seconds as i64 + by_s).bytes()));
            let tracks = news(reader.sample_at(set(seconds, by_s), seconds as f64));
            assert_eq!(time(&tracks), seconds as f64);
            let last = reader.sample_at(set(seconds + 6, by_s), 0.0);
            assert_eq!(last, Ok(Update::Unchanged), "{by_s}");
        }
    }

    #[test]
    fn readings_that_come_back_are_as_old_as_before() {
        let source = source(&intel());
        let mut reader = reader(Selection::Cpu, &source);
        news(reader.sample_at(at(0), 10.0));
        let next = intel().later(2).bytes();
        share(&source, Ok(next.clone()));
        let found = news(reader.sample_at(at_s(2.5), 12.5));
        assert_eq!(time(&found), 12.5);

        share(&source, Err(Unavailable::NotShared));
        let gone = reader.sample_at(at(3), 13.0);
        assert_eq!(gone, Err(Unavailable::NotShared));
        // HWiNFO tells that their second began at 12.0, but they were first seen at 12.5.
        share(&source, Ok(next));
        let back = news(reader.sample_at(at_s(3.5), 13.5));
        assert_eq!(time(&back), 12.5);
        // They get no second life.
        assert_eq!(reader.sample_at(at(8), 18.0), Ok(Update::Unchanged));
        assert_eq!(reader.sample_at(at(9), 19.0), Err(Unavailable::Stale));
    }

    #[test]
    fn polls_in_one_second_are_told_apart_by_their_values() {
        let mut pc = Pc {
            period_ms: Some(200),
            ..intel()
        };
        let source = source(&pc);
        let mut reader = reader(Selection::Cpu, &source);
        news(reader.sample_at(at(0), 0.0));
        assert_eq!(reader.sample_at(at(0), 0.25), Ok(Update::Unchanged));
        pc.readings[PACKAGE].4 = 72.5;
        share(&source, Ok(pc.bytes()));
        let tracks = news(reader.sample_at(at(0), 0.5));
        assert_eq!(values(&tracks)[0], ("CPU Package", "°C", Some(72.5)));

        // Three of its periods are less than the second in which nothing else can change.
        assert_eq!(reader.sample_at(at(3), 0.0), Ok(Update::Unchanged));
        assert_eq!(reader.sample_at(at(4), 0.0), Err(Unavailable::Stale));
    }

    #[test]
    fn an_old_version_gets_more_time() {
        let pc = Pc {
            version: 1,
            period_ms: None,
            extra: 0,
            ..intel()
        };
        let mut reader = reader(Selection::Cpu, &source(&pc));
        news(reader.sample_at(at(0), 0.0));
        assert_eq!(reader.sample_at(at(15), 0.0), Ok(Update::Unchanged));
        assert_eq!(reader.sample_at(at(16), 0.0), Err(Unavailable::Stale));
    }

    #[test]
    fn what_hwinfo_has_left_behind_is_not_new() {
        let first = |polled_s: i64| {
            let pc = Pc {
                polled_s,
                ..intel()
            };
            reader(Selection::Cpu, &source(&pc)).sample_at(at(0), 0.0)
        };
        for age_s in [-1, 0, 7] {
            news(first(POLLED_S - age_s));
        }
        for polled_s in [
            POLLED_S - 8,
            POLLED_S - 86_400,
            // A clock was set.
            POLLED_S + 2,
            0,
            i64::MIN,
            i64::MAX,
        ] {
            assert_eq!(first(polled_s), Err(Unavailable::Stale), "{polled_s}");
        }

        // It stays old until HWiNFO reads its sensors, and that counts whatever the clock says.
        let source = source(&intel());
        let mut reader = reader(Selection::Cpu, &source);
        for seconds in [3600, 3601] {
            assert_eq!(reader.sample_at(at(seconds), 0.0), Err(Unavailable::Stale));
        }
        share(&source, Ok(intel().later(2).bytes()));
        news(reader.sample_at(at(3602), 0.0));
    }

    #[test]
    fn the_last_readings_hold_while_hwinfo_writes() {
        let source: Source = Arc::new(Mutex::new(Err(Unavailable::Busy)));
        let mut reader = reader(Selection::Cpu, &source);
        assert_eq!(reader.sample_at(at(0), 0.0), Err(Unavailable::Busy));
        share(&source, Ok(intel().bytes()));
        news(reader.sample_at(at(0), 0.0));

        share(&source, Err(Unavailable::Busy));
        assert_eq!(reader.sample_at(at(6), 0.0), Ok(Update::Unchanged));
        assert_eq!(reader.diagnostics.problem, None);
        // Nobody writes for that long. A program that hangs may have the mutex.
        assert_eq!(reader.sample_at(at(7), 0.0), Err(Unavailable::Stale));
        assert_eq!(reader.diagnostics.problem, Some(Unavailable::Stale));
        assert_eq!(reader.diagnostics.collisions, 3);
    }

    /// A PC whose readings hold for the shortest time, which is three seconds.
    fn quick() -> Pc {
        Pc {
            period_ms: Some(500),
            ..intel()
        }
    }

    #[test]
    fn a_rare_sample_that_finds_hwinfo_writing_is_no_standstill() {
        let source = source(&quick());
        let mut reader = reader(Selection::Cpu, &source);
        news(reader.sample_at(at(0), 0.0));
        share(&source, Err(Unavailable::Busy));
        assert_eq!(reader.sample_at(at(5), 5.0), Ok(Update::Unchanged));
        assert_eq!(reader.diagnostics.problem, None);
        // Twice in a row it is one.
        assert_eq!(reader.sample_at(at(10), 10.0), Err(Unavailable::Stale));

        // So are the same readings after that time, because HWiNFO has answered.
        share(&source, Ok(quick().later(15).bytes()));
        news(reader.sample_at(at(15), 15.0));
        assert_eq!(reader.sample_at(at(20), 20.0), Err(Unavailable::Stale));

        // Nobody looked for so long that the last readings say nothing about now.
        share(&source, Ok(quick().later(25).bytes()));
        news(reader.sample_at(at(25), 25.0));
        share(&source, Err(Unavailable::Busy));
        assert_eq!(reader.sample_at(at(41), 41.0), Err(Unavailable::Stale));
    }

    #[test]
    fn a_collision_is_tried_again_and_finds_the_news() {
        let source = source(&quick());
        let mut reader = reader(Selection::Cpu, &source);
        news(reader.sample_at(at(0), 0.0));

        share(&source, Err(Unavailable::Busy));
        let (mut looks, mut pauses) = (0_u32, 0);
        let (time_s, result) = reader.sample_with_retries(
            || {
                looks += 1;
                (at(5), 5.0 + f64::from(looks))
            },
            || {
                pauses += 1;
                if pauses == 2 {
                    share(&source, Ok(quick().later(5).bytes()));
                }
                true
            },
        );
        // They have the time of the look that found them.
        assert_eq!((time_s, time(&news(result))), (8.0, 8.0));
        assert_eq!((looks, pauses), (3, 2));
        let counts = reader.diagnostics;
        assert_eq!((counts.samples, counts.updates), (2, 2));
        assert_eq!((counts.collisions, counts.problem), (2, None));
    }

    #[test]
    fn a_mutex_that_stays_taken_is_given_up_soon() {
        let source = source(&quick());
        let mut reader = reader(Selection::Cpu, &source);
        news(reader.sample_at(at(0), 0.0));

        // How often it pauses to look again, and what comes out of it.
        let mut sample = |seconds: u64, goes_on: bool| {
            let mut pauses = 0;
            let clock = || (at(seconds), 0.0);
            let (_, result) = reader.sample_with_retries(clock, || {
                pauses += 1;
                goes_on
            });
            (pauses, result)
        };
        share(&source, Err(Unavailable::Busy));
        assert_eq!(sample(5, true), (RETRIES, Ok(Update::Unchanged)));
        assert_eq!(sample(10, true), (RETRIES, Err(Unavailable::Stale)));
        // The end of a recording does not wait for it.
        assert_eq!(sample(11, false), (1, Err(Unavailable::Stale)));
        // Nothing else is worth another try.
        share(&source, Err(Unavailable::NotShared));
        assert_eq!(sample(12, true), (0, Err(Unavailable::NotShared)));
        share(&source, Ok(quick().bytes()));
        assert_eq!(sample(13, true), (0, Err(Unavailable::Stale)));
    }

    #[test]
    fn a_copy_without_the_lock_counts_once_nothing_changed() {
        let mut pc = intel();
        let old = pc.bytes();
        pc.readings[PACKAGE].4 = 72.5;
        let new = pc.bytes();
        let mut looks = VecDeque::from([
            Memory::unlocked(&[&old, &old, &new]),
            Memory::unlocked(&[&new]),
            Memory::new(&[&new]),
        ]);
        let mut reader = Reader::new(Selection::Cpu, || {
            Ok::<_, Unavailable>(looks.pop_front().unwrap())
        });
        let (_, result) = reader.sample_with_retries(|| (at(0), 0.0), || true);
        assert_eq!(values(&news(result))[0], ("CPU Package", "°C", Some(72.5)));
        let counts = reader.diagnostics;
        assert_eq!((counts.collisions, counts.unlocked), (1, 1));
        assert_eq!(reader.sample_at(at(1), 1.0), Ok(Update::Unchanged));
        assert_eq!(reader.diagnostics.unlocked, 1);
    }

    #[test]
    fn readings_after_an_interruption_are_new() {
        let source = source(&intel());
        let mut reader = reader(Selection::Cpu, &source);
        news(reader.sample_at(at(0), 0.0));
        for reason in [
            Unavailable::NotShared,
            Unavailable::Ended,
            Unavailable::Denied,
        ] {
            share(&source, Err(reason));
            assert_eq!(reader.sample_at(at(1), 0.0), Err(reason));
            assert_eq!(reader.diagnostics.problem, Some(reason));
            share(&source, Ok(intel().bytes()));
            news(reader.sample_at(at(1), 0.0));
            assert_eq!(reader.diagnostics.problem, None);
        }
        assert_eq!(reader.diagnostics.samples, 7);
        assert_eq!(reader.diagnostics.updates, 4);
    }
}

mod recording {
    use super::*;

    fn samples(track: &SensorTrack) -> Vec<(f64, Option<f64>)> {
        track
            .samples
            .iter()
            .map(|sample| (sample.time_s, sample.value))
            .collect()
    }

    /// Something new about sensors that are only called by their keys.
    fn update(time_s: f64, values: &[(&str, Option<f64>)]) -> Result<Update, Unavailable> {
        let track = |&(key, value): &(&str, Option<f64>)| SensorTrack {
            key: key.to_owned(),
            samples: vec![Sample { time_s, value }],
            ..Default::default()
        };
        Ok(Update::New(values.iter().map(track).collect()))
    }

    /// A recording with a sample per second, in which HWiNFO comes late and stops once.
    fn log(monitor_only: bool) -> Log {
        let mut log = Log::new(monitor_only);
        for (second, result) in [
            Err(Unavailable::NotShared),
            update(1.0, &[("a", Some(1.0)), ("b", None)]),
            Ok(Update::Unchanged),
            update(3.0, &[("b", Some(2.0)), ("a", Some(3.0))]),
            Err(Unavailable::Stale),
            Err(Unavailable::Ended),
            update(6.0, &[("a", Some(4.0))]),
        ]
        .into_iter()
        .enumerate()
        {
            log.add(second as f64, result, Diagnostics::default());
        }
        log
    }

    #[test]
    fn a_gap_is_one_sample_and_all_tracks_share_their_times() {
        let finished = log(false).finish();
        assert_eq!(finished.tracks.len(), 2);
        assert_eq!(finished.tracks[0].key, "a");
        assert_eq!(
            samples(&finished.tracks[0]),
            [
                (1.0, Some(1.0)),
                (3.0, Some(3.0)),
                (4.0, None),
                (6.0, Some(4.0)),
            ]
        );
        // It is a track from its first value on.
        assert_eq!(
            samples(&finished.tracks[1]),
            [(3.0, Some(2.0)), (4.0, None), (6.0, None)]
        );
        // Of all reasons the user gets the one with which it began.
        assert_eq!(finished.warnings.len(), 1);
        let reason = Unavailable::Stale.to_string();
        assert!(finished.warnings[0].contains(&reason));
    }

    #[test]
    fn a_monitor_keeps_the_last_sample_only() {
        let finished = log(true).finish();
        assert_eq!(samples(&finished.tracks[0]), [(6.0, Some(4.0))]);
        assert_eq!(samples(&finished.tracks[1]), [(6.0, None)]);
    }

    #[test]
    fn the_latest_values_are_gone_when_nobody_looks() {
        let log = log(false);
        let latest = log.latest(6.0);
        assert_eq!(samples(&latest[0]), [(6.0, Some(4.0))]);
        assert_eq!(samples(&latest[1]), [(6.0, None)]);
        assert_eq!(samples(&log.latest(6.5)[0]), [(6.0, None)]);
        assert!(Log::new(false).latest(0.0).is_empty());
    }

    #[test]
    fn readings_from_before_the_start_are_shown_but_not_recorded() {
        let mut log = Log::new(false);
        let counts = Diagnostics::default();
        log.add(0.0, update(-1.5, &[("a", Some(1.0))]), counts);
        assert_eq!(samples(&log.latest(0.0)[0]), [(-1.5, Some(1.0))]);
        log.add(0.5, Ok(Update::Unchanged), counts);
        log.add(1.0, update(1.0, &[("a", None), ("b", Some(2.0))]), counts);
        assert_eq!(samples(&log.latest(1.0)[0]), [(1.0, None)]);
        let both = update(3.0, &[("a", Some(3.0)), ("b", Some(4.0))]);
        log.add(3.0, both, counts);
        let finished = log.finish();
        // Every track begins with a value from the recording.
        assert_eq!(samples(&finished.tracks[0]), [(3.0, Some(3.0))]);
        assert_eq!(
            samples(&finished.tracks[1]),
            [(1.0, Some(2.0)), (3.0, Some(4.0))]
        );
        assert!(finished.warnings.is_empty());

        // A recording that ends before HWiNFO has read its sensors again has nothing.
        for monitor_only in [false, true] {
            let mut log = Log::new(monitor_only);
            log.add(0.0, update(-1.5, &[("a", Some(1.0))]), counts);
            log.add(0.5, Ok(Update::Unchanged), counts);
            let finished = log.finish();
            assert!(finished.tracks.is_empty());
            assert_eq!(finished.warnings.len(), 1);
            assert!(finished.warnings[0].contains("did not read its sensors again"));
        }
    }

    #[test]
    fn readings_that_come_back_are_not_recorded_again() {
        let mut log = Log::new(false);
        let counts = Diagnostics::default();
        log.add(1.0, update(1.0, &[("a", Some(1.0))]), counts);
        log.add(2.0, Err(Unavailable::NotShared), counts);
        // They are the same as before the gap, and time does not go back.
        log.add(3.0, update(1.0, &[("a", Some(1.0))]), counts);
        assert_eq!(samples(&log.latest(3.0)[0]), [(1.0, Some(1.0))]);
        // This one was read before the gap was noticed.
        log.add(3.5, update(1.9, &[("a", Some(2.0))]), counts);
        log.add(5.0, update(5.0, &[("a", Some(3.0))]), counts);
        let finished = log.finish();
        assert_eq!(
            samples(&finished.tracks[0]),
            [(1.0, Some(1.0)), (2.0, None), (5.0, Some(3.0))]
        );
        assert_eq!(finished.warnings.len(), 1);
    }

    #[test]
    fn readings_without_the_lock_are_one_warning() {
        let counts = |unlocked: u64| Diagnostics {
            unlocked,
            ..Default::default()
        };
        let mut log = Log::new(false);
        log.add(1.0, update(1.0, &[("a", Some(1.0))]), counts(1));
        log.add(2.0, Ok(Update::Unchanged), counts(2));
        log.add(3.0, update(3.0, &[("a", Some(2.0))]), counts(3));
        let finished = log.finish();
        assert_eq!(finished.tracks[0].samples.len(), 2);
        assert_eq!(finished.warnings.len(), 1);
        assert!(finished.warnings[0].contains("without its lock"));

        // It does not matter for what is not recorded.
        let mut log = Log::new(false);
        log.add(0.0, update(-1.0, &[("a", Some(1.0))]), counts(1));
        log.add(1.0, update(1.0, &[("a", Some(2.0))]), counts(1));
        log.add(2.0, Ok(Update::Unchanged), counts(2));
        assert!(log.finish().warnings.is_empty());
    }

    #[test]
    fn a_recording_without_readings_says_why() {
        let mut log = Log::new(false);
        let diagnostics = Diagnostics {
            unknown_units: 2,
            problem: Some(Unavailable::NotShared),
            ..Default::default()
        };
        log.add(0.0, Err(Unavailable::NotShared), diagnostics);
        let finished = log.finish();
        assert!(finished.tracks.is_empty());
        assert_eq!(finished.warnings.len(), 2);
        assert!(finished.warnings[0].contains("Shared Memory Support"));
        assert!(finished.warnings[1].starts_with("2 readings"));
    }

    fn options(interval: Duration) -> Options {
        Options {
            origin: Instant::now(),
            selection: Selection::Cpu,
            interval,
            monitor_only: false,
        }
    }

    fn wait_for(mut happened: impl FnMut() -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !happened() {
            assert!(Instant::now() < deadline, "It never happened");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// The last value of the first track.
    fn first(recorder: &Recorder) -> Option<f64> {
        samples(recorder.latest().first()?)[0].1
    }

    /// The second that HWiNFO tells if it reads its sensors now.
    fn unix_s() -> i64 {
        let unix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        unix.as_secs() as i64
    }

    #[test]
    fn a_recorder_follows_hwinfo() {
        let source: Source = Arc::new(Mutex::new(Err(Unavailable::NotShared)));
        let reader = reader(Selection::Cpu, &source);
        // The recording has been going on for a while. In its first second nobody could tell
        // whether what HWiNFO begins to share is from before it.
        let options = Options {
            origin: Instant::now().checked_sub(PATIENCE).unwrap(),
            ..options(Duration::from_millis(5))
        };
        let recorder = Recorder::run(options, reader).unwrap();
        wait_for(|| recorder.diagnostics().problem == Some(Unavailable::NotShared));
        assert!(recorder.latest().is_empty());

        // It was not there when the recording began.
        for value in [71.0, 72.0, 73.0] {
            let mut pc = Pc {
                polled_s: unix_s(),
                ..intel()
            };
            pc.readings[PACKAGE].4 = value;
            share(&source, Ok(pc.bytes()));
            wait_for(|| first(&recorder) == Some(value));
        }
        share(&source, Err(Unavailable::Ended));
        wait_for(|| recorder.diagnostics().problem == Some(Unavailable::Ended));
        let latest = recorder.latest();
        assert!(latest.iter().all(|track| samples(track)[0].1.is_none()));

        let finished = recorder.finish();
        assert_eq!(finished.tracks.len(), 5);
        assert_eq!(finished.tracks[0].name, "CPU Package");
        let samples = samples(&finished.tracks[0]);
        let recorded: Vec<_> = samples.iter().map(|(_, value)| *value).collect();
        assert_eq!(recorded, [Some(71.0), Some(72.0), Some(73.0), None]);
        assert!(samples.is_sorted_by(|a, b| a.0 < b.0));
        assert_eq!(finished.warnings.len(), 1);
    }

    #[test]
    fn a_recording_does_not_begin_with_older_readings() {
        let mut pc = Pc {
            polled_s: unix_s() - 1,
            ..intel()
        };
        let source = source(&pc);
        let reader = reader(Selection::Cpu, &source);
        let recorder = Recorder::run(options(Duration::from_millis(5)), reader).unwrap();
        wait_for(|| first(&recorder) == Some(71.0));
        pc.readings[PACKAGE].4 = 72.0;
        share(&source, Ok(pc.later(2).bytes()));
        wait_for(|| first(&recorder) == Some(72.0));

        let finished = recorder.finish();
        assert_eq!(finished.tracks.len(), 5);
        let samples = samples(&finished.tracks[0]);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].1, Some(72.0));
        assert!(samples[0].0 >= 0.0);
    }

    /// Readings that come during the recording, and after them whatever `then` does.
    fn before(
        mut then: impl FnMut() -> Result<Memory, Unavailable> + Send + 'static,
    ) -> Reader<impl FnMut() -> Result<Memory, Unavailable> + Send + 'static> {
        // The first poll is out of date, so the second one is news whatever the clock says.
        let mut polls = VecDeque::from([intel(), intel().later(2)]);
        Reader::new(Selection::Cpu, move || match polls.pop_front() {
            Some(pc) => Ok(Memory::new(&[&pc.bytes()])),
            None => then(),
        })
    }

    #[test]
    fn a_look_that_hangs_leaves_what_was_read_before_it() {
        let (release, released) = mpsc::channel::<()>();
        let (is_open, closed) = mpsc::channel::<()>();
        let reader = before(move || {
            // Dropped with the reader.
            let _is_open = &is_open;
            // Nothing is ever sent, so this waits until the other end is dropped.
            let _ = released.recv();
            Err(Unavailable::NotShared)
        });
        let recorder = Recorder::run(options(Duration::from_millis(5)), reader).unwrap();
        // The user hears of it while it goes on, and sees no old values.
        wait_for(|| recorder.diagnostics().problem == Some(Unavailable::Late));
        let latest = recorder.latest();
        assert_eq!(latest.len(), 5);
        assert!(latest.iter().all(|track| samples(track)[0].1.is_none()));

        let began = Instant::now();
        let finished = recorder.finish();
        assert!(began.elapsed() < PATIENCE);
        assert_eq!(finished.tracks.len(), 5);
        assert_eq!(samples(&finished.tracks[0])[0].1, Some(71.0));
        assert_eq!(finished.warnings.len(), 1);
        let reason = Unavailable::Late.to_string();
        assert!(finished.warnings[0].contains(&reason));

        // Its thread was not given up: it ends as soon as the look does.
        assert_eq!(closed.try_recv(), Err(mpsc::TryRecvError::Empty));
        drop(release);
        assert_eq!(
            closed.recv_timeout(PATIENCE),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_thread_that_fails_leaves_what_it_had_read() {
        let reader = before(|| panic!("This look is meant to fail"));
        let recorder = Recorder::run(options(Duration::from_millis(5)), reader).unwrap();
        wait_for(|| recorder.diagnostics().problem == Some(Unavailable::Crashed));
        let finished = recorder.finish();
        assert_eq!(finished.tracks.len(), 5);
        assert_eq!(samples(&finished.tracks[0])[0].1, Some(71.0));
        assert_eq!(finished.warnings.len(), 1);
        let reason = Unavailable::Crashed.to_string();
        assert!(finished.warnings[0].contains(&reason));
    }

    #[test]
    fn a_dropped_recorder_wakes_and_ends_its_thread() {
        let (is_open, closed) = mpsc::channel::<()>();
        let reader = Reader::new(Selection::Cpu, move || {
            // Dropped with the reader.
            let _is_open = &is_open;
            Err::<Memory, _>(Unavailable::NotShared)
        });
        // It sleeps for much longer than this test lasts.
        let recorder = Recorder::run(options(100 * PATIENCE), reader).unwrap();
        wait_for(|| recorder.diagnostics().samples > 0);
        drop(recorder);
        assert_eq!(
            closed.recv_timeout(PATIENCE),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn other_systems_get_an_error() {
        let error = Recorder::start(options(PATIENCE)).err().unwrap();
        assert_eq!(error.to_string(), Unavailable::Unsupported.to_string());
        let mut client = Client::new(Selection::Cpu);
        assert_eq!(client.sample(0.0), Err(Unavailable::Unsupported));
    }
}
