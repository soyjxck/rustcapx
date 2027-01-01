use super::*;
use measurements::Client;
use serde_json::{Value, json};

fn frame(ts: i64) -> Value {
    json!({"vendor":"nvidia","bus":5,"poll_ms":500,"sample":{
        "time_ms":ts,"index":2,"core_mhz":2030,"load_pct":0,"gpu_c":46.75,
        "power_w":97.3,"voltage_mv":1100,"vram_used":1073741824u64,"vram_total":8589934592u64,
        "system":{"sampled_at_ms":9500,"cpu_temp_c":46.0,"cpu_load_pct":5.0,"ram_used_bytes":4_294_967_296u64,"ram_total_bytes":8589934592u64},
        "fan_target_pct":[34,55],"fan_pct":[29,null],"fan_rpm":[850,1770],
        "name":"not an imported label","key":"not an imported identifier"
    }})
}

fn parse(c: &mut Client, v: Value, now: i64, elapsed: f64) -> Result<Batch, Problem> {
    c.decode(2, &serde_json::to_vec(&v).unwrap(), now, elapsed)
}

fn value(tracks: &[SensorTrack], key: &str) -> f64 {
    tracks
        .iter()
        .find(|t| t.key.ends_with(key))
        .unwrap()
        .samples[0]
        .value
        .unwrap()
}

#[test]
fn gpu_fans_ram_and_clock_keep_their_units_and_source() {
    let batch = parse(&mut Client::default(), frame(10000), 10250, 2.).unwrap();
    let (time, tracks) = batch.gpu.unwrap();
    assert_eq!(time, 1.75);
    assert!(
        tracks
            .iter()
            .all(|t| t.key.starts_with("/gpu-rustburner/nvidia-5-2/"))
    );
    assert_eq!(value(&tracks, "/load/0"), 0.);
    assert_eq!(value(&tracks, "/control/0"), 34.);
    assert_eq!(value(&tracks, "/control/1"), 55.);
    assert_eq!(value(&tracks, "/fan/0"), 850.);
    assert_eq!(value(&tracks, "/fan/1"), 1770.);
    assert_eq!(value(&tracks, "/fan/32"), 29.);
    assert_eq!(value(&tracks, "/voltage/0"), 1.1);
    assert_eq!(value(&tracks, "/data/0"), 1.);
    assert_eq!(value(&tracks, "/data/1"), 8.);
    assert_eq!(value(&tracks, "/clock/0"), 2030.);
    assert!(!format!("{tracks:?}").contains("not an imported"));
    let (host_time, host) = batch.host.unwrap();
    assert_eq!(host_time, 1.25);
    assert_eq!(value(&host, "/ram-rustburner/load/0"), 50.);
    assert_eq!(value(&host, "/cpu-rustburner/0/load/0"), 5.);
}

#[test]
fn same_measurement_has_one_timestamp_even_when_the_feed_is_polled_faster() {
    let mut c = Client::default();
    parse(&mut c, frame(10000), 10000, 1.).unwrap();
    let b = parse(&mut c, frame(10000), 10250, 1.25).unwrap();
    assert!(b.gpu.is_none() && b.host.is_none());
    let b = parse(&mut c, frame(10500), 10600, 1.6).unwrap();
    assert!(b.gpu.is_some() && b.host.is_none());
    let b = parse(&mut c, frame(14000), 14000, 5.).unwrap();
    assert!(b.host.unwrap().1.is_empty());
}

#[test]
fn reject_truncated_expired_future_mismatched_or_reassigned_adapters() {
    let mut c = Client::default();
    assert_eq!(c.decode(2, b"{", 10000, 1.).unwrap_err(), Problem::Invalid);
    assert_eq!(
        parse(&mut c, frame(10000), 12501, 1.).unwrap_err(),
        Problem::Stale
    );
    assert_eq!(
        parse(&mut c, frame(10251), 10000, 1.).unwrap_err(),
        Problem::Invalid
    );
    for (key, value) in [
        ("vendor", json!("demo")),
        ("poll_ms", json!(0)),
        ("bus", json!(-2)),
    ] {
        let mut v = frame(10000);
        v[key] = value;
        assert_eq!(parse(&mut c, v, 10000, 1.).unwrap_err(), Problem::Invalid);
    }
    let mut v = frame(10000);
    v["sample"]["index"] = json!(4);
    assert_eq!(parse(&mut c, v, 10000, 1.).unwrap_err(), Problem::Invalid);
    let mut v = frame(10000);
    v["sample"]["fan_rpm"] = json!(vec![0; 33]);
    assert_eq!(parse(&mut c, v, 10000, 1.).unwrap_err(), Problem::Invalid);
    parse(&mut c, frame(10000), 10000, 1.).unwrap();
    let mut v = frame(10500);
    v["bus"] = json!(7);
    assert_eq!(parse(&mut c, v, 10500, 1.5).unwrap_err(), Problem::Changed);
}

