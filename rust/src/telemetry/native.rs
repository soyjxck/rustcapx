//! The calls into Windows and NVIDIA's NVML. Together with `pdh` this is the only unsafe code of
//! the telemetry, and none of the functions it calls changes a setting. The list of GPUs in
//! [`system_info`](crate::system_info) loads its library in the same way.
//!
//! Feature of windows-sys 0.61.2: `Win32_System_SystemInformation`. NVML is loaded with libloading
//! 0.8.9 when a recording starts, so a program that never records does not load it.

use super::{
    gpu::{Identity, LOADER_REDIRECT, Metric, Nvml, Query, Reading, Refusal, available, memory_gb},
    system::PhysicalMemory,
};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use std::{
    ffi::{CStr, OsString, c_char, c_int, c_void},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::null_mut,
};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};

/// The path that a file has in the system directory, whether it is there or not.
fn system_path(name: &str) -> Option<PathBuf> {
    let mut buffer = [0_u16; 512];
    // SAFETY: `buffer` is writable and has the given length.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    // 0 is an error, and a path that does not fit only tells its length.
    let directory = buffer
        .get(..length as usize)
        .filter(|path| !path.is_empty())?;
    Some(PathBuf::from(OsString::from_wide(directory)).join(name))
}

/// Loads a library of the system directory. It is not looked for anywhere else, in particular not
/// in the folder of the program, the current one or those of PATH, and neither are the libraries it
/// needs itself.
pub(crate) fn system_library(name: &str) -> Option<Library> {
    let path = system_path(name)?;
    // SAFETY: only administrators can change the system directory, so this is the library of
    // Windows or of the installed driver, which any program may load and unload.
    unsafe { Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
}

/// The function of a library, None if it does not have it.
///
/// # Safety
/// `F` has to be the type of the function, and the result must not be called without the library.
pub(crate) unsafe fn function<F: Copy>(library: &Library, name: &str) -> Option<F> {
    // SAFETY: the caller answers for the type.
    let function = unsafe { library.get::<F>(name.as_bytes()) }.ok()?;
    Some(*function)
}

/// The physical memory of the PC.
pub(super) fn physical_memory() -> Option<PhysicalMemory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is writable and holds its size.
    let read = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    read.then_some(PhysicalMemory {
        total: status.ullTotalPhys,
        available: status.ullAvailPhys,
    })
}

// The rest follows nvml.h of NVML 13, which NVIDIA publishes with go-nvml and nvidia-settings. Its
// enums have the size of an int.

/// `nvmlDevice_t`. It belongs to a session.
type Handle = *mut c_void;

type Get<T> = unsafe extern "C" fn(Handle, *mut T) -> c_int;
type GetOf = unsafe extern "C" fn(Handle, c_int, *mut u32) -> c_int;
type GetOfFan = unsafe extern "C" fn(Handle, u32, *mut u32) -> c_int;
type GetText = unsafe extern "C" fn(Handle, *mut c_char, u32) -> c_int;

/// The library that the driver of NVIDIA installs.
const NVML: &str = "nvml.dll";

const NVML_SUCCESS: c_int = 0;
const NVML_ERROR_DRIVER_NOT_LOADED: c_int = 9;
/// There is NVIDIA's loader in the system directory, but not the NVML that it should load.
const NVML_ERROR_LIBRARY_NOT_FOUND: c_int = 12;
const NVML_TEMPERATURE_GPU: c_int = 0;
const NVML_CLOCK_GRAPHICS: c_int = 0;
const NVML_CLOCK_MEM: c_int = 2;
/// NVML counts the fans of a card from 0.
const FIRST_FAN: u32 = 0;
/// The longest name or UUID, with its null.
const TEXT_LENGTH: usize = 96;

/// More cards than any PC has, in case the number is wrong.
const MAX_CARDS: u32 = 32;

