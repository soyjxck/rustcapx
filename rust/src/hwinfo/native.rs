//! The calls into Windows: one look at the memory that HWiNFO shares. This is the only unsafe code
//! of the module. It opens what exists with the least rights there are, creates and writes nothing,
//! and closes everything when the look is over.
//!
//! Features of windows-sys 0.61.2: `Win32_Foundation`, `Win32_System_Memory`,
//! `Win32_System_Threading`. The tests make memory and a mutex of their own, which also takes
//! `Win32_Security`.

use super::{
    Unavailable,
    layout::{MAX_BYTES, Shared},
};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::atomic::{Ordering, fence},
};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        System::{
            Memory::{
                FILE_MAP_READ, MEM_COMMIT, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS,
                MapViewOfFile, OpenFileMappingW, PAGE_READONLY, UnmapViewOfFile, VirtualQuery,
            },
            Threading::{
                OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
            },
        },
    },
    core::PCWSTR,
};

const MEMORY: PCWSTR = windows_sys::w!(r"Global\HWiNFO_SENS_SM2");
const MUTEX: PCWSTR = windows_sys::w!(r"Global\HWiNFO_SM2_MUTEX");

/// How many bytes are read at once.
const WORD: usize = size_of::<u64>();

/// The shared memory during a look.
pub(super) struct View {
    /// Dropped first, so that HWiNFO gets its mutex back before the memory is unmapped. None if
    /// there is no mutex or this user may not have it.
    lock: Option<Lock>,
    memory: Mapping,
}

impl View {
    /// Returns at once, also if HWiNFO or another reader has the mutex. Then it is
    /// [`Unavailable::Busy`].
    pub fn open() -> Result<Self, Unavailable> {
        let memory = Mapping::open()?;
        let lock = Lock::try_take()?;
        Ok(Self { lock, memory })
    }
}

impl Shared for View {
    fn size(&self) -> usize {
        self.memory.size
    }

    fn is_locked(&self) -> bool {
        // Whoever abandoned the mutex can have stopped in the middle of writing.
        self.lock.as_ref().is_some_and(|lock| !lock.was_abandoned)
    }

    fn copy(&self, length: usize, into: &mut Vec<u8>) {
        into.clear();
        into.resize(length.next_multiple_of(WORD), 0);
        let places = into.as_chunks_mut::<WORD>().0;
        for (place, word) in places.iter_mut().zip(self.memory.words(length)) {
            *place = word;
        }
        into.truncate(length);
        // The next look tells whether anything changed during this one, so it must not come first.
        fence(Ordering::Acquire);
    }

    fn begins_with(&self, copy: &[u8]) -> bool {
        let words = self.memory.words(copy.len());
        // The last piece of the copy can be shorter than its word.
        let mut pairs = copy.chunks(WORD).zip(words);
        pairs.all(|(piece, word)| word.starts_with(piece))
    }
}

/// The whole shared memory, mapped so that it can only be read.
struct Mapping {
    address: MEMORY_MAPPED_VIEW_ADDRESS,
    /// How many bytes can be read, in whole pages.
    size: usize,
}

impl Mapping {
    fn open() -> Result<Self, Unavailable> {
        // SAFETY: the name ends with a null.
        let section = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, MEMORY) };
        if section.is_null() {
            return Err(refusal());
        }
        // SAFETY: the handle was opened just now and nobody else owns it.
        Self::of(unsafe { OwnedHandle::from_raw_handle(section) })
    }

    /// Maps the memory behind a handle.
    fn of(section: OwnedHandle) -> Result<Self, Unavailable> {
        // SAFETY: the handle is open. The mapping does not need it any more after this call.
        let address = unsafe { MapViewOfFile(section.as_raw_handle(), FILE_MAP_READ, 0, 0, 0) };
        if address.Value.is_null() {
            return Err(refusal());
        }
        // From here on the memory is unmapped whatever happens.
        let mut mapping = Self { address, size: 0 };

        let mut region = MEMORY_BASIC_INFORMATION::default();
        let length = size_of::<MEMORY_BASIC_INFORMATION>();
        // SAFETY: `region` is writable and has the given length.
        let known = unsafe { VirtualQuery(address.Value, &mut region, length) } == length;
        // Pages that are only reserved cannot be read, and the region ends before the first one.
        if !known || region.State != MEM_COMMIT || region.Protect & PAGE_READONLY == 0 {
            return Err(Unavailable::Damaged("it cannot be read"));
        }
        mapping.size = region.RegionSize.min(MAX_BYTES);
        Ok(mapping)
    }

    /// The words that have the first `length` bytes. Each is read when it is asked for.
    fn words(&self, length: usize) -> impl Iterator<Item = [u8; WORD]> {
        assert!(length <= self.size, "There is no more to read");
        let words = self.address.Value.cast::<u64>();
        (0..length.div_ceil(WORD)).map(move |place| {
            // SAFETY: the memory begins with a page and `size` counts whole pages, so every word up
            // to there is aligned and readable. HWiNFO can write it at the same time. That is why
            // it is read as volatile and no reference to it is ever made.
            let word = unsafe { words.add(place).read_volatile() };
            word.to_ne_bytes()
        })
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: this ends what `of` began. All copies are the callers' own.
        unsafe { UnmapViewOfFile(self.address) };
    }
}

