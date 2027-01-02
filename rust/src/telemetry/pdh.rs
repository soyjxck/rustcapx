//! The performance counters of Windows, read through its library PDH. Reading them changes nothing
//! and needs no administrator rights: whoever is logged on at the PC may do it.
//!
//! Features of windows-sys 0.61.2: `Win32_Foundation`, `Win32_System_Performance`. PDH is loaded
//! with libloading 0.8.9 when a recording starts, so a program that never records does not load it.
//!
//! Sources, all below <https://learn.microsoft.com/windows/win32/>:
//! - The functions: `api/pdh/`, above all `nf-pdh-pdhgetrawcounterarrayw` and
//!   `nf-pdh-pdhcalculatecounterfromrawvalue`
//! - What makes a value valid: `perfctrs/checking-pdh-interface-return-values`
//! - Who may read counters: `perfctrs/limited-user-access-support`

use super::{
    adapters::Counters,
    native::{function, system_library},
    system::IdleTime,
};
use crate::system_info::gpus::{self, Gpu};
use libloading::os::windows::Library;
use std::{
    ptr::{self, null, null_mut},
    slice,
};
use windows_sys::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Performance::{
            PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT, PDH_FMT_COUNTERVALUE,
            PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PDH_RAW_COUNTER,
            PDH_RAW_COUNTER_ITEM_W, PdhAddEnglishCounterW, PdhCalculateCounterFromRawValue,
            PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue,
            PdhGetRawCounterArrayW, PdhOpenQueryW,
        },
    },
    core::PCWSTR,
};

/// The idle time of all processors of all groups. The kernel counts it itself, so PDH loads no
/// library of another program for it. The older `\Processor(_Total)\% Idle Time` was reported to
/// stand still on Windows 11 build 26300, where this one works (netdata issue 23482).
const IDLE_TIME: &str = r"\Processor Information(_Total)\% Idle Time";

/// For how long every engine of every GPU works for every process. The graphics kernel of Windows
/// counts this and the next one itself, so no service has to run for them.
const ENGINES: &str = r"\GPU Engine(*)\Utilization Percentage";

/// The dedicated memory in use of every GPU, in bytes.
const DEDICATED_MEMORY: &str = r"\GPU Adapter Memory(*)\Dedicated Usage";

/// Keeps PDH from cutting off numbers above 100. windows-sys does not have it.
const PDH_FMT_NOCAP100: PDH_FMT = 0x8000;

/// The most that the instances of a counter may take up, in case the size is wrong. That is enough
/// for some 80 000 of them, and a busy PC has a few thousand.
const MAX_BYTES: u32 = 16 << 20;

type OpenQuery = unsafe extern "system" fn(PCWSTR, usize, *mut PDH_HQUERY) -> u32;
type AddCounter = unsafe extern "system" fn(PDH_HQUERY, PCWSTR, usize, *mut PDH_HCOUNTER) -> u32;
type CollectData = unsafe extern "system" fn(PDH_HQUERY) -> u32;
type FormatValue =
    unsafe extern "system" fn(PDH_HCOUNTER, PDH_FMT, *mut u32, *mut PDH_FMT_COUNTERVALUE) -> u32;
type ReadArray =
    unsafe extern "system" fn(PDH_HCOUNTER, *mut u32, *mut u32, *mut PDH_RAW_COUNTER_ITEM_W) -> u32;
type Calculate = unsafe extern "system" fn(
    PDH_HCOUNTER,
    PDH_FMT,
    *const PDH_RAW_COUNTER,
    *const PDH_RAW_COUNTER,
    *mut PDH_FMT_COUNTERVALUE,
) -> u32;
type CloseQuery = unsafe extern "system" fn(PDH_HQUERY) -> u32;

// The compiler compares the types with the declarations of windows-sys. The functions are not
// called through those: Windows would then load pdh.dll with the program, and look into its folder
// first.
const _: OpenQuery = PdhOpenQueryW;
const _: AddCounter = PdhAddEnglishCounterW;
const _: CollectData = PdhCollectQueryData;
const _: FormatValue = PdhGetFormattedCounterValue;
const _: ReadArray = PdhGetRawCounterArrayW;
const _: Calculate = PdhCalculateCounterFromRawValue;
const _: CloseQuery = PdhCloseQuery;

// The buffer for the instances is made of u64.
const _: () = assert!(align_of::<PDH_RAW_COUNTER_ITEM_W>() <= align_of::<u64>());

