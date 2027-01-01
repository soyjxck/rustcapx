//! Load only the two system Media Foundation libraries, on demand. Missing media
//! components (for example, on Windows N) must not prevent startup or PNG capture.
use anyhow::{Context, Result, ensure};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::IStream},
    core::{HRESULT, Interface},
};

type Raw = *mut c_void;
type Out = *mut Raw;
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
type Create = unsafe extern "system" fn(Out) -> HRESULT;
type CreateBuffer = unsafe extern "system" fn(u32, Out) -> HRESULT;
type Attributes = unsafe extern "system" fn(Out, u32) -> HRESULT;
type ByteStream = unsafe extern "system" fn(Raw, Out) -> HRESULT;
type SinkWriter = unsafe extern "system" fn(*const u16, Raw, Raw, Out) -> HRESULT;

pub(super) struct MediaFoundation {
    shutdown: Shutdown,
    media_type: Create,
    sample: Create,
    buffer: CreateBuffer,
    attributes: Attributes,
    byte_stream: ByteStream,
    writer: SinkWriter,
    _read_write: Library,
    _platform: Library,
}

impl MediaFoundation {
    pub fn start() -> Result<Self> {
        // SAFETY: fixed Windows DLL names in System32 only. Signatures match mfapi.h,
        // mfidl.h and mfreadwrite.h. Both modules outlive the functions and objects.
        unsafe {
            let platform = Library::load_with_flags("mfplat.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)
                .context("Windows Media Foundation is unavailable.")?;
            let read_write =
                Library::load_with_flags("mfreadwrite.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)
                    .context("Windows Media Foundation is unavailable.")?;
            let startup = *platform.get::<Startup>(b"MFStartup\0")?;
            let shutdown = *platform.get::<Shutdown>(b"MFShutdown\0")?;
            let media_type = *platform.get::<Create>(b"MFCreateMediaType\0")?;
            let sample = *platform.get::<Create>(b"MFCreateSample\0")?;
            let buffer = *platform.get::<CreateBuffer>(b"MFCreateMemoryBuffer\0")?;
            let attributes = *platform.get::<Attributes>(b"MFCreateAttributes\0")?;
            let byte_stream = *platform.get::<ByteStream>(b"MFCreateMFByteStreamOnStream\0")?;
            let writer = *read_write.get::<SinkWriter>(b"MFCreateSinkWriterFromURL\0")?;
            startup(MF_VERSION, MFSTARTUP_NOSOCKET).ok()?;
            Ok(Self {
                shutdown,
                media_type,
                sample,
                buffer,
                attributes,
                byte_stream,
                writer,
                _read_write: read_write,
                _platform: platform,
            })
        }
    }

    pub fn media_type(&self) -> Result<IMFMediaType> {
        // SAFETY: MFCreateMediaType hands over an IMFMediaType.
        unsafe { interface(|out| (self.media_type)(out)) }
    }

    pub fn sample(&self) -> Result<IMFSample> {
        // SAFETY: MFCreateSample hands over an IMFSample.
        unsafe { interface(|out| (self.sample)(out)) }
    }

    pub fn buffer(&self, bytes: u32) -> Result<IMFMediaBuffer> {
        // SAFETY: MFCreateMemoryBuffer hands over an IMFMediaBuffer.
        unsafe { interface(|out| (self.buffer)(bytes, out)) }
    }

    // Keep the decoder tests on the same dynamic loading path as production.
    // Linking a test reader statically would mask errors during MF teardown.
    #[cfg(test)]
    pub fn test_reader(&self, path: &std::path::Path) -> Result<IMFSourceReader> {
        use std::os::windows::ffi::OsStrExt;
        type Reader = unsafe extern "system" fn(*const u16, Raw, Out) -> HRESULT;
        let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the SDK factory takes a terminated path, optional attributes
        // and an output pointer to an IMFSourceReader. Only synthetic test files enter here.
        unsafe {
            let reader = *self
                ._read_write
                .get::<Reader>(b"MFCreateSourceReaderFromURL\0")?;
            interface(|out| reader(path.as_ptr(), null_mut(), out))
        }
    }

    pub fn writer(&self, stream: &IStream) -> Result<IMFSinkWriter> {
        // SAFETY: every COM pointer is kept alive for its call. The null URL forces
        // the muxer to use only our bounded byte stream with an explicit MP4 type.
        unsafe {
            let attrs: IMFAttributes = interface(|out| (self.attributes)(out, 1))?;
            attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            let bytes: IMFByteStream = interface(|out| (self.byte_stream)(stream.as_raw(), out))?;
            interface(|out| (self.writer)(null(), bytes.as_raw(), attrs.as_raw(), out))
        }
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        // SAFETY: this guard is created only on successful startup, and dropped
        // after the writer on its owning encoder thread.
        unsafe {
            let _ = (self.shutdown)();
        }
    }
}

/// # Safety
/// A successful factory call must transfer one reference to exactly T.
unsafe fn interface<T: Interface>(factory: impl FnOnce(Out) -> HRESULT) -> Result<T> {
    let mut raw = null_mut();
    factory(&mut raw).ok()?;
    ensure!(!raw.is_null(), "The media service returned no object.");
    // SAFETY: the caller specified the interface returned by the factory.
    Ok(unsafe { T::from_raw(raw) })
}
