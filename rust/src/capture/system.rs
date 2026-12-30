//! The parts of a capture that need Windows: watching the recorded process, keeping a file as it
//! is, ending a trace session by its name and reading the clock of the frames.
//!
//! Features of windows-sys 0.61.2: `Win32_Foundation`, `Win32_Storage_FileSystem`,
//! `Win32_System_Diagnostics_Etw`, `Win32_System_Performance`, `Win32_System_Threading`.

#[cfg(not(windows))]
pub(super) use fallback::{Target, end_trace_session, hide_console, open_unshared, qpc_ms};
#[cfg(windows)]
pub(super) use native::{Target, end_trace_session, hide_console, open_unshared, qpc_ms};

#[cfg(windows)]
mod native {
    use super::super::supervisor::Losses;
    use anyhow::{Result, ensure};
    use std::{
        ffi::OsString,
        fs::{File, OpenOptions},
        io,
        mem::offset_of,
        os::windows::{
            ffi::OsStringExt,
            fs::OpenOptionsExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
        path::{Path, PathBuf},
        process::Command,
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, ERROR_SUCCESS, ERROR_WMI_INSTANCE_NOT_FOUND,
            STILL_ACTIVE,
        },
        Storage::FileSystem::FILE_SHARE_READ,
        System::{
            Diagnostics::Etw::{
                CONTROLTRACE_HANDLE, ControlTraceW, EVENT_TRACE_CONTROL_STOP,
                EVENT_TRACE_PROPERTIES,
            },
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            Threading::{
                CREATE_NO_WINDOW, GetExitCodeProcess, GetProcessId, OpenProcess,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
    };

    /// The recorded process, which is only looked at. Windows does not give its ID to another
    /// process while the handle is open.
    #[derive(Debug)]
    pub(in super::super) struct Target {
        /// `None` if this user may not query the process. PresentMon may record it all the same.
        process: Option<OwnedHandle>,
    }

    impl Target {
        pub fn open(pid: u32) -> Result<Self> {
            // SAFETY: the call takes no pointers. This right is all that is needed, and protected
            // processes grant it too.
            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if handle.is_null() {
                let error = io::Error::last_os_error();
                ensure!(
                    error.raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32),
                    "No process with the ID {pid} is running"
                );
                return Ok(Self { process: None });
            }
            // SAFETY: the handle was opened just now and nobody else owns it.
            let process = unsafe { OwnedHandle::from_raw_handle(handle) };
            // SAFETY: the handle is open. Windows also opens a process for the three numbers after
            // its ID, for which PresentMon would find nothing.
            let opened = unsafe { GetProcessId(process.as_raw_handle()) };
            let target = Self {
                process: Some(process),
            };
            ensure!(
                opened == pid && !target.exited(),
                "No process with the ID {pid} is running"
            );
            Ok(target)
        }

        /// Whether the process has exited. One that cannot be queried counts as running.
        pub fn exited(&self) -> bool {
            let Some(process) = &self.process else {
                return false;
            };
            let mut code = 0;
            // SAFETY: the handle is open and `code` outlives the call.
            let known = unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } != 0;
            known && code != STILL_ACTIVE as u32
        }

        /// File name of the executable.
        pub fn name(&self) -> Option<String> {
            let process = self.process.as_ref()?;
            let mut path = vec![0; 32_768];
            let mut length = path.len() as u32;
            // SAFETY: the handle is open, and `path` has room for `length` characters.
            let found = unsafe {
                QueryFullProcessImageNameW(
                    process.as_raw_handle(),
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

    /// Ends the trace session of this name. `None` if there is none.
    pub(in super::super) fn end_trace_session(name: &str) -> io::Result<Option<Losses>> {
        /// Longest name of a session and of its log file.
        const CHARACTERS: usize = 1024;

        /// ControlTrace writes the names of the session and of its log file behind the header.
        #[repr(C)]
        struct Properties {
            header: EVENT_TRACE_PROPERTIES,
            session: [u16; CHARACTERS],
            log_file: [u16; CHARACTERS],
        }

        let mut properties = Properties {
            header: EVENT_TRACE_PROPERTIES::default(),
            session: [0; CHARACTERS],
            log_file: [0; CHARACTERS],
        };
        properties.header.Wnode.BufferSize = size_of::<Properties>() as u32;
        properties.header.LoggerNameOffset = offset_of!(Properties, session) as u32;
        properties.header.LogFileNameOffset = offset_of!(Properties, log_file) as u32;
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the name ends with a zero, and the header gives the size of the whole structure,
        // which has room for both names. All of it outlives the call.
        let status = unsafe {
            ControlTraceW(
                CONTROLTRACE_HANDLE::default(),
                name.as_ptr(),
                (&raw mut properties).cast(),
                EVENT_TRACE_CONTROL_STOP,
            )
        };
        match status {
            // More data: the session has ended, only its description did not fit.
            ERROR_SUCCESS | ERROR_MORE_DATA => Ok(Some(Losses {
                events: properties.header.EventsLost,
                buffers: properties.header.RealTimeBuffersLost,
            })),
            ERROR_WMI_INSTANCE_NOT_FOUND => Ok(None),
            error => Err(io::Error::from_raw_os_error(error as i32)),
        }
    }

    /// Keeps a console program from opening a window.
    pub(in super::super) fn hide_console(command: &mut Command) {
        command.creation_flags(CREATE_NO_WINDOW);
    }

    /// Opens a file to read it. Until it is closed others can read and start it, but not write,
    /// rename or delete it. Fails if somebody is writing it right now.
    pub(in super::super) fn open_unshared(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
    }

    /// The performance counter in milliseconds, which PresentMon gives as `CPUStartQPCTimeInMs`.
    pub(in super::super) fn qpc_ms() -> f64 {
        let (mut ticks, mut per_second) = (0, 0);
        // SAFETY: both variables outlive the calls. Neither can fail on a supported Windows.
        unsafe {
            QueryPerformanceCounter(&mut ticks);
            QueryPerformanceFrequency(&mut per_second);
        }
        ticks as f64 * 1e3 / per_second as f64
    }
}

#[cfg(not(windows))]
mod fallback {
    use super::super::supervisor::Losses;
    use anyhow::{Result, bail};
    use std::{convert::Infallible, fs::File, io, path::Path, process::Command};

    /// Never exists, because `open` always fails. So nothing is ever started either.
    #[derive(Debug)]
    pub(in super::super) struct Target(Infallible);

    impl Target {
        pub fn open(_pid: u32) -> Result<Self> {
            bail!("captures with PresentMon are only available on Windows")
        }

        pub fn exited(&self) -> bool {
            match self.0 {}
        }

        pub fn name(&self) -> Option<String> {
            match self.0 {}
        }
    }

    pub(in super::super) fn end_trace_session(_name: &str) -> io::Result<Option<Losses>> {
        Ok(None)
    }

    pub(in super::super) fn hide_console(_command: &mut Command) {}

    pub(in super::super) fn open_unshared(path: &Path) -> io::Result<File> {
        File::open(path)
    }

    pub(in super::super) fn qpc_ms() -> f64 {
        f64::NAN
    }
}
