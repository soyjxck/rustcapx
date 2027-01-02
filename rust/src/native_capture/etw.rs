//! The calls to Windows: Event Tracing for Windows (ETW), the Trace Data Helper (TDH), the
//! performance counter and the target process. All `unsafe` code of the collector is in this file.
//!
//! Every resource belongs to a value that gives it back when it is dropped: the trace session to a
//! [`Controller`], the receiving end with its thread to a [`Consumer`], the process to a
//! [`Target`].
//!
//! Sources, all below <https://learn.microsoft.com/windows/win32/>:
//! - The session: `api/evntrace/nf-evntrace-starttracew`,
//!   `api/evntrace/ns-evntrace-event_trace_properties`, `etw/logging-mode-constants`,
//!   `etw/wnode-header` (the clock), `api/evntrace/nf-evntrace-controltracew`,
//!   `api/evntrace/nf-evntrace-queryalltracesw`
//! - Its filters: `api/evntrace/nf-evntrace-enabletraceex2`,
//!   `api/evntprov/ns-evntprov-event_filter_descriptor`,
//!   `api/evntprov/ns-evntprov-event_filter_event_id`
//! - The receiving end: `api/evntrace/nf-evntrace-opentracew`,
//!   `api/evntrace/nf-evntrace-processtrace`, `api/evntrace/nf-evntrace-closetrace`,
//!   `api/evntrace/nc-evntrace-pevent_record_callback`, `api/evntcons/ns-evntcons-event_header`
//! - The description of an event: `api/tdh/nf-tdh-tdhgetmanifesteventinformation`,
//!   `api/tdh/ns-tdh-trace_event_info`, `api/tdh/ns-tdh-event_property_info`
//! - The end of a process: `api/processthreadsapi/nf-processthreadsapi-getexitcodeprocess`,
//!   `procthread/process-security-and-access-rights`
//!
//! Microsoft's TraceEvent library combines the two filters and the session flags the same way:
//! <https://github.com/microsoft/perfview/blob/main/src/TraceEvent/TraceEventSession.cs>

use super::calls::Runtime;
use super::events::{EVENTS, Event, Field, Identity, Layout, Recorder, Schema};
use super::{FREE_A_SESSION, SessionsTaken, lock, session_owner, timeline::Lost};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::ffi::OsString;
use std::mem::offset_of;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use std::{io, process, ptr, slice};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ACTIVE_CONNECTIONS, ERROR_ALREADY_EXISTS, ERROR_INSUFFICIENT_BUFFER,
    ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, ERROR_NO_SYSTEM_RESOURCES, ERROR_NOACCESS,
    ERROR_SUCCESS, ERROR_TIMEOUT, ERROR_WMI_INSTANCE_NOT_FOUND, STILL_ACTIVE, WAIT_EVENT,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, ENABLE_TRACE_PARAMETERS,
    ENABLE_TRACE_PARAMETERS_VERSION_2, EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_DESCRIPTOR,
    EVENT_ENABLE_PROPERTY_IGNORE_KEYWORD_0, EVENT_FILTER_DESCRIPTOR, EVENT_FILTER_TYPE_EVENT_ID,
    EVENT_FILTER_TYPE_PID, EVENT_HEADER_FLAG_32_BIT_HEADER, EVENT_HEADER_FLAG_64_BIT_HEADER,
    EVENT_PROPERTY_INFO, EVENT_RECORD, EVENT_TRACE_CONTROL, EVENT_TRACE_CONTROL_STOP,
    EVENT_TRACE_INDEPENDENT_SESSION_MODE, EVENT_TRACE_LOGFILEW, EVENT_TRACE_LOGFILEW_0,
    EVENT_TRACE_LOGFILEW_1, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE,
    EVENT_TRACE_STOP_ON_HYBRID_SHUTDOWN, EnableTraceEx2, OpenTraceW,
    PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_RAW_TIMESTAMP,
    PROCESS_TRACE_MODE_REAL_TIME, PROCESSTRACE_HANDLE, ProcessTrace, PropertyHasTags,
    QueryAllTracesW, StartTraceW, TRACE_EVENT_INFO, TRACE_LEVEL_CRITICAL,
    TdhGetManifestEventInformation, WNODE_FLAG_TRACED_GUID,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessId, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    WaitForSingleObject,
};
use windows_sys::core::GUID;

/// The clock type of a session whose time stamps are those of `QueryPerformanceCounter`.
const QPC_CLOCK: u32 = 1;
/// Longer than any name of [`session_name`], in UTF-16 units.
const NAME_UNITS: usize = 128;
/// So many names are tried. A RustCapX that was killed and had the same process ID can have left
/// sessions behind.
const NAME_ATTEMPTS: usize = 16;
/// How long the target may take to confirm that its events are on.
const ENABLE_TIMEOUT_MS: u32 = 1000;
/// `ProcessTrace` returns by itself after the end of the session. If it takes longer than this,
/// closing the trace hurries it up.
const RETURN_WAIT: Duration = Duration::from_millis(250);
/// How long it may then take until its thread is left to itself.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

const NO_RIGHTS: &str = "Windows denied trace access. An administrator account running normally \
                         may still lack access. Use an authorized elevated session or ask your \
                         administrator about Performance Log Users. RustCapX does not change permissions";

/// An error with the words Windows has for a status.
fn failure(what: &str, status: u32) -> anyhow::Error {
    anyhow!("{what}: {}", io::Error::from_raw_os_error(status as i32))
}

/// The time on the clock of the events.
pub(super) fn now() -> i64 {
    let mut ticks = 0;
    // SAFETY: `ticks` outlives the call, which always succeeds since Windows XP.
    unsafe { QueryPerformanceCounter(&mut ticks) };
    ticks
}

/// Ticks per second. They are the same until Windows restarts.
fn frequency() -> i64 {
    let mut frequency = 0;
    // SAFETY: `frequency` outlives the call, which always succeeds since Windows XP.
    unsafe { QueryPerformanceFrequency(&mut frequency) };
    frequency
}

/// The process to record, which is only looked at.
///
/// Windows does not give its ID to another process while the handle is open:
/// <https://devblogs.microsoft.com/oldnewthing/20110107-00/?p=11803>
#[derive(Debug)]
pub(super) struct Target {
    process: OwnedHandle,
}

