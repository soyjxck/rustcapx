//! The calls into Windows: the performance counter of the logical processors, through the library
//! PDH, and which of them belong together. This is the only unsafe code of the module. It reads and
//! changes nothing, and whoever is logged on at the PC may do that.
//!
//! Features of windows-sys 0.61.2: `Win32_Foundation`, `Win32_System_Performance`,
//! `Win32_System_SystemInformation`. PDH is loaded with libloading 0.8.9 when a recording starts,
//! so a program that never records these loads does not load it for them.
//!
//! Sources, all below <https://learn.microsoft.com/windows/win32/>:
//! - The counter: `api/pdh/nf-pdh-pdhgetrawcounterarrayw`,
//!   `api/pdh/nf-pdh-pdhcalculatecounterfromrawvalue`, and what makes a value valid in
//!   `perfctrs/checking-pdh-interface-return-values`
//! - The processors: `api/sysinfoapi/nf-sysinfoapi-getlogicalprocessorinformationex`,
//!   `api/winnt/ns-winnt-processor_relationship` and `api/winnt/ns-winnt-numa_node_relationship`

use super::{
    Problem, Source,
    loads::Counter,
    topology::{self, Topology},
};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use std::{
    mem::offset_of,
    ptr::{null, null_mut},
    slice,
};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_INSUFFICIENT_BUFFER, ERROR_MOD_NOT_FOUND, ERROR_PROC_NOT_FOUND, ERROR_SUCCESS,
            GetLastError,
        },
        System::{
            Performance::{
                PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT, PDH_FMT_COUNTERVALUE,
                PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PDH_RAW_COUNTER,
                PDH_RAW_COUNTER_ITEM_W, PdhAddEnglishCounterW, PdhCalculateCounterFromRawValue,
                PdhCloseQuery, PdhCollectQueryData, PdhGetRawCounterArrayW, PdhOpenQueryW,
            },
            SystemInformation::{
                GROUP_AFFINITY, GetLogicalProcessorInformationEx, NUMA_NODE_RELATIONSHIP,
                PROCESSOR_RELATIONSHIP, RelationAll, RelationNumaNode, RelationProcessorCore,
                SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
            },
        },
    },
    core::PCWSTR,
};

/// The idle time of every logical processor of all groups, and that of their totals. The kernel
/// counts it itself, so PDH loads no library of another program for it. `\Processor(*)` only knows
/// the processors of one group.
const IDLE_TIME: PCWSTR = windows_sys::w!(r"\Processor Information(*)\% Idle Time");

/// Keeps PDH from cutting off numbers above 100. windows-sys does not have it.
const PDH_FMT_NOCAP100: PDH_FMT = 0x8000;

/// More than Windows can have to tell about 2048 processors, in case a size is wrong.
const MAX_BYTES: u32 = 4 << 20;

type OpenQuery = unsafe extern "system" fn(PCWSTR, usize, *mut PDH_HQUERY) -> u32;
type AddCounter = unsafe extern "system" fn(PDH_HQUERY, PCWSTR, usize, *mut PDH_HCOUNTER) -> u32;
type CollectData = unsafe extern "system" fn(PDH_HQUERY) -> u32;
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
const _: ReadArray = PdhGetRawCounterArrayW;
const _: Calculate = PdhCalculateCounterFromRawValue;
const _: CloseQuery = PdhCloseQuery;

// The buffer for the instances is made of u64.
const _: () = assert!(align_of::<PDH_RAW_COUNTER_ITEM_W>() <= align_of::<u64>());

// `topology` interprets the records of Windows by these numbers.
const _: () = {
    let body = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let of_core = body + offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
    let of_node = body + offset_of!(NUMA_NODE_RELATIONSHIP, GroupCount);
    assert!(of_core == topology::GROUP_COUNT && of_node == topology::GROUP_COUNT);
    let of_core = body + offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
    let of_node = body + offset_of!(NUMA_NODE_RELATIONSHIP, Anonymous);
    assert!(of_core == topology::MASKS && of_node == topology::MASKS);
    let number = body + offset_of!(NUMA_NODE_RELATIONSHIP, NodeNumber);
    assert!(number == topology::NODE_NUMBER);
    assert!(offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size) == topology::SIZE);
    assert!(offset_of!(GROUP_AFFINITY, Group) == topology::GROUP);
    assert!(size_of::<GROUP_AFFINITY>() == topology::MASK_LENGTH);
    assert!(RelationProcessorCore == topology::CORE && RelationNumaNode == topology::NODE);
};

