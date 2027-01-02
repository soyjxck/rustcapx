//! The GPUs of this computer, as the graphics kernel of Windows lists them.
//!
//! It knows every GPU that can render. EnumDisplayDevicesW leaves out those without display outputs,
//! such as the card in many laptops. DXGI has them, but there a virtual display looks like one more
//! card: it has the name and the IDs of the one that draws for it.
//!
//! The kernel only answers questions. That loads no driver, changes nothing and needs no
//! administrator rights. All unsafe code is in `native`, and the rest is compiled everywhere.

/// A GPU that can render.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Gpu {
    /// What its driver calls it.
    pub name: String,
    /// What Windows calls it until the PC or its driver starts again.
    pub luid: u64,
    /// The PCI IDs of its maker and its model.
    pub vendor: u32,
    pub device: u32,
    /// Whether it is a part of the processor.
    pub integrated: bool,
    /// The memory that only the GPU has, in bytes.
    pub memory: u64,
    /// The version of its driver, such as `32.0.16.2147`.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub driver: Option<String>,
}

/// The PCI ID of NVIDIA.
const NVIDIA: u32 = 0x10de;

/// Drivers tell whether a GPU is a part of the processor. Where one does not, a GPU with less memory
/// of its own than this is: the firmware usually sets aside half a GB for it, and cards have more.
const LEAST_MEMORY_OF_A_CARD: u64 = 1 << 30;

// The bits of D3DKMT_ADAPTERTYPE.
const RENDERS: u32 = 1 << 0;
const IS_SOFTWARE: u32 = 1 << 2;
const IS_DISCRETE: u32 = 1 << 4;
const IS_INTEGRATED: u32 = 1 << 5;
const IS_VIRTUAL_DISPLAY: u32 = 1 << 6;
const ONLY_COMPUTES: u32 = 1 << 11;

impl Gpu {
    pub fn is_nvidia(&self) -> bool {
        self.vendor == NVIDIA
    }
}

/// The GPUs of this computer. There are none if Windows does not tell.
#[cfg(windows)]
pub(crate) fn list() -> Vec<Gpu> {
    native::adapters()
        .into_iter()
        .filter_map(Answer::gpu)
        .collect()
}

/// What the kernel tells about an adapter. None is what it does not know.
#[derive(Debug, Clone, Default)]
struct Answer {
    luid: u64,
    /// What it is, in the bits above.
    kind: u32,
    name: Option<String>,
    /// The PCI IDs of its maker and its model.
    ids: Option<[u32; 2]>,
    memory: Option<u64>,
    /// Four numbers of 16 bits.
    driver: Option<u64>,
}

impl Answer {
    /// None for what is no GPU: the software renderer of Windows, a virtual display or a neural
    /// processor.
    fn gpu(self) -> Option<Gpu> {
        let has = |bit: u32| self.kind & bit != 0;
        if !has(RENDERS) || has(IS_SOFTWARE) || has(IS_VIRTUAL_DISPLAY) || has(ONLY_COMPUTES) {
            return None;
        }
        let memory = self.memory.unwrap_or_default();
        let [vendor, device] = self.ids.unwrap_or_default();
        Some(Gpu {
            integrated: has(IS_INTEGRATED)
                || (!has(IS_DISCRETE) && memory < LEAST_MEMORY_OF_A_CARD),
            name: self.name.unwrap_or_default(),
            luid: self.luid,
            vendor,
            device,
            memory,
            driver: self.driver.map(|version| {
                let part = |bits: u32| (version >> bits) & 0xffff;
                format!("{}.{}.{}.{}", part(48), part(32), part(16), part(0))
            }),
        })
    }
}

/// The types and functions follow d3dkmthk.h of the Windows Driver Kit, which Microsoft describes
/// below <https://learn.microsoft.com/windows-hardware/drivers/ddi/d3dkmthk/>. windows-sys 0.61.2
/// has them behind its features for drivers. gdi32.dll hands the calls on to the kernel.
#[cfg(windows)]
mod native {
    use super::Answer;
    use crate::{
        system_info::decode,
        telemetry::native::{function, system_library},
    };
    use libloading::os::windows::Library;
    use std::{ffi::c_void, ptr::null_mut};
    use windows_sys::Win32::Foundation::{LUID, NTSTATUS, STATUS_SUCCESS};

