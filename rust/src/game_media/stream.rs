//! The MP4 muxer can seek to patch its headers, but cannot write beyond the budget.
//! Give Media Foundation a duplicate of the already-open file, never a URL or a path.
use super::output::MAX_BYTES;
use std::{
    ffi::c_void,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{
            E_FAIL, E_NOTIMPL, E_POINTER, S_FALSE, S_OK, STG_E_INVALIDFUNCTION, STG_E_MEDIUMFULL,
            STG_E_READFAULT, STG_E_SEEKERROR, STG_E_WRITEFAULT,
        },
        System::Com::{
            ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC,
            STGM_READWRITE, STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END,
            STREAM_SEEK_SET,
        },
    },
    core::{HRESULT, Ref, Result, implement},
};

#[implement(IStream)]
struct CappedStream {
    file: Mutex<File>,
    failed: Arc<AtomicBool>,
    limit: u64,
}

pub(super) fn create(file: File) -> (IStream, Arc<AtomicBool>) {
    create_with_limit(file, MAX_BYTES)
}

fn create_with_limit(file: File, limit: u64) -> (IStream, Arc<AtomicBool>) {
    let failed = Arc::new(AtomicBool::new(false));
    let stream = CappedStream {
        file: Mutex::new(file),
        failed: failed.clone(),
        limit,
    };
    (stream.into(), failed)
}

impl CappedStream {
    fn lock(&self) -> Result<MutexGuard<'_, File>> {
        self.file.lock().map_err(|_| E_FAIL.into())
    }

    fn failure(&self, code: HRESULT) -> HRESULT {
        self.failed.store(true, Ordering::Release);
        code
    }
}

impl ISequentialStream_Impl for CappedStream_Impl {
    fn Read(&self, dest: *mut c_void, count: u32, read: *mut u32) -> HRESULT {
        // SAFETY: ISequentialStream supplies an optional writable byte count.
        if !read.is_null() {
            unsafe { read.write(0) };
        }
        if count == 0 {
            return S_OK;
        }
        if dest.is_null() {
            return E_POINTER;
        }
        let Ok(mut file) = self.lock() else {
            return E_FAIL;
        };
        let n = (count as u64).min(self.limit) as usize;
        // SAFETY: COM guarantees count writable bytes. Initialize before borrowing as a slice.
        let dst = unsafe {
            dest.cast::<u8>().write_bytes(0, n);
            std::slice::from_raw_parts_mut(dest.cast::<u8>(), n)
        };
        let Ok(n) = file.read(dst) else {
            return self.failure(STG_E_READFAULT);
        };
        // SAFETY: as above.
        if !read.is_null() {
            unsafe { read.write(n as u32) };
        }
        if n == count as usize { S_OK } else { S_FALSE }
    }

    fn Write(&self, src: *const c_void, count: u32, written: *mut u32) -> HRESULT {
        // SAFETY: ISequentialStream supplies an optional writable byte count.
        if !written.is_null() {
            unsafe { written.write(0) };
        }
        if count == 0 {
            return S_OK;
        }
        if src.is_null() {
            return self.failure(E_POINTER);
        }
        let Ok(mut file) = self.lock() else {
            return self.failure(E_FAIL);
        };
        let Ok(at) = file.stream_position() else {
            return self.failure(STG_E_SEEKERROR);
        };
        if u64::from(count) > self.limit.saturating_sub(at) {
            return self.failure(STG_E_MEDIUMFULL);
        }
        // SAFETY: the caller supplies count readable bytes for this call only.
        let bytes = unsafe { std::slice::from_raw_parts(src.cast::<u8>(), count as usize) };
        if file.write_all(bytes).is_err() {
            return self.failure(STG_E_WRITEFAULT);
        }
        // SAFETY: as above.
        if !written.is_null() {
            unsafe { written.write(count) };
        }
        S_OK
    }
}

impl IStream_Impl for CappedStream_Impl {
    fn Seek(&self, delta: i64, origin: STREAM_SEEK, position: *mut u64) -> Result<()> {
        let mut file = self.lock()?;
        let start = match origin {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => file.stream_position().map_err(|_| STG_E_SEEKERROR)?,
            STREAM_SEEK_END => file.metadata().map_err(|_| STG_E_SEEKERROR)?.len(),
            _ => return Err(STG_E_INVALIDFUNCTION.into()),
        };
        let next = start
            .checked_add_signed(delta)
            .filter(|p| *p <= self.limit)
            .ok_or(STG_E_SEEKERROR)?;
        file.seek(SeekFrom::Start(next))
            .map_err(|_| STG_E_SEEKERROR)?;
        // SAFETY: a non-null output pointer in IStream::Seek receives one u64.
        if !position.is_null() {
            unsafe { position.write(next) };
        }
        Ok(())
    }

    fn SetSize(&self, len: u64) -> Result<()> {
        if len > self.limit {
            return Err(self.failure(STG_E_MEDIUMFULL).into());
        }
        self.lock()?
            .set_len(len)
            .map_err(|_| self.failure(STG_E_WRITEFAULT).into())
    }

    fn Stat(&self, stat: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if stat.is_null() {
            return Err(E_POINTER.into());
        }
        let value = STATSTG {
            r#type: STGTY_STREAM.0 as u32,
            cbSize: self.lock()?.metadata().map_err(|_| E_FAIL)?.len(),
            grfMode: STGM_READWRITE,
            ..Default::default()
        };
        // SAFETY: the caller provided storage for one STATSTG. The stream has no name.
        unsafe { stat.write(value) };
        Ok(())
    }

    fn Commit(&self, _: &STGC) -> Result<()> {
        self.lock()?
            .flush()
            .map_err(|_| self.failure(STG_E_WRITEFAULT).into())
    }

    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muxer_can_patch_headers_but_cannot_grow_past_budget() {
        let file = tempfile::tempfile().unwrap();
        let (stream, failed) = create_with_limit(file.try_clone().unwrap(), 8);
        let bytes = *b"12345678";
        // SAFETY: the arrays cover all read and write sizes used here.
        unsafe {
            stream.Write(bytes.as_ptr().cast(), 8, None).ok().unwrap();
            stream.Seek(-4, STREAM_SEEK_END, None).unwrap();
            stream.Write(bytes.as_ptr().cast(), 4, None).ok().unwrap();
            stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
            let mut out = [0_u8; 8];
            stream.Read(out.as_mut_ptr().cast(), 8, None).ok().unwrap();
            assert_eq!(&out, b"12341234");
            assert!(!failed.load(Ordering::Acquire));
            assert_eq!(
                stream.Write(bytes.as_ptr().cast(), 1, None),
                STG_E_MEDIUMFULL
            );
            assert!(failed.load(Ordering::Acquire));
            assert!(stream.SetSize(9).is_err());
            assert!(stream.Seek(-1, STREAM_SEEK_SET, None).is_err());
            assert!(stream.Seek(i64::MAX, STREAM_SEEK_CUR, None).is_err());
        }
        assert_eq!(file.metadata().unwrap().len(), 8);
    }
}
