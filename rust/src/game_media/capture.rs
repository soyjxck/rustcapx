//! Windows Graphics Capture and D3D11 only. A free-threaded frame pool wakes
//! the capture worker. Neither the callback nor the UI thread maps a texture.
use super::{
    frames::{Frame, Size},
    runtime::{Apartment, factory},
    target::Binding,
};
use anyhow::{Context, Result, bail, ensure};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use std::{
    ops::Deref,
    ptr::{null, null_mut},
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};
use windows::{
    Foundation::{IClosable, TypedEventHandler},
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureSession,
            IDirect3D11CaptureFramePoolStatics2,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{E_NOINTERFACE, HMODULE, S_OK},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                DXGI_ERROR_WAS_STILL_DRAWING, IDXGIDevice,
            },
        },
        System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess,
    },
    core::{HRESULT, IInspectable, Interface, OutRef, Ref},
};

const BUFFERS: i32 = 2;
/// A game that keeps the graphics device busy only delays a frame. This long is a hang.
const STALLED: Duration = Duration::from_secs(5);
const RESIZED: &str = "The selected window changed size. Capture discarded.";

pub(super) trait Source {
    fn size(&self) -> Size;
    fn start(&mut self) -> Result<()>;
    fn validate(&self) -> Result<()>;
    fn next(&mut self, wait: Duration, output: Size) -> Result<Option<Frame>>;
}

pub(super) struct Capture {
    // Close the session, then its frame pool, before releasing the device and apartment.
    session: Closing<GraphicsCaptureSession>,
    pool: Closing<Direct3D11CaptureFramePool>,
    token: i64,
    arrived: Receiver<()>,
    /// When the frame was copied that the graphics device has not handed over yet.
    copied: Option<Instant>,
    gpu: Readback,
    target: Arc<Binding>,
    _apartment: Apartment,
}

impl Capture {
    /// Allocate resources, but defer StartCapture until the worker has checked
    /// its deadline, cancellation state and the destination.
    pub fn prepare(target: Arc<Binding>) -> Result<Self> {
        let apartment = Apartment::worker()?;
        let size = target.validate()?;
        let gpu = Readback::new(size).context("Cannot create a Direct3D capture device.")?;
        let factory = factory::<Direct3D11CaptureFramePool, IDirect3D11CaptureFramePoolStatics2>()?;
        let mut raw = std::ptr::null_mut();
        // SAFETY: the factory and D3D device stay live throughout the call.
        // On success CreateFreeThreaded transfers an owned frame pool reference.
        let pool = unsafe {
            (factory.vtable().CreateFreeThreaded)(
                factory.as_raw(),
                gpu.device.as_raw(),
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                BUFFERS,
                SizeInt32 {
                    Width: size.width as i32,
                    Height: size.height as i32,
                },
                &mut raw,
            )
            .ok()?;
            ensure!(
                !raw.is_null(),
                "Windows did not return a capture frame pool."
            );
            Closing(Direct3D11CaptureFramePool::from_raw(raw))
        };
        let session = Closing(pool.CreateCaptureSession(&target.item)?);
        session
            .SetIsCursorCaptureEnabled(false)
            .context("This Windows version cannot exclude the pointer from capture.")?;
        // Older sessions do not have this switch and capture a single window.
        if let Err(e) = session.SetIncludeSecondaryWindows(false)
            && e.code() != E_NOINTERFACE
        {
            return Err(e.into());
        }
        // Keep the Windows capture border. A notification carries no frame
        // or COM object and a full channel simply coalesces notifications.
        let (tx, arrived) = mpsc::sync_channel(1);
        let token = pool.FrameArrived(&TypedEventHandler::<
            Direct3D11CaptureFramePool,
            IInspectable,
        >::new(move |_, _| {
            let _ = tx.try_send(());
            Ok(())
        }))?;
        Ok(Self {
            session,
            pool,
            token,
            arrived,
            copied: None,
            gpu,
            target,
            _apartment: apartment,
        })
    }
}

impl Source for Capture {
    fn size(&self) -> Size {
        self.gpu.size
    }