/// `nvmlPciInfo_t`.
#[repr(C)]
#[derive(Default)]
struct PciInfo {
    _legacy_bus_id: [u8; 16],
    domain: u32,
    bus: u32,
    device: u32,
    _device_id: u32,
    _subsystem_id: u32,
    _bus_id: [u8; 32],
}

/// `nvmlUtilization_t`, in percent.
#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: u32,
    _memory: u32,
}

/// `nvmlMemory_t`, in bytes.
#[repr(C)]
#[derive(Default)]
struct MemoryInfo {
    total: u64,
    _free: u64,
    used: u64,
}

/// `nvmlTemperature_v1_t`. NVML expects its version and the sensor.
#[repr(C)]
struct Temperature {
    _version: u32,
    _sensor: c_int,
    celsius: c_int,
}

impl Default for Temperature {
    fn default() -> Self {
        Self {
            _version: size_of::<Self>() as u32 | (1 << 24),
            _sensor: NVML_TEMPERATURE_GPU,
            celsius: 0,
        }
    }
}

const _: () = assert!(size_of::<PciInfo>() == 68);
const _: () = assert!(size_of::<Utilization>() == 8);
const _: () = assert!(size_of::<MemoryInfo>() == 24);
const _: () = assert!(size_of::<Temperature>() == 12);

/// The functions of NVML that are called. A driver without one of the optional ones only lacks that
/// reading.
struct Functions {
    init: unsafe extern "C" fn() -> c_int,
    shutdown: unsafe extern "C" fn() -> c_int,
    count: unsafe extern "C" fn(*mut u32) -> c_int,
    handle: unsafe extern "C" fn(u32, *mut Handle) -> c_int,
    pci_info: Get<PciInfo>,
    uuid: Option<GetText>,
    name: Option<GetText>,
    utilization: Option<Get<Utilization>>,
    temperature: Option<Get<Temperature>>,
    /// Deprecated since NVML 13. Older drivers have no other.
    old_temperature: Option<GetOf>,
    power: Option<Get<u32>>,
    memory: Option<Get<MemoryInfo>>,
    clock: Option<GetOf>,
    /// The speed that a fan is told to have, not the one that it has. Neither this function nor the
    /// next one sets it.
    fan_speed: Option<GetOfFan>,
    /// Knows only one fan. Older drivers have no other.
    old_fan_speed: Option<Get<u32>>,
}

impl Functions {
    /// None if NVML lacks one that is not optional.
    ///
    /// # Safety
    /// The library has to be NVML, and the functions must not be called without it.
    unsafe fn of(library: &Library) -> Option<Self> {
        // SAFETY: the types are those of nvml.h. The caller answers for the rest.
        unsafe {
            Some(Self {
                init: function(library, "nvmlInit_v2")?,
                shutdown: function(library, "nvmlShutdown")?,
                count: function(library, "nvmlDeviceGetCount_v2")?,
                handle: function(library, "nvmlDeviceGetHandleByIndex_v2")?,
                pci_info: function(library, "nvmlDeviceGetPciInfo_v3")?,
                uuid: function(library, "nvmlDeviceGetUUID"),
                name: function(library, "nvmlDeviceGetName"),
                utilization: function(library, "nvmlDeviceGetUtilizationRates"),
                temperature: function(library, "nvmlDeviceGetTemperatureV"),
                old_temperature: function(library, "nvmlDeviceGetTemperature"),
                power: function(library, "nvmlDeviceGetPowerUsage"),
                memory: function(library, "nvmlDeviceGetMemoryInfo"),
                clock: function(library, "nvmlDeviceGetClockInfo"),
                fan_speed: function(library, "nvmlDeviceGetFanSpeed_v2"),
                old_fan_speed: function(library, "nvmlDeviceGetFanSpeed"),
            })
        }
    }
}

/// An initialized NVML with the cards it had then.
pub(super) struct Session {
    functions: Functions,
    cards: Vec<(Handle, Identity)>,
    /// Unloaded after NVML is shut down.
    _library: Library,
}

