//! The HUDs behind the handles of `rustcapx_host_hud`.

use crate::HANDLES;
use crate::abi::{self, Image, Reading};
use crate::status::{Failure, Outcome, Status};
use rustcapx::model::{Frame, Run};
use rustcapx::overlay::host::{HostHud, HudFrame};
use rustcapx::overlay::profile::{self, Design, Profile};
use rustcapx::overlay::{Layout, Readout};
use rustcapx::rustburner::HudFeed;
use std::time::{Duration, Instant};

/// `RUSTCAPX_HOST_MAX_IMAGE_SIDE` and `RUSTCAPX_HOST_MAX_IMAGE_PIXELS`, the limits of [`HostHud`].
pub(crate) const MAX_IMAGE_SIDE: u32 = 8192;
pub(crate) const MAX_IMAGE_PIXELS: u32 = 3840 * 2160;

/// `RUSTCAPX_HOST_READOUT_RECORDING`.
pub(crate) const RECORDING: u32 = 1;

/// Anything beyond, either way, is no measurement of a PC. Its digits would only blow up the HUD.
const LARGEST_READING: f64 = 1e6;

type Field = fn(&mut Readout) -> &mut Option<f64>;

/// The names of the readings after `RUSTCAPX_HOST_READING_`, in the order of their ids from 1 on.
pub(crate) static READINGS: [(&str, Field); 20] = [
    ("FPS", |readout| &mut readout.fps),
    ("P1_FPS", |readout| &mut readout.p1),
    ("LOW1_FPS", |readout| &mut readout.low1_fps),
    ("LOW01_FPS", |readout| &mut readout.low01_fps),
    ("STUTTER_PERCENT", |readout| &mut readout.stutter_pct),
    ("CPU_BUSY_MS", |readout| &mut readout.cpu_busy_ms),
    ("GPU_BUSY_MS", |readout| &mut readout.gpu_busy_ms),
    ("LATENCY_MS", |readout| &mut readout.latency_ms),
    ("ANIMATION_ERROR_MS", |readout| &mut readout.animation_ms),
    ("GPU_LOAD_PERCENT", |readout| &mut readout.gpu_pct),
    ("GPU_CELSIUS", |readout| &mut readout.gpu_c),
    ("GPU_WATTS", |readout| &mut readout.gpu_w),
    ("GPU_MHZ", |readout| &mut readout.gpu_mhz),
    ("GPU_MEMORY_MHZ", |readout| &mut readout.gpu_memory_mhz),
    ("GPU_MEMORY_GB", |readout| &mut readout.vram_gb),
    ("CPU_LOAD_PERCENT", |readout| &mut readout.cpu_pct),
    ("CPU_CELSIUS", |readout| &mut readout.cpu_c),
    ("CPU_WATTS", |readout| &mut readout.cpu_w),
    ("CPU_MHZ", |readout| &mut readout.cpu_mhz),
    ("MEMORY_GB", |readout| &mut readout.ram_gb),
];

/// What a handle leads to.
#[derive(Default)]
struct Hud {
    renderer: HostHud,
    layout: Layout,
    rustburner: Option<RustBurner>,
}

/// Each HUD polls on its own render calls. A failed poll replaces the entire previous sample.
struct RustBurner {
    gpu_index: i32,
    sample: Box<dyn FnMut() -> Result<Readout, String> + Send>,
    polled: Option<Instant>,
    latest: Result<Readout, String>,
}

impl RustBurner {
    fn new(
        gpu_index: i32,
        sample: impl FnMut() -> Result<Readout, String> + Send + 'static,
    ) -> Self {
        Self {
            gpu_index,
            sample: Box::new(sample),
            polled: None,
            latest: Err("Render the HUD to get the first RustBurner sample".into()),
        }
    }

