//! Time RustCapX's frame statistics and default CPU HUD independently of a game.
//! This never starts a trace or opens a window. One warm-up precedes 20 updates.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use rustcapx::{
    model::Run,
    overlay::{Layout, Readout, host::HostHud},
    storage,
};
use serde_json::{Value, json};
use std::{
    hint::black_box,
    path::PathBuf,
    time::{Duration, Instant},
};

const COUNT: usize = 20;
/// The rows behind percentiles and lows, and the time behind the averages of imported designs.
const PREVIEW: usize = 1500;
const AVERAGE_S: f64 = 20.;

#[derive(Parser)]
#[command(about = "Measure the default HUD in memory on one saved stream")]
struct Options {
    recording: PathBuf,
    /// Stream number, starting at one. Required for multi-stream files.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    run: Option<u32>,
}

fn summary(mut timings: [f64; COUNT]) -> Value {
    timings.sort_by(f64::total_cmp);
    json!({
        "median_us": (timings[COUNT/2 - 1] + timings[COUNT/2]) / 2.,
        "p95_us": timings[(95 * COUNT).div_ceil(100) - 1],
        "max_us": timings[COUNT - 1],
    })
}

fn main() -> Result<()> {
    let options = Options::parse();
    let session = storage::open(&options.recording)?;
    ensure!(
        session.runs.len() == 1 || options.run.is_some(),
        "Choose a stream with --run"
    );
    let number = options.run.unwrap_or(1);
    let source = session
        .runs
        .get((number - 1) as usize)
        .context("Missing stream")?;
    let rows = source.frames.len();
    ensure!(rows > COUNT, "Need at least {} rows", COUNT + 1);

    let mut hud = HostHud::default();
    let layout = Layout::default();
    let mut readout_us = [0.; COUNT];
    let mut paint_us = [0.; COUNT];
    let mut combined_us = [0.; COUNT];
    let mut pixels = 0;
    // Use full windows where possible and always end on the last frame.
    let first = PREVIEW.min(rows - COUNT);
    for step in 0..=COUNT {
        let end = first + (rows - first) * step / COUNT;
        let time = source.frames[end - 1].time_s;
        let averaged = source.frames[..end].partition_point(|f| f.time_s < time - AVERAGE_S);
        let sample = Run {
            frames: source.frames[averaged.min(end.saturating_sub(PREVIEW))..end].to_vec(),
            ..Default::default()
        };
        let start = Instant::now();
        let values = Readout::recent(Some(&sample), &[], time, false);
        let middle = Instant::now();
        let frame = hud.render(&layout, black_box(&values))?;
        black_box(frame.pixels);
        let finish = Instant::now();
        ensure!(frame.width > 0 && frame.height > 0, "Empty HUD");
        if step > 0 {
            pixels = pixels.max(frame.width * frame.height);
            readout_us[step - 1] = (middle - start).as_secs_f64() * 1e6;
            paint_us[step - 1] = (finish - middle).as_secs_f64() * 1e6;
            combined_us[step - 1] = (finish - start).as_secs_f64() * 1e6;
        }
        if step < COUNT {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    let report = json!({
        "scope": "offline default HUD at 1x, no sensors, compositor or game",
        "debug_assertions": cfg!(debug_assertions),
        "run": number,
        "source_frames": rows,
        "samples": COUNT,
        "max_pixels": pixels,
        "readout": summary(readout_us),
        "cpu_paint": summary(paint_us),
        "combined": summary(combined_us),
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[test]
fn p95_uses_the_nearest_rank_and_median_averages_the_middle_pair() {
    let samples = std::array::from_fn(|i| (COUNT - i) as f64);
    assert_eq!(
        summary(samples),
        json!({"median_us":10.5,"p95_us":19.0,"max_us":20.0})
    );
}
