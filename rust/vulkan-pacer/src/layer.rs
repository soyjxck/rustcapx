//! The layer's functions in the call chains of Vulkan, and what they remember about instances and
//! devices.
//!
//! A layer gets into a chain because its lookups return functions of its own. This one has a
//! function for the few names below. It does its part and calls the next layer. For any other name
//! the lookups return what the next layer returns, so a function that this layer does not know
//! works as it would without it.
//!
//! Handles are passed on as they came. The layer neither wraps them nor creates objects of its own.

use crate::interface::{
    DeviceLink, INTERFACE_STRUCT, INTERFACE_VERSION, InstanceLink, NegotiateLayerInterface,
    find_link, look_up,
};
use crate::limit::{LimiterFactory, OptIn, QueueLimiters};
use ash::vk::{self, Handle};
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, PoisonError, RwLock};

/// The name by which an application enables the layer. The loader reads it from
/// `rustcapx_vulkan_pacer.json`, like the three values after it. A test compares them.
pub(crate) const LAYER_NAME: &CStr = c"VK_LAYER_RUSTCAPX_frame_pacer";
pub(crate) const DESCRIPTION: &CStr = c"Limits the frame rate of an application that asks for it";
/// The newest version that was checked for functions that present. There is only
/// `vkQueuePresentKHR`.
pub(crate) const API_VERSION: u32 = vk::make_api_version(0, 1, 4, 341);
pub(crate) const IMPLEMENTATION_VERSION: u32 = 1;

static INSTANCES: Registry<Instance> = Registry::new();
static DEVICES: Registry<Device> = Registry::new();

struct Instance {
    handle: vk::Instance,
    get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
    destroy_instance: Option<vk::PFN_vkDestroyInstance>,
    enumerate_device_extension_properties: Option<vk::PFN_vkEnumerateDeviceExtensionProperties>,
    /// None if the application did not ask for a limit.
    limiters: Option<LimiterFactory>,
}

struct Device {
    get_device_proc_addr: vk::PFN_vkGetDeviceProcAddr,
    destroy_device: Option<vk::PFN_vkDestroyDevice>,
    /// None if the application did not ask for a limit, or if the device cannot present.
    present: Option<LimitedPresent>,
}

struct LimitedPresent {
    queue_present: vk::PFN_vkQueuePresentKHR,
    queues: QueueLimiters,
}

/// What the layer knows about all instances or all devices, by their dispatch pointers.
///
/// The lock is held only to find or change an entry, never while a limiter or another layer runs.
/// Whoever uses an entry keeps it alive.
struct Registry<T>(RwLock<BTreeMap<usize, Arc<T>>>);

impl<T> Registry<T> {
    const fn new() -> Self {
        Self(RwLock::new(BTreeMap::new()))
    }

    fn insert(&self, key: usize, entry: T) {
        let mut entries = self.0.write().unwrap_or_else(PoisonError::into_inner);
        entries.insert(key, Arc::new(entry));
    }

    fn get(&self, key: usize) -> Option<Arc<T>> {
        let entries = self.0.read().unwrap_or_else(PoisonError::into_inner);
        entries.get(&key).cloned()
    }

    fn remove(&self, key: usize) -> Option<Arc<T>> {
        let mut entries = self.0.write().unwrap_or_else(PoisonError::into_inner);
        entries.remove(&key)
    }
}

/// The pointer to the loader's dispatch table, with which every dispatchable object starts. None
/// for a null handle.
///
/// An instance has the same one as its physical devices, and a device the same one as its queues.
/// So it leads from the object of a call to what the layer knows, and the loader's documentation
/// recommends it as the key.
///
/// # Safety
///
/// `handle` is null or valid.
unsafe fn dispatch_key(handle: impl Handle) -> Option<usize> {
    let object = handle.as_raw() as usize as *const *const c_void;
    if object.is_null() {
        return None;
    }
    // SAFETY: a valid handle points to an object that starts with this pointer.
    Some(unsafe { object.read() }.addr())
}

