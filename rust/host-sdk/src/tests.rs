//! Calls the exported functions the way a program does and compares them with the header. Nothing
//! here sleeps: a real limiter only gets first waits, which return at once.

use super::*;
use crate::limiter::Limiter;
use crate::status::Outcome;
use rustcapx::pacer::Policy;
use std::collections::BTreeSet;
use std::ffi::CStr;
use std::hint;
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const HEADER: &str = include_str!("../include/rustcapx_host.h");

/// The answer to a first wait: it has nothing to measure from.
const FIRST_WAIT: (Status, PaceSample) = (Status::Ok, PaceSample::EMPTY);

/// What a limiter is asked to do.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    Wait,
    Reset,
    SetRate(f64),
    SetPolicy(Policy),
}

/// A limiter that leaves everything to the test. Only the answer to a wait counts.
struct Scripted<F>(F);

impl<F: FnMut(Call) -> PaceSample + Send> Limiter for Scripted<F> {
    fn wait(&mut self) -> PaceSample {
        (self.0)(Call::Wait)
    }

    fn reset(&mut self) {
        (self.0)(Call::Reset);
    }

    fn set_rate(&mut self, frames_per_second: f64) -> Outcome {
        (self.0)(Call::SetRate(frames_per_second));
        Ok(())
    }

    fn set_policy(&mut self, policy: Policy) {
        (self.0)(Call::SetPolicy(policy));
    }
}

fn scripted(answer: impl FnMut(Call) -> PaceSample + Send + 'static) -> *mut PacerHandle {
    ptr::without_provenance_mut(limiter::insert(Scripted(answer)).unwrap())
}

/// A limiter that notes what reaches it. Its waits last 4 ms, or so their samples say.
fn noting() -> (*mut PacerHandle, Arc<Mutex<Vec<Call>>>) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&calls);
    let pacer = scripted(move |call| {
        log.lock().unwrap().push(call);
        PaceSample {
            wait_ms: 4.0,
            ..PaceSample::EMPTY
        }
    });
    (pacer, calls)
}

/// Lets the clock move on by at least this much without a sleep.
fn spend(time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        hint::spin_loop();
    }
}

fn create(abi_version: u32, frames_per_second: f64) -> (Status, *mut PacerHandle) {
    let mut pacer = ptr::dangling_mut();
    // SAFETY: the variable is there and nobody else uses it.
    let status = unsafe { rustcapx_host_pacer_create(abi_version, frames_per_second, &mut pacer) };
    (status, pacer)
}

fn wait(pacer: *mut PacerHandle) -> (Status, PaceSample) {
    let mut sample = PaceSample::EMPTY;
    // SAFETY: the sample is a whole one and nobody else uses it.
    let status = unsafe { rustcapx_host_pacer_wait(pacer, &mut sample) };
    (status, sample)
}

fn last_error() -> String {
    // SAFETY: the text ends with a zero, and this thread has no failure while it is copied.
    let text = unsafe { CStr::from_ptr(rustcapx_host_last_error()) };
    text.to_str().unwrap().to_owned()
}

#[test]
fn the_versions_are_those_of_the_header_and_the_package() {
    assert_eq!(rustcapx_host_abi_version(), 1);
    // SAFETY: the text ends with a zero and never changes.
    let version = unsafe { CStr::from_ptr(rustcapx_host_version()) };
    assert_eq!(version.to_str(), Ok(env!("CARGO_PKG_VERSION")));
}

