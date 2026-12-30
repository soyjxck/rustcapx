//! The HUDs behind the handles of `rustcap_host_hud`.

use crate::HANDLES;
use crate::abi::{self, Image, Reading};
use crate::status::{Failure, Outcome, Status};
use rustcap::model::{Frame, Run};
use rustcap::overlay::host::{HostHud, HudFrame};
use rustcap::overlay::profile::{self, Design, Profile};
use rustcap::overlay::{Layout, Readout};

/// `RUSTCAP_HOST_MAX_IMAGE_SIDE` and `RUSTCAP_HOST_MAX_IMAGE_PIXELS`, the limits of [`HostHud`].
pub(crate) const MAX_IMAGE_SIDE: u32 = 8192;
pub(crate) const MAX_IMAGE_PIXELS: u32 = 3840 * 2160;

/// `RUSTCAP_HOST_READOUT_RECORDING`.
pub(crate) const RECORDING: u32 = 1;

/// Anything beyond, either way, is no measurement of a PC. Its digits would only blow up the HUD.
const LARGEST_READING: f64 = 1e6;

type Field = fn(&mut Readout) -> &mut Option<f64>;

/// The names of the readings after `RUSTCAP_HOST_READING_`, in the order of their ids from 1 on.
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

/// The picture stays in the memory of the HUD, which the next call may change or free.
pub(crate) fn render(
    handle: usize,
    readout: &abi::Readout,
    intervals_ms: &[f64],
    readings: &[Reading],
) -> Outcome<Image> {
    let readout = collect(readout, intervals_ms, readings)?;
    HANDLES.with(handle, |hud: &mut Hud| {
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
             that the overlay page of RustCap exported",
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
        format!(r#"{{"format": "rustcap-layout", "version": 1, "layout": {layout}}}"#)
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