/// An open query with a single counter. With more of them, PDH would report success although one
/// could not be read.
struct Counter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    collect: CollectData,
    format: FormatValue,
    read_array: ReadArray,
    calculate: Calculate,
    close: CloseQuery,
    /// Unloaded after the query is closed.
    _library: Library,
}

impl Counter {
    /// None if Windows does not have the counter, or if its counters are switched off or damaged.
    /// The path is in English in every language of Windows.
    fn open(path: &str) -> Option<Self> {
        let library = system_library("pdh.dll")?;
        // SAFETY: the types are compared above, and the counter keeps the library.
        let (open, add, collect, format, read_array, calculate, close) = unsafe {
            (
                function::<OpenQuery>(&library, "PdhOpenQueryW")?,
                function::<AddCounter>(&library, "PdhAddEnglishCounterW")?,
                function::<CollectData>(&library, "PdhCollectQueryData")?,
                function::<FormatValue>(&library, "PdhGetFormattedCounterValue")?,
                function::<ReadArray>(&library, "PdhGetRawCounterArrayW")?,
                function::<Calculate>(&library, "PdhCalculateCounterFromRawValue")?,
                function::<CloseQuery>(&library, "PdhCloseQuery")?,
            )
        };

        let mut query = null_mut();
        // SAFETY: `query` is writable. Without a data source the query is about this PC.
        if unsafe { open(null(), 0, &mut query) } != ERROR_SUCCESS {
            return None;
        }
        let mut counter = Self {
            query,
            counter: null_mut(),
            collect,
            format,
            read_array,
            calculate,
            close,
            _library: library,
        };
        let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // SAFETY: the query is open, the path ends with a null and `counter.counter` is writable.
        let added = unsafe { add(query, path.as_ptr(), 0, &mut counter.counter) };
        (added == ERROR_SUCCESS).then_some(counter)
    }

    /// Reads the counter. False if Windows does not answer.
    fn collect(&mut self) -> bool {
        // SAFETY: the query is open as long as `self` lives.
        unsafe { (self.collect)(self.query) == ERROR_SUCCESS }
    }

    /// Reads a counter with a wildcard in its path and writes all instances into a buffer. Returns
    /// how many there are, None if Windows does not answer.
    fn collect_instances(&mut self, buffer: &mut Vec<u64>) -> Option<usize> {
        if !self.collect() {
            return None;
        }
        let mut bytes = 0;
        let mut count = 0;
        // SAFETY: the counter belongs to the open query. With a size of 0, PDH only writes the size
        // that it needs and the number of instances.
        let sized = unsafe { (self.read_array)(self.counter, &mut bytes, &mut count, null_mut()) };
        if sized == ERROR_SUCCESS {
            // There is nothing that would need a buffer.
            return Some(0);
        }
        if sized != PDH_MORE_DATA || bytes > MAX_BYTES {
            return None;
        }

        // The size cannot change before the next collection, which only this thread starts.
        let words = (bytes as usize).div_ceil(size_of::<u64>());
        if buffer.len() < words {
            buffer.resize(words, 0);
        }
        bytes = size_of_val(buffer.as_slice()) as u32;
        let to = buffer.as_mut_ptr().cast();
        // SAFETY: as above, and `to` is writable for the given size and aligned for the instances.
        let read = unsafe { (self.read_array)(self.counter, &mut bytes, &mut count, to) };
        (read == ERROR_SUCCESS).then_some(count as usize)
    }

    /// The number that a raw value of this counter stands for. The counter of a rate also needs the
    /// raw value of an earlier collection.
    fn number(&self, now: &PDH_RAW_COUNTER, earlier: Option<&PDH_RAW_COUNTER>) -> Option<f64> {
        let format = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
        let earlier = earlier.map_or(null(), ptr::from_ref);
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the counter belongs to the open query, `value` is writable and the raw values are
        // only read. The older one comes second and may be null.
        let status = unsafe { (self.calculate)(self.counter, format, now, earlier, &mut value) };
        double(status, &value)
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        // SAFETY: the query is open, and nothing uses it or its counter afterwards.
        unsafe { (self.close)(self.query) };
    }
}

/// Whether PDH vouches for a value, which is new or the same as before.
fn is_valid(status: u32) -> bool {
    [PDH_CSTATUS_VALID_DATA, PDH_CSTATUS_NEW_DATA].contains(&status)
}

