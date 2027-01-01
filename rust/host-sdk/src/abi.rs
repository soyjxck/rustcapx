//! What crosses the interface: the structures of `rustcapx_host.h`, and the checks of everything a
//! program passes by pointer. The header has the comments on the fields.

use crate::status::{Failure, Outcome, Status};
use std::mem::offset_of;
use std::ptr;
use std::slice;

/// `RUSTCAPX_HOST_ABI_VERSION`.
///
/// What a version has stays as it is. Something new is a function, an id or a larger structure of
/// the next version, and the library goes on serving programs of all versions before. Until the
/// first release, version 1 still takes additions itself.
pub(crate) const VERSION: u32 = 1;

pub(crate) fn check_version(version: u32) -> Outcome {
    if (1..=VERSION).contains(&version) {
        return Ok(());
    }
    let reason = format!(
        "The program was built with version {version} of rustcapx_host.h. This library knows the \
         versions up to {VERSION}"
    );
    Err(Failure::new(Status::AbiMismatch, reason))
}

/// `rustcapx_host_pacer`. None exists: a pointer to one is a number of [`crate::handles`].
#[repr(C)]
pub struct PacerHandle {
    _private: [u8; 0],
}

/// `rustcapx_host_hud`. The same goes for it.
#[repr(C)]
pub struct HudHandle {
    _private: [u8; 0],
}

/// `rustcapx_host_pace_sample`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaceSample {
    pub struct_size: u32,
    pub reserved: u32,
    pub wait_ms: f64,
    pub interval_ms: f64,
    pub late_ms: f64,
    pub skipped_slots: u64,
}

impl PaceSample {
    pub const EMPTY: Self = Self {
        struct_size: size_of::<Self>() as u32,
        reserved: 0,
        wait_ms: 0.0,
        interval_ms: 0.0,
        late_ms: 0.0,
        skipped_slots: 0,
    };
}

/// `rustcapx_host_reading`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub id: u32,
    pub reserved: u32,
    pub value: f64,
}

/// `rustcapx_host_readout`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Readout {
    pub struct_size: u32,
    pub flags: u32,
    pub elapsed_s: f64,
    pub intervals_ms: *const f64,
    pub interval_count: usize,
    pub readings: *const Reading,
    pub reading_count: usize,
}

#[cfg(all(test, feature = "hud"))]
impl Readout {
    pub const EMPTY: Self = Self {
        struct_size: size_of::<Self>() as u32,
        flags: 0,
        elapsed_s: 0.0,
        intervals_ms: ptr::null(),
        interval_count: 0,
        readings: ptr::null(),
        reading_count: 0,
    };
}

/// `rustcapx_host_image`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Image {
    pub struct_size: u32,
    pub width: u32,
    pub height: u32,
    pub row_pitch: u32,
    pub pixels: *const u8,
    pub size: usize,
}

impl Image {
    pub const EMPTY: Self = Self {
        struct_size: size_of::<Self>() as u32,
        width: 0,
        height: 0,
        row_pitch: 0,
        pixels: ptr::null(),
        size: 0,
    };
}

/// The same numbers as in `tests/abi.c`, where a C compiler checks them. Targets differ only in the
/// size of a pointer and of `size_t`.
const _: () = {
    const WORD: usize = size_of::<usize>();
    assert!(size_of::<*const u8>() == WORD);

    assert!(size_of::<PaceSample>() == 40);
    assert!(offset_of!(PaceSample, struct_size) == 0);
    assert!(offset_of!(PaceSample, reserved) == 4);
    assert!(offset_of!(PaceSample, wait_ms) == 8);
    assert!(offset_of!(PaceSample, interval_ms) == 16);
    assert!(offset_of!(PaceSample, late_ms) == 24);
    assert!(offset_of!(PaceSample, skipped_slots) == 32);

    assert!(size_of::<Reading>() == 16);
    assert!(offset_of!(Reading, id) == 0);
    assert!(offset_of!(Reading, reserved) == 4);
    assert!(offset_of!(Reading, value) == 8);

    assert!(size_of::<Readout>() == 16 + 4 * WORD);
    assert!(offset_of!(Readout, struct_size) == 0);
    assert!(offset_of!(Readout, flags) == 4);
    assert!(offset_of!(Readout, elapsed_s) == 8);
    assert!(offset_of!(Readout, intervals_ms) == 16);
    assert!(offset_of!(Readout, interval_count) == 16 + WORD);
    assert!(offset_of!(Readout, readings) == 16 + 2 * WORD);
    assert!(offset_of!(Readout, reading_count) == 16 + 3 * WORD);

    assert!(size_of::<Image>() == 16 + 2 * WORD);
    assert!(offset_of!(Image, struct_size) == 0);
    assert!(offset_of!(Image, width) == 4);
    assert!(offset_of!(Image, height) == 8);
    assert!(offset_of!(Image, row_pitch) == 12);
    assert!(offset_of!(Image, pixels) == 16);
    assert!(offset_of!(Image, size) == 16 + WORD);
};

