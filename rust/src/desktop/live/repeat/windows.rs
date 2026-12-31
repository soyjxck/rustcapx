//! Retain the process object across every backend teardown and countdown.
//! Windows cannot recycle its PID while this handle remains open.
use anyhow::{Result, ensure};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::WAIT_TIMEOUT,
    System::Threading::{
        GetProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        WaitForSingleObject,
    },
};

pub(super) struct Process(OwnedHandle);

impl Process {
    pub(super) fn pin(pid: u32) -> Result<Self> {
        // SAFETY: no pointers. Request only process identity and a wait for exit.
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        ensure!(
            !raw.is_null(),
            "Cannot verify process {pid} for automatic repetitions."
        );
        // SAFETY: OpenProcess returned a new, non-null handle owned here.
        let process = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        // SAFETY: the process owns the handle for the duration of this call.
        ensure!(
            unsafe { GetProcessId(raw) } == pid && process.running(),
            "The benchmark process is no longer running."
        );
        Ok(process)
    }

    pub(super) fn running(&self) -> bool {
        // SAFETY: the handle is live and was opened with synchronization rights.
        // Both an exit and a failed wait must prevent another automatic start.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
}