#[test]
fn a_limiter_works_until_it_is_destroyed() {
    let (status, pacer) = create(abi::VERSION, 60.0);
    assert_eq!(status, Status::Ok);
    assert_eq!(wait(pacer), FIRST_WAIT);
    assert_eq!(rustcapx_host_pacer_set_rate(pacer, 144.0), Status::Ok);
    // 0 is no rate, and the reason says what to call instead.
    assert_eq!(
        rustcapx_host_pacer_set_rate(pacer, 0.0),
        Status::InvalidArgument
    );
    assert!(last_error().contains("rustcapx_host_pacer_set_enabled"));
    assert_eq!(rustcapx_host_pacer_reset(pacer), Status::Ok);
    assert_eq!(rustcapx_host_pacer_destroy(pacer), Status::Ok);

    let late_calls = [
        wait(pacer).0,
        rustcapx_host_pacer_set_rate(pacer, 60.0),
        rustcapx_host_pacer_set_policy(pacer, limiter::STRICT),
        rustcapx_host_pacer_set_enabled(pacer, 0),
        rustcapx_host_pacer_reset(pacer),
        rustcapx_host_pacer_destroy(pacer),
        wait(ptr::null_mut()).0,
    ];
    assert_eq!(late_calls, [Status::InvalidHandle; 7]);
    assert_eq!(rustcapx_host_pacer_destroy(ptr::null_mut()), Status::Ok);
}

#[test]
fn every_call_reaches_the_limiter_behind_the_handle() {
    let (pacer, calls) = noting();
    let statuses = [
        rustcapx_host_pacer_set_rate(pacer, 144.0),
        rustcapx_host_pacer_set_policy(pacer, limiter::STRICT),
        rustcapx_host_pacer_set_policy(pacer, limiter::BALANCED),
        rustcapx_host_pacer_set_policy(pacer, limiter::CADENCE),
        rustcapx_host_pacer_reset(pacer),
        wait(pacer).0,
    ];
    assert_eq!(statuses, [Status::Ok; 6]);
    let unknown = [
        rustcapx_host_pacer_set_policy(pacer, limiter::BALANCED + 1),
        rustcapx_host_pacer_set_policy(pacer, u32::MAX),
        rustcapx_host_pacer_set_enabled(pacer, 2),
        rustcapx_host_pacer_set_enabled(pacer, u32::MAX),
    ];
    assert_eq!(unknown, [Status::InvalidArgument; 4]);
    let expected = [
        Call::SetRate(144.0),
        Call::SetPolicy(Policy::Strict),
        Call::SetPolicy(Policy::Balanced),
        Call::SetPolicy(Policy::Cadence),
        Call::Reset,
        Call::Wait,
    ];
    assert_eq!(*calls.lock().unwrap(), expected);

    // The limiter goes with its handle.
    assert_eq!(Arc::strong_count(&calls), 2);
    assert_eq!(rustcapx_host_pacer_destroy(pacer), Status::Ok);
    assert_eq!(Arc::strong_count(&calls), 1);
}

#[test]
fn a_limiter_that_is_off_only_measures() {
    let (pacer, calls) = noting();
    // A new one is on already, so nothing reaches it here.
    assert_eq!(rustcapx_host_pacer_set_enabled(pacer, 1), Status::Ok);
    assert_eq!(wait(pacer).1.wait_ms, 4.0);

    assert_eq!(rustcapx_host_pacer_set_enabled(pacer, 0), Status::Ok);
    assert_eq!(wait(pacer), FIRST_WAIT);
    for _ in 0..3 {
        spend(Duration::from_micros(50));
        // It is off already. A real change would make the next wait a first one.
        assert_eq!(rustcapx_host_pacer_set_enabled(pacer, 0), Status::Ok);
        let (status, sample) = wait(pacer);
        assert!(sample.interval_ms >= 0.05, "{sample:?}");
        let only_measured = PaceSample {
            interval_ms: sample.interval_ms,
            ..PaceSample::EMPTY
        };
        assert_eq!((status, sample), (Status::Ok, only_measured));
    }
    assert_eq!(rustcapx_host_pacer_reset(pacer), Status::Ok);
    assert_eq!(wait(pacer), FIRST_WAIT);

    // The limiter gets its rate and policy for later, but none of these waits.
    let statuses = [
        rustcapx_host_pacer_set_rate(pacer, 30.0),
        rustcapx_host_pacer_set_policy(pacer, limiter::BALANCED),
        rustcapx_host_pacer_set_enabled(pacer, 1),
    ];
    assert_eq!(statuses, [Status::Ok; 3]);
    assert_eq!(wait(pacer).1.wait_ms, 4.0);
    let expected = [
        Call::Wait,
        // Off, the reset of the program, and on again.
        Call::Reset,
        Call::Reset,
        Call::SetRate(30.0),
        Call::SetPolicy(Policy::Balanced),
        Call::Reset,
        Call::Wait,
    ];
    assert_eq!(*calls.lock().unwrap(), expected);
    rustcapx_host_pacer_destroy(pacer);
}

