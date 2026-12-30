//! Core topologies, synthetic HUD designs and untrusted recordings.

use super::*;
use crate::model::Sample;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::{fs, slice};

/// Cores of one type in a row: the type, how many there are, and the threads of each.
type Block = (&'static str, u32, u32);

const CORE_ULTRA_9_285K: &[Block] = &[("P", 8, 1), ("E", 16, 1)];
const CORE_I9_14900K: &[Block] = &[("P", 8, 2), ("E", 16, 1)];
const PANTHER_LAKE: &[Block] = &[("P", 4, 1), ("E", 8, 1), ("LPE", 4, 1)];
const NOVA_LAKE: &[Block] = &[("P", 8, 1), ("E", 16, 1), ("LPE", 4, 1)];

/// These, others that the tests of the original simulate, and one whose P- and E-cores take turns.
const CPUS: [&[Block]; 10] = [
    CORE_ULTRA_9_285K,
    CORE_I9_14900K,
    PANTHER_LAKE,
    NOVA_LAKE,
    &[("", 6, 2)],
    &[("", 8, 2)],
    &[("", 16, 2)],
    &[("P", 4, 2), ("D", 8, 2)],
    &[("P", 6, 2), ("E", 8, 1), ("LPE", 2, 1)],
    &[
        ("P", 2, 1),
        ("E", 8, 1),
        ("P", 4, 1),
        ("E", 8, 1),
        ("P", 2, 1),
    ],
];

fn track(key: &str, name: &str, kind: &str, unit: &str, value: Option<f64>) -> SensorTrack {
    SensorTrack {
        key: key.to_owned(),
        name: name.to_owned(),
        kind: kind.to_owned(),
        unit: unit.to_owned(),
        samples: vec![Sample { time_s: 1.0, value }],
    }
}

fn load(name: &str, value: Option<f64>) -> SensorTrack {
    track("/intelcpu/0/load/2", name, "Load", "%", value)
}

/// Loads with these names, whose values count from 1.
fn named(names: &[&str]) -> Values {
    let tracks: Vec<SensorTrack> = names
        .iter()
        .zip(1_u32..)
        .map(|(name, value)| load(name, Some(f64::from(value))))
        .collect();
    Values::from_tracks(&tracks)
}

/// One reading for every thread of a CPU, with the names and in the order of the original. The
/// value is the place, and `above` more.
fn sensors(cpu: &[Block], kind: &str, unit: &str, above: f64) -> Vec<SensorTrack> {
    let mut names = Vec::new();
    let mut number = 0;
    for &(core_type, cores, threads) in cpu {
        for _ in 0..cores {
            number += 1;
            // Without a type the original leaves its space.
            let core = format!("Core #{number} {core_type}");
            if threads == 1 {
                names.push(core);
            } else {
                names.extend((1..=threads).map(|thread| format!("{core} Thread #{thread}")));
            }
        }
    }
    let key = format!("/intelcpu/0/{}", kind.to_lowercase());
    names
        .iter()
        .zip(1_u32..)
        .map(|(name, place)| {
            let key = format!("{key}/{place}");
            track(&key, name, kind, unit, Some(above + f64::from(place)))
        })
        .collect()
}

fn loads(cpu: &[Block]) -> Vec<SensorTrack> {
    sensors(cpu, "Load", "%", 0.0)
}

#[track_caller]
fn get(values: &Values, key: &str) -> Option<f64> {
    values.get(Key::parse(key).expect(key))
}

/// The first places of a group, such as `cpu-loads|P`.
#[track_caller]
fn shown(values: &Values, group: &str, count: usize) -> Vec<Option<f64>> {
    (1..=count)
        .map(|place| get(values, &format!("role:{group}/{place}")))
        .collect()
}

/// The values of tracks, and that nothing comes after them.
fn values_of<'a>(tracks: impl Iterator<Item = &'a SensorTrack>) -> Vec<Option<f64>> {
    let values = tracks.map(|track| track.samples[0].value);
    values.chain([None]).collect()
}

