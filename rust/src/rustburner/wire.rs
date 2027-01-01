//! Local sensor feed v1. Keep the reader independent of drivers and application
//! state. No pointer, length or offset supplied by another process is trusted.
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::atomic::{AtomicU32, Ordering, fence},
};
use windows_sys::Win32::System::Memory::{
    FILE_MAP, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
    UnmapViewOfFile,
};

const MAGIC: u32 = u32::from_le_bytes(*b"RBT1");
const CAPACITY: usize = 600;
const HEADER: usize = 16;
const SLOT: usize = 1024;
const MAX_BYTES: usize = (SLOT - 2) * 4;
const MAP_BYTES: usize = (HEADER + CAPACITY * SLOT) * 4;

pub(super) fn name(index: u32) -> String {
    format!(r"Local\RustBurner.Telemetry.v1.{index}")
}

pub(super) struct View(MEMORY_MAPPED_VIEW_ADDRESS);

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: exactly one view was acquired by map and it is still live.
        unsafe { UnmapViewOfFile(self.0) };
    }
}

impl View {
    fn map(file: &OwnedHandle, access: FILE_MAP) -> io::Result<Self> {
        // SAFETY: map exactly our ABI size. Smaller sections fail here.
        let view = unsafe { MapViewOfFile(file.as_raw_handle(), access, 0, 0, MAP_BYTES) };
        if view.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(view))
    }

    pub(super) fn open(name: &str) -> io::Result<Self> {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the name is terminated. Readers never request write access.
        let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenFileMappingW returned a new handle. The mapped view
        // keeps the section alive independently until UnmapViewOfFile.
        let owned = unsafe { OwnedHandle::from_raw_handle(handle) };
        Self::map(&owned, FILE_MAP_READ)
    }

    fn words(&self) -> &[AtomicU32] {
        // SAFETY: mapped at offset zero, page aligned, MAP_BYTES long and
        // alive throughout the borrow. Every bit pattern is a valid word.
        unsafe { std::slice::from_raw_parts(self.0.Value.cast(), MAP_BYTES / 4) }
    }
}

// A four-byte relaxed load is supported on read-only pages on Windows x86,
// x64 and ARM64. Use an acquire fence after it, never an RMW or a stronger
// load on the read-only mapping.
fn acquire(word: &AtomicU32) -> u32 {
    let value = word.load(Ordering::Relaxed);
    fence(Ordering::Acquire);
    value
}

fn slot(words: &[AtomicU32], sequence: u32) -> &[AtomicU32] {
    let start = HEADER + (sequence as usize - 1) % CAPACITY * SLOT;
    &words[start..start + SLOT]
}

fn read_slot(words: &[AtomicU32], sequence: u32) -> Option<Vec<u8>> {
    let slot = slot(words, sequence);
    if acquire(&slot[0]) != sequence {
        return None;
    }
    let length = slot[1].load(Ordering::Relaxed) as usize;
    if !(1..=MAX_BYTES).contains(&length) {
        return None;
    }
    let mut body = Vec::with_capacity(length.next_multiple_of(4));
    for word in &slot[2..2 + length.div_ceil(4)] {
        body.extend_from_slice(&word.load(Ordering::Relaxed).to_le_bytes());
    }
    body.truncate(length);
    // Detect a writer wrapping onto this slot while we were copying.
    fence(Ordering::Acquire);
    (slot[0].load(Ordering::Relaxed) == sequence).then_some(body)
}

pub(super) fn packets(view: &View, limit: usize) -> io::Result<Vec<Vec<u8>>> {
    let words = view.words();
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid or incomplete sensor feed.",
        )
    };
    if !(1..=CAPACITY).contains(&limit) || acquire(&words[0]) != MAGIC {
        return Err(invalid());
    }
    let result = (0..3).find_map(|_| {
        let head = acquire(&words[1]);
        if head == 0 {
            return None;
        }
        let first = head.saturating_sub(limit as u32 - 1).max(1);
        let items = (first..=head)
            .map(|seq| read_slot(words, seq))
            .collect::<Option<Vec<_>>>()?;
        fence(Ordering::Acquire);
        (acquire(&words[0]) == MAGIC && acquire(&words[1]) >= head).then_some(items)
    });
    result.ok_or_else(invalid)
}
