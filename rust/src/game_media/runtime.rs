//! WinRT initialization is balanced on the thread that requested it.
use std::{marker::PhantomData, rc::Rc, sync::OnceLock};
use windows::{
    Graphics::Capture::{GraphicsCaptureSession, IGraphicsCaptureSessionStatics},
    Win32::Foundation::HMODULE,
    Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
    },
    Win32::System::WinRT::{
        RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED, RO_INIT_TYPE, RoGetActivationFactory,
        RoInitialize, RoUninitialize,
    },
    core::{HSTRING, Interface, PCWSTR, RuntimeName},
};

/// A chooser can be dismissed and recreated after the last WinRT apartment
/// has gone away. Scope factories to their apartment instead of retaining the
/// projection's process-wide static factory pointers across those teardowns.
pub(super) fn factory<C: RuntimeName, I: Interface>() -> windows::core::Result<I> {
    // SAFETY: only SDK-defined classes and their matching interfaces are
    // requested. The class identifier outlives this synchronous call.
    unsafe { RoGetActivationFactory(&HSTRING::from(C::NAME)) }
}

/// Windows can finish asynchronous WGC teardown after the final apartment
/// has exited. Keep only the OS implementation code resident for the life of
/// this process. All factories, items, sessions and event handlers still drop.
pub(super) fn capture_supported() -> windows::core::Result<bool> {
    static RESIDENT: OnceLock<()> = OnceLock::new();
    let support = factory::<GraphicsCaptureSession, IGraphicsCaptureSessionStatics>()?;
    if RESIDENT.get().is_none() {
        let mut module = HMODULE::default();
        // SAFETY: FROM_ADDRESS treats the argument as an address inside the
        // already-loaded OS module, never as a string. The live SDK interface
        // owns this method. PIN lasts until process exit and needs no FreeLibrary.
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                PCWSTR(support.vtable().IsSupported as *const u16),
                &mut module,
            )?;
        }
        let _ = RESIDENT.set(());
    }
    let mut supported = false;
    // SAFETY: call the typed SDK method with its own live activation factory.
    unsafe { (support.vtable().IsSupported)(support.as_raw(), &mut supported).ok()? };
    Ok(supported)
}

pub(super) struct Apartment(PhantomData<Rc<()>>);

impl Apartment {
    pub fn ui() -> windows::core::Result<Self> {
        Self::enter(RO_INIT_SINGLETHREADED)
    }

    pub fn worker() -> windows::core::Result<Self> {
        Self::enter(RO_INIT_MULTITHREADED)
    }

    fn enter(mode: RO_INIT_TYPE) -> windows::core::Result<Self> {
        // SAFETY: this guard cannot be sent to a different thread.
        unsafe { RoInitialize(mode)? };
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: also balance the successful S_FALSE case.
        unsafe { RoUninitialize() };
    }
}