    fn start(&mut self) -> Result<()> {
        self.validate()?;
        self.session
            .StartCapture()
            .context("Windows could not start capturing this window.")
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.target.validate()? == self.size(), RESIZED);
        Ok(())
    }

    fn next(&mut self, wait: Duration, output: Size) -> Result<Option<Frame>> {
        let copied = match self.copied {
            Some(copied) => copied,
            None => {
                if !self.copy_newest(wait)? {
                    return Ok(None);
                }
                *self.copied.insert(Instant::now())
            }
        };
        // There is one staging texture. Under load the frames after this one are dropped
        // until it has been read.
        let frame = self.gpu.read(output, copied, wait)?;
        if frame.is_some() {
            self.copied = None;
        }
        Ok(frame)
    }
}

impl Capture {
    fn copy_newest(&self, wait: Duration) -> Result<bool> {
        match self.arrived.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => return Ok(false),
            Err(RecvTimeoutError::Disconnected) => bail!("The capture session ended."),
            Ok(()) => (),
        }
        let mut newest = None;
        for _ in 0..BUFFERS {
            match self.pool.TryGetNextFrame() {
                Ok(frame) => newest = Some(Closing(frame)),
                // A successful WinRT call with a null frame means the pool is
                // empty. A coalesced notification can legitimately arrive late.
                Err(e) if e.code() == S_OK => break,
                Err(e) => return Err(e.into()),
            }
        }
        let Some(frame) = newest else {
            return Ok(false);
        };
        self.gpu.copy(&frame)?;
        Ok(true)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
    }
}

struct Closing<T: Interface>(T);

impl<T: Interface> Deref for Closing<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Interface> Drop for Closing<T> {
    fn drop(&mut self) {
        let _ = self.0.cast::<IClosable>().and_then(|obj| obj.Close());
    }
}

type WrapDevice =
    unsafe extern "system" fn(Ref<'_, IDXGIDevice>, OutRef<'_, IInspectable>) -> HRESULT;

// Keep optional capture imports out of ordinary desktop startup. The library
// must outlive every device, context and texture created through its exports.
struct D3d11 {
    create: PFN_D3D11_CREATE_DEVICE,
    wrap: WrapDevice,
    _library: Library,
}

impl D3d11 {
    fn load() -> Result<Self> {
        // SAFETY: System32 only. The SDK declares the first signature. The second
        // takes a borrowed IDXGIDevice and returns one owned IInspectable.
        unsafe {
            let library = Library::load_with_flags("d3d11.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            Ok(Self {
                create: *library.get(b"D3D11CreateDevice\0")?,
                wrap: *library.get(b"CreateDirect3D11DeviceFromDXGIDevice\0")?,
                _library: library,
            })
        }
    }
}

#[test]
fn resolves_capture_exports_without_creating_a_device() -> Result<()> {
    assert!(D3d11::load()?.create.is_some());
    Ok(())
}