/// HWiNFO's mutex while this thread has it. It never leaves the thread, because it is part of a
/// [`View`], whose pointer keeps that from being sent.
struct Lock {
    mutex: OwnedHandle,
    /// Whether a program ended without giving it back, be it HWiNFO or another reader. This thread
    /// has it all the same.
    was_abandoned: bool,
}

impl Lock {
    /// Takes the mutex if it is free. None if there is none or this user may not have it.
    fn try_take() -> Result<Option<Self>, Unavailable> {
        // SAFETY: the name ends with a null. Windows asks for no other right to use a mutex.
        let mutex = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, MUTEX) };
        if mutex.is_null() {
            return Ok(None);
        }
        // SAFETY: the handle was opened just now and nobody else owns it.
        Self::of(unsafe { OwnedHandle::from_raw_handle(mutex) })
    }

    /// Takes the mutex behind a handle.
    fn of(mutex: OwnedHandle) -> Result<Option<Self>, Unavailable> {
        // SAFETY: the handle is open. With no time to wait the call returns at once.
        let was_abandoned = match unsafe { WaitForSingleObject(mutex.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => false,
            WAIT_ABANDONED => true,
            WAIT_TIMEOUT => return Err(Unavailable::Busy),
            _ => return Ok(None),
        };
        Ok(Some(Self {
            mutex,
            was_abandoned,
        }))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and this thread took the mutex and still has it.
        unsafe { ReleaseMutex(self.mutex.as_raw_handle()) };
    }
}

/// Why the last call failed.
fn refusal() -> Unavailable {
    let code = io::Error::last_os_error().raw_os_error();
    match code.unwrap_or_default() as u32 {
        ERROR_FILE_NOT_FOUND => Unavailable::NotShared,
        ERROR_ACCESS_DENIED => Unavailable::Denied,
        code => Unavailable::Failed(code),
    }
}

/// These make memory and a mutex without a name, so they cannot meet those of HWiNFO.
#[cfg(test)]
mod tests {
    use super::*;
    use std::{mem, ptr, thread};
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::{
            Memory::{CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE},
            Threading::CreateMutexW,
        },
    };

    const PAGE: u32 = 4096;

    #[test]
    fn a_copy_is_compared_byte_by_byte() {
        let (no_file, no_name) = (INVALID_HANDLE_VALUE, ptr::null());
        // SAFETY: without a file and a name this makes new memory.
        let section =
            unsafe { CreateFileMappingW(no_file, ptr::null(), PAGE_READWRITE, 0, PAGE, no_name) };
        assert!(!section.is_null());
        // SAFETY: the handle was made just now and nobody else owns it.
        let section = unsafe { OwnedHandle::from_raw_handle(section) };
        // SAFETY: the handle is open. The mapping does not need it any more after this call.
        let address = unsafe { MapViewOfFile(section.as_raw_handle(), FILE_MAP_WRITE, 0, 0, 0) };
        assert!(!address.Value.is_null());
        // Unmapped at the end of this test.
        let writer = Mapping {
            address,
            size: PAGE as usize,
        };
        let start = writer.address.Value.cast::<u8>();
        let write = |place: usize, byte: u8| {
            assert!(place < writer.size);
            // SAFETY: the place is in the page, which `writer` keeps mapped to be written.
            unsafe { start.add(place).write_volatile(byte) };
        };
        let bytes: Vec<u8> = (1..=200).collect();
        for (place, &byte) in bytes.iter().enumerate() {
            write(place, byte);
        }

        let view = View {
            lock: None,
            memory: Mapping::of(section).unwrap(),
        };
        assert_eq!(view.size(), PAGE as usize);
        assert!(!view.is_locked());
        let mut copy = vec![0xff; 3];
        for length in [0, 1, 8, 13, 200] {
            view.copy(length, &mut copy);
            assert_eq!(copy, bytes[..length]);
            assert!(view.begins_with(&copy));
        }
        // Also those behind the last whole word.
        for place in [0, 7, 8, 198, 199] {
            write(place, 0);
            assert!(!view.begins_with(&bytes), "{place}");
            assert!(view.begins_with(&bytes[..place]), "{place}");
            write(place, bytes[place]);
        }
        assert!(view.begins_with(&bytes));
    }

    #[test]
    fn a_mutex_is_not_waited_for_and_an_abandoned_one_is_told_apart() {
        // SAFETY: without a name this makes a new mutex, which nobody has yet.
        let mutex = unsafe { CreateMutexW(ptr::null(), 0, ptr::null()) };
        assert!(!mutex.is_null());
        // SAFETY: the handle was made just now and nobody else owns it.
        let mutex = unsafe { OwnedHandle::from_raw_handle(mutex) };
        let take = || Lock::of(mutex.try_clone().unwrap());

        // A thread gets a mutex that it already has, so the others have to be asked.
        let lock = take().unwrap().unwrap();
        assert!(!lock.was_abandoned);
        let other = || thread::scope(|scope| scope.spawn(|| take().err()).join().unwrap());
        assert_eq!(other(), Some(Unavailable::Busy));
        drop(lock);
        assert_eq!(other(), None);

        // This one ends without giving it back.
        thread::scope(|scope| {
            let thread = scope.spawn(|| mem::forget(take().unwrap()));
            thread.join().unwrap();
        });
        assert!(take().unwrap().unwrap().was_abandoned);
        assert!(!take().unwrap().unwrap().was_abandoned);
    }
}