/// What PDH answered when it was asked for a double, None if it is not valid.
fn double(status: u32, value: &PDH_FMT_COUNTERVALUE) -> Option<f64> {
    if status != ERROR_SUCCESS || !is_valid(value.CStatus) {
        return None;
    }
    // SAFETY: a successful PDH_FMT_DOUBLE request returned a valid double.
    Some(unsafe { value.Anonymous.doubleValue })
}

/// The counter [`IDLE_TIME`].
pub(super) struct IdleCounter(Counter);

impl IdleCounter {
    /// None if the performance counters are switched off or damaged.
    pub fn open() -> Option<Self> {
        Counter::open(IDLE_TIME).map(Self)
    }
}

impl IdleTime for IdleCounter {
    fn collect(&mut self) -> bool {
        self.0.collect()
    }

    fn percent(&self) -> Option<f64> {
        let Self(idle) = self;
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the counter belongs to the open query, and `value` is writable. The type of the
        // counter is optional.
        let status = unsafe { (idle.format)(idle.counter, PDH_FMT_DOUBLE, null_mut(), &mut value) };
        double(status, &value)
    }
}

/// A counter with a wildcard for its instances, which are all read at once.
///
/// They are taken raw and calculated one by one. If PDH formats all of them itself, a single
/// process that came or went since the last read can make it report an error and no value at all
/// (amd/gaia issue 7012, vulture20/G19Screen pull request 24).
struct Instances {
    counter: Counter,
    /// The instances and, behind them, their names. It is kept for the next read.
    buffer: Vec<u64>,
}

impl Instances {
    fn open(path: &str) -> Option<Self> {
        Some(Self {
            counter: Counter::open(path)?,
            buffer: Vec::new(),
        })
    }

    /// Reads the counter and hands over every valid instance with its name. False if Windows does
    /// not answer.
    fn read(&mut self, mut each: impl FnMut(&Counter, &str, PDH_RAW_COUNTER)) -> bool {
        let Some(count) = self.counter.collect_instances(&mut self.buffer) else {
            return false;
        };
        for item in items(&self.buffer, count) {
            if is_valid(item.RawValue.CStatus)
                && let Some(name) = text(&self.buffer, item.szName)
            {
                each(&self.counter, &name, item.RawValue);
            }
        }
        true
    }
}

/// The instances at the start of a buffer that PDH has filled, but no more than fit into it.
fn items(buffer: &[u64], count: usize) -> &[PDH_RAW_COUNTER_ITEM_W] {
    let count = count.min(size_of_val(buffer) / size_of::<PDH_RAW_COUNTER_ITEM_W>());
    // SAFETY: so many fit into the buffer, which is aligned for them. All of it is initialized, and
    // they consist of numbers and a pointer, for which every pattern of bits is valid.
    unsafe { slice::from_raw_parts(buffer.as_ptr().cast(), count) }
}

/// The text at an address inside a buffer, up to its null. None if it does not lie in there.
fn text(buffer: &[u64], address: *const u16) -> Option<String> {
    let units = size_of_val(buffer) / size_of::<u16>();
    // SAFETY: this is the same memory, which is initialized and needs less alignment for this.
    let units: &[u16] = unsafe { slice::from_raw_parts(buffer.as_ptr().cast(), units) };
    let offset = address.addr().checked_sub(units.as_ptr().addr())?;
    let text = units.get(offset / size_of::<u16>()..)?;
    let end = text.iter().position(|&unit| unit == 0)?;
    Some(String::from_utf16_lossy(&text[..end]))
}

/// The counters of the graphics kernel for all GPUs. One of the two can be missing.
pub(super) struct GpuCounters {
    engines: Option<Instances>,
    memory: Option<Instances>,
}

impl GpuCounters {
    /// None if Windows has neither of them. Opening takes far longer than a read, so it is done
    /// once.
    pub fn open() -> Option<Self> {
        let engines = Instances::open(ENGINES);
        let memory = Instances::open(DEDICATED_MEMORY);
        (engines.is_some() || memory.is_some()).then_some(Self { engines, memory })
    }
}

impl Counters for GpuCounters {
    type Busy = PDH_RAW_COUNTER;

    fn engines(&mut self, mut each: impl FnMut(&str, Self::Busy)) -> bool {
        let Some(engines) = &mut self.engines else {
            return false;
        };
        engines.read(|_, name, busy| each(name, busy))
    }