    fn apply(&mut self, now: Instant, host: &mut Readout) {
        const INTERVAL: Duration = Duration::from_millis(250);
        if self
            .polled
            .is_none_or(|last| now.duration_since(last) >= INTERVAL)
        {
            self.latest = (self.sample)();
            self.polled = Some(now);
        }

        // Replace even absent readings. A program's sensors can refer to a different adapter.
        // Busy times, frame statistics, the graph and the recording timer stay with the host.
        let sensors = match &self.latest {
            Ok(readout) => readout,
            Err(_) => &Readout::default(),
        };
        host.cores.clone_from(&sensors.cores);
        host.gpu_pct = sensors.gpu_pct;
        host.gpu_c = sensors.gpu_c;
        host.gpu_w = sensors.gpu_w;
        host.gpu_mhz = sensors.gpu_mhz;
        host.gpu_memory_mhz = sensors.gpu_memory_mhz;
        host.gpu_hotspot_c = sensors.gpu_hotspot_c;
        host.gpu_fan_rpm = sensors.gpu_fan_rpm;
        host.gpu_fan_pct = sensors.gpu_fan_pct;
        host.vram_c = sensors.vram_c;
        host.vram_gb = sensors.vram_gb;
        host.vram_total_gb = sensors.vram_total_gb;
        host.vram_pct = sensors.vram_pct;
        host.cpu_pct = sensors.cpu_pct;
        host.cpu_c = sensors.cpu_c;
        host.cpu_w = sensors.cpu_w;
        host.cpu_mhz = sensors.cpu_mhz;
        host.ram_gb = sensors.ram_gb;
        host.ram_total_gb = sensors.ram_total_gb;
        host.ram_pct = sensors.ram_pct;
    }
}

pub(crate) fn create() -> Outcome<usize> {
    HANDLES.insert(Hud::default())
}

/// `None` brings back the standard layout.
pub(crate) fn set_layout(handle: usize, json: Option<&[u8]>) -> Outcome {
    let layout = match json {
        Some(json) => read_layout(json)?,
        None => Layout::default(),
    };
    HANDLES.with(handle, |hud: &mut Hud| {
        hud.layout = layout;
        Ok(())
    })
}

pub(crate) fn set_rustburner(handle: usize, gpu_index: i32) -> Outcome {
    HANDLES.with(handle, |hud: &mut Hud| {
        if gpu_index == -1 {
            hud.rustburner = None;
        } else if !(0..=31).contains(&gpu_index) {
            return Err(Failure::invalid_argument(
                "Choose a RustBurner GPU index from 0 to 31 or -1 to disable it",
            ));
        } else if hud
            .rustburner
            .as_ref()
            .is_none_or(|s| s.gpu_index != gpu_index)
        {
            let mut feed = HudFeed::new(gpu_index as u32)
                .map_err(|error| Failure::new(Status::Unsupported, error))?;
            hud.rustburner = Some(RustBurner::new(gpu_index, move || {
                feed.sample().map_err(|error| error.to_string())
            }));
        }
        Ok(())
    })
}

pub(crate) fn rustburner_status(handle: usize) -> Outcome {
    HANDLES.with(handle, |hud: &mut Hud| {
        let Some(source) = &hud.rustburner else {
            return Err(Failure::new(
                Status::Failed,
                "RustBurner is disabled for this HUD",
            ));
        };
        source
            .latest
            .as_ref()
            .map(|_| ())
            .map_err(|reason| Failure::new(Status::Failed, reason))
    })
}

/// The picture stays in the memory of the HUD, which the next call may change or free.
pub(crate) fn render(
    handle: usize,
    readout: &abi::Readout,
    intervals_ms: &[f64],
    readings: &[Reading],
) -> Outcome<Image> {
    let mut readout = collect(readout, intervals_ms, readings)?;
    HANDLES.with(handle, |hud: &mut Hud| {
        if let Some(source) = &mut hud.rustburner {
            source.apply(Instant::now(), &mut readout);
        }
        let frame = hud
            .renderer
            .render(&hud.layout, &readout)
            .map_err(|error| Failure::new(Status::Failed, error))?;
        Ok(image(frame))
    })
}

pub(crate) fn destroy(handle: usize) -> Outcome {
    HANDLES.remove::<Hud>(handle)
}

fn read_layout(json: &[u8]) -> Outcome<Layout> {
    // For a text in C, `sizeof` counts the zero behind it and `strlen` does not.
    let json = json.strip_suffix(b"\0").unwrap_or(json);
    let design = profile::decode(json).map_err(Failure::invalid_argument)?;
    let Design::Editable(Profile {
        layout,
        visible,
        // Rows of CapFrameX also become a layout, but with omissions nobody would hear of here.
        omitted: None,
    }) = design
    else {
        return Err(Failure::new(
            Status::Unsupported,
            "This is a tile design or a list of overlay entries. The HUD texture takes a layout \
             that the overlay page of RustCapX exported",
        ));
    };
    if visible == 0 {
        return Err(Failure::invalid_argument("The layout shows nothing"));
    }
    Ok(layout)
}