/// A structure that says how large it is.
///
/// # Safety
///
/// It is `repr(C)`, starts with its size as a `u32`, and any bytes make a valid value of it.
pub(crate) unsafe trait Structure: Copy {}

// SAFETY: they consist of numbers and raw pointers and have no padding, as the sizes above show.
unsafe impl Structure for PaceSample {}
// SAFETY: as above.
unsafe impl Structure for Readout {}
// SAFETY: as above.
unsafe impl Structure for Image {}

fn check_pointer<T>(pointer: *const T, name: &str) -> Outcome {
    if pointer.is_null() {
        return Err(Failure::invalid_argument(format!("{name} is null")));
    }
    if !pointer.is_aligned() {
        return Err(Failure::invalid_argument(format!("{name} is misaligned")));
    }
    Ok(())
}

/// Checks that a structure has the size of this version before anything else of it is touched.
///
/// # Safety
///
/// `structure` is null or leads to an initialized `u32`.
pub(crate) unsafe fn check_structure<T: Structure>(structure: *const T, name: &str) -> Outcome {
    check_pointer(structure, name)?;
    // SAFETY: the caller promises the `u32`, and it is aligned because the whole structure is.
    let size = unsafe { structure.cast::<u32>().read() };
    let expected = size_of::<T>();
    if size as usize == expected {
        return Ok(());
    }
    let reason = format!(
        "{name}->struct_size is {size} and not {expected}. Initialize {name} with its _INIT macro"
    );
    Err(Failure::new(Status::AbiMismatch, reason))
}

/// Copies a structure of a program.
///
/// # Safety
///
/// `structure` is null or leads to an initialized `u32` and, if that is the size of a `T`, to a
/// whole one.
pub(crate) unsafe fn read<T: Structure>(structure: *const T, name: &str) -> Outcome<T> {
    // SAFETY: the caller's promise.
    unsafe { check_structure(structure, name)? };
    // SAFETY: it is a whole one, is aligned, and any bytes make a `T`.
    Ok(unsafe { structure.read() })
}

/// Borrows an array of a program. It may be null if it is empty.
///
/// # Safety
///
/// `items` is null, or `count` is above `limit`, or there are `count` initialized items that nobody
/// changes for as long as the slice is used.
pub(crate) unsafe fn array<'a, T: Copy>(
    items: *const T,
    count: usize,
    limit: usize,
    name: &str,
) -> Outcome<&'a [T]> {
    if count == 0 {
        return Ok(&[]);
    }
    if count > limit {
        let reason = format!("{name} has a length of {count}. The limit is {limit}");
        return Err(Failure::new(Status::Limit, reason));
    }
    check_pointer(items, name)?;
    // SAFETY: the caller promises the items. All limits are far below `isize::MAX` bytes.
    Ok(unsafe { slice::from_raw_parts(items, count) })
}

/// Borrows the variable of a program that takes a new handle, and makes it null until there is one.
///
/// # Safety
///
/// `variable` is null or leads to memory for a pointer that nobody else uses during the call. It
/// need not be initialized.
pub(crate) unsafe fn handle_variable<'a, T>(
    variable: *mut *mut T,
    name: &str,
) -> Outcome<&'a mut *mut T> {
    check_pointer(variable, name)?;
    // SAFETY: the caller promises the memory, and it is initialized before the reference exists.
    Ok(unsafe {
        variable.write(ptr::null_mut());
        &mut *variable
    })
}