impl Target {
    pub(super) fn open(pid: u32) -> Result<Self> {
        // The right to wait for its end is worth asking for and not needed. See `has_exited`.
        let process = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE)
            .or_else(|_| open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION));
        let process = match process {
            Ok(process) => process,
            Err(error) if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => {
                bail!("No process with the ID {pid} is running")
            }
            // Without the handle, the ID could pass to another process during the capture.
            Err(error) => bail!("Windows does not let this user look at process {pid}: {error}"),
        };
        // SAFETY: the handle is open. Windows also opens a process for the three numbers after its
        // ID, but no event would carry them.
        let opened = unsafe { GetProcessId(process.as_raw_handle()) };
        let target = Self { process };
        ensure!(
            opened == pid && !target.exited(),
            "No process with the ID {pid} is running"
        );
        Ok(target)
    }

    pub(super) fn exited(&self) -> bool {
        let process = self.process.as_raw_handle();
        // SAFETY: the handle is open. Without the right to wait, the call fails.
        let wait = unsafe { WaitForSingleObject(process, 0) };
        let mut code = 0;
        // SAFETY: the handle is open with the right this needs, and `code` outlives the call.
        let known = unsafe { GetExitCodeProcess(process, &mut code) } != 0;
        has_exited(wait, known.then_some(code))
    }

    /// File name of the executable. Its folder can contain the name of the user, so it is left out.
    pub(super) fn name(&self) -> Option<String> {
        let mut path = vec![0; 32_768];
        let mut length = path.len() as u32;
        // SAFETY: the handle is open, and `path` has room for `length` characters.
        let found = unsafe {
            QueryFullProcessImageNameW(
                self.process.as_raw_handle(),
                PROCESS_NAME_WIN32,
                path.as_mut_ptr(),
                &mut length,
            )
        } != 0;
        if !found {
            return None;
        }
        let path = PathBuf::from(OsString::from_wide(path.get(..length as usize)?));
        Some(path.file_name()?.to_string_lossy().into_owned())
    }
}

/// Whether no process has this ID any more. In doubt one has it.
fn is_gone(pid: u32) -> bool {
    match open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION) {
        Ok(process) => Target { process }.exited(),
        Err(error) => error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32),
    }
}

