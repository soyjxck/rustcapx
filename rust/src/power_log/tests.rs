//! Every log here was made up for its test. None is a vendor's export.

use super::*;
use crate::model::Frame;

const WIDE: &str = "\
time_s,GPU Power [W],CPU Power [W],System Power [W]
0.0,312.5,88.0,497.0
0.1,,88.5,499.5
0.25,320.0,NA,505.0
";

/// One sensor after the other, so the time goes back between them.
const LONG: &str = "\
time_ms,key,name,unit,value
0,GPU_P,GPU Power,W,312.5
100,GPU_P,GPU Power,W,
20,EPS1_V,EPS 1,mV,11980
100,EPS1_V,EPS 1,mV,11975
";

fn log(text: &str) -> Vec<SensorTrack> {
    read(text.as_bytes()).unwrap()
}

fn run(times: &[f64]) -> Run {
    Run {
        frames: times
            .iter()
            .map(|&time_s| Frame {
                time_s,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn labels(track: &SensorTrack) -> [&str; 4] {
    [&track.key, &track.name, &track.kind, &track.unit]
}

fn samples(track: &SensorTrack) -> Vec<(f64, Option<f64>)> {
    track
        .samples
        .iter()
        .map(|sample| (sample.time_s, sample.value))
        .collect()
}

#[test]
fn the_wide_form_keeps_its_labels_and_gaps() {
    let tracks = log(WIDE);
    assert_eq!(tracks.len(), 3);
    assert_eq!(
        labels(&tracks[0]),
        ["GPU Power [W]", "GPU Power", "Power", "W"]
    );
    assert_eq!(
        labels(&tracks[2]),
        ["System Power [W]", "System Power", "Power", "W"]
    );
    assert_eq!(
        samples(&tracks[0]),
        [(0.0, Some(312.5)), (0.1, None), (0.25, Some(320.0))]
    );
    assert_eq!(
        samples(&tracks[1]),
        [(0.0, Some(88.0)), (0.1, Some(88.5)), (0.25, None)]
    );
}

#[test]
fn the_long_form_gives_every_sensor_its_own_times() {
    let tracks = log(LONG);
    assert_eq!(tracks.len(), 2);
    assert_eq!(labels(&tracks[0]), ["GPU_P", "GPU Power", "Power", "W"]);
    assert_eq!(samples(&tracks[0]), [(0.0, Some(312.5)), (0.1, None)]);
    assert_eq!(labels(&tracks[1]), ["EPS1_V", "EPS 1", "Voltage", "V"]);
    assert_eq!(
        samples(&tracks[1]),
        [(0.02, Some(11.98)), (0.1, Some(11.975))]
    );
}

#[test]
fn a_kind_always_comes_in_its_native_unit() {
    let tracks =
        log("time_s,A [mW],B [kW],C [mA],D [C],E [rpm],F [%]\n0,1500,0.5,250,61.5,900,40\n");
    let readings: Vec<_> = tracks
        .iter()
        .map(|t| (t.kind.as_str(), t.unit.as_str(), t.samples[0].value))
        .collect();
    assert_eq!(
        readings,
        [
            ("Power", "W", Some(1.5)),
            ("Power", "W", Some(500.0)),
            ("Current", "A", Some(0.25)),
            ("Temperature", "°C", Some(61.5)),
            ("Fan", "RPM", Some(900.0)),
            ("", "%", Some(40.0)),
        ]
    );
}

#[test]
fn an_unavailable_reading_is_a_gap_but_zero_is_a_value() {
    let tracks = log("time_s,Fan [RPM]\n0,0\n1,null\n2,n/a\n3,NaN\n4,-\n5,\n\
         6,-1.7976931348623157E+308\n7,1200\n");
    let values: Vec<_> = tracks[0]
        .samples
        .iter()
        .map(|sample| sample.value)
        .collect();
    assert_eq!(
        values,
        [Some(0.0), None, None, None, None, None, None, Some(1200.0)]
    );
}

#[test]
fn spreadsheet_quirks_and_repeated_times_are_read() {
    let tracks = log("\u{feff}\"GPU Power [W]\", Time_S\r\n300, 0\r\n\r\n,\r\n310,0\r\n");
    assert_eq!(
        samples(&tracks[0]),
        [(0.0, Some(300.0)), (0.0, Some(310.0))]
    );
}

#[test]
fn an_unclear_log_is_rejected_with_the_reason() {
    for (text, reason) in [
        ("", "time_s or time_ms"),
        ("time_s;GPU Power [W]\n0;300\n", "commas"),
        ("time_s,time_ms,GPU Power [W]\n0,0,300\n", "one time column"),
        (
            "time_s,GPU Power\n0,300\n",
            "Column 2 'GPU Power' needs a unit",
        ),
        (
            "time_s,GPU Power [W],GPU Power [W]\n0,300,20\n",
            "two columns named 'GPU Power [W]'",
        ),
        (
            "time_s,key,name,value\n0,GPU_P,GPU Power,300\n",
            "unit and value columns",
        ),
        (
            "time_s,key,name,unit,value,device\n0,P,GPU Power,W,300,1\n",
            "no others",
        ),
        ("time_s,GPU Power [W]\n", "no readings"),
        ("time_s,GPU Power [W]\n0,NA\n", "no readings"),
        (
            "time_s,GPU Power [W]\n0,300\n1,300 W\n",
            "Row 3: GPU Power [W]: '300 W'",
        ),
        (
            "time_s,GPU Power [W]\n12:30:00,300\n",
            "Row 2: the time '12:30:00'",
        ),
        ("time_s,GPU Power [W]\n,300\n", "Row 2: the time ''"),
        (
            "time_s,GPU Power [W]\n1,300\n0,300\n",
            "Row 3: The time goes back from 1 to 0 s",
        ),
        ("time_s,GPU Power [W]\n0\n", "1 fields"),
        (
            "time_s,key,name,unit,value\n0,P,GPU Power,,300\n",
            "Row 2: A reading needs its key",
        ),
        (
            "time_s,key,name,unit,value\n0,P,GPU Power,W,300\n0,P,CPU Power,W,90\n",
            "Row 3: The key 'P' stands for 'GPU Power [W]'",
        ),
    ] {
        let error = format!("{:#}", read(text.as_bytes()).unwrap_err());
        assert!(error.contains(reason), "{text:?} gave: {error}");
    }
    assert!(read(b"time_s,GPU Temp [\xb0C]\n0,60\n".as_slice()).is_err());
}

#[test]
fn readings_keep_their_spacing_from_the_first_frame_to_the_last() {
    let tracks =
        log("time_s,GPU Power [W]\n100,50\n105,300\n105.25,310\n106,\n107.5,320\n109,60\n");
    // The log showed 105 s when the capture began.
    let mut run = run(&[10.0, 11.0, 12.5]);
    assert_eq!(attach(&mut run, &tracks, -105.0).unwrap(), 1);
    assert_eq!(
        samples(&run.sensors[0]),
        [
            (10.0, Some(300.0)),
            (10.25, Some(310.0)),
            (11.0, None),
            (12.5, Some(320.0))
        ]
    );
}

#[test]
fn attaching_changes_nothing_the_run_holds() {
    let mut run = run(&[0.0, 0.5, 1.0]);
    run.extras.insert("Hash".into(), "abc".into());
    run.sensors.push(SensorTrack {
        key: "/gpu-nvidia/0/power/0".into(),
        name: "GPU Power".into(),
        kind: "Power".into(),
        unit: "W".into(),
        samples: vec![Sample {
            time_s: 0.0,
            value: Some(290.0),
        }],
    });
    let before = run.clone();

    assert_eq!(attach(&mut run, &log(WIDE), 0.0).unwrap(), 3);
    assert_eq!(
        labels(&run.sensors[1]),
        ["GPU Power [W]", "GPU Power (external)", "Power", "W"]
    );
    assert_eq!(
        labels(&run.sensors[2]),
        ["CPU Power [W]", "CPU Power", "Power", "W"]
    );
    run.sensors.truncate(1);
    assert_eq!(run, before);
}

#[test]
fn a_log_is_attached_once_per_offset_and_never_replaces_a_track() {
    let tracks = log(WIDE);
    let mut run = run(&[0.0, 1.0]);
    assert_eq!(attach(&mut run, &tracks, 0.0).unwrap(), 3);
    let first = run.clone();
    let error = attach(&mut run, &tracks, 0.0).unwrap_err().to_string();
    assert!(error.contains("already holds"), "{error}");
    assert_eq!(run, first);

    assert_eq!(attach(&mut run, &tracks, 0.5).unwrap(), 3);
    assert!(attach(&mut run, &tracks, 0.5).is_err());
    assert_eq!(attach(&mut run, &tracks, 0.25).unwrap(), 3);
    assert_eq!(run.sensors[..3], first.sensors[..]);
    assert_eq!(
        labels(&run.sensors[3])[..2],
        ["GPU Power [W] (external)", "GPU Power (external)"]
    );
    assert_eq!(
        labels(&run.sensors[6])[..2],
        ["GPU Power [W] (external 2)", "GPU Power (external 2)"]
    );
}

#[test]
fn one_name_may_stand_for_several_quantities() {
    let mut run = run(&[0.0, 1.0]);
    let tracks = log("time_s,EPS 1 [V],EPS 1 [A]\n0,12.0,8.0\n");
    assert_eq!(attach(&mut run, &tracks, 0.0).unwrap(), 2);
    assert_eq!(run.sensors[1].name, "EPS 1");
}

#[test]
fn a_log_beside_the_run_is_rejected_with_an_offset_that_fits() {
    let tracks = log("time_s,GPU Power [W]\n120,300\n180,310\n");
    let mut run = run(&[0.0, 60.0]);
    let before = run.clone();
    let error = attach(&mut run, &tracks, 0.0).unwrap_err().to_string();
    assert!(
        error.contains("from 120.000 to 180.000 s. An offset of -120.000 s"),
        "{error}"
    );
    assert!(attach(&mut run, &tracks, f64::NAN).is_err());
    assert_eq!(run, before);

    assert_eq!(attach(&mut run, &tracks, -120.0).unwrap(), 1);
    assert!(attach(&mut Run::default(), &tracks, 0.0).is_err());
}

#[test]
fn parts_of_the_run_without_readings_are_named() {
    let text = "time_s,GPU Power [W],System Power [W]\n0,300,\n1,310,\n2,305,\n3,,\n6,,\n7,,480\n";
    let tracks = log(text);
    let mut run = run(&[0.0, 6.0]);
    assert_eq!(
        warnings(&run, &tracks, 0.0),
        [
            "GPU Power [W] has no reading from 2.0 to 6.0 s of the run",
            "System Power [W] has no reading within the run and is left out",
        ]
    );
    assert_eq!(attach(&mut run, &tracks, 0.0).unwrap(), 1);

    // Readings every 2 s cover a run of 6 s, a single one does not.
    assert!(warnings(&run, &log("time_s,T [C]\n1,60\n3,61\n5,62\n"), 0.0).is_empty());
    assert_eq!(warnings(&run, &log("time_s,T [C]\n1,60\n"), 0.0).len(), 1);
}