#[test]
fn drop_missing_metrics_and_impossible_values_without_losing_the_capture() {
    let mut c = Client::default();
    let mut log = Log::default();
    log.update(parse(&mut c, frame(10000), 10000, 1.), 1.);
    let mut v = frame(10500);
    let s = &mut v["sample"];
    s["vram_total"] = json!(1);
    s["gpu_c"] = json!(600.);
    s["load_pct"] = json!(105);
    s["fan_rpm"] = json!([]);
    log.update(parse(&mut c, v, 10500, 1.5), 1.5);
    log.update(Err(Problem::Absent), 1.75);
    log.update(Err(Problem::Absent), 1.8);
    log.update(parse(&mut c, frame(11000), 11000, 2.), 2.);
    let (tracks, warnings) = log.finish();
    assert_eq!(warnings.len(), 1);
    for key in ["temperature/0", "data/0", "load/0", "fan/1"] {
        let track = tracks
            .iter()
            .find(|t| t.key.starts_with("/gpu-") && t.key.ends_with(key))
            .unwrap();
        let values = &track.samples;
        assert_eq!(values.len(), 4);
        assert!(
            values[0].value.is_some()
                && values[1].value.is_none()
                && values[2].value.is_none()
                && values[3].value.is_some()
        );
    }
}

#[test]
fn pre_start_readings_and_monitor_only_are_never_saved() {
    for monitor_only in [false, true] {
        let mut log = Log {
            monitor_only,
            ..Default::default()
        };
        let mut c = Client::default();
        log.update(parse(&mut c, frame(10000), 10200, 0.1), 0.1);
        #[cfg(feature = "desktop")]
        assert!(!log.latest().is_empty());
        log.update(parse(&mut c, frame(10500), 10600, 0.5), 0.5);
        let (tracks, _) = log.finish();
        assert_eq!(tracks.is_empty(), monitor_only);
        assert!(
            tracks
                .iter()
                .all(|t| t.samples.len() == 1 && t.samples[0].time_s == 0.4)
        );
    }
}

#[test]
fn shutdown_wakes_a_long_poll_and_refuses_unknown_gpu_numbers() {
    assert!(Recorder::start(Instant::now(), Duration::from_secs(1), true, 32).is_err());
    let (tx, rx) = mpsc::channel();
    let recorder = Recorder::run(
        Instant::now(),
        Duration::from_secs(5),
        false,
        2,
        move |_| {
            tx.send(()).unwrap();
            Err(Problem::Denied)
        },
    )
    .unwrap();
    rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let before = Instant::now();
    let (tracks, notes) = recorder.finish();
    assert!(tracks.is_empty() && !notes.is_empty() && before.elapsed() < Duration::from_secs(2));
}

#[test]
fn bounded_history_discards_the_oldest_sample() {
    let mut series = Series::default();
    for i in 0..5 {
        assert_eq!(
            series.push(
                Sample {
                    time_s: i as f64,
                    value: Some(i as f64)
                },
                3
            ),
            i >= 3
        );
    }
    assert_eq!(series.samples.len(), 3);
    assert_eq!(series.samples.front().unwrap().time_s, 2.);
}

#[cfg(all(windows, feature = "desktop"))]
#[test]
fn a_cooperating_fullscreen_host_gets_only_fresh_hardware_fields() {
    assert!(HudFeed::new(32).is_err());
    let mut feed = HudFeed::new(2).unwrap();
    let packet = |ts| Ok(serde_json::to_vec(&frame(ts)).unwrap());
    let first = feed.consume(packet(10000), 10200, 0.1).unwrap();
    assert_eq!(first.gpu_fan_rpm, Some(850.));
    assert_eq!(first.gpu_fan_pct, Some(34.));
    assert_eq!(first.gpu_pct, Some(0.));
    assert_eq!(first.cpu_c, Some(46.));
    assert_eq!(first.ram_gb, Some(4.));
    assert!(first.fps.is_none() && first.intervals_ms.is_empty());
    assert_eq!(feed.consume(packet(10000), 10250, 0.15).unwrap(), first);
    assert!(feed.consume(Err(Problem::Absent), 10400, 0.3).is_err());
    assert!(feed.consume(packet(10000), 10450, 0.35).is_err());
    let recovered = feed.consume(packet(10600), 10650, 0.55).unwrap();
    assert_eq!(recovered.gpu_fan_rpm, Some(850.));
    assert_eq!(recovered.cpu_c, None);
    assert!(feed.consume(packet(10600), 15000, 4.9).is_err());
    let mut other = frame(15100);
    other["bus"] = json!(3);
    let message = feed
        .consume(Ok(serde_json::to_vec(&other).unwrap()), 15100, 5.)
        .unwrap_err()
        .to_string();
    assert!(message.contains("select the GPU again"));
    assert!(feed.log.series.values().all(|s| s.samples.is_empty()));
}