/// Opens the counter and asks which processors belong together. The recording works without the
/// second one, but then nobody knows its cores.
pub(super) fn open() -> Result<Source<IdleTimes>, Problem> {
    Ok(Source {
        counter: IdleTimes::open().map_err(Problem::Unavailable)?,
        topology: describe(),
    })
}

/// Which processors belong together. The error is a sentence without its period.
fn describe() -> Result<Topology, String> {
    let answer = relations().map_err(|code| {
        let text = "Windows could not tell which of them belong together";
        format!("{text} (error 0x{code:08X})")
    })?;
    Topology::parse(&answer).map_err(|what| {
        let text = "What Windows tells about them makes no sense";
        format!("{text}: {what}")
    })
}

/// Everything that Windows knows about the relations of the processors in all groups. The error is
/// that of Windows.
fn relations() -> Result<Vec<u8>, u32> {
    let mut words: Vec<u64> = Vec::new();
    // The first call tells the size. It can change until the next one, but not again and again.
    for _ in 0..4 {
        let mut bytes = size_of_val(words.as_slice()) as u32;
        let to = if words.is_empty() {
            null_mut()
        } else {
            words.as_mut_ptr().cast()
        };
        // SAFETY: `to` is writable for the given size and aligned for the records. Without a buffer
        // Windows only tells the size that it needs.
        if unsafe { GetLogicalProcessorInformationEx(RelationAll, to, &mut bytes) } != 0 {
            let written = words.iter().flat_map(|word| word.to_ne_bytes());
            return Ok(written.take(bytes as usize).collect());
        }
        // SAFETY: this can be called at any time.
        let code = unsafe { GetLastError() };
        if code != ERROR_INSUFFICIENT_BUFFER || bytes > MAX_BYTES {
            return Err(code);
        }
        words.resize((bytes as usize).div_ceil(size_of::<u64>()), 0);
    }
    Err(ERROR_INSUFFICIENT_BUFFER)
}

/// The functions of PDH that are called.
struct Functions {
    open: OpenQuery,
    add: AddCounter,
    collect: CollectData,
    read_array: ReadArray,
    calculate: Calculate,
    close: CloseQuery,
}

impl Functions {
    /// None if the library does not have all of them.
    fn load(library: &Library) -> Option<Self> {
        // SAFETY: the types are compared above, and `IdleTimes` keeps the library for as long as it
        // calls the functions.
        unsafe {
            Some(Self {
                open: function(library, "PdhOpenQueryW")?,
                add: function(library, "PdhAddEnglishCounterW")?,
                collect: function(library, "PdhCollectQueryData")?,
                read_array: function(library, "PdhGetRawCounterArrayW")?,
                calculate: function(library, "PdhCalculateCounterFromRawValue")?,
                close: function(library, "PdhCloseQuery")?,
            })
        }
    }
}

/// The function of a library, None if it does not have it.
///
/// # Safety
/// `F` has to be the type of the function, and the result must not be called without the library.
unsafe fn function<F: Copy>(library: &Library, name: &str) -> Option<F> {
    // SAFETY: the caller answers for the type.
    let function = unsafe { library.get::<F>(name.as_bytes()) }.ok()?;
    Some(*function)
}

/// The counter [`IDLE_TIME`] in a query of its own. With more counters in it, PDH would report
/// success although one could not be read.
pub(super) struct IdleTimes {
    functions: Functions,
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    /// The instances and, behind them, their names. It is kept for the next read.
    buffer: Vec<u64>,
    /// Unloaded after the query is closed.
    _library: Library,
}