/// Agrees on the interface version with the loader and returns the layer's lookups.
///
/// # Safety
///
/// `p_version_struct` is null or points to a structure that nothing else uses during the call.
pub(crate) unsafe fn negotiate<O: OptIn>(
    p_version_struct: *mut NegotiateLayerInterface,
) -> vk::Result {
    // SAFETY: the caller promises just this.
    let Some(interface) = (unsafe { p_version_struct.as_mut() }) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    if interface.s_type != INTERFACE_STRUCT
        || interface.loader_layer_interface_version < INTERFACE_VERSION
    {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    }
    interface.loader_layer_interface_version = INTERFACE_VERSION;
    interface.pfn_get_instance_proc_addr = Some(get_instance_proc_addr::<O>);
    interface.pfn_get_device_proc_addr = Some(get_device_proc_addr);
    // This lookup is for layers with new functions that take a physical device.
    interface.pfn_get_physical_device_proc_addr = None;
    vk::Result::SUCCESS
}

/// `vkGetInstanceProcAddr`.
unsafe extern "system" fn get_instance_proc_addr<O: OptIn>(
    instance: vk::Instance,
    p_name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    if p_name.is_null() {
        return None;
    }
    // SAFETY: the name is a string.
    let name = unsafe { CStr::from_ptr(p_name) }.to_bytes();
    let own = function_without_instance::<O>(name);
    if own.is_some() {
        return own;
    }
    // SAFETY: the handle is null or valid.
    let state = unsafe { dispatch_key(instance) }.and_then(|key| INSTANCES.get(key))?;
    match name {
        b"vkDestroyInstance" => untyped!(destroy_instance, vk::PFN_vkDestroyInstance),
        b"vkEnumerateDeviceExtensionProperties" => untyped!(
            enumerate_device_extension_properties,
            vk::PFN_vkEnumerateDeviceExtensionProperties
        ),
        b"vkGetDeviceProcAddr" => untyped!(get_device_proc_addr, vk::PFN_vkGetDeviceProcAddr),
        b"vkDestroyDevice" => untyped!(destroy_device, vk::PFN_vkDestroyDevice),
        _ => {
            // SAFETY: the arguments are those of this call.
            let next = unsafe { (state.get_instance_proc_addr)(instance, p_name) };
            if name == b"vkQueuePresentKHR" && state.limiters.is_some() {
                // It only takes the place of a function that is there.
                next.and(untyped!(queue_present, vk::PFN_vkQueuePresentKHR))
            } else {
                next
            }
        }
    }
}

/// The layer's functions that are found with any instance and without one.
///
/// The loader asks for `vkCreateInstance` with an instance that no layer knows yet. Some layers
/// ask for `vkCreateDevice` without one, although Vulkan does not allow it.
fn function_without_instance<O: OptIn>(name: &[u8]) -> vk::PFN_vkVoidFunction {
    match name {
        b"vkGetInstanceProcAddr" => {
            untyped!(get_instance_proc_addr::<O>, vk::PFN_vkGetInstanceProcAddr)
        }
        b"vkCreateInstance" => untyped!(create_instance::<O>, vk::PFN_vkCreateInstance),
        b"vkCreateDevice" => untyped!(create_device, vk::PFN_vkCreateDevice),
        b"vkEnumerateInstanceLayerProperties" => untyped!(
            enumerate_instance_layer_properties,
            vk::PFN_vkEnumerateInstanceLayerProperties
        ),
        b"vkEnumerateInstanceExtensionProperties" => untyped!(
            enumerate_instance_extension_properties,
            vk::PFN_vkEnumerateInstanceExtensionProperties
        ),
        _ => None,
    }
}

/// `vkGetDeviceProcAddr`.
unsafe extern "system" fn get_device_proc_addr(
    device: vk::Device,
    p_name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    if p_name.is_null() {
        return None;
    }
    // SAFETY: the handle is null or valid.
    let state = unsafe { dispatch_key(device) }.and_then(|key| DEVICES.get(key))?;
    // SAFETY: the name is a string.
    match unsafe { CStr::from_ptr(p_name) }.to_bytes() {
        b"vkGetDeviceProcAddr" => untyped!(get_device_proc_addr, vk::PFN_vkGetDeviceProcAddr),
        b"vkDestroyDevice" => untyped!(destroy_device, vk::PFN_vkDestroyDevice),
        b"vkQueuePresentKHR" if state.present.is_some() => {
            untyped!(queue_present, vk::PFN_vkQueuePresentKHR)
        }
        // SAFETY: the arguments are those of this call.
        _ => unsafe { (state.get_device_proc_addr)(device, p_name) },
    }
}

