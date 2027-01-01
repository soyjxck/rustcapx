//! RustCapX adaptation of selected declarations from `vulkan/vk_layer.h`.
//! The Rust definitions use ash types, rename fields and combine the two link-info
//! prefixes in `LayerCreateInfo<T>`. Only the active layer link of the C union is read.
//! The chain traversal and typed lookups below are RustCapX code.
//!
//! Upstream header credits (Apache-2.0, see `rust/notices/vulkan-headers-LICENSE.txt`):
//!
//! - Copyright 2015-2023 The Khronos Group Inc.
//! - Copyright 2015-2023 Valve Corporation
//! - Copyright 2015-2023 LunarG, Inc.
//!
//! References:
//!
//! - <https://github.com/KhronosGroup/Vulkan-Headers/blob/b5c8f996196ba4aa6d8f97e52b5d3b6e70f7e4e2/include/vulkan/vk_layer.h>
//! - <https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderLayerInterface.md>

use ash::vk;
use std::ffi::{CStr, c_char, c_void};
use std::mem;

/// `CURRENT_LOADER_LAYER_INTERFACE_VERSION`. Since version 2 the loader takes the lookups of a
/// layer from the negotiation. Before, it looked for exports, which this layer does not have.
pub(crate) const INTERFACE_VERSION: u32 = 2;

/// `LAYER_NEGOTIATE_INTERFACE_STRUCT`, the type of a [`NegotiateLayerInterface`].
pub(crate) const INTERFACE_STRUCT: i32 = 1;

/// `VK_LAYER_LINK_INFO`, the function of the [`LayerCreateInfo`] that holds the links.
pub(crate) const LINK_INFO: i32 = 0;

/// `PFN_GetPhysicalDeviceProcAddr`, which has the signature of `vkGetInstanceProcAddr`.
pub(crate) type GetPhysicalDeviceProcAddr = vk::PFN_vkGetInstanceProcAddr;

/// `VkNegotiateLayerInterface`.
#[repr(C)]
pub struct NegotiateLayerInterface {
    pub(crate) s_type: i32,
    pub(crate) p_next: *mut c_void,
    pub(crate) loader_layer_interface_version: u32,
    pub(crate) pfn_get_instance_proc_addr: Option<vk::PFN_vkGetInstanceProcAddr>,
    pub(crate) pfn_get_device_proc_addr: Option<vk::PFN_vkGetDeviceProcAddr>,
    pub(crate) pfn_get_physical_device_proc_addr: Option<GetPhysicalDeviceProcAddr>,
}

/// `VkLayerInstanceLink`: the lookups of the next layer, and the link after it.
#[repr(C)]
pub(crate) struct InstanceLink {
    pub(crate) p_next: *mut InstanceLink,
    pub(crate) pfn_next_get_instance_proc_addr: Option<vk::PFN_vkGetInstanceProcAddr>,
    pub(crate) pfn_next_get_physical_device_proc_addr: Option<GetPhysicalDeviceProcAddr>,
}

/// `VkLayerDeviceLink`, the same for a device.
#[repr(C)]
pub(crate) struct DeviceLink {
    pub(crate) p_next: *mut DeviceLink,
    pub(crate) pfn_next_get_instance_proc_addr: Option<vk::PFN_vkGetInstanceProcAddr>,
    pub(crate) pfn_next_get_device_proc_addr: Option<vk::PFN_vkGetDeviceProcAddr>,
}

/// `VkLayerInstanceCreateInfo` with an [`InstanceLink`] and `VkLayerDeviceCreateInfo` with a
/// [`DeviceLink`].
#[repr(C)]
pub(crate) struct LayerCreateInfo<T> {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    /// Says what the union after it holds.
    pub(crate) function: i32,
    /// The union, as far as this layer needs it. It is a link only if `function` is [`LINK_INFO`].
    pub(crate) p_layer_info: *mut T,
}

/// Finds the structure with the layer's link in a `pNext` chain.
///
/// The loader puts several structures of the same type into a chain. The others hold callbacks and
/// flags, and only their `function` tells them apart.
///
/// # Safety
///
/// `p_next` is null or a valid chain. All its structures of the type `s_type` come from the loader
/// and are a [`LayerCreateInfo<T>`].
pub(crate) unsafe fn find_link<T>(
    p_next: *const c_void,
    s_type: vk::StructureType,
) -> Option<*mut LayerCreateInfo<T>> {
    let mut next = p_next.cast::<vk::BaseInStructure<'_>>();
    while !next.is_null() {
        // SAFETY: every structure of a chain starts with its type and the pointer to the next one.
        let base = unsafe { next.read() };
        if base.s_type == s_type {
            let info = next.cast_mut().cast::<LayerCreateInfo<T>>();
            // SAFETY: the type says that this is the loader's structure. Its union is only read if
            // it holds a link. The flags of another function would not even fill a pointer.
            let has_link =
                unsafe { (*info).function == LINK_INFO && !(*info).p_layer_info.is_null() };
            if has_link {
                return Some(info);
            }
        }
        next = base.p_next;
    }
    None
}

/// Looks up a function and gives it its type.
///
/// # Safety
///
/// `object` is valid for `lookup`, and `F` is the function pointer type that belongs to `name`.
pub(crate) unsafe fn look_up<H, F>(
    lookup: unsafe extern "system" fn(H, *const c_char) -> vk::PFN_vkVoidFunction,
    object: H,
    name: &CStr,
) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<unsafe extern "system" fn()>()) };
    // SAFETY: the caller vouches for the object, and the name is a string.
    let function = unsafe { lookup(object, name.as_ptr()) }?;
    // SAFETY: this is the function called `name`, and the caller vouches for its type.
    Some(unsafe { mem::transmute_copy(&function) })
}

/// A function of this layer the way a lookup returns it: without its type, which follows from the
/// name that was looked up.
macro_rules! untyped {
    ($function:expr, $type:ty) => {{
        let function: $type = $function;
        // SAFETY: a function pointer stays one. Who looked it up gives it its type back.
        Some(unsafe { std::mem::transmute::<$type, unsafe extern "system" fn()>(function) })
    }};
}
