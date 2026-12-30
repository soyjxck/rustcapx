//! The bytes that HWiNFO shares. Another program wrote them, so every count, size and offset is
//! checked before it is followed, and only a copy is ever interpreted.
//!
//! All numbers are little-endian and nothing is aligned. The header has, by offset:
//!
//! - 0: the signature `HWiS` as long as HWiNFO shares its readings
//! - 4 and 8: the version and the revision of the layout
//! - 12: when the sensors were read last, in seconds of Unix time with 64 bits
//! - 20, 24 and 28: where the sensors begin, the size of one and their count
//! - 32, 36 and 40: the same for the readings
//! - 44: the milliseconds from one poll to the next, if the sensors begin behind it
//!
//! A sensor has its English name at 8. A reading has its type at 0, the place of its sensor at 4,
//! its English label at 12, its unit at 268 and its value at 284 as a 64-bit float. Names and
//! labels have 128 bytes and units 16, with a null at the end of the text. Version 2 added fields
//! behind those of version 1. They repeat the texts that a user can change, which nothing here
//! needs.
//!
//! This follows the accounts of independent readers and not the header of HWiNFO's SDK:
//!
//! - <https://pkg.go.dev/github.com/MatthiasKunnen/hwinfo-go/pkg/hwinfoshmem> on the fields and the
//!   versions
//! - <https://github.com/Seraksab/Hwinfo.SharedMemory.Net> on the offsets and on how HWiNFO
//!   replaces its readings
//! - <https://docs.slawrensen.com/hwinfo-streamdeck/data-sources.html> on the types and on what is
//!   left when the sharing ends

use super::Unavailable;
use encoding_rs::WINDOWS_1252;
use std::{
    borrow::Cow,
    ops::{Range, RangeInclusive},
    slice::ChunksExact,
    time::Duration,
};

/// Memory that another program writes, perhaps at this moment. It can only be copied, because a
/// reference to it would promise that nobody changes it.
pub(super) trait Shared {
    /// How many bytes can be read.
    fn size(&self) -> usize;

    /// Whether nobody can write as long as this exists, and nobody ended in the middle of writing.
    fn is_locked(&self) -> bool;

    /// Replaces the content of `into` by the first `length` bytes. There have to be that many.
    fn copy(&self, length: usize, into: &mut Vec<u8>);

    /// Whether the memory still begins with `copy`. It is read once more for that, but not stored.
    fn begins_with(&self, copy: &[u8]) -> bool;
}

const SIGNATURE: [u8; 4] = *b"HWiS";

/// What takes the place of the signature when HWiNFO stops sharing. It is written as one number, so
/// accounts of it differ in the order of the letters.
const ENDED: [[u8; 4]; 2] = [*b"DEAD", *b"DAED"];

const VERSIONS: RangeInclusive<u32> = 1..=2;

/// The header without the time between two polls, which old versions do not have, and with it.
const HEADER: usize = 44;
const LONG_HEADER: usize = 48;

/// The sizes of a sensor and a reading in version 1. Later versions have larger ones.
const SENSOR: usize = 264;
const READING: usize = 316;

const SENSOR_NAME: Range<usize> = 8..136;
const LABEL: Range<usize> = 12..140;
const UNIT: Range<usize> = 268..284;
const VALUE: usize = 284;

/// Limits that no PC reaches. One with 23 sensors and 490 readings is nothing unusual.
const MAX_SENSORS: usize = 4096;
const MAX_READINGS: usize = 1 << 15;
const MAX_ELEMENT: usize = 4096;

/// No more than this is ever copied.
pub(super) const MAX_BYTES: usize = 16 << 20;

/// An hour. A longer time between two polls is no setting but a broken number.
const MAX_PERIOD_MS: u32 = 3_600_000;

/// A header that fits the memory it was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    pub version: u32,
    pub revision: u32,
    /// When HWiNFO last read its sensors, in whole seconds of Unix time.
    pub polled_s: i64,
    /// The time from one poll to the next, if HWiNFO tells it.
    pub period: Option<Duration>,
    sensors: Table,
    readings: Table,
}

/// Elements of one size in a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Table {
    start: usize,
    end: usize,
    element: usize,
}

/// A reading, as far as it is needed.
pub(super) struct Reading<'a> {
    /// What it measures, as a number of HWiNFO.
    pub kind: u32,
    /// The place of its sensor among all sensors. There may be none.
    pub sensor: usize,
    pub label: Cow<'a, str>,
    pub unit: Cow<'a, str>,
    pub value: f64,
}

/// Copies the header and both tables, and nothing behind them.
///
/// HWiNFO counts its readings from zero again while it replaces them. So a header without readings,
/// or one that changes during the copy, means that it is just writing, and there is no copy.
///
/// With HWiNFO's mutex the header is enough, because nobody writes then. Without it a value can
/// change under the same header, so everything that was copied is compared with the memory again.
/// That finds whatever is written during the copy. It cannot find a HWiNFO that was held up in the
/// middle of its writing before the copy began and until after it. Then some of the readings are
/// still those of the poll before.
pub(super) fn copy(shared: &impl Shared, into: &mut Vec<u8>) -> Result<Header, Unavailable> {
    let size = shared.size().min(MAX_BYTES);
    let mut before = Vec::new();
    shared.copy(size.min(LONG_HEADER), &mut before);
    let header = Header::parse(&before, size)?;
    shared.copy(header.sensors.end.max(header.readings.end), into);
    let unchanged = if shared.is_locked() {
        before.as_slice()
    } else {
        into.as_slice()
    };
    if !into.starts_with(&before) || !shared.begins_with(unchanged) {
        return Err(Unavailable::Busy);
    }
    Ok(header)
}