#[test]
fn turning_the_limit_off_or_on_starts_over() {
    // With slots of a second, anything left from before a change would show in the next sample.
    let (_, pacer) = create(abi::VERSION, 1.0);
    for enabled in [1, 0, 1, 0, 1] {
        assert_eq!(rustcapx_host_pacer_set_enabled(pacer, enabled), Status::Ok);
        spend(Duration::from_micros(50));
        assert_eq!(wait(pacer), FIRST_WAIT, "enabled is {enabled}");
    }
    rustcapx_host_pacer_destroy(pacer);
}

#[test]
fn without_a_limiter_the_handle_is_null() {
    let version = abi::VERSION;
    for (abi_version, rate, expected) in [
        (0, 60.0, Status::AbiMismatch),
        (version + 1, 60.0, Status::AbiMismatch),
        (version, 0.0, Status::InvalidArgument),
        (version, -60.0, Status::InvalidArgument),
        (version, f64::NAN, Status::InvalidArgument),
        (version, f64::INFINITY, Status::InvalidArgument),
    ] {
        let (status, pacer) = create(abi_version, rate);
        assert_eq!(status, expected, "version {abi_version}, {rate} FPS");
        assert!(pacer.is_null());
        assert!(!last_error().is_empty());
    }
    // SAFETY: null is refused.
    let status = unsafe { rustcapx_host_pacer_create(version, 60.0, ptr::null_mut()) };
    assert_eq!(status, Status::InvalidArgument);
}

#[test]
fn a_wait_passes_on_what_the_limiter_measured() {
    let pacer = scripted(|_| PaceSample {
        wait_ms: 3.25,
        interval_ms: 8.5,
        late_ms: 0.125,
        skipped_slots: 2,
        ..PaceSample::EMPTY
    });
    let (status, sample) = wait(pacer);
    assert_eq!(status, Status::Ok);
    assert_eq!((sample.wait_ms, sample.interval_ms), (3.25, 8.5));
    assert_eq!((sample.late_ms, sample.skipped_slots), (0.125, 2));
    // SAFETY: a sample may be null.
    let status = unsafe { rustcapx_host_pacer_wait(pacer, ptr::null_mut()) };
    assert_eq!(status, Status::Ok);
    rustcapx_host_pacer_destroy(pacer);
}

#[test]
fn a_mistake_in_the_call_is_found_before_the_wait() {
    let pacer = scripted(|call| panic!("{call:?} came through"));
    let mut sample = PaceSample {
        struct_size: 0,
        wait_ms: 7.0,
        ..PaceSample::EMPTY
    };
    // SAFETY: the sample is a whole one and nobody else uses it.
    let status = unsafe { rustcapx_host_pacer_wait(pacer, &mut sample) };
    assert_eq!(status, Status::AbiMismatch);
    assert!(last_error().contains("sample->struct_size is 0"));
    assert_eq!((sample.struct_size, sample.wait_ms), (0, 7.0));

    let misaligned = ptr::from_mut(&mut sample).wrapping_byte_add(1);
    // SAFETY: a misaligned pointer is refused.
    let status = unsafe { rustcapx_host_pacer_wait(pacer, misaligned) };
    assert_eq!(status, Status::InvalidArgument);
    rustcapx_host_pacer_destroy(pacer);
}

#[test]
fn a_defect_ends_the_handle_and_not_the_program() {
    let pacer = scripted(|_| panic!("the clock ran backwards"));
    assert_eq!(wait(pacer).0, Status::Internal);
    assert!(last_error().contains("the clock ran backwards"));
    assert_eq!(wait(pacer).0, Status::Internal);
    assert_eq!(rustcapx_host_pacer_reset(pacer), Status::Internal);
    assert_eq!(rustcapx_host_pacer_destroy(pacer), Status::Ok);
}