    fn percent(&self, before: Self::Busy, now: Self::Busy) -> Option<f64> {
        let engines = self.engines.as_ref()?;
        engines.counter.number(&now, Some(&before))
    }

    fn memory(&mut self, mut each: impl FnMut(&str, f64)) {
        let Some(memory) = &mut self.memory else {
            return;
        };
        memory.read(|counter, name, bytes| {
            if let Some(bytes) = counter.number(&bytes, None) {
                each(name, bytes);
            }
        });
    }

    fn gpus(&self) -> Vec<Gpu> {
        gpus::list()
    }
}

/// Buffers as PDH fills them. PDH itself is neither loaded nor called.
#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Performance::{
        PDH_CSTATUS_INVALID_DATA, PDH_CSTATUS_NO_INSTANCE, PDH_FMT_COUNTERVALUE_0, PDH_INVALID_DATA,
    };

    /// Lays out instances like PDH: first all of them, then their names.
    fn filled(instances: &[(&str, i64)]) -> Vec<u64> {
        let names: Vec<Vec<u16>> = instances
            .iter()
            .map(|(name, _)| name.encode_utf16().chain([0]).collect())
            .collect();
        let units: usize = names.iter().map(Vec::len).sum();
        let bytes =
            instances.len() * size_of::<PDH_RAW_COUNTER_ITEM_W>() + units * size_of::<u16>();
        let mut buffer = vec![0_u64; bytes.div_ceil(size_of::<u64>())];

        let first = buffer.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        // SAFETY: the buffer has room for all instances and, behind them, for all names.
        unsafe {
            let mut free = first.add(instances.len()).cast::<u16>();
            for (index, (name, (_, value))) in names.iter().zip(instances).enumerate() {
                first.add(index).write(PDH_RAW_COUNTER_ITEM_W {
                    szName: free,
                    RawValue: PDH_RAW_COUNTER {
                        FirstValue: *value,
                        ..Default::default()
                    },
                });
                free.copy_from_nonoverlapping(name.as_ptr(), name.len());
                free = free.add(name.len());
            }
        }
        buffer
    }

    #[test]
    fn instances_are_read_with_their_names() {
        let instances = [
            ("luid_0x00000000_0x0000D1A3_phys_0", 11 << 30),
            ("", -1),
            ("pid_4_engtype_Größe", 3),
        ];
        let buffer = filled(&instances);
        let read: Vec<(String, i64)> = items(&buffer, instances.len())
            .iter()
            .map(|item| {
                let name = text(&buffer, item.szName).unwrap();
                (name, item.RawValue.FirstValue)
            })
            .collect();
        assert_eq!(
            read,
            instances.map(|(name, value)| (name.to_owned(), value))
        );
    }

    #[test]
    fn a_wrong_number_or_address_does_not_lead_out_of_the_buffer() {
        let buffer = filled(&[("a", 1), ("b", 2)]);
        assert_eq!(items(&buffer, usize::MAX).len(), 2);
        assert!(items(&[], 1).is_empty());

        let start = buffer.as_ptr().cast::<u16>();
        let units = size_of_val(buffer.as_slice()) / size_of::<u16>();
        for address in [
            null(),
            start.wrapping_sub(1),
            start.wrapping_add(units),
            start.wrapping_add(units + 1),
        ] {
            assert_eq!(text(&buffer, address), None);
        }
        // Without a null up to the end.
        let endless = [u64::MAX; 2];
        assert_eq!(text(&endless, endless.as_ptr().cast()), None);
    }

    #[test]
    fn only_a_value_that_pdh_vouches_for_is_a_number() {
        let answer = |status, value_status| {
            let value = PDH_FMT_COUNTERVALUE {
                CStatus: value_status,
                Anonymous: PDH_FMT_COUNTERVALUE_0 { doubleValue: 42.5 },
            };
            double(status, &value)
        };
        assert_eq!(answer(ERROR_SUCCESS, PDH_CSTATUS_VALID_DATA), Some(42.5));
        assert_eq!(answer(ERROR_SUCCESS, PDH_CSTATUS_NEW_DATA), Some(42.5));
        assert_eq!(answer(ERROR_SUCCESS, PDH_CSTATUS_INVALID_DATA), None);
        assert_eq!(answer(ERROR_SUCCESS, PDH_CSTATUS_NO_INSTANCE), None);
        assert_eq!(answer(PDH_INVALID_DATA, PDH_CSTATUS_VALID_DATA), None);
    }
}