    /// `D3DKMT_ADAPTERINFO`.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Adapter {
        handle: u32,
        luid: LUID,
        _sources: u32,
        _precise_present_regions: i32,
    }

    /// `D3DKMT_ENUMADAPTERS2`.
    #[repr(C)]
    struct Adapters {
        count: u32,
        list: *mut Adapter,
    }

    /// `D3DKMT_QUERYADAPTERINFO`.
    #[repr(C)]
    struct Question {
        adapter: u32,
        about: i32,
        answer: *mut c_void,
        size: u32,
    }

    /// `D3DKMT_QUERY_DEVICE_IDS`, here about the first of several linked cards.
    #[repr(C)]
    #[derive(Default)]
    struct DeviceIds {
        _part: u32,
        vendor: u32,
        device: u32,
        _others: [u32; 4],
    }

    /// `D3DKMT_SEGMENTSIZEINFO`, in bytes.
    #[repr(C)]
    #[derive(Default)]
    struct MemorySizes {
        dedicated: u64,
        _system: u64,
        _shared: u64,
    }

    /// `D3DKMT_ADAPTERREGISTRYINFO`. The first of the four texts is the name of the adapter.
    type Texts = [[u16; 260]; 4];

    const _: () = assert!(size_of::<Adapter>() == 20);
    const _: () = assert!(size_of::<Adapters>() == 16);
    const _: () = assert!(size_of::<Question>() == 24);
    const _: () = assert!(size_of::<DeviceIds>() == 28);
    const _: () = assert!(size_of::<MemorySizes>() == 24);
    const _: () = assert!(size_of::<Texts>() == 2080);

    // What can be asked, by `KMTQUERYADAPTERINFOTYPE`.
    const MEMORY_SIZES: i32 = 3;
    const TEXTS: i32 = 8;
    const KIND: i32 = 15;
    const DEVICE_IDS: i32 = 31;
    const DRIVER_VERSION: i32 = 49;

    type List = unsafe extern "system" fn(*mut Adapters) -> NTSTATUS;
    type Ask = unsafe extern "system" fn(*mut Question) -> NTSTATUS;
    /// The only field of `D3DKMT_CLOSEADAPTER` is the handle.
    type Close = unsafe extern "system" fn(*const u32) -> NTSTATUS;

    /// More adapters than any PC has, in case the number is wrong.
    const MAX_ADAPTERS: u32 = 1024;

    struct Kernel {
        list: List,
        ask: Ask,
        close: Close,
        _library: Library,
    }

    /// What the kernel knows about every adapter. There are none if it does not answer.
    pub(super) fn adapters() -> Vec<Answer> {
        let kernel = Kernel::open();
        kernel.map_or_else(Vec::new, |kernel| kernel.adapters())
    }

    impl Kernel {
        fn open() -> Option<Self> {
            let library = system_library("gdi32.dll")?;
            // SAFETY: the types are those of d3dkmthk.h, and the library is kept with the functions.
            unsafe {
                Some(Self {
                    list: function(&library, "D3DKMTEnumAdapters2")?,
                    ask: function(&library, "D3DKMTQueryAdapterInfo")?,
                    close: function(&library, "D3DKMTCloseAdapter")?,
                    _library: library,
                })
            }
        }

        fn adapters(&self) -> Vec<Answer> {
            let mut adapters = Adapters {
                count: 0,
                list: null_mut(),
            };
            // SAFETY: without a list the kernel only writes how many adapters there can be.
            if unsafe { (self.list)(&mut adapters) } != STATUS_SUCCESS {
                return Vec::new();
            }
            let mut found = vec![Adapter::default(); adapters.count.min(MAX_ADAPTERS) as usize];
            adapters = Adapters {
                count: found.len() as u32,
                list: found.as_mut_ptr(),
            };
            // SAFETY: the list is writable for the given count.
            if unsafe { (self.list)(&mut adapters) } != STATUS_SUCCESS {
                return Vec::new();
            }
            found.truncate(adapters.count as usize);
            let answers = found.iter().map(|adapter| {
                let answer = self.describe(adapter);
                // SAFETY: the kernel has opened the adapter for this list, and nobody uses it again.
                unsafe { (self.close)(&adapter.handle) };
                answer
            });
            answers.collect()
        }

        fn describe(&self, adapter: &Adapter) -> Answer {
            let &Adapter { handle, luid, .. } = adapter;
            // SAFETY: every question comes with the type of its answer.
            unsafe {
                let ids = self.ask(handle, DEVICE_IDS, DeviceIds::default());
                let memory = self.ask(handle, MEMORY_SIZES, MemorySizes::default());
                let texts: Option<Texts> = self.ask(handle, TEXTS, [[0; 260]; 4]);
                Answer {
                    luid: (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart),
                    kind: self.ask(handle, KIND, 0_u32).unwrap_or_default(),
                    name: texts.map(|[name, ..]| decode(&name)),
                    ids: ids.map(|ids| [ids.vendor, ids.device]),
                    memory: memory.map(|memory| memory.dedicated),
                    driver: self.ask(handle, DRIVER_VERSION, 0_u64),
                }
            }
        }

        /// Asks about an open adapter. `answer` is what the kernel finds and then writes over.
        ///
        /// # Safety
        /// `T` has to be the type that belongs to `about`.
        unsafe fn ask<T>(&self, adapter: u32, about: i32, mut answer: T) -> Option<T> {
            let mut question = Question {
                adapter,
                about,
                answer: (&raw mut answer).cast(),
                size: size_of::<T>() as u32,
            };
            // SAFETY: the answer is writable for its size. The caller answers for its type.
            let status = unsafe { (self.ask)(&mut question) };
            (status == STATUS_SUCCESS).then_some(answer)
        }
    }
}