/// Ignore loader-side enabling alone. A nonempty list in the original
/// create info must explicitly name this layer before we consult the rate.
///
/// # Safety
/// The layer name array and strings must satisfy the vkCreateInstance contract.
unsafe fn requested(info: &vk::InstanceCreateInfo<'_>) -> bool {
    if info.pp_enabled_layer_names.is_null() {
        return false;
    }
    (0..info.enabled_layer_count as usize).any(|index| {
        // SAFETY: each of the enabled names is a valid terminated string for the call.
        unsafe { is_this_layer(*info.pp_enabled_layer_names.add(index)) }
    })
}

/// `vkCreateInstance`.
unsafe extern "system" fn create_instance<O: OptIn>(
    p_create_info: *const vk::InstanceCreateInfo<'_>,
    p_allocator: *const vk::AllocationCallbacks<'_>,
    p_instance: *mut vk::Instance,
) -> vk::Result {
    // SAFETY: the create info is valid, and so is its chain.
    let Some((lookup, create)) = (unsafe { next_of_instance((*p_create_info).p_next) }) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    // `*p_instance` is not to be touched before this call. The loader keeps an object of its own
    // there, which the end of the chain needs.
    // SAFETY: the arguments are those of this call.
    let result = unsafe { create(p_create_info, p_allocator, p_instance) };
    if result != vk::Result::SUCCESS {
        return result;
    }
    // SAFETY: the instance was created, so its handle is there.
    let handle = unsafe { p_instance.read() };
    // Both functions have to be looked up now. The end of the chain in loader 1.3.250 answers a
    // later lookup with the start of the chain, and the layer would call itself without end.
    // SAFETY: the instance belongs to the lookup, and the fields have the types of these names.
    let (destroy_instance, enumerate_device_extension_properties) = unsafe {
        (
            look_up(lookup, handle, c"vkDestroyInstance"),
            look_up(lookup, handle, c"vkEnumerateDeviceExtensionProperties"),
        )
    };
    let instance = Instance {
        handle,
        get_instance_proc_addr: lookup,
        destroy_instance,
        enumerate_device_extension_properties,
        // SAFETY: vkCreateInstance's arguments remain valid until this call returns.
        limiters: if unsafe { requested(&*p_create_info) } {
            O::limiters()
        } else {
            None
        },
    };
    // SAFETY: the handle is valid.
    if let Some(key) = unsafe { dispatch_key(handle) } {
        INSTANCES.insert(key, instance);
    }
    result
}

/// Takes the next layer's lookup and its `vkCreateInstance` out of the chain, and moves the chain
/// on to the link of the next layer. None if the chain is not that of a loader.
///
/// # Safety
///
/// `p_next` is the chain of a call to `vkCreateInstance` that has not returned.
unsafe fn next_of_instance(
    p_next: *const c_void,
) -> Option<(vk::PFN_vkGetInstanceProcAddr, vk::PFN_vkCreateInstance)> {
    let s_type = vk::StructureType::LOADER_INSTANCE_CREATE_INFO;
    // SAFETY: in this chain, only the loader uses the type, and for this structure.
    let info = unsafe { find_link::<InstanceLink>(p_next, s_type) }?;
    // SAFETY: the structure holds a link, and both are valid until the call returns.
    let link = unsafe { (*info).p_layer_info.read() };
    let lookup = link.pfn_next_get_instance_proc_addr?;
    // SAFETY: this function is looked up without an instance, and it has this type.
    let create = unsafe { look_up(lookup, vk::Instance::null(), c"vkCreateInstance") }?;
    // SAFETY: the loader expects every layer to write here. The next one reads its link from it.
    unsafe { (*info).p_layer_info = link.p_next };
    Some((lookup, create))
}