impl Session {
    /// Fails without an NVIDIA driver, or with one that cannot be used.
    pub fn open() -> Result<Self, Refusal> {
        // Before anything else, so that the variable does not count on a PC without NVML.
        let path = system_path(NVML).filter(|path| path.is_file());
        if path.is_none() {
            return Err(Refusal::NotInstalled);
        }
        if std::env::var_os(LOADER_REDIRECT).is_some() {
            return Err(Refusal::Redirected);
        }
        let library = system_library(NVML).ok_or(Refusal::Unusable)?;
        // SAFETY: this is NVML, and the session keeps it.
        let functions = unsafe { Functions::of(&library) }.ok_or(Refusal::Unusable)?;
        // SAFETY: this can be called at any time. NVML counts the calls, and dropping the session
        // makes up for this one.
        match unsafe { (functions.init)() } {
            NVML_SUCCESS => {}
            NVML_ERROR_DRIVER_NOT_LOADED => return Err(Refusal::NotRunning),
            NVML_ERROR_LIBRARY_NOT_FOUND => return Err(Refusal::NotInstalled),
            error => return Err(Refusal::Failed(error)),
        }
        let mut session = Self {
            functions,
            cards: Vec::new(),
            _library: library,
        };
        // SAFETY: NVML is initialized, and `to` is writable.
        let count = filled(0, |to| unsafe { (session.functions.count)(to) });
        let places = 0..count.ok_or(Refusal::Silent)?.min(MAX_CARDS);
        session.cards = places.filter_map(|index| session.card(index)).collect();
        Ok(session)
    }

    /// A card without an address is left out, because its readings could not be told from others.
    fn card(&self, index: u32) -> Option<(Handle, Identity)> {
        let functions = &self.functions;
        // SAFETY: NVML is initialized and checks the index, and `to` is writable.
        let card = filled(null_mut(), |to| unsafe { (functions.handle)(index, to) })?;
        let pci = self.get(Some(functions.pci_info), card)?;
        let identity = Identity {
            address: format!("{:04x}:{:02x}:{:02x}.0", pci.domain, pci.bus, pci.device),
            uuid: self.text(functions.uuid, card),
            model: self.text(functions.name, card),
        };
        Some((card, identity))
    }

    // The next four are only called with the handles of this session.

    fn get<T: Default>(&self, query: Option<Get<T>>, card: Handle) -> Option<T> {
        let query = query?;
        // SAFETY: NVML is initialized as long as `self` lives, which is where the handle is from,
        // and `to` is a writable `T`.
        filled(T::default(), |to| unsafe { query(card, to) })
    }

    /// Asks for one of several clocks or sensors.
    fn get_of(&self, query: Option<GetOf>, card: Handle, which: c_int) -> Option<u32> {
        let query = query?;
        // SAFETY: as in `get`.
        filled(0, |to| unsafe { query(card, which, to) })
    }

    /// Asks for the target of the first fan. The description of the newer function says that some
    /// cards do not support it, so the older one gets its turn then too.
    fn fan_target(&self, card: Handle) -> Option<u32> {
        let functions = &self.functions;
        let target = functions.fan_speed.and_then(|query| {
            // SAFETY: as in `get`, and NVML checks the number of the fan.
            filled(0, |to| unsafe { query(card, FIRST_FAN, to) })
        });
        target.or_else(|| self.get(functions.old_fan_speed, card))
    }

    fn text(&self, query: Option<GetText>, card: Handle) -> Option<String> {
        let query = query?;
        // SAFETY: as in `get`, and the text has the given length.
        let text = filled([0_u8; TEXT_LENGTH], |to| unsafe {
            query(card, to.cast(), TEXT_LENGTH as u32)
        })?;
        let text = CStr::from_bytes_until_nul(&text).ok()?;
        Some(text.to_string_lossy().into_owned())
    }
}

impl Nvml for Session {
    fn cards(&self) -> Vec<Identity> {
        let identities = self.cards.iter().map(|(_, identity)| identity.clone());
        identities.collect()
    }

