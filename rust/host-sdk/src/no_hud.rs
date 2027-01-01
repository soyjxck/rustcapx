//! Takes the place of `hud.rs` in a build without the feature `hud`. The library exports the same
//! functions, so a program runs with either one, and here they all answer that there is no HUD.

use crate::abi::{Image, Reading, Readout};
use crate::status::{Failure, Outcome, Status};

pub(crate) fn create() -> Outcome<usize> {
    Err(no_hud())
}

pub(crate) fn set_layout(_handle: usize, _json: Option<&[u8]>) -> Outcome {
    Err(no_hud())
}

pub(crate) fn set_rustburner(_handle: usize, _gpu_index: i32) -> Outcome {
    Err(no_hud())
}

pub(crate) fn rustburner_status(_handle: usize) -> Outcome {
    Err(no_hud())
}

pub(crate) fn render(
    _handle: usize,
    _readout: &Readout,
    _intervals_ms: &[f64],
    _readings: &[Reading],
) -> Outcome<Image> {
    Err(no_hud())
}

/// There is none to destroy, so the handle can only be null or a mistake.
pub(crate) fn destroy(handle: usize) -> Outcome {
    if handle == 0 { Ok(()) } else { Err(no_hud()) }
}

fn no_hud() -> Failure {
    Failure::new(
        Status::Unsupported,
        "This build of rustcapx_host has no HUD",
    )
}