#[test]
fn a_call_during_a_wait_of_another_thread_is_refused() {
    let entered = Arc::new(Barrier::new(2));
    let leave = Arc::new(Barrier::new(2));
    let pacer = scripted({
        let (entered, leave) = (Arc::clone(&entered), Arc::clone(&leave));
        move |_| {
            entered.wait();
            leave.wait();
            PaceSample::EMPTY
        }
    });
    let handle = pacer.addr();
    let waiting = thread::spawn(move || wait(ptr::without_provenance_mut(handle)).0);
    entered.wait();
    let refused = [
        wait(pacer).0,
        rustcapx_host_pacer_reset(pacer),
        rustcapx_host_pacer_set_enabled(pacer, 0),
        rustcapx_host_pacer_set_rate(pacer, 60.0),
        rustcapx_host_pacer_set_policy(pacer, limiter::BALANCED),
        rustcapx_host_pacer_destroy(pacer),
    ];
    leave.wait();
    assert_eq!(refused, [Status::Busy; 6]);
    assert_eq!(waiting.join().unwrap(), Status::Ok);
    assert_eq!(rustcapx_host_pacer_destroy(pacer), Status::Ok);
}

/// The names of the functions that follow each marker.
fn functions(text: &'static str, marker: &str) -> BTreeSet<&'static str> {
    text.split(marker)
        .skip(1)
        .filter_map(|rest| rest.split('(').next())
        .map(str::trim)
        .filter(|name| name.starts_with("rustcapx_host_"))
        .collect()
}

#[test]
fn the_header_declares_every_exported_function_and_no_other() {
    let exported = functions(include_str!("lib.rs"), "extern \"C\" fn");
    assert_eq!(exported.len(), 16);
    assert_eq!(functions(HEADER, "RUSTCAPX_HOST_CALL"), exported);
}

#[cfg(not(feature = "hud"))]
#[test]
fn a_build_without_a_hud_says_so() {
    let mut hud = ptr::dangling_mut();
    // SAFETY: the variable is there and nobody else uses it.
    let status = unsafe { rustcapx_host_hud_create(abi::VERSION, &mut hud) };
    assert_eq!(status, Status::Unsupported);
    assert!(hud.is_null());
    assert!(last_error().contains("no HUD"));
    assert_eq!(
        rustcapx_host_hud_set_rustburner(hud, 0),
        Status::Unsupported
    );
    assert_eq!(
        rustcapx_host_hud_rustburner_status(hud),
        Status::Unsupported
    );
    assert_eq!(rustcapx_host_hud_destroy(hud), Status::Ok);
}

#[cfg(feature = "hud")]
mod with_a_hud {
    use super::*;
    use crate::abi::Reading;
    use std::collections::BTreeMap;
    use std::slice;

    fn create_hud() -> *mut HudHandle {
        let mut hud = ptr::dangling_mut();
        // SAFETY: the variable is there and nobody else uses it.
        let status = unsafe { rustcapx_host_hud_create(abi::VERSION, &mut hud) };
        assert_eq!(status, Status::Ok);
        hud
    }

    fn set_layout(hud: *mut HudHandle, json: &str) -> Status {
        // SAFETY: the text is as long as it says.
        unsafe { rustcapx_host_hud_set_layout(hud, json.as_ptr().cast(), json.len()) }
    }

    fn render(hud: *mut HudHandle, readout: &Readout) -> (Status, Image) {
        let mut image = Image {
            pixels: ptr::dangling(),
            ..Image::EMPTY
        };
        // SAFETY: the structures are whole ones. The arrays of a readout are up to its test.
        let status = unsafe { rustcapx_host_hud_render(hud, readout, &mut image) };
        (status, image)
    }

    /// The size of a picture without readings.
    fn size(hud: *mut HudHandle) -> (u32, u32) {
        let (status, image) = render(hud, &Readout::EMPTY);
        assert_eq!(status, Status::Ok, "{}", last_error());
        (image.width, image.height)
    }

    fn layout(settings: &str) -> String {
        format!(r#"{{"format": "rustcapx-layout", "version": 1, "layout": {settings}}}"#)
    }

    #[test]
    fn selecting_rustburner_is_optional_and_does_not_poll() {
        let hud = create_hud();
        assert_eq!(rustcapx_host_hud_rustburner_status(hud), Status::Failed);
        assert!(last_error().contains("disabled"));
        for index in [i32::MIN, -2, 32, i32::MAX] {
            assert_eq!(
                rustcapx_host_hud_set_rustburner(hud, index),
                Status::InvalidArgument
            );
        }
        for index in [0, 31] {
            let status = rustcapx_host_hud_set_rustburner(hud, index);
            if cfg!(windows) {
                assert_eq!(status, Status::Ok);
                assert_eq!(rustcapx_host_hud_rustburner_status(hud), Status::Failed);
                assert!(last_error().contains("first"));
            } else {
                assert_eq!(status, Status::Unsupported);
            }
        }
        assert_eq!(rustcapx_host_hud_set_rustburner(hud, -1), Status::Ok);
        assert_eq!(rustcapx_host_hud_rustburner_status(hud), Status::Failed);
        assert!(last_error().contains("disabled"));
        assert_eq!(rustcapx_host_hud_destroy(hud), Status::Ok);
        assert_eq!(
            rustcapx_host_hud_set_rustburner(hud, -1),
            Status::InvalidHandle
        );
        assert_eq!(
            rustcapx_host_hud_rustburner_status(hud),
            Status::InvalidHandle
        );
    }

    #[test]
    fn a_program_gets_the_whole_picture() {
        let hud = create_hud();
        let intervals = [8.0; 240];
        let readings = [Reading {
            id: 1,
            reserved: 0,
            value: 125.0,
        }];
        let readout = Readout {
            intervals_ms: intervals.as_ptr(),
            interval_count: intervals.len(),
            readings: readings.as_ptr(),
            reading_count: readings.len(),
            ..Readout::EMPTY
        };
        let (status, image) = render(hud, &readout);
        assert_eq!(status, Status::Ok, "{}", last_error());
        assert_eq!(image.struct_size, Image::EMPTY.struct_size);
        assert_eq!(image.row_pitch, 4 * image.width);
        assert_eq!(image.size, (image.row_pitch * image.height) as usize);
        // SAFETY: the header promises these bytes until the next call with the handle.
        let pixels = unsafe { slice::from_raw_parts(image.pixels, image.size) };
        let (pixels, _) = pixels.as_chunks::<4>();
        assert!(pixels.iter().any(|pixel| pixel[3] > 200));
        assert!(pixels.iter().all(|[r, g, b, a]| r.max(g).max(b) <= a));
        assert_eq!(rustcapx_host_hud_destroy(hud), Status::Ok);
        assert_eq!(render(hud, &readout).0, Status::InvalidHandle);
    }

    #[test]
    fn the_layout_of_the_readme_works_and_a_wrong_one_changes_nothing() {
        let hud = create_hud();
        let standard = size(hud);
        let readme = include_str!("../README.md");
        let mut parts = readme.split("```");
        let example = parts.find_map(|part| part.strip_prefix("json"));
        assert_eq!(set_layout(hud, example.unwrap()), Status::Ok);
        let changed = size(hud);
        assert_ne!(changed, standard);

        assert_eq!(set_layout(hud, "{}"), Status::InvalidArgument);
        assert_eq!(set_layout(hud, ""), Status::InvalidArgument);
        let nothing = layout(r#"{"items": []}"#);
        assert_eq!(set_layout(hud, &nothing), Status::InvalidArgument);
        // SAFETY: null is refused, and so is a length beyond the limit.
        let statuses = unsafe {
            [
                rustcapx_host_hud_set_layout(hud, ptr::null(), 2),
                rustcapx_host_hud_set_layout(hud, c"{}".as_ptr(), MAX_LAYOUT_BYTES + 1),
            ]
        };
        assert_eq!(statuses, [Status::InvalidArgument, Status::Limit]);
        assert_eq!(size(hud), changed);

        // SAFETY: null without a length stands for the standard layout.
        let status = unsafe { rustcapx_host_hud_set_layout(hud, ptr::null(), 0) };
        assert_eq!(status, Status::Ok);
        assert_eq!(size(hud), standard);
        rustcapx_host_hud_destroy(hud);
    }

    #[test]
    fn the_reason_of_a_refused_layout_leads_to_a_wrong_metric() {
        let hud = create_hud();
        let standard = size(hud);
        let wrong = layout("{\"items\": [\n{\"metric\": \"fps\"},\n{\"metric\": \"gpu_tmp\"}\n]}");
        assert_eq!(set_layout(hud, &wrong), Status::InvalidArgument);
        // That is where the name ends.
        let reason = last_error();
        assert!(reason.contains("line 3 column 20"), "{reason}");
        assert_eq!(size(hud), standard);
        rustcapx_host_hud_destroy(hud);
    }

    #[test]
    fn a_picture_that_would_be_too_large_leaves_the_hud_in_order() {
        let metrics = "fps p1 frame_time graph gpu_load gpu_temp gpu_power cpu_load capture low1 \
            low01 cpu_busy gpu_busy latency animation_error gpu_clock memory_clock vram ram \
            stuttering cpu_clock cpu_temp cpu_power history";
        let items: Vec<String> = metrics
            .split_whitespace()
            .map(|name| format!(r#"{{"metric": "{name}", "show": true}}"#))
            .collect();
        let items = items.join(", ");
        let everything = layout(&format!(
            r#"{{"arrangement": "strip", "scale": 3, "width": 480, "items": [{items}]}}"#
        ));
        let hud = create_hud();
        assert_eq!(set_layout(hud, &everything), Status::Ok, "{}", last_error());
        let count = hud::READINGS.len() as u32;
        let readings: Vec<Reading> = (1..=count)
            .map(|id| Reading {
                id,
                reserved: 0,
                value: 1e6,
            })
            .collect();
        let readout = Readout {
            readings: readings.as_ptr(),
            reading_count: readings.len(),
            ..Readout::EMPTY
        };
        let (status, image) = render(hud, &readout);
        assert_eq!(status, Status::Failed);
        assert!(last_error().contains("pixels"), "{}", last_error());
        assert!(image.pixels.is_null() && image.size == 0);

        assert_eq!(set_layout(hud, &layout("{}")), Status::Ok);
        assert!(size(hud).0 > 0);
        rustcapx_host_hud_destroy(hud);
    }

    #[test]
    fn a_picture_needs_whole_structures_and_arrays() {
        let hud = create_hud();
        let one_too_many = Readout {
            intervals_ms: ptr::dangling(),
            interval_count: MAX_INTERVALS + 1,
            ..Readout::EMPTY
        };
        let nowhere = Readout {
            reading_count: 1,
            ..Readout::EMPTY
        };
        let other_size = Readout {
            struct_size: Readout::EMPTY.struct_size - 8,
            ..Readout::EMPTY
        };
        let unknown_flag = Readout {
            flags: 2,
            ..Readout::EMPTY
        };
        for (readout, expected) in [
            (one_too_many, Status::Limit),
            (nowhere, Status::InvalidArgument),
            (other_size, Status::AbiMismatch),
            (unknown_flag, Status::InvalidArgument),
        ] {
            let (status, image) = render(hud, &readout);
            assert_eq!(status, expected, "{readout:?}");
            assert!(image.pixels.is_null());
        }
        let mut image = Image::EMPTY;
        // SAFETY: null is refused.
        let statuses = unsafe {
            [
                rustcapx_host_hud_render(hud, &Readout::EMPTY, ptr::null_mut()),
                rustcapx_host_hud_render(hud, ptr::null(), &mut image),
            ]
        };
        assert_eq!(statuses, [Status::InvalidArgument; 2]);
        rustcapx_host_hud_destroy(hud);
    }

    #[test]
    fn a_handle_only_works_for_its_own_kind() {
        let hud = create_hud();
        let (_, pacer) = create(abi::VERSION, 60.0);
        assert_eq!(
            rustcapx_host_pacer_destroy(hud.cast()),
            Status::InvalidHandle
        );
        assert_eq!(
            rustcapx_host_hud_destroy(pacer.cast()),
            Status::InvalidHandle
        );
        assert_eq!(rustcapx_host_hud_destroy(hud), Status::Ok);
        assert_eq!(rustcapx_host_pacer_destroy(pacer), Status::Ok);
    }

    /// The numbers that the header gives a name, without the prefix they all have.
    fn constants() -> BTreeMap<&'static str, f64> {
        let constant = |line: &'static str| {
            let (name, value) = match line.strip_prefix("#define ") {
                Some(definition) => definition.split_once(' ')?,
                None => line.split_once(" = ")?,
            };
            let value = value.trim_end_matches([',', 'u']).parse::<f64>().ok()?;
            Some((name.strip_prefix("RUSTCAPX_HOST_")?, value))
        };
        HEADER
            .lines()
            .filter_map(|line| constant(line.trim()))
            .collect()
    }

    #[test]
    fn the_header_has_the_numbers_of_the_library() {
        let statuses = [
            ("OK", Status::Ok),
            ("ERROR_INVALID_ARGUMENT", Status::InvalidArgument),
            ("ERROR_INVALID_HANDLE", Status::InvalidHandle),
            ("ERROR_BUSY", Status::Busy),
            ("ERROR_ABI_MISMATCH", Status::AbiMismatch),
            ("ERROR_UNSUPPORTED", Status::Unsupported),
            ("ERROR_LIMIT", Status::Limit),
            ("ERROR_FAILED", Status::Failed),
            ("ERROR_INTERNAL", Status::Internal),
        ]
        .map(|(name, status)| (name.to_owned(), f64::from(status as i32)));
        let limits = [
            ("ABI_VERSION", f64::from(abi::VERSION)),
            ("MIN_FPS", 1.0),
            ("MAX_FPS", 1000.0),
            ("MAX_HANDLES", handles::MAX_HANDLES as f64),
            ("MAX_INTERVALS", MAX_INTERVALS as f64),
            ("MAX_READINGS", MAX_READINGS as f64),
            ("MAX_LAYOUT_BYTES", MAX_LAYOUT_BYTES as f64),
            ("MAX_IMAGE_SIDE", f64::from(hud::MAX_IMAGE_SIDE)),
            ("MAX_IMAGE_PIXELS", f64::from(hud::MAX_IMAGE_PIXELS)),
            ("POLICY_CADENCE", f64::from(limiter::CADENCE)),
            ("POLICY_STRICT", f64::from(limiter::STRICT)),
            ("POLICY_BALANCED", f64::from(limiter::BALANCED)),
            ("READOUT_RECORDING", f64::from(hud::RECORDING)),
        ]
        .map(|(name, value)| (name.to_owned(), value));
        let readings = hud::READINGS.iter().zip(1_u32..);
        let readings = readings.map(|((name, _), id)| (format!("READING_{name}"), f64::from(id)));
        let expected: BTreeMap<String, f64> =
            statuses.into_iter().chain(limits).chain(readings).collect();
        let found = constants().into_iter();
        let found: BTreeMap<String, f64> = found.map(|(name, n)| (name.to_owned(), n)).collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn the_rates_of_the_header_are_the_limits_of_a_limiter() {
        let constants = constants();
        let (slowest, fastest) = (constants["MIN_FPS"], constants["MAX_FPS"]);
        for (rate, expected) in [
            (slowest, Status::Ok),
            (fastest, Status::Ok),
            (slowest - 0.01, Status::InvalidArgument),
            (fastest + 0.01, Status::InvalidArgument),
        ] {
            let (status, pacer) = create(abi::VERSION, rate);
            assert_eq!(status, expected, "{rate}");
            rustcapx_host_pacer_destroy(pacer);
        }
    }
}