/// Only the last one of these asks the kernel.
#[cfg(test)]
mod tests {
    use super::*;

    /// What the kernel tells about an RTX 4090 beside a virtual display (driver 32.0.16.2147).
    fn card() -> Answer {
        Answer {
            luid: 0x1529c,
            kind: 0x231b,
            name: Some("NVIDIA GeForce RTX 4090".to_owned()),
            ids: Some([0x10de, 0x2684]),
            memory: Some(24_138 << 20),
            driver: Some((32 << 48) | (16 << 16) | 2147),
        }
    }

    #[test]
    fn a_card_is_a_gpu_with_its_ids_and_driver() {
        let gpu = card().gpu().unwrap();
        assert_eq!(
            gpu,
            Gpu {
                name: "NVIDIA GeForce RTX 4090".to_owned(),
                luid: 0x1529c,
                vendor: 0x10de,
                device: 0x2684,
                integrated: false,
                memory: 24_138 << 20,
                driver: Some("32.0.16.2147".to_owned()),
            }
        );
        assert!(gpu.is_nvidia());
    }

    #[test]
    fn a_virtual_display_and_what_cannot_render_are_no_gpus() {
        for (kind, what) in [
            // It has the name and the IDs of the card that draws for it.
            (0x342, "a virtual display"),
            (0x105, "the software renderer of Windows"),
            (0x801, "a neural processor"),
            (0x002, "a display without a renderer"),
            (0, "nothing that the kernel knows"),
        ] {
            let adapter = Answer { kind, ..card() };
            assert_eq!(adapter.gpu(), None, "{what}");
        }
    }

    #[test]
    fn the_driver_tells_what_is_a_part_of_the_processor_and_else_its_memory() {
        for (kind, memory, integrated) in [
            (RENDERS | IS_INTEGRATED, 512 << 20, true),
            // The firmware can set aside much more for it.
            (RENDERS | IS_INTEGRATED, 16 << 30, true),
            (RENDERS | IS_DISCRETE, 16 << 30, false),
            (RENDERS, 128 << 20, true),
            (RENDERS, 16 << 30, false),
        ] {
            let adapter = Answer {
                kind,
                memory: Some(memory),
                ..card()
            };
            let gpu = adapter.gpu().unwrap();
            assert_eq!(gpu.integrated, integrated, "{kind:#x} {memory}");
        }
    }

    #[test]
    fn what_the_kernel_does_not_know_stays_empty() {
        let adapter = Answer {
            kind: RENDERS,
            ..Answer::default()
        };
        let gpu = adapter.gpu().unwrap();
        assert!(gpu.name.is_empty() && gpu.driver.is_none() && !gpu.is_nvidia());
    }

    /// This reads no sensor and changes nothing.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires a PC with a GPU"]
    fn the_gpus_of_this_pc_are_listed_once_each() {
        let gpus = list();
        println!("{gpus:#?}");
        assert!(!gpus.is_empty());
        for (place, gpu) in gpus.iter().enumerate() {
            assert!(gpu.vendor != 0 && !gpu.name.is_empty() && gpu.driver.is_some());
            assert!(gpus[..place].iter().all(|other| other.luid != gpu.luid));
        }
    }
}
