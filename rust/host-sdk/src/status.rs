//! How a call ends: a status for the program and a text for its log.

use std::any::Any;
use std::cell::Cell;
use std::ffi::c_char;
use std::fmt::Display;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// `rustcapx_host_status`. The header says what each one means.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok = 0,
    InvalidArgument = -1,
    InvalidHandle = -2,
    Busy = -3,
    AbiMismatch = -4,
    Unsupported = -5,
    Limit = -6,
    Failed = -7,
    Internal = -8,
}

/// Anything but [`Status::Ok`], with its reason.
#[derive(Debug)]
pub(crate) struct Failure {
    pub status: Status,
    pub reason: String,
}

impl Failure {
    pub fn new(status: Status, reason: impl Display) -> Self {
        // The alternate form of an error from rustcapx includes its causes.
        let reason = format!("{reason:#}");
        Self { status, reason }
    }

    pub fn invalid_argument(reason: impl Display) -> Self {
        Self::new(Status::InvalidArgument, reason)
    }
}

pub(crate) type Outcome<T = ()> = Result<T, Failure>;

/// Runs the body of an exported function. Failures and panics end here.
///
/// It may assert unwind safety because all that a call changes is the object behind its handle. A
/// panic poisons the lock of that object, so no later call gets to see it half changed.
pub(crate) fn guard(body: impl FnOnce() -> Outcome) -> Status {
    let failure = match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(())) => return Status::Ok,
        Ok(Err(failure)) => failure,
        Err(payload) => {
            let reason = format!(
                "Defect in rustcapx_host: {}",
                panic_message(payload.as_ref())
            );
            // Dropping a payload of an unknown type could panic again, and here nothing catches it.
            mem::forget(payload);
            Failure::new(Status::Internal, reason)
        }
    };
    remember(&failure.reason);
    failure.status
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(message) = payload.downcast_ref::<&str>() {
        message
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message
    } else {
        "a panic without a message"
    }
}

/// Room for a reason with the zero behind it.
const REASON_BYTES: usize = 512;

thread_local! {
    /// Always ends with a zero. It has no destructor, so it can be used until the thread is gone.
    static LAST_ERROR: Cell<[u8; REASON_BYTES]> = const { Cell::new([0; REASON_BYTES]) };
}

/// Keeps as many whole characters of a reason as there is room for.
fn remember(reason: &str) {
    let mut length = reason.len().min(REASON_BYTES - 1);
    while !reason.is_char_boundary(length) {
        length -= 1;
    }
    let mut text = [0; REASON_BYTES];
    text[..length].copy_from_slice(&reason.as_bytes()[..length]);
    LAST_ERROR.set(text);
}

/// The reason of the last failure on this thread. The place stays the same for the whole thread, so
/// a program may read it at any time from there.
pub(crate) fn last_error() -> *const c_char {
    LAST_ERROR.with(Cell::as_ptr).cast_const().cast()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    fn text() -> String {
        // SAFETY: the text ends with a zero, and this thread has no failure while it is copied.
        let text = unsafe { CStr::from_ptr(last_error()) };
        text.to_str().unwrap().to_owned()
    }

    #[test]
    fn the_reason_of_a_failure_stays_until_the_next_one() {
        let fail = |reason: &str| guard(|| Err(Failure::invalid_argument(reason)));
        assert_eq!(text(), "");
        assert_eq!(fail("first"), Status::InvalidArgument);
        assert_eq!(guard(|| Ok(())), Status::Ok);
        assert_eq!(text(), "first");
        assert_eq!(fail("2nd"), Status::InvalidArgument);
        assert_eq!(text(), "2nd");
    }

    #[test]
    fn every_thread_has_its_own_reason() {
        guard(|| Err(Failure::invalid_argument("mine")));
        assert_eq!(std::thread::spawn(text).join().unwrap(), "");
        assert_eq!(text(), "mine");
    }

    #[test]
    fn a_long_reason_ends_with_a_whole_character() {
        guard(|| Err(Failure::invalid_argument("é".repeat(400))));
        assert_eq!(text(), "é".repeat(255));
    }

    #[test]
    fn a_panic_becomes_a_status() {
        let slots = 0;
        assert_eq!(guard(|| panic!("{slots} slots")), Status::Internal);
        assert_eq!(text(), "Defect in rustcapx_host: 0 slots");
        assert_eq!(guard(|| panic!("no slots")), Status::Internal);
        assert_eq!(text(), "Defect in rustcapx_host: no slots");
        assert_eq!(guard(|| std::panic::panic_any(7)), Status::Internal);
        assert!(text().ends_with("a panic without a message"));
    }
}