/// Asks for a copied texture until it is ready or `wait` is over. Only a device that hands
/// over nothing for seconds is an error.
fn ready(
    copied: Instant,
    wait: Duration,
    mut map: impl FnMut() -> windows::core::Result<()>,
) -> Result<bool> {
    let start = Instant::now();
    loop {
        match map() {
            Ok(()) => return Ok(true),
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                ensure!(
                    copied.elapsed() < STALLED,
                    "The graphics device did not return a frame in time."
                );
                if start.elapsed() >= wait {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

#[test]
fn a_busy_graphics_device_delays_a_frame_and_only_a_hang_ends_the_clip() {
    use windows::core::Error;
    let busy = || Err(Error::from_hresult(DXGI_ERROR_WAS_STILL_DRAWING));
    let wait = Duration::from_millis(3);
    let second = Instant::now() - Duration::from_secs(1);
    assert!(!ready(second, wait, busy).unwrap());
    assert!(ready(second, wait, || Ok(())).unwrap());
    let mut polls = 0;
    let soon = ready(Instant::now(), Duration::from_secs(60), || {
        polls += 1;
        if polls < 4 { busy() } else { Ok(()) }
    });
    assert!(soon.unwrap() && polls == 4);
    assert!(ready(Instant::now() - STALLED, wait, busy).is_err());
    assert!(ready(second, wait, || Err(Error::from_hresult(E_NOINTERFACE))).is_err());
}

struct Readback {
    size: Size,
    texture: ID3D11Texture2D,
    context: ID3D11DeviceContext,
    device: Closing<IDirect3DDevice>,
    _d3d11: D3d11,
}

impl Readback {
    fn new(size: Size) -> Result<Self> {
        let d3d11 = D3d11::load()?;
        let create = d3d11.create.context("Missing D3D11 device factory.")?;
        let mut device = None;
        let mut context = None;
        let mut texture = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.width as u32,
            Height: size.height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        // SAFETY: validated dimensions, one non-MSAA readback texture, and
        // writable output slots. This worker owns its immediate context.
        let wrapped: IDirect3DDevice = unsafe {
            create(
                Ref::default(),
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT.0,
                null(),
                0,
                D3D11_SDK_VERSION,
                (&mut device).into(),
                null_mut(),
                (&mut context).into(),
            )
            .ok()?;
            let device = device.context("Missing D3D11 device.")?;
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let dxgi = device.cast::<IDXGIDevice>()?;
            let mut inspectable = None;
            (d3d11.wrap)((&dxgi).into(), (&mut inspectable).into()).ok()?;
            inspectable.context("Missing WinRT device.")?.cast()?
        };
        Ok(Self {
            size,
            texture: texture.context("Missing D3D11 texture.")?,
            context: context.context("Missing D3D11 context.")?,
            device: Closing(wrapped),
            _d3d11: d3d11,
        })
    }

    fn copy(&self, frame: &Direct3D11CaptureFrame) -> Result<()> {
        let content = frame.ContentSize()?;
        ensure!(
            Size::checked(content.Width, content.Height)? == self.size,
            RESIZED
        );
        let access = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?;
        let area = D3D11_BOX {
            right: self.size.width as u32,
            bottom: self.size.height as u32,
            back: 1,
            ..Default::default()
        };
        // SAFETY: both textures are owned by the capture device. The copy is
        // restricted to the valid content, never the unused part of the surface.
        unsafe {
            let source: ID3D11Texture2D = access.GetInterface()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut desc);
            ensure!(
                desc.Width >= area.right
                    && desc.Height >= area.bottom
                    && desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
                    && desc.SampleDesc.Count == 1,
                "Unexpected Windows capture texture."
            );
            self.context
                .CopySubresourceRegion(&self.texture, 0, 0, 0, 0, &source, 0, Some(&area));
            self.context.Flush();
        }
        Ok(())
    }

    fn read(&self, output: Size, copied: Instant, wait: Duration) -> Result<Option<Frame>> {
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        let mapped = ready(copied, wait, || {
            // SAFETY: only this worker maps the staging resource, always read-only.
            unsafe {
                self.context.Map(
                    &self.texture,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut map),
                )
            }
        })?;
        if !mapped {
            return Ok(None);
        }
        let _guard = Mapped(self);
        let pitch = map.RowPitch as usize;
        let bytes = self.size.width * 4;
        ensure!(
            !map.pData.is_null()
                && pitch >= bytes
                && pitch
                    .checked_mul(self.size.height)
                    .is_some_and(|n| n <= isize::MAX as usize),
            "Invalid row layout from the graphics device."
        );
        Frame::from_rows(self.size, output, |y| {
            // SAFETY: y is a validated source row. Only initialized content bytes
            // are borrowed and all reads end before the guard unmaps the resource.
            assert!(y < self.size.height);
            unsafe { std::slice::from_raw_parts(map.pData.cast::<u8>().add(y * pitch), bytes) }
        })
        .map(Some)
    }
}

struct Mapped<'a>(&'a Readback);

impl Drop for Mapped<'_> {
    fn drop(&mut self) {
        // SAFETY: constructed only after a successful Map of this subresource.
        unsafe { self.0.context.Unmap(&self.0.texture, 0) };
    }
}