/// Turns what a program passed into what the HUD shows.
fn collect(passed: &abi::Readout, intervals_ms: &[f64], readings: &[Reading]) -> Outcome<Readout> {
    if passed.flags & !RECORDING != 0 {
        let reason = format!("readout->flags has unknown bits: {:#x}", passed.flags);
        return Err(Failure::invalid_argument(reason));
    }
    let frames = intervals_ms.iter().map(|&ms| Frame {
        present_ms: Some(ms),
        ..Frame::default()
    });
    let run = Run {
        frames: frames.collect(),
        ..Run::default()
    };
    // The app gets the rates of its own HUD in the same way: the frame rate from the last second,
    // the others from all of the frames.
    let recording = passed.flags & RECORDING != 0;
    let mut readout = Readout::recent(Some(&run), &[], passed.elapsed_s, recording);
    for (index, reading) in readings.iter().enumerate() {
        let known = (reading.id as usize)
            .checked_sub(1)
            .and_then(|position| READINGS.get(position));
        let Some((_, field)) = known.filter(|_| reading.reserved == 0) else {
            return Err(Failure::invalid_argument(format!(
                "readout->readings[{index}] has the id {} and a reserved of {}. Choose an id from \
                 1 to {} and leave reserved at 0",
                reading.id,
                reading.reserved,
                READINGS.len()
            )));
        };
        let is_plausible = reading.value.abs() <= LARGEST_READING;
        *field(&mut readout) = is_plausible.then_some(reading.value);
    }
    Ok(readout)
}