/// Checks all places for the loads of a CPU, which come in the order of the original.
#[track_caller]
fn check(tracks: &[SensorTrack]) -> Values {
    let values = Values::from_tracks(tracks);
    let all = values_of(tracks.iter());
    assert_eq!(shown(&values, "cpu-loads", all.len()), all);
    for core_type in ["P", "E", "LPE", "D", "LP"] {
        let is_one = |track: &&SensorTrack| track.name.split(' ').nth(2) == Some(core_type);
        let cores = values_of(tracks.iter().filter(is_one));
        let group = format!("cpu-loads|{core_type}");
        assert_eq!(shown(&values, &group, cores.len()), cores, "{group}");
    }
    values
}

fn file(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(path)
}

fn design(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// The keys of an element and of everything in it, each with the unit beside it.
fn keys(element: &Value) -> Vec<(String, String)> {
    let unit = element["unit"].as_str().unwrap_or_default();
    // A heat map has a list of them.
    let list = element["keys"].as_array().into_iter().flatten();
    let own = list.chain([&element["key"]]).filter_map(Value::as_str);
    let mut found: Vec<_> = own.map(|key| (key.to_owned(), unit.to_owned())).collect();
    for child in element["children"].as_array().into_iter().flatten() {
        found.extend(keys(child));
    }
    found
}

#[test]
fn places_follow_the_cores_and_then_their_threads() {
    for cpu in CPUS {
        let mut tracks = loads(cpu);
        let values = check(&tracks);
        tracks.reverse();
        assert_eq!(Values::from_tracks(&tracks), values, "{cpu:?}");
        // "Core #10" comes before "Core #2" now.
        tracks.sort_by_cached_key(|track| track.name.clone());
        assert_eq!(Values::from_tracks(&tracks), values, "{cpu:?}");
    }
}

#[test]
fn every_core_in_a_synthetic_design_has_a_key() {
    let mut count = 0;
    for folder in ["fixtures/synthetic/layouts", "fixtures/synthetic/designs"] {
        for entry in fs::read_dir(file(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            for (key, unit) in keys(&design(&path)["root"]) {
                let is_core = key.contains("role:cpu-") || key.contains("Core%20%23");
                let average = key.strip_prefix("avg:10:");
                if average.is_some() {
                    assert_eq!(Key::parse(&key), None, "{key}");
                }
                let found = Key::parse(average.unwrap_or(&key));
                let expected = is_core.then_some(unit.as_str());
                assert_eq!(found.map(Key::unit), expected, "{}: {key}", path.display());
                count += usize::from(is_core);
            }
        }
    }
    // At least the 56 role readings in hybrid and the 16 saved hardware keys.
    assert!(count >= 72, "only {count} core readings");
}

#[test]
fn all_role_families_accept_core_groups_and_the_last_two_places() {
    // Use the design vocabulary directly so mistaken names or units in the
    // production lookup table cannot change the expected results.
    let mut count = 0;
    for (role, unit) in [
        ("cpu-loads", "%"),
        ("cpu-clocks", "MHz"),
        ("cpu-effective-clocks", "MHz"),
        ("cpu-temperatures", "°C"),
        ("cpu-thermal-headroom", "°C"),
        ("cpu-core-power", "W"),
        ("cpu-core-vid", "V"),
    ] {
        for group in ["", "|P", "|E", "|LPE", "|D", "|LP"] {
            for place in (1..=16).chain([127, 128]) {
                let key = format!("role:{role}{group}/{place}");
                assert_eq!(Key::parse(&key).map(Key::unit), Some(unit), "{key}");
                assert_eq!(Key::parse(&format!("avg:10:{key}")), None);
                count += 1;
            }
        }
    }
    assert_eq!(count, 756);
}

#[test]
fn a_hybrid_design_shows_every_core_of_a_cpu_with_three_types() {
    let design = design(&file("fixtures/synthetic/designs/hybrid.json"));
    let keys: Vec<_> = keys(&design["root"])
        .into_iter()
        .filter(|(key, _)| key.starts_with("role:"))
        .collect();
    assert_eq!(keys.len(), 56);

    let mut tracks = loads(NOVA_LAKE);
    tracks.extend(sensors(NOVA_LAKE, "Clock", "MHz", 5000.0));
    let values = Values::from_tracks(&tracks);
    for (key, unit) in keys {
        let (group, place) = key.split_once('/').unwrap();
        let cores_before = match group.split_once('|').unwrap().1 {
            "P" => 0.0,
            "E" => 8.0,
            _ => 24.0,
        };
        let above = if unit == "MHz" { 5000.0 } else { 0.0 };
        let place: f64 = place.parse().unwrap();
        let expected = above + cores_before + place;
        assert_eq!(get(&values, &key), Some(expected), "{key}");
    }

    // This CPU has no LP-E cores and no clocks were recorded.
    let values = Values::from_tracks(&loads(CORE_ULTRA_9_285K));
    assert_eq!(get(&values, "role:cpu-loads|E/16"), Some(24.0));
    assert_eq!(get(&values, "role:cpu-loads|LPE/1"), None);
    assert_eq!(get(&values, "role:cpu-clocks|P/1"), None);
}

#[test]
fn a_design_saved_on_a_pc_finds_cores_by_number_and_type() {
    let design = design(&file("fixtures/synthetic/designs/saved.json"));
    let mut keys = keys(&design["root"]);
    keys.retain(|(key, _)| key.contains("Core%20%23"));
    let shown = |tracks: &[SensorTrack]| -> Vec<Option<f64>> {
        let values = Values::from_tracks(tracks);
        keys.iter().map(|(key, _)| get(&values, key)).collect()
    };
    let cores: Vec<_> = (1_u32..=16).map(|core| Some(f64::from(core))).collect();
    assert_eq!(shown(&loads(PANTHER_LAKE)), cores);

    // The only thread of a core can have a number, and the name can begin with "CPU".
    let mut numbered = loads(PANTHER_LAKE);
    for track in &mut numbered {
        track.name = format!("CPU {} Thread #1", track.name);
    }
    assert_eq!(shown(&numbered), cores);

    // Here the P-cores have two threads, 5 to 8 are P-cores too, and there are no LP-E cores.
    let mut others = vec![None; 16];
    for (core, place) in (9..=12).zip(17_u32..) {
        others[core - 1] = Some(f64::from(place));
    }
    assert_eq!(shown(&loads(CORE_I9_14900K)), others);
}

/// This app names cores as the original does. Windows tells no types, though, and if it does not
/// even tell which processors share a core, they have no name but their number.
#[test]
fn loads_from_windows_have_places_but_no_types() {
    let count = 32;
    let cores = (1..=8)
        .flat_map(|core| [1, 2].map(|thread| format!("CPU Core #{core} Thread #{thread}")))
        .chain((9..=24).map(|core| format!("CPU Core #{core}")));
    let processors = (0..count).map(|index| format!("CPU Logical Core {index}"));
    for names in [cores.collect::<Vec<_>>(), processors.collect()] {
        let tracks: Vec<SensorTrack> = names
            .iter()
            .zip(0_u32..)
            .map(|(name, index)| {
                let key = format!("/cpu-logical/{index}/load/0");
                track(&key, name, "Load", "%", Some(f64::from(index)))
            })
            .collect();
        assert_eq!(tracks.len(), count);
        // Tiles for a type stay empty, because nobody knows which cores belong there.
        let values = check(&tracks);
        assert_eq!(get(&values, "role:cpu-loads|P/1"), None);
        assert_eq!(get(&values, "sensor:CPU%2Fload%2FCore%20%239%20E"), None);
    }
}

#[test]
fn a_core_without_a_value_keeps_its_place() {
    for cpu in CPUS {
        let all = loads(cpu);
        for silent in 0..all.len() {
            let mut tracks = all.clone();
            tracks[silent].samples[0].value = None;
            check(&tracks);
        }
    }
}

#[test]
fn a_core_without_a_track_keeps_its_place_too() {
    for cpu in CPUS {
        let all = loads(cpu);
        for missing in 0..all.len() {
            let mut places = values_of(all.iter());
            places[missing] = None;
            let mut tracks = all.clone();
            tracks.remove(missing);
            let values = Values::from_tracks(&tracks);
            let shown = shown(&values, "cpu-loads", places.len());
            assert_eq!(shown, places, "{cpu:?} without {missing}");
        }
    }
}

#[test]
fn a_type_has_a_gap_only_where_the_missing_core_is_certain() {
    // Number 3 stands between two E-cores.
    let values = named(&["Core #1 P", "Core #2 E", "Core #4 E"]);
    assert_eq!(
        shown(&values, "cpu-loads|E", 3),
        [Some(2.0), None, Some(3.0)]
    );

    // Every hybrid CPU begins with a P-core.
    let values = named(&["Core #2 P", "Core #3 E"]);
    assert_eq!(shown(&values, "cpu-loads|P", 2), [None, Some(1.0)]);
    assert_eq!(shown(&values, "cpu-loads|E", 1), [Some(2.0)]);

    // Number 2 can be of either type.
    let values = named(&["Core #1 P", "Core #3 E"]);
    assert_eq!(shown(&values, "cpu-loads|E", 1), [Some(2.0)]);
    assert_eq!(shown(&values, "cpu-loads", 3), [Some(1.0), None, Some(2.0)]);

    // Numbers 3 to 10 can be E-cores that nobody recorded.
    let values = named(&["Core #1 P", "Core #2 P", "Core #11 P"]);
    assert_eq!(
        shown(&values, "cpu-loads|P", 4),
        [Some(1.0), Some(2.0), Some(3.0), None]
    );
    assert_eq!(get(&values, "role:cpu-loads/11"), Some(3.0));
}

#[test]
fn threads_count_as_far_as_the_names_tell() {
    // Hyper-Threading is off for the second core alone.
    let values = named(&[
        "Core #1 P Thread #1",
        "Core #1 P Thread #2",
        "Core #2 P",
        "Core #3 P Thread #1",
        "Core #3 P Thread #2",
    ]);
    let all = [1.0, 2.0, 3.0, 4.0, 5.0].map(Some);
    assert_eq!(shown(&values, "cpu-loads", 5), all);
    assert_eq!(shown(&values, "cpu-loads|P", 5), all);

    // Older versions gave E-cores no type, and their only thread a number.
    let values = named(&[
        "Core #1 Thread #1",
        "Core #1 Thread #2",
        "Core #2 Thread #1",
        "Core #3 Thread #1",
    ]);
    assert_eq!(shown(&values, "cpu-loads", 4), all[..4]);

    // The first core has two threads as well, and one of them has no track.
    let values = named(&[
        "Core #1 Thread #1",
        "Core #2 Thread #1",
        "Core #2 Thread #2",
    ]);
    assert_eq!(
        shown(&values, "cpu-loads", 4),
        [Some(1.0), None, Some(2.0), Some(3.0)]
    );

    // Here a core with one thread would have no number for it.
    let values = named(&["Core #1 Thread #1", "Core #2"]);
    assert_eq!(shown(&values, "cpu-loads", 3), [Some(1.0), None, Some(2.0)]);
}

#[test]
fn a_numbering_from_0_moves_up() {
    let values = named(&["Core #1", "Core #0"]);
    assert_eq!(shown(&values, "cpu-loads", 3), [Some(2.0), Some(1.0), None]);
    let first = get(&values, "sensor:CPU%2Fload%2FCore%20%231");
    assert_eq!(first, Some(2.0));
}

#[test]
fn only_the_latest_sample_counts() {
    let mut track = load("Core #1", None);
    for (samples, value) in [
        (vec![(1.0, Some(10.0)), (2.0, Some(20.0))], Some(20.0)),
        (vec![(1.0, Some(10.0)), (2.0, None)], None),
        (vec![(2.0, Some(20.0)), (1.0, Some(10.0))], Some(20.0)),
        (vec![(1.0, Some(10.0)), (1.0, Some(11.0))], Some(11.0)),
        (vec![(1.0, Some(10.0)), (f64::NAN, Some(20.0))], Some(10.0)),
        (vec![(1.0, Some(10.0)), (2.0, Some(f64::NAN))], None),
        (vec![(1.0, Some(f64::INFINITY))], None),
        (vec![], None),
    ] {
        let samples = samples.into_iter();
        track.samples = samples
            .map(|(time_s, value)| Sample { time_s, value })
            .collect();
        let values = Values::from_tracks(slice::from_ref(&track));
        assert_eq!(get(&values, "role:cpu-loads/1"), value);
    }
}

#[test]
fn a_group_with_readings_from_two_sources_stays_empty() {
    let heat = track(
        "/intelcpu/0/temperature/2",
        "Core #1",
        "Temperature",
        "°C",
        Some(60.0),
    );
    let tracks = [
        load("Core #1", Some(10.0)),
        load("Core #2", Some(20.0)),
        heat,
    ];
    let values = Values::from_tracks(&tracks);
    assert_eq!(shown(&values, "cpu-loads", 2), [Some(10.0), Some(20.0)]);
    let with = |other: SensorTrack| {
        let mut tracks = tracks.to_vec();
        tracks.push(other);
        Values::from_tracks(&tracks)
    };

    // A second CPU, Windows, and logs of two other programs.
    for (key, name) in [
        ("/intelcpu/1/load/4", "Core #3"),
        ("/cpu-logical/2/load/0", "CPU Core #3 Thread #1"),
        ("Core 2 T0 Usage [%]", "Core 2 T0 Usage"),
        ("cpucoreutil%[2]", "CPU Logical Core 2"),
    ] {
        for value in [Some(30.0), None] {
            let values = with(track(key, name, "Load", "%", value));
            assert_eq!(shown(&values, "cpu-loads", 3), [None::<f64>; 3], "{key}");
            assert_eq!(get(&values, "sensor:CPU%2Fload%2FCore%20%231"), None);
            assert_eq!(get(&values, "role:cpu-temperatures/1"), Some(60.0));
        }
    }

    // Other devices have no cores of a CPU, whatever their sensors are called.
    for key in ["/gpu-nvidia/0/load/0", "/lpc/nct6798d/0/load/0", "/"] {
        let other = track(key, "Core #3", "Load", "%", Some(30.0));
        assert_eq!(with(other), values, "{key}");
    }
}

#[test]
fn two_tracks_for_one_core_have_to_agree() {
    for (second, value) in [(Some(50.0), Some(50.0)), (Some(60.0), None), (None, None)] {
        let mut tracks = [
            load("Core #1", Some(50.0)),
            load("CPU Core #1 Thread #1", second),
            load("Core #2", Some(70.0)),
        ];
        for _ in 0..tracks.len() {
            tracks.rotate_left(1);
            let values = Values::from_tracks(&tracks);
            assert_eq!(shown(&values, "cpu-loads", 2), [value, Some(70.0)]);
        }
    }
}

#[test]
fn every_group_has_readings_and_a_unit_of_its_own() {
    let groups = [
        ("cpu-loads", "Core #1 P Thread #1", "Load", "%"),
        ("cpu-clocks", "Core #1 P", "Clock", "MHz"),
        (
            "cpu-effective-clocks",
            "Core #1 P Thread #1 (Effective)",
            "Clock",
            "MHz",
        ),
        ("cpu-temperatures", "Core #1 P", "Temperature", "°C"),
        (
            "cpu-thermal-headroom",
            "Core #1 P Distance to TjMax",
            "Temperature",
            "°C",
        ),
        ("cpu-core-power", "Core #1 P (SMU)", "Power", "W"),
        ("cpu-core-vid", "Core #1 P VID", "Voltage", "V"),
    ];
    let tracks: Vec<SensorTrack> = groups
        .iter()
        .zip(1_u32..)
        .map(|((_, name, kind, unit), value)| {
            track("/amdcpu/0", name, kind, unit, Some(f64::from(value)))
        })
        .collect();
    let values = Values::from_tracks(&tracks);
    for ((group, name, kind, unit), value) in groups.into_iter().zip(1_u32..) {
        let name = name.replace(' ', "%20").replace('#', "%23");
        let sensor = format!("sensor:AMD%20Ryzen%2F{}%2F{name}", kind.to_lowercase());
        for key in [
            format!("role:{group}/1"),
            format!("role:{group}|P/1"),
            sensor,
        ] {
            assert_eq!(get(&values, &key), Some(f64::from(value)), "{key}");
            assert_eq!(Key::parse(&key).map(Key::unit), Some(unit), "{key}");
        }
    }
}

#[test]
fn kind_and_unit_have_to_be_those_of_a_group() {
    for (kind, unit, is_taken) in [
        ("Load", "%", true),
        ("load", " % ", true),
        ("Load", "", true),
        ("Clock", "MHz", true),
        ("Temperature", "°C", true),
        // An attached log has no kind for a share.
        ("", "%", true),
        ("", "MHz", true),
        ("", "", false),
        ("Level", "%", false),
        ("Load", "MHz", false),
        ("Clock", "GHz", false),
        ("", "GHz", false),
        ("Temperature", "°F", false),
        // The original has other names for these.
        ("Power", "W", false),
        ("Voltage", "V", false),
    ] {
        let track = track("/intelcpu/0", "Core #1", kind, unit, Some(5.0));
        let values = Values::from_tracks(slice::from_ref(&track));
        assert_eq!(values != Values::default(), is_taken, "{kind} in {unit}");
    }
}

#[test]
fn other_names_are_no_cores() {
    let long = format!("Core #1{}", " ".repeat(200));
    for (name, kind, unit) in [
        // CapFrameX.
        ("CPU Total", "Load", "%"),
        ("CPU Max", "Load", "%"),
        ("CPU Core Max", "Load", "%"),
        ("CPU P Max", "Clock", "MHz"),
        ("Core Max", "Temperature", "°C"),
        ("Core Average", "Temperature", "°C"),
        ("CPU Core", "Voltage", "V"),
        ("CPU Cores", "Power", "W"),
        // What this app reads from HWiNFO.
        ("CPU Clock", "Clock", "MHz"),
        ("CPU Core Max", "Temperature", "°C"),
        ("CPU CCD1 (Tdie)", "Temperature", "°C"),
        ("CPU Core (SVI3 TFN)", "Power", "W"),
        // A log of HWiNFO, and FrameView.
        ("Core Clocks (avg)", "Clock", "MHz"),
        ("Core 0 (avg)", "Temperature", "°C"),
        ("Core 0 T0 Utility", "", "%"),
        ("Core 0 Ratio", "", "x"),
        ("E-Core Clock", "Clock", "MHz"),
        ("P-Core Power", "Power", "W"),
        // Nobody.
        ("", "Load", "%"),
        ("Core", "Load", "%"),
        ("Core #", "Load", "%"),
        ("Core # 1", "Load", "%"),
        ("Core #+1", "Load", "%"),
        ("Core #-1", "Load", "%"),
        ("Core #1.5", "Load", "%"),
        ("Core #１", "Load", "%"),
        ("Core #1\u{200b}", "Load", "%"),
        ("Core #1025", "Load", "%"),
        ("Core #99999999999", "Load", "%"),
        ("Core #1 P E", "Load", "%"),
        ("Core #1 (Average)", "Clock", "MHz"),
        ("Core #1 Thread", "Load", "%"),
        ("Core #1 Thread #0", "Load", "%"),
        ("Core #1 Thread #9", "Load", "%"),
        ("My Core #1", "Load", "%"),
        ("Core 1024", "Temperature", "°C"),
        ("Core 0 (CCD1) Max", "Temperature", "°C"),
        ("CPU Logical Core", "Load", "%"),
        ("CPU Logical Core 1024", "Load", "%"),
        (long.as_str(), "Load", "%"),
    ] {
        let track = track("/intelcpu/0", name, kind, unit, Some(5.0));
        let values = Values::from_tracks(slice::from_ref(&track));
        assert_eq!(values, Values::default(), "{name:?}");
    }
}

#[test]
fn an_attached_log_can_have_the_names_of_hwinfo() {
    // It counts cores and threads from 0.
    let hybrid = [
        ("P-core 0 T0 Usage [%]", "role:cpu-loads/1", 11.0),
        ("P-core 0 T1 Usage [%]", "role:cpu-loads|P/2", 12.0),
        ("P-core 1 T0 Usage [%]", "role:cpu-loads/3", 13.0),
        (
            "P-core 1 T1 Usage [%]",
            "sensor:CPU%2Fload%2FCore%20%232%20P%20Thread%20%232",
            14.0,
        ),
        ("E-core 2 T0 Usage [%]", "role:cpu-loads|E/1", 15.0),
        (
            "E-core 3 T0 Usage [%]",
            "sensor:CPU%2Fload%2FCore%20%234%20E",
            16.0,
        ),
        ("P-core 0 Clock [MHz]", "role:cpu-clocks|P/1", 5500.0),
        ("E-core 2 Clock [MHz]", "role:cpu-clocks/3", 4300.0),
        (
            "P-core 1 T1 Effective Clock [MHz]",
            "role:cpu-effective-clocks/4",
            900.0,
        ),
        ("P-core 1 [°C]", "role:cpu-temperatures/2", 71.0),
        (
            "E-core 2 Distance to TjMAX [°C]",
            "role:cpu-thermal-headroom/3",
            35.0,
        ),
        ("P-core 0 VID [V]", "role:cpu-core-vid/1", 1.25),
    ];
    let ryzen = [
        ("Core 0 T0 Usage [%]", "role:cpu-loads/1", 21.0),
        ("Core 0 T1 Usage [%]", "role:cpu-loads/2", 22.0),
        (
            "Core 0 Clock (perf #1/8) [MHz]",
            "role:cpu-clocks/1",
            5200.0,
        ),
        ("Core1 (CCD1) [°C]", "role:cpu-temperatures/2", 61.0),
        ("Core 0 Power [W]", "role:cpu-core-power/1", 9.5),
    ];
    for cells in [&hybrid[..], &ryzen] {
        let mut lines = ["time_s".to_owned(), "0".to_owned()];
        for (column, _, value) in cells {
            lines[0] += &format!(",{column}");
            lines[1] += &format!(",{value}");
        }
        let log = crate::power_log::read(lines.join("\n").as_bytes()).unwrap();
        let values = Values::from_tracks(&log);
        for &(column, key, value) in cells {
            assert_eq!(get(&values, key), Some(value), "{column}");
        }
    }
}

#[test]
fn the_processors_in_a_log_of_frameview_are_loads() {
    let log = file("fixtures/synthetic/recordings/SyntheticFrameView6x.csv");
    let session = crate::csv_import::read(fs::File::open(log).unwrap()).unwrap();
    let mut processors = session.runs[0].sensors.clone();
    processors.retain(|track| track.name.starts_with("CPU Logical Core "));
    let mut latest: Vec<_> = processors
        .iter()
        .map(|track| track.samples.last().unwrap().value)
        .collect();
    assert_eq!(latest.len(), 16);
    assert!(latest.iter().all(Option::is_some));

    latest.push(None);
    let values = Values::from_tracks(&session.runs[0].sensors);
    assert_eq!(shown(&values, "cpu-loads", 17), latest);

    processors.remove(4);
    latest[4] = None;
    let values = Values::from_tracks(&processors);
    assert_eq!(shown(&values, "cpu-loads", 17), latest);
    // Their numbers are not those of cores.
    assert_eq!(get(&values, "sensor:CPU%2Fload%2FCore%20%231"), None);
}

#[test]
fn a_core_has_one_key_however_it_is_written() {
    let key = |text: &str| Key::parse(text).expect(text);
    assert_eq!(key("role:cpu-loads|lpe/2"), key("role:cpu-loads|LPE/2"));
    assert_ne!(key("role:cpu-loads|P/2"), key("role:cpu-loads/2"));

    let core = key(
        "sensor:AMD%20Ryzen%20AI%209%20HX%20370%20w%2F%20Radeon%20890M%2Fclock%2FCore%20%235%20D",
    );
    assert_eq!(core, key("sensor:CPU%2fclock%2fCPU%20Core%20%235%20D"));
    assert_eq!(core, key("sensor:CPU/clock/Core #5  D "));
    assert_ne!(core, key("sensor:CPU/clock/Core #5"));
    assert_ne!(core, key("sensor:CPU/temperature/Core #5 D"));
    assert_eq!(core.unit(), "MHz");
}

#[test]
fn other_keys_are_refused() {
    let long = format!("sensor:{}%2Fload%2FCore%20%231", "C".repeat(600));
    for key in [
        "",
        "fps",
        "cpuLoad",
        "role:",
        "role:cpu-loads",
        "role:cpu-loads|P",
        "role:cpu-loads/",
        "role:cpu-loads/0",
        "role:cpu-loads/+1",
        "role:cpu-loads/-1",
        "role:cpu-loads/ 1",
        "role:cpu-loads/1.0",
        "role:cpu-loads/1/2",
        "role:cpu-loads/129",
        "role:cpu-loads/99999999999",
        "role:cpu-loads|/1",
        "role:cpu-loads|X/1",
        "role:cpu-loads|P|E/1",
        "role:gpu-loads/1",
        "Role:cpu-loads/1",
        "avg:10:role:cpu-loads/1",
        "sensor:",
        "sensor:Core%20%231",
        "sensor:CPU%2Fload%2FCPU%20Total",
        "sensor:CPU%2Fload%2FCPU%20Logical%20Core%201",
        "sensor:CPU%2Fload%2FCore%201%20T0%20Usage",
        "sensor:CPU%2Fload%2FCore%20%231%20Distance%20to%20TjMax",
        "sensor:CPU%2Ffactor%2FCore%20%231",
        "sensor:CPU%2Fload%2FCore%20%2",
        "sensor:CPU%2Fload%2FCore%20%23%FF",
        "sensor:CPU%2Fload%2FCore%20%231%",
        // One of two CPUs with the same name.
        "sensor:CPU%2Fload%2FCore%20%231:runtime:%2Fintelcpu%2F1%2Fload%2F2",
        "sensor-id:%2Fintelcpu%2F0%2Fload%2F2",
        "device:Cpu%2FCPU/cpu-loads",
        long.as_str(),
    ] {
        assert_eq!(Key::parse(key), None, "{key}");
    }
}

#[test]
fn neither_keys_nor_values_keep_the_name_of_a_device() {
    let key = Key::parse("sensor:Janes%20PC%2Fload%2FCore%20%231").unwrap();
    let track = track("/cpu-Jane/7/load/1", "Core #1", "Load", "%", Some(5.0));
    let values = Values::from_tracks(slice::from_ref(&track));
    assert_eq!(values.get(key), Some(5.0));
    assert!(!format!("{key:?} {values:?}").contains("Jane"));
}

/// What the overlay relies on, checked by the compiler.
#[test]
fn keys_are_copied_and_values_shared() {
    fn is_key<T: std::fmt::Debug + Copy + Eq + std::hash::Hash>() {}
    fn is_part_of_a_readout<T: std::fmt::Debug + Default + Clone + Send + Sync>() {}
    is_key::<Key>();
    is_part_of_a_readout::<Values>();
}