/// `vkDestroyInstance`.
unsafe extern "system" fn destroy_instance(
    instance: vk::Instance,
    p_allocator: *const vk::AllocationCallbacks<'_>,
) {
    // The entry goes first. Once the instance is gone, another thread may create one with the same
    // dispatch pointer.
    // SAFETY: the handle is null or valid.
    let state = unsafe { dispatch_key(instance) }.and_then(|key| INSTANCES.remove(key));
    if let Some(destroy) = state.and_then(|state| state.destroy_instance) {
        // SAFETY: the arguments are those of this call.
        unsafe { destroy(instance, p_allocator) };
    }
}

/// `vkCreateDevice`.
unsafe extern "system" fn create_device(
    physical_device: vk::PhysicalDevice,
    p_create_info: *const vk::DeviceCreateInfo<'_>,
    p_allocator: *const vk::AllocationCallbacks<'_>,
    p_device: *mut vk::Device,
) -> vk::Result {
    // SAFETY: the handle is valid.
    let instance = unsafe { dispatch_key(physical_device) }.and_then(|key| INSTANCES.get(key));
    let Some(instance) = instance else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    // SAFETY: the create info is valid, and so is its chain. The instance is that of the physical
    // device.
    let next = unsafe { next_of_device((*p_create_info).p_next, instance.handle) };
    let Some((lookup, create)) = next else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    // SAFETY: the arguments are those of this call.
    let result = unsafe { create(physical_device, p_create_info, p_allocator, p_device) };
    if result != vk::Result::SUCCESS {
        return result;
    }
    // SAFETY: the device was created, so its handle is there.
    let handle = unsafe { p_device.read() };
    // Without `VK_KHR_swapchain` there is no present. The lookups then keep returning null.
    let present = instance.limiters.clone().and_then(|limiters| {
        // SAFETY: the device belongs to the lookup, and the field has the type of this name.
        let queue_present = unsafe { look_up(lookup, handle, c"vkQueuePresentKHR") }?;
        Some(LimitedPresent {
            queue_present,
            queues: QueueLimiters::new(limiters),
        })
    });
    let device = Device {
        get_device_proc_addr: lookup,
        // SAFETY: as for the present function.
        destroy_device: unsafe { look_up(lookup, handle, c"vkDestroyDevice") },
        present,
    };
    // SAFETY: the handle is valid, and the loader has already set its dispatch pointer.
    if let Some(key) = unsafe { dispatch_key(handle) } {
        DEVICES.insert(key, device);
    }
    result
}

/// [`next_of_instance`] for a device: the next layer's lookup for devices and its `vkCreateDevice`.
///
/// # Safety
///
/// `p_next` is the chain of a call to `vkCreateDevice` that has not returned, and `instance` is
/// the instance of its physical device.
unsafe fn next_of_device(
    p_next: *const c_void,
    instance: vk::Instance,
) -> Option<(vk::PFN_vkGetDeviceProcAddr, vk::PFN_vkCreateDevice)> {
    let s_type = vk::StructureType::LOADER_DEVICE_CREATE_INFO;
    // SAFETY: in this chain, only the loader uses the type, and for this structure.
    let info = unsafe { find_link::<DeviceLink>(p_next, s_type) }?;
    // SAFETY: the structure holds a link, and both are valid until the call returns.
    let link = unsafe { (*info).p_layer_info.read() };
    let lookup = link.pfn_next_get_device_proc_addr?;
    let instance_lookup = link.pfn_next_get_instance_proc_addr?;
    // SAFETY: the instance is valid for the next layer's lookup, and the function has this type.
    let create = unsafe { look_up(instance_lookup, instance, c"vkCreateDevice") }?;
    // SAFETY: the loader expects every layer to write here. The next one reads its link from it.
    unsafe { (*info).p_layer_info = link.p_next };
    Some((lookup, create))
}