/// Describes a picture to the program, which then reads as many bytes as this says. If anything
/// about it is wrong, a panic is better than one byte too many.
fn image(frame: HudFrame<'_>) -> Image {
    let HudFrame {
        width,
        height,
        pixels,
    } = frame;
    assert!(
        width.max(height) <= MAX_IMAGE_SIDE && width * height <= MAX_IMAGE_PIXELS,
        "{width} x {height} pixels are more than the header allows"
    );
    let row_pitch = 4 * width;
    let size = row_pitch as usize * height as usize;
    assert!(
        size > 0 && pixels.len() == size,
        "{} bytes for {width} x {height} pixels",
        pixels.len()
    );
    Image {
        width,
        height,
        row_pitch,
        pixels: pixels.as_ptr(),
        size,
        ..Image::EMPTY
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MAX_INTERVALS;

    const PASSED: abi::Readout = abi::Readout::EMPTY;

    fn reading(id: u32, value: f64) -> Reading {
        Reading {
            id,
            reserved: 0,
            value,
        }
    }

    /// The text of an exported layout.
    fn exported(layout: &str) -> String {
        format!(r#"{{"format": "rustcapx-layout", "version": 1, "layout": {layout}}}"#)
    }

    #[test]
    fn rates_come_from_the_frames_unless_the_program_has_its_own() {
        let intervals = [10.0; 100];
        let readout = collect(&PASSED, &intervals, &[]).unwrap();
        assert_eq!(readout.intervals_ms, intervals);
        assert_eq!((readout.fps, readout.p1), (Some(100.0), Some(100.0)));
        assert_eq!((readout.low1_fps, readout.low01_fps), (Some(100.0), None));
        assert_eq!((readout.gpu_busy_ms, readout.gpu_c), (None, None));

        let own = [reading(1, 90.0), reading(7, 6.5), reading(1, 91.0)];
        let readout = collect(&PASSED, &intervals, &own).unwrap();
        assert_eq!((readout.fps, readout.p1), (Some(91.0), Some(100.0)));
        assert_eq!(readout.gpu_busy_ms, Some(6.5));
    }

    #[test]
    fn the_frame_rate_covers_a_second_and_the_other_rates_all_frames() {
        // As many frames as a call takes, with a hitch in the first one and 200 FPS at the end.
        let mut intervals = [10.0; MAX_INTERVALS];
        intervals[0] = 100.0;
        intervals[MAX_INTERVALS - 200..].fill(5.0);
        let readout = collect(&PASSED, &intervals, &[]).unwrap();
        assert_eq!((readout.fps, readout.p1), (Some(200.0), Some(100.0)));
        assert_eq!(readout.low01_fps, Some(10.0));

        // Rates that need more frames are missing.
        let readout = collect(&PASSED, &intervals[..99], &[]).unwrap();
        assert!(readout.fps.is_some() && readout.stutter_pct.is_some());
        assert_eq!((readout.p1, readout.low1_fps), (None, None));
    }

    #[test]
    fn a_number_that_is_no_measurement_is_missing() {
        let intervals = [10.0, f64::NAN, 0.0, -4.0, f64::INFINITY, 20.0];
        for value in [f64::NAN, f64::INFINITY, -2e6, 1e300] {
            let readout = collect(&PASSED, &intervals, &[reading(1, value)]).unwrap();
            assert_eq!(readout.fps, None, "{value}");
            assert_eq!(readout.intervals_ms, [10.0, 20.0]);
        }
        let readout = collect(&PASSED, &[], &[reading(9, -1.5)]).unwrap();
        assert_eq!((readout.fps, readout.animation_ms), (None, Some(-1.5)));
    }

    #[test]
    fn every_id_leads_to_a_reading_of_its_own() {
        let count = READINGS.len() as u32;
        let all: Vec<Reading> = (1..=count).map(|id| reading(id, f64::from(id))).collect();
        let mut readout = collect(&PASSED, &[], &all).unwrap();
        for ((name, field), id) in READINGS.iter().zip(1_u32..) {
            assert_eq!(*field(&mut readout), Some(f64::from(id)), "{name}");
        }
    }

    #[test]
    fn rustburner_replaces_only_hardware_and_caches_gaps_as_well_as_samples() {
        let passed = abi::Readout {
            flags: RECORDING,
            elapsed_s: 12.0,
            ..PASSED
        };
        let own: Vec<_> = (1..=20).map(|id| reading(id, f64::from(id))).collect();
        let host = collect(&passed, &[8.0; 120], &own).unwrap();
        let timing = collect(&passed, &[8.0; 120], &own[..9]).unwrap();
        let expected = Readout {
            gpu_pct: Some(87.0),
            gpu_c: Some(62.0),
            gpu_w: Some(94.0),
            gpu_mhz: Some(2200.0),
            gpu_memory_mhz: Some(1200.0),
            gpu_hotspot_c: Some(76.0),
            gpu_fan_rpm: Some(1100.0),
            gpu_fan_pct: Some(50.0),
            vram_c: Some(68.0),
            vram_gb: Some(6.0),
            vram_total_gb: Some(12.0),
            vram_pct: Some(50.0),
            cpu_pct: Some(31.0),
            cpu_c: Some(51.0),
            cpu_w: Some(41.0),
            cpu_mhz: Some(3800.0),
            ram_gb: Some(8.25),
            ram_total_gb: Some(32.0),
            ram_pct: Some(25.78),
            ..timing.clone()
        };
        // Even conflicting timing readings from the source must leave the host's timing intact.
        let sensors = Readout {
            fps: Some(600.0),
            gpu_busy_ms: Some(0.5),
            intervals_ms: Vec::new(),
            recording: false,
            elapsed_s: 0.0,
            ..expected.clone()
        };
        let recovered = Readout {
            gpu_c: Some(55.0),
            ..Readout::default()
        };
        let mut polls = [
            Ok(sensors.clone()),
            Err("feed ended".into()),
            Ok(sensors.clone()),
            Err("stale sample".into()),
            Ok(sensors),
            Err("adapter changed".into()),
            Ok(recovered),
        ]
        .into_iter();
        let mut source = RustBurner::new(3, move || polls.next().expect("unexpected extra poll"));
        let start = Instant::now();
        let mut at = |ms| {
            let mut out = host.clone();
            source.apply(start + Duration::from_millis(ms), &mut out);
            out
        };
        for ms in [0, 500, 1000] {
            assert_eq!(at(ms), expected);
            assert_eq!(at(ms + 249), expected);
            assert_eq!(at(ms + 250), timing);
            assert_eq!(at(ms + 499), timing);
        }
        assert_eq!(
            at(1500),
            Readout {
                gpu_c: Some(55.0),
                ..timing
            }
        );
    }

    #[test]
    fn a_missing_feed_still_renders_and_its_status_is_per_hud() {
        let mut first = Some(Readout {
            gpu_c: Some(64.0),
            ..Default::default()
        });
        let source = RustBurner::new(0, move || {
            first.take().ok_or_else(|| "synthetic outage".into())
        });
        let handle = HANDLES
            .insert(Hud {
                rustburner: Some(source),
                ..Hud::default()
            })
            .unwrap();
        let other = create().unwrap();
        let layout = exported(
            r#"{"items":[{"metric":"fps","show":true},{"metric":"gpu_temp","show":true}]}"#,
        );
        for id in [handle, other] {
            set_layout(id, Some(layout.as_bytes())).unwrap();
        }
        let picture = |id, celsius| {
            let frame = render(id, &PASSED, &[10.0; 100], &[reading(11, celsius)]).unwrap();
            // SAFETY: the test owns these handles and copies each image before the next call.
            unsafe { std::slice::from_raw_parts(frame.pixels, frame.size).to_vec() }
        };
        let reason = |id| rustburner_status(id).unwrap_err().reason;
        assert!(reason(handle).contains("first"));
        let active = picture(handle, 38.0);
        assert!(active == picture(other, 64.0));
        rustburner_status(handle).unwrap();
        // Force the second poll without sleeping.
        HANDLES
            .with(handle, |hud: &mut Hud| {
                hud.rustburner.as_mut().unwrap().polled = None;
                Ok(())
            })
            .unwrap();
        let missing = picture(handle, 38.0);
        assert!(missing != active && missing == picture(other, f64::NAN));
        assert_eq!(reason(handle), "synthetic outage");
        assert!(reason(other).contains("disabled"));
        set_rustburner(handle, 0).unwrap();
        assert_eq!(reason(handle), "synthetic outage");
        assert_eq!(
            set_rustburner(handle, 32).unwrap_err().status,
            Status::InvalidArgument
        );
        assert_eq!(reason(handle), "synthetic outage");
        #[cfg(windows)]
        {
            set_rustburner(handle, 1).unwrap();
            assert!(reason(handle).contains("first"));
        }
        set_rustburner(handle, -1).unwrap();
        assert!(reason(handle).contains("disabled"));
        assert!(picture(handle, 38.0) == picture(other, 38.0));
        destroy(handle).unwrap();
        destroy(other).unwrap();
    }

    #[test]
    fn unknown_ids_and_flags_are_refused() {
        let mut readings = [0, 21, u32::MAX, 1].map(|id| reading(id, 60.0));
        readings[3].reserved = 1;
        for wrong in readings {
            let failure = collect(&PASSED, &[], &[wrong]).unwrap_err();
            assert_eq!(failure.status, Status::InvalidArgument, "{wrong:?}");
        }
        for (flags, recording) in [(0, Some(false)), (RECORDING, Some(true)), (2, None)] {
            let passed = abi::Readout { flags, ..PASSED };
            let readout = collect(&passed, &[], &[]).ok();
            assert_eq!(readout.map(|readout| readout.recording), recording);
        }
    }

    #[test]
    fn only_a_layout_that_shows_something_is_taken() {
        let read = |layout: &str| read_layout(exported(layout).as_bytes());
        assert_eq!(read("{}").unwrap(), Layout::default());
        let status = |outcome: Outcome<Layout>| outcome.unwrap_err().status;
        assert_eq!(status(read(r#"{"items": []}"#)), Status::InvalidArgument);
        assert_eq!(status(read_layout(b"")), Status::InvalidArgument);
        assert_eq!(status(read_layout(b"{")), Status::InvalidArgument);

        // Both are designs that the app can import, but no layouts.
        let tiles = include_bytes!("../../../fixtures/synthetic/layouts/strip.json");
        let rows = br#"{"OverlayEntries": [{"Identifier": "Framerate", "ShowOnOverlay": true}]}"#;
        assert_eq!(status(read_layout(tiles)), Status::Unsupported);
        assert_eq!(status(read_layout(rows)), Status::Unsupported);
    }

    #[test]
    fn a_layout_may_end_with_one_zero() {
        let read = |end: &str| read_layout((exported(r#"{"scale": 2}"#) + end).as_bytes());
        let layout = read("").unwrap();
        assert_ne!(layout, Layout::default());
        assert_eq!(read("\0").unwrap(), layout);
        for refused in [read("\0\0"), read("\0 "), read_layout(b"\0")] {
            assert_eq!(refused.unwrap_err().status, Status::InvalidArgument);
        }
    }
}