    fn query(&self, place: usize, query: Query, reading: &mut Reading) {
        let Some(&(card, _)) = self.cards.get(place) else {
            return;
        };
        let functions = &self.functions;
        match query {
            Query::Load => {
                let load = self.get(functions.utilization, card).map(|load| load.gpu);
                let load = load.filter(|&percent| percent <= 100);
                reading.set(Metric::Load, load.map(f64::from));
            }
            Query::Temperature => {
                let celsius = match self.get(functions.temperature, card) {
                    Some(sensor) => Some(f64::from(sensor.celsius)),
                    None => self
                        .get_of(functions.old_temperature, card, NVML_TEMPERATURE_GPU)
                        .and_then(available),
                };
                reading.set(Metric::Temperature, celsius);
            }
            Query::Power => {
                let milliwatts = self.get(functions.power, card).and_then(available);
                let watts = milliwatts.map(|milliwatts| milliwatts / 1e3);
                reading.set(Metric::Power, watts);
            }
            Query::Memory => {
                if let Some(memory) = self.get(functions.memory, card) {
                    let [used, total] = memory_gb(memory.used, memory.total);
                    reading.set(Metric::MemoryUsed, used);
                    reading.set(Metric::MemoryTotal, total);
                }
            }
            Query::CoreClock => {
                let clock = self.get_of(functions.clock, card, NVML_CLOCK_GRAPHICS);
                reading.set(Metric::CoreClock, clock.and_then(available));
            }
            Query::MemoryClock => {
                let clock = self.get_of(functions.clock, card, NVML_CLOCK_MEM);
                reading.set(Metric::MemoryClock, clock.and_then(available));
            }
            Query::FanTarget => {
                let target = self.fan_target(card).and_then(available);
                reading.set(Metric::FanTarget, target);
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: this ends what `open` began, and no handle is used afterwards.
        unsafe { (self.functions.shutdown)() };
    }
}

/// Calls a function that fills in `value` and returns that if NVML reports success.
fn filled<T>(mut value: T, call: impl FnOnce(*mut T) -> c_int) -> Option<T> {
    (call(&raw mut value) == NVML_SUCCESS).then_some(value)
}

/// A session with functions that only exist here. NVML is neither loaded nor called.
#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, ptr};

    const NVML_ERROR_NOT_SUPPORTED: c_int = 3;

    /// What the functions answer, None for an error, and which of them were called. Its address is
    /// the handle of the card.
    #[derive(Default)]
    struct Card {
        /// All of it and what is in use, in bytes.
        memory: Option<[u64; 2]>,
        fan_speed: Option<u32>,
        old_fan_speed: Option<u32>,
        calls: RefCell<Vec<&'static str>>,
    }

    /// Answers a call as NVML does.
    ///
    /// # Safety
    /// `card` has to be the address of a [`Card`], and `to` has to be writable.
    unsafe fn answer<T>(
        card: Handle,
        name: &'static str,
        to: *mut T,
        read: fn(&Card) -> Option<T>,
    ) -> c_int {
        // SAFETY: the caller answers for the address.
        let card = unsafe { &*card.cast::<Card>() };
        card.calls.borrow_mut().push(name);
        let Some(value) = read(card) else {
            return NVML_ERROR_NOT_SUPPORTED;
        };
        // SAFETY: the caller answers for this address too.
        unsafe { to.write(value) };
        NVML_SUCCESS
    }

    unsafe extern "C" fn memory(card: Handle, to: *mut MemoryInfo) -> c_int {
        let read = |card: &Card| {
            let [total, used] = card.memory?;
            Some(MemoryInfo {
                total,
                _free: 0,
                used,
            })
        };
        // SAFETY: a session calls this with its card and with room for the answer.
        unsafe { answer(card, "memory", to, read) }
    }

    unsafe extern "C" fn fan_speed(card: Handle, fan: u32, to: *mut u32) -> c_int {
        let name = if fan == 0 { "fan 0" } else { "another fan" };
        // SAFETY: as in `memory`.
        unsafe { answer(card, name, to, |card| card.fan_speed) }
    }

    unsafe extern "C" fn old_fan_speed(card: Handle, to: *mut u32) -> c_int {
        // SAFETY: as in `memory`.
        unsafe { answer(card, "the fan", to, |card| card.old_fan_speed) }
    }

    /// NVML with one card, which has to live longer.
    fn session(card: &Card) -> Session {
        unsafe extern "C" fn done() -> c_int {
            NVML_SUCCESS
        }
        unsafe extern "C" fn no_count(_: *mut u32) -> c_int {
            NVML_ERROR_NOT_SUPPORTED
        }
        unsafe extern "C" fn no_handle(_: u32, _: *mut Handle) -> c_int {
            NVML_ERROR_NOT_SUPPORTED
        }
        unsafe extern "C" fn no_address(_: Handle, _: *mut PciInfo) -> c_int {
            NVML_ERROR_NOT_SUPPORTED
        }
        let identity = Identity {
            address: "0000:01:00.0".to_owned(),
            uuid: None,
            model: None,
        };
        Session {
            functions: Functions {
                init: done,
                shutdown: done,
                count: no_count,
                handle: no_handle,
                pci_info: no_address,
                uuid: None,
                name: None,
                utilization: None,
                temperature: None,
                old_temperature: None,
                power: None,
                memory: Some(memory),
                clock: None,
                fan_speed: Some(fan_speed),
                old_fan_speed: Some(old_fan_speed),
            },
            cards: vec![(ptr::from_ref(card).cast_mut().cast(), identity)],
            // The test program itself, which is loaded anyway.
            _library: Library::this().unwrap(),
        }
    }

    /// What the card tells when it is asked once.
    fn ask(session: &Session, query: Query) -> Reading {
        let mut reading = Reading::default();
        session.query(0, query, &mut reading);
        reading
    }

    #[test]
    fn one_call_tells_the_memory_in_use_and_all_of_it() {
        let card = Card {
            memory: Some([24 << 30, 8 << 30]),
            ..Default::default()
        };
        let told = ask(&session(&card), Query::Memory);
        assert_eq!(told.get(Metric::MemoryUsed), Some(8.0));
        assert_eq!(told.get(Metric::MemoryTotal), Some(24.0));
        assert_eq!(*card.calls.borrow(), ["memory"]);
    }

    #[test]
    fn only_the_first_fan_is_asked_and_the_older_function_stands_in() {
        const NEWER: &[&str] = &["fan 0"];
        const BOTH: &[&str] = &["fan 0", "the fan"];
        for (fan_speed, old_fan_speed, target, calls) in [
            (Some(0), Some(50), Some(0.0), NEWER),
            (Some(115), Some(50), Some(115.0), NEWER),
            (Some(u32::MAX), Some(50), None, NEWER),
            (None, Some(35), Some(35.0), BOTH),
            (None, None, None, BOTH),
        ] {
            let card = Card {
                fan_speed,
                old_fan_speed,
                ..Default::default()
            };
            let told = ask(&session(&card), Query::FanTarget);
            assert_eq!(told.get(Metric::FanTarget), target);
            assert_eq!(*card.calls.borrow(), calls);
        }
    }

    #[test]
    fn a_driver_without_a_function_only_lacks_what_that_tells() {
        let card = Card {
            memory: Some([24 << 30, 8 << 30]),
            fan_speed: Some(30),
            old_fan_speed: Some(40),
            ..Default::default()
        };
        let mut session = session(&card);
        session.functions.fan_speed = None;
        let told = ask(&session, Query::FanTarget);
        assert_eq!(told.get(Metric::FanTarget), Some(40.0));

        session.functions.old_fan_speed = None;
        let told = ask(&session, Query::FanTarget);
        assert_eq!(told.get(Metric::FanTarget), None);
        let told = ask(&session, Query::Memory);
        assert_eq!(told.get(Metric::MemoryTotal), Some(24.0));
        assert_eq!(*card.calls.borrow(), ["the fan", "memory"]);
    }
}