impl IdleTimes {
    /// The error is that of Windows, which does not have the counter or whose counters are switched
    /// off or damaged. The name of the counter is English in every language of Windows.
    fn open() -> Result<Self, u32> {
        // SAFETY: only administrators can change the system directory, so this is the library of
        // Windows, which any program may load and unload. With this flag, neither it nor what it
        // needs is looked for anywhere else.
        let library = unsafe { Library::load_with_flags("pdh.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) };
        let library = library.map_err(|_| ERROR_MOD_NOT_FOUND)?;
        let functions = Functions::load(&library).ok_or(ERROR_PROC_NOT_FOUND)?;

        let mut query = null_mut();
        // SAFETY: `query` is writable. Without a data source the query is about this PC.
        succeed(unsafe { (functions.open)(null(), 0, &mut query) })?;
        // From here on the query is closed whatever happens.
        let mut times = Self {
            functions,
            query,
            counter: null_mut(),
            buffer: Vec::new(),
            _library: library,
        };
        // SAFETY: the query is open, the path ends with a null and `times.counter` is writable.
        succeed(unsafe { (times.functions.add)(query, IDLE_TIME, 0, &mut times.counter) })?;
        Ok(times)
    }

    /// Reads all instances into the buffer and returns how many there are.
    fn collect(&mut self) -> Result<usize, u32> {
        // SAFETY: the query is open as long as `self` lives.
        succeed(unsafe { (self.functions.collect)(self.query) })?;
        let read_array = self.functions.read_array;
        let mut bytes = 0;
        let mut count = 0;
        // SAFETY: the counter belongs to the open query. With a size of 0, PDH only writes the size
        // that it needs and the number of instances.
        let sized = unsafe { read_array(self.counter, &mut bytes, &mut count, null_mut()) };
        match sized {
            // There is nothing that would need a buffer.
            ERROR_SUCCESS => return Ok(0),
            PDH_MORE_DATA if bytes <= MAX_BYTES => {}
            code => return Err(code),
        }

        // The size cannot change before the next collection, which only this thread starts.
        let words = (bytes as usize).div_ceil(size_of::<u64>());
        if self.buffer.len() < words {
            self.buffer.resize(words, 0);
        }
        bytes = size_of_val(self.buffer.as_slice()) as u32;
        let to = self.buffer.as_mut_ptr().cast();
        // SAFETY: as above, and `to` is writable for the given size and aligned for the instances.
        succeed(unsafe { read_array(self.counter, &mut bytes, &mut count, to) })?;
        Ok(count as usize)
    }
}

impl Counter for IdleTimes {
    type Idle = PDH_RAW_COUNTER;

    fn read(&mut self, mut each: impl FnMut(&str, Option<Self::Idle>)) -> Result<(), u32> {
        let count = self.collect()?;
        for item in items(&self.buffer, count) {
            if let Some(name) = text(&self.buffer, item.szName) {
                let idle = item.RawValue;
                each(&name, is_valid(idle.CStatus).then_some(idle));
            }
        }
        Ok(())
    }

    fn percent(&self, before: Self::Idle, now: Self::Idle) -> Option<f64> {
        let calculate = self.functions.calculate;
        let format = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the counter belongs to the open query, `value` is writable and the raw values are
        // only read. The older one comes second.
        let status = unsafe { calculate(self.counter, format, &now, &before, &mut value) };
        double(status, &value)
    }
}

impl Drop for IdleTimes {
    fn drop(&mut self) {
        // SAFETY: the query is open, and nothing uses it or its counter afterwards.
        unsafe { (self.functions.close)(self.query) };
    }
}

fn succeed(status: u32) -> Result<(), u32> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(status)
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

/// Buffers as PDH fills them. Windows is not asked for anything.
#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Performance::{
        PDH_CSTATUS_INVALID_DATA, PDH_FMT_COUNTERVALUE_0, PDH_INVALID_DATA,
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
        let instances = [("0,0", 11 << 40), ("0,_Total", -1), ("_Total", 3)];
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
        let buffer = filled(&[("0,0", 1), ("0,1", 2)]);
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
        assert_eq!(answer(PDH_INVALID_DATA, PDH_CSTATUS_VALID_DATA), None);
    }
}