/// Opens a process with these rights and no others.
fn open_process(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> io::Result<OwnedHandle> {
    // SAFETY: the call takes no pointers.
    let handle = unsafe { OpenProcess(rights, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle was opened just now and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Whether a process has exited, from the result of waiting for it and its exit code.
///
/// The code alone would do for every process but one that exits with 259, which stands for one that
/// still runs. Windows may refuse the right to wait, and then it has to do.
fn has_exited(wait: WAIT_EVENT, code: Option<u32>) -> bool {
    match wait {
        WAIT_OBJECT_0 => true,
        WAIT_TIMEOUT => false,
        _ => code.is_some_and(|code| code != STILL_ACTIVE as u32),
    }
}

/// Reads the event from the manifest of its own provider. It records nothing.
pub(super) fn registered_schema(published: &Layout) -> Result<Schema> {
    let provider = GUID::from_u128(published.runtime.provider());
    let descriptor = EVENT_DESCRIPTOR {
        Id: published.identity.id,
        Version: published.identity.version,
        // The provider's analytic channel, which bit 63 of the keyword stands for as well.
        Channel: 16,
        Level: 0,
        Opcode: published.identity.opcode,
        Task: published.identity.task,
        Keyword: (1 << 63) | EVENTS,
    };
    // Whole words, because the structure has to be aligned like one. 4 KB are plenty.
    let mut words = vec![0_u64; 512];
    for _ in 0..2 {
        let mut size = size_of_val(words.as_slice()) as u32;
        // SAFETY: the pointers refer to values that outlive the call, and `size` is the room behind
        // the third one.
        let status = unsafe {
            TdhGetManifestEventInformation(
                &provider,
                &descriptor,
                words.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match status {
            ERROR_SUCCESS => break,
            // `size` is now what it takes.
            ERROR_INSUFFICIENT_BUFFER => {
                words.resize((size as usize).div_ceil(size_of::<u64>()), 0);
            }
            _ => {
                return Err(failure("Windows does not know the Present event", status));
            }
        }
    }
    let info: Vec<u8> = words.into_iter().flat_map(u64::to_ne_bytes).collect();
    read_schema(&info).context("Windows describes the Present event in an unreadable way")
}

/// Reads a `TRACE_EVENT_INFO` with the fields and names behind it. `None` if anything lies outside.
fn read_schema(info: &[u8]) -> Option<Schema> {
    let u16_at = |offset| bytes_at(info, offset).map(u16::from_ne_bytes);
    let u32_at = |offset| bytes_at(info, offset).map(u32::from_ne_bytes);

    let provider = offset_of!(TRACE_EVENT_INFO, ProviderGuid);
    let provider = GUID {
        data1: u32_at(provider + offset_of!(GUID, data1))?,
        data2: u16_at(provider + offset_of!(GUID, data2))?,
        data3: u16_at(provider + offset_of!(GUID, data3))?,
        data4: bytes_at(info, provider + offset_of!(GUID, data4))?,
    };
    let descriptor = offset_of!(TRACE_EVENT_INFO, EventDescriptor);
    let identity = Identity {
        id: u16_at(descriptor + offset_of!(EVENT_DESCRIPTOR, Id))?,
        version: *info.get(descriptor + offset_of!(EVENT_DESCRIPTOR, Version))?,
        opcode: *info.get(descriptor + offset_of!(EVENT_DESCRIPTOR, Opcode))?,
        task: u16_at(descriptor + offset_of!(EVENT_DESCRIPTOR, Task))?,
    };
    let keywords: [u8; 8] = bytes_at(info, descriptor + offset_of!(EVENT_DESCRIPTOR, Keyword))?;

    // Members of structures come after the top-level fields. Counting them in makes a description
    // that has any fail the comparison with the published one.
    let count = u32_at(offset_of!(TRACE_EVENT_INFO, PropertyCount))?;
    let table = offset_of!(TRACE_EVENT_INFO, EventPropertyInfoArray);
    let mut fields = Vec::new();
    for index in 0..count as usize {
        let field = table + index * size_of::<EVENT_PROPERTY_INFO>();
        let flags = u32_at(field + offset_of!(EVENT_PROPERTY_INFO, Flags))?;
        let values = u16_at(field + offset_of!(EVENT_PROPERTY_INFO, Anonymous2.count))?;
        let name = u32_at(field + offset_of!(EVENT_PROPERTY_INFO, NameOffset))?;
        fields.push(Field {
            name: text_at(info, name as usize)?,
            in_type: u16_at(
                field + offset_of!(EVENT_PROPERTY_INFO, Anonymous1.nonStructType.InType),
            )?,
            // Every other flag stands for a structure, an array, a length or a custom schema.
            scalar: flags & !(PropertyHasTags as u32) == 0 && values == 1,
        });
    }
    Some(Schema {
        provider: guid_bits(&provider),
        identity,
        keywords: u64::from_ne_bytes(keywords),
        fields,
    })
}

fn bytes_at<const N: usize>(info: &[u8], offset: usize) -> Option<[u8; N]> {
    info.get(offset..)?.first_chunk().copied()
}

/// The null-terminated UTF-16 text at an offset. Zero stands for no text.
fn text_at(info: &[u8], offset: usize) -> Option<String> {
    let bytes = info.get(offset..).filter(|_| offset != 0)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_ne_bytes)
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16(&units).ok()
}

/// `EVENT_TRACE_PROPERTIES` with room for the session name, which ETW writes behind it.
#[repr(C)]
struct Properties {
    etw: EVENT_TRACE_PROPERTIES,
    name: [u16; NAME_UNITS],
}

impl Properties {
    /// What every call about a session has to say. The offset of the log file name stays zero: the
    /// session has no log file.
    fn new(session: GUID) -> Self {
        let mut etw = EVENT_TRACE_PROPERTIES::default();
        etw.Wnode.BufferSize = size_of::<Self>() as u32;
        etw.Wnode.Guid = session;
        etw.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        etw.LoggerNameOffset = offset_of!(Self, name) as u32;
        Self {
            etw,
            name: [0; NAME_UNITS],
        }
    }

    /// How the session of a capture is set up. ETW chooses its identifier.
    fn of_a_capture() -> Self {
        let mut properties = Self::new(GUID::default());
        properties.etw.Wnode.ClientContext = QPC_CLOCK;
        // Independent: if this session cannot take an event, other sessions still get it, and the
        // other way round. The last flag keeps a session that was left behind from surviving a
        // shutdown with fast startup.
        properties.etw.LogFileMode = EVENT_TRACE_REAL_TIME_MODE
            | EVENT_TRACE_INDEPENDENT_SESSION_MODE
            | EVENT_TRACE_STOP_ON_HYBRID_SHUTDOWN;
        // Kilobytes per buffer, each good for about 170 calls with their returns. ETW starts with
        // two buffers per processor and may go up to 8 MB.
        properties.etw.BufferSize = 32;
        properties.etw.MaximumBuffers = 256;
        // One second is the minimum automatic flush interval. An active desktop
        // preview can also request earlier delivery from its own worker.
        properties.etw.FlushTimer = 1;
        properties
    }

    /// Covers the name as well, unlike a pointer to the first member.
    fn as_mut_ptr(&mut self) -> *mut EVENT_TRACE_PROPERTIES {
        ptr::from_mut(self).cast()
    }
}

/// A name that says whose session it is and that no other capture of this process has. See
/// [`session_owner`].
fn session_name() -> String {
    static NAMES: AtomicU32 = AtomicU32::new(1);
    let number = NAMES.fetch_add(1, Ordering::Relaxed);
    format!("RustCapX-DXGI-{}-{number}", process::id())
}

/// Asks for something about the session of this name.
fn control(name: &str, guid: GUID, request: EVENT_TRACE_CONTROL) -> (u32, Properties) {
    let mut properties = Properties::new(guid);
    // SAFETY: all pointers refer to values that outlive the call. The name ends with a null, and
    // the properties contain their size. Without a handle, the call goes by the name.
    let status = unsafe {
        ControlTraceW(
            CONTROLTRACE_HANDLE::default(),
            wide(name).as_ptr(),
            properties.as_mut_ptr(),
            request,
        )
    };
    (status, properties)
}

/// The names of all trace sessions that this user may know about.
fn session_names() -> Vec<String> {
    /// As many characters as the name of a session and that of its log file can have.
    const CHARACTERS: usize = 1024;

    #[repr(C)]
    #[derive(Clone)]
    struct Listed {
        etw: EVENT_TRACE_PROPERTIES,
        name: [u16; CHARACTERS],
        log_file: [u16; CHARACTERS],
    }

    let mut blank = Listed {
        etw: EVENT_TRACE_PROPERTIES::default(),
        name: [0; CHARACTERS],
        log_file: [0; CHARACTERS],
    };
    blank.etw.Wnode.BufferSize = size_of::<Listed>() as u32;
    blank.etw.LoggerNameOffset = offset_of!(Listed, name) as u32;
    blank.etw.LogFileNameOffset = offset_of!(Listed, log_file) as u32;

    // Windows runs no more at the same time, unless somebody raised the limit.
    let mut room = 64;
    for _ in 0..2 {
        let mut listed = vec![blank.clone(); room];
        let mut pointers: Vec<*mut EVENT_TRACE_PROPERTIES> = listed
            .iter_mut()
            .map(|session| ptr::from_mut(session).cast())
            .collect();
        let mut count = 0;
        // SAFETY: there are as many pointers as the call is told. Each leads to a structure of its
        // own that contains its size, and all of them outlive the call.
        let status =
            unsafe { QueryAllTracesW(pointers.as_mut_ptr(), pointers.len() as u32, &mut count) };
        let count = count as usize;
        match status {
            ERROR_MORE_DATA if count > room => room = count,
            ERROR_SUCCESS | ERROR_MORE_DATA => {
                let names = listed.iter().take(count).map(|session| {
                    let units = session.name.iter().copied().take_while(|unit| *unit != 0);
                    String::from_utf16_lossy(&units.collect::<Vec<_>>())
                });
                return names.collect();
            }
            _ => break,
        }
    }
    Vec::new()
}

/// Ends the sessions of every RustCapX that was killed. Each would keep one of the eight places
/// that a provider has, until Windows restarts.
///
/// No session of a program that still runs is ended, and none whose process ID another program has
/// by now. What Windows does not let this user list or end stays as it is.
pub(super) fn end_abandoned() {
    for name in abandoned(session_names(), is_gone) {
        control(&name, GUID::default(), EVENT_TRACE_CONTROL_STOP);
    }
}

fn abandoned(mut names: Vec<String>, is_gone: impl Fn(u32) -> bool) -> Vec<String> {
    names.retain(|name| session_owner(name).is_some_and(&is_gone));
    names
}

/// The trace session of one capture. It ends when this is dropped.
pub(super) struct Controller {
    /// Used only to switch the event on, right after the start. Once a session has ended, its
    /// handle is no longer valid and may stand for another one.
    handle: CONTROLTRACE_HANDLE,
    guid: GUID,
    name: String,
    running: bool,
}

impl Controller {
    /// Starts a new session, after those that a killed RustCapX left behind were ended. Any other
    /// one that exists is never opened, changed or ended.
    pub(super) fn start() -> Result<Self> {
        end_abandoned();
        for _ in 0..NAME_ATTEMPTS {
            if let Some(session) = Self::start_as(session_name())? {
                return Ok(session);
            }
        }
        bail!("Trace sessions with all names RustCapX tried exist already. {FREE_A_SESSION}")
    }

    /// `None` if a session already has the name.
    fn start_as(name: String) -> Result<Option<Self>> {
        let mut properties = Properties::of_a_capture();
        let mut handle = CONTROLTRACE_HANDLE::default();
        // SAFETY: all pointers refer to values that outlive the call. The name ends with a null
        // and fits behind the properties, whose size they contain.
        let status =
            unsafe { StartTraceW(&mut handle, wide(&name).as_ptr(), properties.as_mut_ptr()) };
        match status {
            ERROR_SUCCESS => Ok(Some(Self {
                handle,
                guid: properties.etw.Wnode.Guid,
                name,
                running: true,
            })),
            ERROR_ALREADY_EXISTS => Ok(None),
            ERROR_ACCESS_DENIED => bail!(NO_RIGHTS),
            ERROR_NO_SYSTEM_RESOURCES => Err(SessionsTaken(format!(
                "Windows has no room for another trace session. {FREE_A_SESSION}"
            ))
            .into()),
            _ => Err(failure("The trace session could not be started", status)),
        }
    }

    /// Lets only the chosen events of this provider in one process into the session.
    /// Returns whether the process confirmed it in time.
    ///
    /// ETW does not keep the process ID. It switches the events on where the runtime is loaded right
    /// now, so a process that loads it later stays silent.
    pub(super) fn enable(&self, pid: u32, runtime: Runtime, events: &[u16]) -> Result<bool> {
        ensure!(!events.is_empty(), "No Present events were selected");
        let processes = [pid];
        let ids = event_ids(events);
        let mut filters = [
            filter(EVENT_FILTER_TYPE_PID, &processes),
            filter(EVENT_FILTER_TYPE_EVENT_ID, &ids),
        ];
        let parameters = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableProperty: EVENT_ENABLE_PROPERTY_IGNORE_KEYWORD_0,
            ControlFlags: 0,
            SourceId: self.guid,
            FilterDescCount: filters.len() as u32,
            EnableFilterDesc: filters.as_mut_ptr(),
        };
        // SAFETY: the pointers, also those inside the parameters and filters, refer to values that
        // outlive the call.
        let status = unsafe {
            EnableTraceEx2(
                self.handle,
                &GUID::from_u128(runtime.provider()),
                EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                // The events have the level 0 and pass every limit. This is the lowest one.
                TRACE_LEVEL_CRITICAL as u8,
                EVENTS,
                0,
                ENABLE_TIMEOUT_MS,
                &parameters,
            )
        };
        match status {
            ERROR_SUCCESS => Ok(true),
            // The change goes on in the background.
            ERROR_TIMEOUT => Ok(false),
            ERROR_ACCESS_DENIED => bail!(NO_RIGHTS),
            ERROR_NO_SYSTEM_RESOURCES => Err(SessionsTaken(
                "Eight trace sessions record it already, the most Windows allows".to_owned(),
            )
            .into()),
            _ => Err(failure(
                "The Present events could not be switched on",
                status,
            )),
        }
    }

    /// Ask for earlier delivery to the desktop, leaving the automatic timer in place.
    /// A refused request only costs freshness. Never retry with a stale trace handle.
    #[cfg(feature = "desktop")]
    pub(super) fn flush_preview(&self) -> bool {
        use windows_sys::Win32::System::Diagnostics::Etw::EVENT_TRACE_CONTROL_FLUSH;
        // No ETW callback, recorder lock or UI thread waits on this call.
        self.running && control(&self.name, self.guid, EVENT_TRACE_CONTROL_FLUSH).0 == ERROR_SUCCESS
    }

    /// Ends the session. ETW still delivers what its buffers hold. Returns its count of losses, or
    /// nothing if the session had ended before.
    pub(super) fn stop(&mut self) -> Result<Option<Lost>> {
        if !self.running {
            return Ok(None);
        }
        let (status, properties) = control(&self.name, self.guid, EVENT_TRACE_CONTROL_STOP);
        let lost = match status {
            ERROR_SUCCESS => Some(Lost {
                events: properties.etw.EventsLost,
                buffers: properties
                    .etw
                    .RealTimeBuffersLost
                    .saturating_add(properties.etw.LogBuffersLost),
            }),
            // Ended by this call, which then had no room for the counters; ending already; ended by
            // another program.
            ERROR_MORE_DATA | ERROR_ACTIVE_CONNECTIONS | ERROR_WMI_INSTANCE_NOT_FOUND => None,
            _ => {
                let what = format!(
                    "The trace session {} could not be ended and may run until Windows restarts",
                    self.name
                );
                return Err(failure(&what, status));
            }
        };
        self.running = false;
        Ok(lost)
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // Also the second attempt if `stop` failed. Nobody is left to hear about an error.
        let _ = self.stop();
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Describes the filter in `data`, which has to outlive the call that gets the description.
fn filter<T>(kind: u32, data: &[T]) -> EVENT_FILTER_DESCRIPTOR {
    EVENT_FILTER_DESCRIPTOR {
        Ptr: data.as_ptr() as u64,
        Size: size_of_val(data) as u32,
        Type: kind,
    }
}

/// An `EVENT_FILTER_EVENT_ID` that lets these events in. Windows declares it with room for a single
/// identifier and expects the size to fit their number.
fn event_ids(events: &[u16]) -> Vec<u16> {
    // FilterIn with the reserved byte behind it, and the count.
    let mut data = vec![u16::from_ne_bytes([1, 0]), events.len() as u16];
    data.extend(events);
    data
}

/// The receiving end of a session. ETW allows closing it while events are still being delivered,
/// and then stops delivering them.
struct Trace(PROCESSTRACE_HANDLE);

impl Drop for Trace {
    fn drop(&mut self) {
        // SAFETY: the handle is from `OpenTraceW` and is closed nowhere else. The result only tells
        // whether `ProcessTrace` still runs.
        unsafe { CloseTrace(self.0) };
    }
}

/// Receives the events of a session on a thread of its own and files them in a recorder.
pub(super) struct Consumer {
    trace: Option<Trace>,
    thread: Option<JoinHandle<()>>,
    returned: Receiver<u32>,
    /// What `ProcessTrace` returned.
    status: Option<u32>,
    /// Ticks per second in the time stamps of the events.
    pub frequency: i64,
}

impl Consumer {
    pub(super) fn attach(session: &Controller, recorder: Arc<Mutex<Recorder>>) -> Result<Self> {
        let mut name = wide(&session.name);
        let mut source = EVENT_TRACE_LOGFILEW {
            LoggerName: name.as_mut_ptr(),
            Anonymous1: EVENT_TRACE_LOGFILEW_0 {
                ProcessTraceMode: PROCESS_TRACE_MODE_REAL_TIME
                    | PROCESS_TRACE_MODE_EVENT_RECORD
                    | PROCESS_TRACE_MODE_RAW_TIMESTAMP,
            },
            Anonymous2: EVENT_TRACE_LOGFILEW_1 {
                EventRecordCallback: Some(on_event),
            },
            Context: Arc::as_ptr(&recorder).cast_mut().cast(),
            ..Default::default()
        };
        // SAFETY: `source` and `name` outlive the call. The thread below keeps the recorder and the
        // name for as long as ETW may use them.
        let handle = unsafe { OpenTraceW(&mut source) };
        // INVALID_PROCESSTRACE_HANDLE is as wide as a pointer.
        if handle.Value == usize::MAX as u64 {
            let error = io::Error::last_os_error();
            bail!("The events of the trace session cannot be received: {error}");
        }
        let trace = Trace(handle);

        // Real-time sessions may leave the type of the clock and its frequency at zero.
        let (clock, reported) = (
            source.LogfileHeader.ReservedFlags,
            source.LogfileHeader.PerfFreq,
        );
        let frequency = frequency();
        let as_asked = clock <= QPC_CLOCK && (reported == 0 || reported == frequency);
        ensure!(
            as_asked,
            "The trace session does not use the performance counter as its clock"
        );

        let (sender, returned) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("native-capture-events".to_owned())
            .spawn(move || {
                // SAFETY: the array has one handle, which is open or, if the capture was given up
                // in the meantime, refused. The callback uses the recorder, which this thread owns.
                let status = unsafe { ProcessTrace(&handle, 1, ptr::null(), ptr::null()) };
                drop((recorder, name));
                // Without a receiver nobody waits for this thread anymore.
                let _ = sender.send(status);
            })
            .context("Could not start the thread that receives the events")?;
        Ok(Self {
            trace: Some(trace),
            thread: Some(thread),
            returned,
            status: None,
            frequency,
        })
    }

    /// Whether ETW delivers no more events. Waits for that, but no longer than told.
    pub(super) fn ended(&mut self, patience: Duration) -> bool {
        if self.status.is_none() {
            self.status = match self.returned.recv_timeout(patience) {
                Ok(status) => Some(status),
                Err(RecvTimeoutError::Timeout) => None,
                // Only a panic ends the thread without a word.
                Err(RecvTimeoutError::Disconnected) => Some(ERROR_NOACCESS),
            };
        }
        self.status.is_some()
    }

    /// The error that ended the delivery, if it was one.
    pub(super) fn error(&self) -> Option<anyhow::Error> {
        let status = self.status.filter(|status| *status != ERROR_SUCCESS)?;
        Some(failure("Windows stopped delivering trace events", status))
    }

    /// Ends the delivery and its thread. Has to follow the end of the session, which normally takes
    /// care of both.
    pub(super) fn close(&mut self) {
        let Some(trace) = self.trace.take() else {
            return;
        };
        self.ended(RETURN_WAIT);
        drop(trace);
        if self.ended(CLOSE_WAIT)
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
        // A thread that still runs is left to itself. All that the callback uses belongs to it.
    }
}

impl Drop for Consumer {
    fn drop(&mut self) {
        self.close();
    }
}

/// ETW calls this for every event, on the thread that is in `ProcessTrace`.
unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    // SAFETY: ETW passes a record that is valid until this function returns.
    let record = unsafe { record.as_ref() };
    let Some(record) = record else { return };
    // SAFETY: this is the context given to `OpenTraceW`. It points to a recorder that the thread
    // keeps until `ProcessTrace` has returned.
    let recorder = unsafe { record.UserContext.cast::<Mutex<Recorder>>().as_ref() };
    let Some(recorder) = recorder else { return };
    // A panic that got out of here would end the process, and nobody would end the session.
    let filed = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the record comes from ETW, so its members describe its data.
        let event = unsafe { read_event(record) };
        lock(recorder).record(&event);
    }));
    if filed.is_err() {
        lock(recorder).fault = Some("A trace event could not be processed");
    }
}

/// The parts of an event that the capture interprets.
///
/// # Safety
///
/// `UserData` has to be null or point to `UserDataLength` bytes.
unsafe fn read_event(record: &EVENT_RECORD) -> Event<'_> {
    let header = &record.EventHeader;
    let descriptor = &header.EventDescriptor;
    let flags = u32::from(header.Flags);
    let payload: &[u8] = if record.UserData.is_null() {
        &[]
    } else {
        // SAFETY: the caller vouches for both members.
        unsafe {
            slice::from_raw_parts(
                record.UserData.cast::<u8>(),
                usize::from(record.UserDataLength),
            )
        }
    };
    Event {
        provider: guid_bits(&header.ProviderId),
        identity: Identity {
            id: descriptor.Id,
            version: descriptor.Version,
            opcode: descriptor.Opcode,
            task: descriptor.Task,
        },
        pid: header.ProcessId,
        thread: header.ThreadId,
        qpc: header.TimeStamp,
        pointer: match flags & (EVENT_HEADER_FLAG_64_BIT_HEADER | EVENT_HEADER_FLAG_32_BIT_HEADER) {
            EVENT_HEADER_FLAG_64_BIT_HEADER => 8,
            EVENT_HEADER_FLAG_32_BIT_HEADER => 4,
            _ => 0,
        },
        payload,
    }
}

/// The reverse of [`GUID::from_u128`].
fn guid_bits(guid: &GUID) -> u128 {
    (u128::from(guid.data1) << 96)
        | (u128::from(guid.data2) << 80)
        | (u128::from(guid.data3) << 64)
        | u128::from(u64::from_be_bytes(guid.data4))
}

/// Only the ignored test calls Windows. The others hand synthetic structures to this module.
#[cfg(test)]
mod tests {
    use super::super::NativeCapture;
    use super::super::calls::{Call, Present, Return};
    use super::super::events::{
        D3D9, D3D9_START, D3D9_STOP, DXGI, LOST_EVENT, PRESENT_START, PRESENT_STOP, Providers,
    };
    use super::*;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::WAIT_FAILED;
    use windows_sys::Win32::System::Diagnostics::Etw::{
        EVENT_DATA_DESCRIPTOR, EVENT_FILTER_EVENT_ID, EVENT_HEADER, EventRegister, EventUnregister,
        EventWrite, REGHANDLE,
    };

    const PID: u32 = 4711;
    const THREAD: u32 = 815;

    fn recorder() -> Mutex<Recorder> {
        let mut recorder = Recorder::new(PID, 10, Providers::BOTH);
        recorder.ledger.begin(0, i64::MAX);
        Mutex::new(recorder)
    }

    fn frames(recorder: Mutex<Recorder>) -> Vec<Call> {
        recorder.into_inner().unwrap().ledger.close().frames
    }

    /// The header of a `Present_Start`.
    fn header(provider: u128, flags: u32) -> EVENT_HEADER {
        EVENT_HEADER {
            Flags: flags as u16,
            ProcessId: PID,
            ThreadId: THREAD,
            TimeStamp: 123_456_789,
            ProviderId: GUID::from_u128(provider),
            EventDescriptor: EVENT_DESCRIPTOR {
                Id: 42,
                Version: 0,
                Channel: 16,
                Level: 0,
                Opcode: 1,
                Task: 9,
                Keyword: 0x8000_0000_0000_0002,
            },
            ..Default::default()
        }
    }

    /// The header of the `Present_Stop` that follows 500 ticks later.
    fn return_header(flags: u32) -> EVENT_HEADER {
        let mut header = header(DXGI, flags);
        header.TimeStamp += 500;
        header.EventDescriptor.Id = 43;
        header.EventDescriptor.Opcode = 2;
        header
    }

    /// Hands an event to the callback the way ETW does.
    fn deliver(recorder: &Mutex<Recorder>, header: EVENT_HEADER, payload: &mut [u8]) {
        let mut record = EVENT_RECORD {
            EventHeader: header,
            UserDataLength: payload.len() as u16,
            UserData: payload.as_mut_ptr().cast(),
            UserContext: ptr::from_ref(recorder).cast_mut().cast(),
            ..Default::default()
        };
        // SAFETY: the record and everything it points to outlive the call.
        unsafe { on_event(&mut record) };
    }

    fn put(info: &mut [u8], offset: usize, value: &[u8]) {
        info[offset..offset + value.len()].copy_from_slice(value);
    }

    /// A description laid out as TDH returns it: the structure, the table of fields, their names.
    fn description(layout: &Layout) -> Vec<u8> {
        let Layout {
            runtime,
            identity,
            fields,
        } = layout;
        let table = offset_of!(TRACE_EVENT_INFO, EventPropertyInfoArray);
        let mut info = vec![0_u8; table + fields.len() * size_of::<EVENT_PROPERTY_INFO>()];
        let offset = offset_of!(TRACE_EVENT_INFO, ProviderGuid);
        let guid = GUID::from_u128(runtime.provider());
        put(&mut info, offset, &guid.data1.to_ne_bytes());
        put(&mut info, offset + 4, &guid.data2.to_ne_bytes());
        put(&mut info, offset + 6, &guid.data3.to_ne_bytes());
        put(&mut info, offset + 8, &guid.data4);
        let descriptor = offset_of!(TRACE_EVENT_INFO, EventDescriptor);
        let (id, task) = (identity.id.to_ne_bytes(), identity.task.to_ne_bytes());
        for (offset, value) in [
            (offset_of!(EVENT_DESCRIPTOR, Id), &id[..]),
            (offset_of!(EVENT_DESCRIPTOR, Version), &[identity.version]),
            (offset_of!(EVENT_DESCRIPTOR, Opcode), &[identity.opcode]),
            (offset_of!(EVENT_DESCRIPTOR, Task), &task),
            (
                offset_of!(EVENT_DESCRIPTOR, Keyword),
                &0x8000_0000_0000_0002_u64.to_ne_bytes(),
            ),
        ] {
            put(&mut info, descriptor + offset, value);
        }
        let count = (fields.len() as u32).to_ne_bytes();
        put(
            &mut info,
            offset_of!(TRACE_EVENT_INFO, PropertyCount),
            &count,
        );
        put(
            &mut info,
            offset_of!(TRACE_EVENT_INFO, TopLevelPropertyCount),
            &count,
        );
        for (index, (name, in_type)) in fields.iter().enumerate() {
            let field = table + index * size_of::<EVENT_PROPERTY_INFO>();
            let name_offset = (info.len() as u32).to_ne_bytes();
            put(
                &mut info,
                field + offset_of!(EVENT_PROPERTY_INFO, NameOffset),
                &name_offset,
            );
            // The input type is the first member of its union.
            put(
                &mut info,
                field + offset_of!(EVENT_PROPERTY_INFO, Anonymous1),
                &in_type.to_ne_bytes(),
            );
            put(
                &mut info,
                field + offset_of!(EVENT_PROPERTY_INFO, Anonymous2),
                &1_u16.to_ne_bytes(),
            );
            info.extend(wide(name).into_iter().flat_map(u16::to_ne_bytes));
        }
        info
    }

    #[test]
    fn the_callback_files_calls_of_both_pointer_sizes() {
        // An address, no flags, sync interval 1, no rectangles.
        let mut long = [0_u8; 24];
        long[..8].copy_from_slice(&0x1F2_E6D5_C4B0_u64.to_le_bytes());
        long[12] = 1;
        let mut short = [0_u8; 20];
        short[..4].copy_from_slice(&0x0A1B_2C3D_u32.to_le_bytes());
        short[8] = 1;
        for (flags, payload, swap_chain) in [
            (
                EVENT_HEADER_FLAG_64_BIT_HEADER,
                &mut long[..],
                0x1F2_E6D5_C4B0,
            ),
            (EVENT_HEADER_FLAG_32_BIT_HEADER, &mut short[..], 0x0A1B_2C3D),
        ] {
            let recorder = recorder();
            deliver(&recorder, header(DXGI, flags), payload);
            deliver(&recorder, return_header(flags), &mut [0; 4]);
            assert_eq!(lock(&recorder).fault, None);
            let present = Present {
                runtime: Runtime::Dxgi,
                qpc: 123_456_789,
                swap_chain,
                thread: THREAD,
                flags: 0,
                sync_interval: Some(1),
                losses: 0,
            };
            let returned = Some(Return {
                runtime: Runtime::Dxgi,
                qpc: 123_457_289,
                thread: THREAD,
                result: 0,
                losses: 0,
            });
            assert_eq!(frames(recorder), [Call { present, returned }]);
        }
    }

    #[test]
    fn the_callback_refuses_a_start_without_one_clear_pointer_size() {
        for flags in [
            0,
            EVENT_HEADER_FLAG_32_BIT_HEADER | EVENT_HEADER_FLAG_64_BIT_HEADER,
        ] {
            let recorder = recorder();
            deliver(&recorder, header(DXGI, flags), &mut [0; 24]);
            assert!(lock(&recorder).fault.is_some());
            assert!(frames(recorder).is_empty());
        }
    }

    #[test]
    fn the_callback_counts_loss_notices() {
        let recorder = recorder();
        let mut notice = header(LOST_EVENT, EVENT_HEADER_FLAG_64_BIT_HEADER);
        notice.EventDescriptor = EVENT_DESCRIPTOR {
            Opcode: 32,
            ..Default::default()
        };
        deliver(&recorder, notice, &mut []);
        assert_eq!(lock(&recorder).losses, 1);
    }

    #[test]
    fn the_callback_survives_missing_pointers() {
        // SAFETY: the callback checks for null.
        unsafe { on_event(ptr::null_mut()) };
        let mut record = EVENT_RECORD::default();
        // SAFETY: the record outlives the call, and it has no context.
        unsafe { on_event(&mut record) };

        let recorder = recorder();
        let mut record = EVENT_RECORD {
            EventHeader: header(DXGI, EVENT_HEADER_FLAG_64_BIT_HEADER),
            // Without data the length means nothing.
            UserDataLength: 24,
            UserContext: ptr::from_ref(&recorder).cast_mut().cast(),
            ..Default::default()
        };
        // SAFETY: the record and its context outlive the call.
        unsafe { on_event(&mut record) };
        assert!(lock(&recorder).fault.is_some());
    }

    #[test]
    fn reads_the_descriptions_of_both_runtimes() {
        for layout in [&PRESENT_START, &PRESENT_STOP, &D3D9_START, &D3D9_STOP] {
            let schema = read_schema(&description(layout)).unwrap();
            assert!(schema.matches(layout), "{schema:?}");
            assert_eq!(schema.keywords, 0x8000_0000_0000_0002);
        }

        // The same identity with fewer fields.
        let fewer = Layout {
            fields: &PRESENT_START.fields[..3],
            ..PRESENT_START
        };
        let schema = read_schema(&description(&fewer)).unwrap();
        assert_eq!(schema.fields.len(), 3);
        assert!(!schema.matches(&PRESENT_START));
    }

    #[test]
    fn a_field_that_is_no_single_value_is_recognized() {
        let table = offset_of!(TRACE_EVENT_INFO, EventPropertyInfoArray);
        let flags = table + offset_of!(EVENT_PROPERTY_INFO, Flags);
        let count = table + offset_of!(EVENT_PROPERTY_INFO, Anonymous2);
        // PropertyStruct, PropertyParamLength, PropertyParamCount, PropertyParamFixedLength,
        // PropertyParamFixedCount, PropertyHasCustomSchema
        for flag in [0x1_u32, 0x2, 0x4, 0x10, 0x20, 0x80] {
            let mut info = description(&PRESENT_START);
            put(&mut info, flags, &flag.to_ne_bytes());
            let schema = read_schema(&info).unwrap();
            assert!(!schema.fields[0].scalar, "{flag:#x}");
            assert!(!schema.matches(&PRESENT_START), "{flag:#x}");
        }
        let mut info = description(&PRESENT_START);
        put(&mut info, count, &2_u16.to_ne_bytes());
        let schema = read_schema(&info).unwrap();
        assert!(!schema.matches(&PRESENT_START));

        // A tag says nothing about the layout.
        let mut info = description(&PRESENT_START);
        put(&mut info, flags, &(PropertyHasTags as u32).to_ne_bytes());
        let schema = read_schema(&info).unwrap();
        assert!(schema.matches(&PRESENT_START));
    }

    #[test]
    fn a_description_that_points_outside_is_refused() {
        let info = description(&PRESENT_START);
        // The names are at the end, so every cut takes away something that is needed or changes a
        // name.
        for length in 0..info.len() - 2 {
            let schema = read_schema(&info[..length]);
            let matches = schema.is_some_and(|schema| schema.matches(&PRESENT_START));
            assert!(!matches, "{length} of {} bytes", info.len());
        }
        for name_offset in [0, info.len() as u32 + 1, u32::MAX] {
            let mut info = info.clone();
            let field = offset_of!(TRACE_EVENT_INFO, EventPropertyInfoArray);
            put(
                &mut info,
                field + offset_of!(EVENT_PROPERTY_INFO, NameOffset),
                &name_offset.to_ne_bytes(),
            );
            assert_eq!(read_schema(&info), None);
        }
        let mut info = info;
        put(
            &mut info,
            offset_of!(TRACE_EVENT_INFO, PropertyCount),
            &u32::MAX.to_ne_bytes(),
        );
        assert_eq!(read_schema(&info), None);
    }

    #[test]
    fn a_session_is_real_time_only_and_has_a_name_of_its_own() {
        let properties = Properties::of_a_capture();
        let etw = &properties.etw;
        assert_eq!(etw.Wnode.BufferSize as usize, size_of::<Properties>());
        assert_eq!(etw.Wnode.Flags, WNODE_FLAG_TRACED_GUID);
        assert_eq!(etw.Wnode.ClientContext, QPC_CLOCK);
        assert_eq!(
            etw.LoggerNameOffset as usize,
            size_of::<EVENT_TRACE_PROPERTIES>()
        );
        // No log file, neither by name nor by mode: the low byte has all modes that write one.
        assert_eq!(etw.LogFileNameOffset, 0);
        assert_eq!(etw.LogFileMode & 0xFF, 0);
        assert_ne!(etw.LogFileMode & EVENT_TRACE_REAL_TIME_MODE, 0);

        let (first, second) = (session_name(), session_name());
        assert_ne!(first, second);
        assert!(first.starts_with("RustCapX-DXGI-"));
        assert!(wide(&first).len() <= NAME_UNITS);
        assert_eq!(wide("é"), [0xE9, 0]);
    }

    #[test]
    fn only_the_sessions_of_processes_that_are_gone_are_ended() {
        let names = [
            "RustCapX-DXGI-4711-1",
            "RustCapX-DXGI-815-3",
            "RustCapX-4711-19b6a3f0c2d-0",
            "NT Kernel Logger",
        ];
        let gone = |pid| abandoned(names.map(String::from).to_vec(), |id| id == pid);
        assert_eq!(gone(4711), [names[0], names[2]]);
        assert_eq!(gone(815), [names[1]]);
        assert!(gone(0).is_empty());
        assert_eq!(session_owner(&session_name()), Some(process::id()));
    }

    /// Stands in for the `dxgi.dll` of a game: it writes the same events in this process.
    struct Game(REGHANDLE);

    impl Game {
        fn start() -> Self {
            let mut provider = 0;
            // SAFETY: both pointers refer to values that outlive the call, which gets no callback.
            let status =
                unsafe { EventRegister(&GUID::from_u128(DXGI), None, ptr::null(), &mut provider) };
            assert_eq!(status, ERROR_SUCCESS);
            Self(provider)
        }

        fn present(&self) {
            // An address, no flags, sync interval 1, no rectangles. Then the result S_OK.
            let mut call = [0_u8; 24];
            (call[0], call[12]) = (0xA, 1);
            self.write(header(DXGI, 0).EventDescriptor, &call);
            self.write(return_header(0).EventDescriptor, &[0; 4]);
        }

        fn write(&self, event: EVENT_DESCRIPTOR, payload: &[u8]) {
            let data = EVENT_DATA_DESCRIPTOR {
                Ptr: payload.as_ptr() as u64,
                Size: payload.len() as u32,
                ..Default::default()
            };
            // The result is no help: it also tells of other sessions that could not take the event.
            // SAFETY: the provider is registered, and the event and its data outlive the call.
            unsafe { EventWrite(self.0, &event, 1, &data) };
        }
    }

    impl Drop for Game {
        fn drop(&mut self) {
            // SAFETY: the provider was registered in `start` and is given back only here.
            unsafe { EventUnregister(self.0) };
        }
    }

    /// The calls to Windows from the start of a session to its end. This process records itself.
    ///
    /// It needs the right to trace, which an administrator has:
    /// `cargo test --lib -- --ignored --exact native_capture::etw::tests::a_real_trace_session_starts_and_leaves_nothing_behind`
    #[test]
    #[ignore = "starts a real trace session, for which Windows wants an administrator"]
    fn a_real_trace_session_starts_and_leaves_nothing_behind() {
        let own = format!("RustCapX-DXGI-{}-", process::id());
        let running = || {
            let names = session_names().into_iter();
            names.filter(|name| name.starts_with(&own)).count()
        };
        assert_eq!(running(), 0);
        // As if a RustCapX had been killed. Windows never gives a process such an ID.
        let left_behind = format!("RustCapX-DXGI-{}-1", u32::MAX - 3);
        let _session = Controller::start_as(left_behind.clone()).unwrap().unwrap();
        assert!(session_names().contains(&left_behind));

        let game = Game::start();
        let minute = Duration::from_secs(60);
        let mut capture = NativeCapture::start(process::id(), minute).unwrap();
        assert!(!session_names().contains(&left_behind));
        assert_eq!(running(), 1);
        // Windows hands the events over about once per second.
        let began = Instant::now();
        let frames = || capture.preview().map_or(0, |run| run.frames.len());
        while frames() < 10 {
            assert!(began.elapsed() < minute, "no event arrived");
            game.present();
            thread::sleep(Duration::from_millis(10));
        }
        capture.stop();
        let session = loop {
            if let Some(result) = capture.try_finish() {
                break result.unwrap();
            }
            assert!(began.elapsed() < minute, "the capture does not end");
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(running(), 0);
        let run = &session.runs[0];
        assert!(run.frames.len() >= 10);
        assert_eq!(
            (run.id.pid, run.id.swap_chain.as_str()),
            (process::id(), "0xA")
        );
        assert_eq!(session.metadata["capture"]["results"], "recorded");

        // One that is dropped ends its session as well.
        let capture = NativeCapture::start(process::id(), minute).unwrap();
        assert_eq!(running(), 1);
        drop(capture);
        assert_eq!(running(), 0);
    }

    #[test]
    fn filters_have_the_size_of_their_data() {
        let processes = [PID];
        let descriptor = filter(EVENT_FILTER_TYPE_PID, &processes);
        assert_eq!(descriptor.Size, 4);
        assert_eq!(descriptor.Type, 0x8000_0004);
        assert_eq!(descriptor.Ptr, processes.as_ptr() as u64);

        // FilterIn, the count and the identifiers lie where Windows declares them.
        assert_eq!(offset_of!(EVENT_FILTER_EVENT_ID, FilterIn), 0);
        assert_eq!(offset_of!(EVENT_FILTER_EVENT_ID, Count), 2);
        assert_eq!(offset_of!(EVENT_FILTER_EVENT_ID, Events), 4);
        let both = event_ids(&[42, 43]);
        assert_eq!(both, [1, 2, 42, 43]);
        assert_eq!(event_ids(&[1, 2]), [1, 2, 1, 2]);
        assert_eq!(filter(EVENT_FILTER_TYPE_EVENT_ID, &both).Size, 8);
        // With one of them it is the structure as declared.
        let one = event_ids(&[42]);
        let descriptor = filter(EVENT_FILTER_TYPE_EVENT_ID, &one);
        assert_eq!(descriptor.Size as usize, size_of::<EVENT_FILTER_EVENT_ID>());
    }

    #[test]
    fn a_process_that_exits_with_259_has_exited() {
        let looks_active = Some(STILL_ACTIVE as u32);
        assert!(has_exited(WAIT_OBJECT_0, looks_active));
        assert!(!has_exited(WAIT_TIMEOUT, looks_active));
        // Without the right to wait, nothing but the code can tell.
        assert!(!has_exited(WAIT_FAILED, looks_active));
        assert!(has_exited(WAIT_FAILED, Some(0)));
        assert!(has_exited(WAIT_FAILED, Some(0xC000_0005)));
        assert!(!has_exited(WAIT_FAILED, None));
    }

    #[test]
    fn guids_survive_the_way_through_windows() {
        for bits in [DXGI, D3D9, LOST_EVENT, 1, u128::MAX - 2] {
            assert_eq!(guid_bits(&GUID::from_u128(bits)), bits);
        }
    }
}