impl Header {
    /// Checks the first bytes of a memory with `size` bytes.
    fn parse(bytes: &[u8], size: usize) -> Result<Self, Unavailable> {
        let number = |at: usize| u32_at(bytes, at).ok_or(Unavailable::Damaged("it is too small"));

        let signature = number(0)?.to_le_bytes();
        if ENDED.contains(&signature) {
            return Err(Unavailable::Ended);
        }
        // New memory is zero until HWiNFO has written into it.
        if signature == [0; 4] {
            return Err(Unavailable::Busy);
        }
        if signature != SIGNATURE {
            return Err(Unavailable::Damaged("its signature is wrong"));
        }
        let version = number(4)?;
        if !VERSIONS.contains(&version) {
            return Err(Unavailable::UnknownVersion(version));
        }

        let sensors = [number(20)?, number(24)?, number(28)?];
        let readings = [number(32)?, number(36)?, number(40)?];
        if sensors[2] == 0 || readings[2] == 0 {
            return Err(Unavailable::Busy);
        }
        let sensors = Table::check(sensors, SENSOR, MAX_SENSORS, size)?;
        let readings = Table::check(readings, READING, MAX_READINGS, size)?;
        if sensors.start < readings.end && readings.start < sensors.end {
            return Err(Unavailable::Damaged("its tables overlap"));
        }

        let has_period = sensors.start.min(readings.start) >= LONG_HEADER;
        let period_ms = u32_at(bytes, HEADER)
            .filter(|period_ms| has_period && (1..=MAX_PERIOD_MS).contains(period_ms));
        let (low, high) = (number(12)?, number(16)?);
        Ok(Self {
            version,
            revision: number(8)?,
            polled_s: ((u64::from(high) << 32) | u64::from(low)) as i64,
            period: period_ms.map(|period_ms| Duration::from_millis(period_ms.into())),
            sensors,
            readings,
        })
    }

    /// The English names of the sensors in a copy. A sensor stands for a device or a part of one.
    pub fn sensor_names<'a>(&self, copy: &'a [u8]) -> impl Iterator<Item = Cow<'a, str>> {
        let sensors = self.sensors.elements(copy);
        sensors.map(|sensor| text(sensor, SENSOR_NAME))
    }

    pub fn readings<'a>(&self, copy: &'a [u8]) -> impl Iterator<Item = Reading<'a>> {
        let readings = self.readings.elements(copy);
        readings.filter_map(|reading| {
            Some(Reading {
                kind: u32_at(reading, 0)?,
                sensor: u32_at(reading, 4)? as usize,
                label: text(reading, LABEL),
                unit: text(reading, UNIT),
                value: f64_at(reading, VALUE)?,
            })
        })
    }
}

impl Table {
    /// Checks the offset, the size of an element and the count that the header has for a table.
    fn check(
        numbers: [u32; 3],
        min_element: usize,
        max_count: usize,
        size: usize,
    ) -> Result<Self, Unavailable> {
        let [start, element, count] = numbers.map(|number| number as usize);
        if !(min_element..=MAX_ELEMENT).contains(&element) {
            return Err(Unavailable::Damaged("the size of its elements is wrong"));
        }
        if count > max_count {
            return Err(Unavailable::Damaged("it has too many elements"));
        }
        let length = element.checked_mul(count);
        let end = length.and_then(|length| start.checked_add(length));
        match end {
            Some(end) if start >= HEADER && end <= size => Ok(Self {
                start,
                end,
                element,
            }),
            _ => Err(Unavailable::Damaged("a table lies outside of it")),
        }
    }

    fn elements<'a>(&self, copy: &'a [u8]) -> ChunksExact<'a, u8> {
        let table = copy.get(self.start..self.end).unwrap_or_default();
        table.chunks_exact(self.element)
    }
}

/// The text in a field, up to its null or the end of the field.
fn text(element: &[u8], field: Range<usize>) -> Cow<'_, str> {
    let field = element.get(field).unwrap_or_default();
    let end = field.iter().position(|&byte| byte == 0);
    let bytes = &field[..end.unwrap_or(field.len())];
    match str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        // These fields are in the code page of Windows. Whichever that is, English letters are the
        // same, and nothing else is compared.
        Err(_) => WINDOWS_1252.decode_without_bom_handling(bytes).0,
    }
}

// The next two return None behind the end.

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_le_bytes(*bytes))
}

fn f64_at(bytes: &[u8], at: usize) -> Option<f64> {
    let bytes = bytes.get(at..)?.first_chunk::<8>()?;
    Some(f64::from_le_bytes(*bytes))
}
