//! The C interface to the RustCapX frame limiter and HUD texture.
//!
//! `include/rustcapx_host.h` is the contract: what each function does, and what a program has to see
//! to. README.md shows where the calls go in a frame. This crate only translates, and lets a
//! program turn its limiter off. The limiter is `rustcapx::pacer`, and `rustcapx::overlay::host`
//! paints the HUD.
//!
//! What keeps a wrong call from doing harm:
//!
//! - A handle is a number that `handles` looks up, never an address. One that is not in use is
//!   refused.
//! - `abi` checks every pointer, size and count before it touches the memory behind it.
//! - `status::guard` turns errors and panics into a status. Nothing unwinds into the program.
//!
//! Whether memory really holds what a program says it does, nobody can check from here. These are
//! the promises in the `# Safety` sections.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(panic = "unwind"))]
compile_error!(
    "With panic = \"abort\", a defect in rustcapx_host would end the program that uses it"
);

mod abi;
mod handles;
#[cfg(feature = "hud")]
mod hud;
#[cfg(not(feature = "hud"))]
#[path = "no_hud.rs"]
mod hud;
mod limiter;
mod status;
#[cfg(test)]
mod tests;

use abi::{HudHandle, Image, PaceSample, PacerHandle, Readout};
use handles::Handles;
use status::{Status, guard};
use std::ffi::c_char;
use std::ptr;

/// Everything that the handles of the program lead to.
static HANDLES: Handles = Handles::new();

/// `RUSTCAPX_HOST_MAX_INTERVALS`: as many frames as the app looks at for its own HUD.
const MAX_INTERVALS: usize = 1500;
/// `RUSTCAPX_HOST_MAX_READINGS`.
const MAX_READINGS: usize = 64;
/// `RUSTCAPX_HOST_MAX_LAYOUT_BYTES`: the largest file that the app imports.
const MAX_LAYOUT_BYTES: usize = 2 * 1024 * 1024;

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_abi_version() -> u32 {
    abi::VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_last_error() -> *const c_char {
    status::last_error()
}

/// # Safety
///
/// `pacer` is null or leads to a variable for a handle that nobody else uses during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustcapx_host_pacer_create(
    abi_version: u32,
    frames_per_second: f64,
    pacer: *mut *mut PacerHandle,
) -> Status {
    guard(|| {
        // SAFETY: the caller's promise.
        let variable = unsafe { abi::handle_variable(pacer, "pacer")? };
        abi::check_version(abi_version)?;
        *variable = ptr::without_provenance_mut(limiter::create(frames_per_second)?);
        Ok(())
    })
}

/// # Safety
///
/// `sample` is null or leads to a structure that is as large as its `struct_size` says and that
/// nobody else uses during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustcapx_host_pacer_wait(
    pacer: *mut PacerHandle,
    sample: *mut PaceSample,
) -> Status {
    guard(|| {
        // First, because a mistake in the call should not cost a slot.
        if !sample.is_null() {
            // SAFETY: the caller's promise.
            unsafe { abi::check_structure(sample, "sample")? };
        }
        let measured = limiter::wait(pacer.addr())?;
        if !sample.is_null() {
            // SAFETY: the caller's promise, and the size and the alignment are right.
            unsafe { sample.write(measured) };
        }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_pacer_reset(pacer: *mut PacerHandle) -> Status {
    guard(|| limiter::reset(pacer.addr()))
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_pacer_set_enabled(pacer: *mut PacerHandle, enabled: u32) -> Status {
    guard(|| limiter::set_enabled(pacer.addr(), enabled))
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_pacer_set_rate(
    pacer: *mut PacerHandle,
    frames_per_second: f64,
) -> Status {
    guard(|| limiter::set_rate(pacer.addr(), frames_per_second))
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_pacer_set_policy(pacer: *mut PacerHandle, policy: u32) -> Status {
    guard(|| limiter::set_policy(pacer.addr(), policy))
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_pacer_destroy(pacer: *mut PacerHandle) -> Status {
    guard(|| limiter::destroy(pacer.addr()))
}

/// # Safety
///
/// `hud` is null or leads to a variable for a handle that nobody else uses during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustcapx_host_hud_create(
    abi_version: u32,
    hud: *mut *mut HudHandle,
) -> Status {
    guard(|| {
        // SAFETY: the caller's promise.
        let variable = unsafe { abi::handle_variable(hud, "hud")? };
        abi::check_version(abi_version)?;
        *variable = ptr::without_provenance_mut(hud::create()?);
        Ok(())
    })
}

/// # Safety
///
/// `json` is null or leads to `length` bytes that nobody changes during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustcapx_host_hud_set_layout(
    hud: *mut HudHandle,
    json: *const c_char,
    length: usize,
) -> Status {
    guard(|| {
        if json.is_null() && length == 0 {
            return hud::set_layout(hud.addr(), None);
        }
        // SAFETY: the caller's promise.
        let json = unsafe { abi::array(json.cast::<u8>(), length, MAX_LAYOUT_BYTES, "json")? };
        hud::set_layout(hud.addr(), Some(json))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_hud_set_rustburner(hud: *mut HudHandle, gpu_index: i32) -> Status {
    guard(|| hud::set_rustburner(hud.addr(), gpu_index))
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_hud_rustburner_status(hud: *mut HudHandle) -> Status {
    guard(|| hud::rustburner_status(hud.addr()))
}

/// # Safety
///
/// - `readout` and `image` are null or lead to structures that are as large as their `struct_size`
///   says. Nobody changes the first or uses the second during the call.
/// - The arrays of `readout` have as many items as it says, which nobody changes during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustcapx_host_hud_render(
    hud: *mut HudHandle,
    readout: *const Readout,
    image: *mut Image,
) -> Status {
    guard(|| {
        // SAFETY: the caller's promise.
        unsafe { abi::check_structure(image, "image")? };
        // A picture from before is as good as gone, so the program should not find its address.
        // SAFETY: the caller's promise, and the size and the alignment are right.
        unsafe { image.write(Image::EMPTY) };

        // SAFETY: the caller's promise.
        let readout = unsafe { abi::read(readout, "readout")? };
        // SAFETY: the caller's promise.
        let intervals_ms = unsafe {
            abi::array(
                readout.intervals_ms,
                readout.interval_count,
                MAX_INTERVALS,
                "readout->intervals_ms",
            )?
        };
        // SAFETY: the caller's promise.
        let readings = unsafe {
            abi::array(
                readout.readings,
                readout.reading_count,
                MAX_READINGS,
                "readout->readings",
            )?
        };
        let picture = hud::render(hud.addr(), &readout, intervals_ms, readings)?;
        // SAFETY: as for the empty one.
        unsafe { image.write(picture) };
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn rustcapx_host_hud_destroy(hud: *mut HudHandle) -> Status {
    guard(|| hud::destroy(hud.addr()))
}