/// `vkDestroyDevice`.
unsafe extern "system" fn destroy_device(
    device: vk::Device,
    p_allocator: *const vk::AllocationCallbacks<'_>,
) {
    // The entry goes first, as for an instance.
    // SAFETY: the handle is null or valid.
    let state = unsafe { dispatch_key(device) }.and_then(|key| DEVICES.remove(key));
    if let Some(destroy) = state.and_then(|state| state.destroy_device) {
        // SAFETY: the arguments are those of this call.
        unsafe { destroy(device, p_allocator) };
    }
}

/// `vkQueuePresentKHR`.
unsafe extern "system" fn queue_present(
    queue: vk::Queue,
    p_present_info: *const vk::PresentInfoKHR<'_>,
) -> vk::Result {
    // SAFETY: the handle is null or valid.
    let device = unsafe { dispatch_key(queue) }.and_then(|key| DEVICES.get(key));
    let Some(present) = device.as_ref().and_then(|device| device.present.as_ref()) else {
        // The device was destroyed or cannot present, so there is nobody to pass the call on to.
        return vk::Result::ERROR_UNKNOWN;
    };
    present.queues.wait(queue);
    // SAFETY: the arguments are those of this call.
    unsafe { (present.queue_present)(queue, p_present_info) }
}

/// `vkEnumerateInstanceLayerProperties`, which lists this layer alone.
unsafe extern "system" fn enumerate_instance_layer_properties(
    p_property_count: *mut u32,
    p_properties: *mut vk::LayerProperties,
) -> vk::Result {
    let properties = vk::LayerProperties::default()
        .spec_version(API_VERSION)
        .implementation_version(IMPLEMENTATION_VERSION)
        .layer_name(LAYER_NAME)
        .and_then(|properties| properties.description(DESCRIPTION));
    let Ok(properties) = properties else {
        return vk::Result::ERROR_UNKNOWN;
    };
    // SAFETY: the count is valid. It says for how many there is room, unless the list is null.
    unsafe {
        if !p_properties.is_null() {
            if p_property_count.read() == 0 {
                return vk::Result::INCOMPLETE;
            }
            p_properties.write(properties);
        }
        p_property_count.write(1);
    }
    vk::Result::SUCCESS
}

/// `vkEnumerateInstanceExtensionProperties`, which answers for this layer alone. It has none.
unsafe extern "system" fn enumerate_instance_extension_properties(
    p_layer_name: *const c_char,
    p_property_count: *mut u32,
    _p_properties: *mut vk::ExtensionProperties,
) -> vk::Result {
    // SAFETY: the name is null or a string.
    if !unsafe { is_this_layer(p_layer_name) } {
        return vk::Result::ERROR_LAYER_NOT_PRESENT;
    }
    // SAFETY: the count is valid.
    unsafe { p_property_count.write(0) };
    vk::Result::SUCCESS
}

/// `vkEnumerateDeviceExtensionProperties`. This layer has none, and other questions are passed on.
unsafe extern "system" fn enumerate_device_extension_properties(
    physical_device: vk::PhysicalDevice,
    p_layer_name: *const c_char,
    p_property_count: *mut u32,
    p_properties: *mut vk::ExtensionProperties,
) -> vk::Result {
    // SAFETY: the name is null or a string.
    if unsafe { is_this_layer(p_layer_name) } {
        // SAFETY: the count is valid.
        unsafe { p_property_count.write(0) };
        return vk::Result::SUCCESS;
    }
    // SAFETY: the handle is valid.
    let next = unsafe { dispatch_key(physical_device) }
        .and_then(|key| INSTANCES.get(key))
        .and_then(|instance| instance.enumerate_device_extension_properties);
    let Some(next) = next else {
        return vk::Result::ERROR_UNKNOWN;
    };
    // SAFETY: the arguments are those of this call.
    unsafe {
        next(
            physical_device,
            p_layer_name,
            p_property_count,
            p_properties,
        )
    }
}

/// Tells whether a question about extensions is about this layer.
///
/// # Safety
///
/// `p_layer_name` is null or a string.
unsafe fn is_this_layer(p_layer_name: *const c_char) -> bool {
    // SAFETY: a name that is not null is a string.
    !p_layer_name.is_null() && unsafe { CStr::from_ptr(p_layer_name) } == LAYER_NAME
}
