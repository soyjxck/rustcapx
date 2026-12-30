//! A loader and a driver made of plain memory, with the application that uses them.
//!
//! They treat the layer the way `loader_create_instance_chain` and `loader_create_device_chain` in
//! `loader.c` of the Khronos loader do:
//!
//! - Every dispatchable object starts with a dispatch pointer. A device shares it with its queues,
//!   an instance with its physical devices.
//! - An object of the loader is already in the place of the new handle when a creation starts.
//! - Several structures of the loader are in the `pNext` chain. One of them holds the links.
//!
//! All objects are leaked. The layer recognizes them by their addresses, so no address may come
//! back for another object while the tests run beside each other.

use crate::interface::{
    DeviceLink, INTERFACE_STRUCT, INTERFACE_VERSION, InstanceLink, LINK_INFO, LayerCreateInfo,
    NegotiateLayerInterface, find_link, look_up,
};
use crate::layer::negotiate;
use crate::limit::{Limiter, LimiterFactory, OptIn};
use ash::vk::{self, Handle};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::{mem, ptr};

/// So many extensions has the physical device of the driver.
pub(super) const DRIVER_EXTENSIONS: u32 = 3;

/// What reached the driver and the limiters, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Event {
    CreateInstance,
    CreateDevice,
    /// `known` tells whether the layer still answered for the object at that moment.
    DestroyInstance {
        known: bool,
    },
    DestroyDevice {
        device: vk::Device,
        known: bool,
    },
    Present(vk::Queue),
    /// The limiter with this number was asked. They are numbered in the order they are made.
    Wait(u32),
    /// The limiter with this number was dropped.
    LimiterGone(u32),
}

/// What the next layer gets when something is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Creation {
    /// The addresses of both arguments.
    pub(super) info: usize,
    pub(super) allocator: usize,
    /// The address of the link that it finds for itself.
    pub(super) link: usize,
    /// So many structures are in the chain.
    pub(super) structures: usize,
}

/// The loader and the driver of one test, and what happened to them.
pub(super) struct World {
    /// The layer's lookups, as the negotiation returned them.
    instance_lookup: vk::PFN_vkGetInstanceProcAddr,
    device_lookup: vk::PFN_vkGetDeviceProcAddr,
    events: Mutex<Vec<Event>>,
    creations: Mutex<Vec<Creation>>,
    /// The results of the next creations and presents. Without one they succeed.
    results: Mutex<VecDeque<vk::Result>>,
    /// Functions that the driver does not have.
    missing: Mutex<Vec<&'static CStr>>,
    limiters: AtomicU32,
    /// The address of the last present info that reached the driver.
    present_info: AtomicUsize,
}

impl World {
    /// Negotiates with the layer as the loader does.
    pub(super) fn new() -> &'static Self {
        let mut interface = negotiation(INTERFACE_VERSION);
        // SAFETY: the structure outlives the call.
        let result = unsafe { negotiate::<TestOptIn>(&mut interface) };
        assert_eq!(result, vk::Result::SUCCESS);
        Box::leak(Box::new(Self {
            instance_lookup: interface.pfn_get_instance_proc_addr.unwrap(),
            device_lookup: interface.pfn_get_device_proc_addr.unwrap(),
            events: Mutex::default(),
            creations: Mutex::default(),
            results: Mutex::default(),
            missing: Mutex::default(),
            limiters: AtomicU32::default(),
            present_info: AtomicUsize::default(),
        }))
    }

    /// Calls the layer's `vkCreateInstance`. The application asks for these limiters.
    pub(super) fn create_instance(
        &'static self,
        limiters: Option<LimiterFactory>,
        info: &vk::InstanceCreateInfo<'_>,
        p_allocator: *const vk::AllocationCallbacks<'_>,
    ) -> (vk::Result, Instance) {
        LIMITERS.set(limiters);
        let mut handle: vk::Instance = self.object(new_dispatch());
        // Like the loader, this asks with an instance that no layer knows yet.
        // SAFETY: the handle is valid, and the function has this type.
        let create: vk::PFN_vkCreateInstance =
            unsafe { look_up(self.instance_lookup, handle, c"vkCreateInstance") }.unwrap();
        // SAFETY: all arguments are valid during the call.
        let result = unsafe { create(info, p_allocator, &mut handle) };
        (result, self.instance_with(handle))
    }

    /// An instance of an application that asks for these limiters.
    pub(super) fn instance(&'static self, limiters: Option<LimiterFactory>) -> Instance {
        let names = [
            c"VK_LAYER_other".as_ptr(),
            crate::layer::LAYER_NAME.as_ptr(),
        ];
        let info = vk::InstanceCreateInfo {
            p_next: instance_chain(Some(get_instance_proc_addr)).p_next,
            ..Default::default()
        }
        .enabled_layer_names(&names);
        let (result, instance) = self.create_instance(limiters, &info, ptr::null());
        assert_eq!(result, vk::Result::SUCCESS);
        instance
    }

    /// Lookups without an instance.
    pub(super) fn no_instance(&'static self) -> Instance {
        self.instance_with(vk::Instance::null())
    }

    fn instance_with(&'static self, handle: vk::Instance) -> Instance {
        // SAFETY: the handle is null or valid, and the function has the type of the field.
        let destroy_instance =
            unsafe { look_up(self.instance_lookup, handle, c"vkDestroyInstance") };
        Instance {
            world: self,
            handle,
            destroy_instance,
        }
    }

    /// Limiters that never wait and note what happens to them.
    pub(super) fn limiters(&'static self) -> LimiterFactory {
        Arc::new(move || {
            let number = self.limiters.fetch_add(1, Ordering::Relaxed);
            let limiter = NotingLimiter {
                world: self,
                number,
            };
            Some(Box::new(limiter) as Box<dyn Limiter>)
        })
    }

    /// Makes the next creation or present below the layer return this.
    pub(super) fn return_next(&self, result: vk::Result) {
        self.results.lock().unwrap().push_back(result);
    }

    /// Takes a function away from the driver.
    pub(super) fn remove(&self, name: &'static CStr) {
        self.missing.lock().unwrap().push(name);
    }

    /// What happened since the last call.
    pub(super) fn take_events(&self) -> Vec<Event> {
        mem::take(&mut *self.events.lock().unwrap())
    }

    pub(super) fn creations(&self) -> Vec<Creation> {
        self.creations.lock().unwrap().clone()
    }

    pub(super) fn present_info(&self) -> usize {
        self.present_info.load(Ordering::Relaxed)
    }

    /// Makes a dispatchable object.
    fn object<H: Handle>(&'static self, dispatch: *const u8) -> H {
        let object = Box::into_raw(Box::new(Object {
            dispatch,
            world: self,
        }));
        H::from_raw(object as usize as u64)
    }

    fn note(&self, event: Event) {
        self.events.lock().unwrap().push(event);
    }

    fn has(&self, name: &CStr) -> bool {
        !self.missing.lock().unwrap().contains(&name)
    }

    fn result(&self) -> vk::Result {
        let result = self.results.lock().unwrap().pop_front();
        result.unwrap_or(vk::Result::SUCCESS)
    }

    /// Does what the next layer does first, notes what it got and returns the result.
    ///
    /// # Safety
    ///
    /// `p_next` is the chain of the creation, and `T` the link that belongs to `s_type`.
    unsafe fn create<T>(
        &self,
        info: usize,
        allocator: usize,
        p_next: *const c_void,
        s_type: vk::StructureType,
    ) -> vk::Result {
        // SAFETY: the caller promises just this.
        let link = unsafe { find_link::<T>(p_next, s_type) };
        let mut structures = 0;
        let mut next = p_next.cast::<vk::BaseInStructure<'_>>();
        while !next.is_null() {
            structures += 1;
            // SAFETY: the chain is valid.
            next = unsafe { (*next).p_next };
        }
        self.creations.lock().unwrap().push(Creation {
            info,
            allocator,
            // SAFETY: `find_link` returned a structure with a link.
            link: link.map_or(0, |info| unsafe { (*info).p_layer_info }.addr()),
            structures,
        });
        self.result()
    }
}

/// An instance as the application sees it. It may not exist, if its creation failed.
pub(super) struct Instance {
    world: &'static World,
    handle: vk::Instance,
    destroy_instance: Option<vk::PFN_vkDestroyInstance>,
}

impl Instance {
    /// What the layer returns for this name.
    pub(super) fn function(&self, name: &CStr) -> vk::PFN_vkVoidFunction {
        // SAFETY: the handle is null or valid, and the name is a string.
        unsafe { (self.world.instance_lookup)(self.handle, name.as_ptr()) }
    }

    /// Tells whether the layer returns the same as the driver for this name.
    pub(super) fn passes(&self, name: &CStr) -> bool {
        // SAFETY: the handle is null or valid, and the name is a string.
        let driver = unsafe { get_instance_proc_addr(self.handle, name.as_ptr()) };
        address(self.function(name)) == address(driver)
    }

    /// Returns the layer's function with this name.
    ///
    /// # Safety
    ///
    /// `F` is the function pointer type that belongs to the name.
    unsafe fn look_up<F>(&self, name: &CStr) -> F {
        // SAFETY: the handle is null or valid, and the caller vouches for the type.
        unsafe { look_up(self.world.instance_lookup, self.handle, name) }.unwrap()
    }

    /// Asks the layer for its list of layers, with room for up to two. Without room, this asks for
    /// their number alone. Returns the first one with the number.
    pub(super) fn layers(&self, room: Option<u32>) -> (vk::Result, u32, vk::LayerProperties) {
        // SAFETY: the function has this type.
        let enumerate: vk::PFN_vkEnumerateInstanceLayerProperties =
            unsafe { self.look_up(c"vkEnumerateInstanceLayerProperties") };
        let mut list = [vk::LayerProperties::default(); 2];
        let mut count = room.unwrap_or(u32::MAX);
        let p_properties = room.map_or(ptr::null_mut(), |_| list.as_mut_ptr());
        // SAFETY: the count is valid, and the list is null or has the room that the count says.
        let result = unsafe { enumerate(&mut count, p_properties) };
        (result, count, list[0])
    }

    /// Asks the layer for the number of instance extensions of the layer with this name.
    pub(super) fn extensions(&self, p_layer_name: *const c_char) -> Result<u32, vk::Result> {
        // SAFETY: the function has this type.
        let enumerate: vk::PFN_vkEnumerateInstanceExtensionProperties =
            unsafe { self.look_up(c"vkEnumerateInstanceExtensionProperties") };
        let mut count = u32::MAX;
        // SAFETY: the name is null or a string, and the count is valid.
        let result = unsafe { enumerate(p_layer_name, &mut count, ptr::null_mut()) };
        result.result_with_success(count)
    }

    /// Calls the layer's `vkCreateDevice` for a physical device of this instance.
    pub(super) fn create_device(
        &self,
        info: &vk::DeviceCreateInfo<'_>,
        p_allocator: *const vk::AllocationCallbacks<'_>,
    ) -> (vk::Result, Device) {
        // SAFETY: the function has this type.
        let create: vk::PFN_vkCreateDevice = unsafe { self.look_up(c"vkCreateDevice") };
        let mut handle: vk::Device = self.world.object(new_dispatch());
        // SAFETY: all arguments are valid during the call.
        let result = unsafe { create(self.physical_device(), info, p_allocator, &mut handle) };
        let lookup = self.world.device_lookup;
        // SAFETY: the handle is valid, and the functions have the types of the fields.
        let (destroy_device, queue_present) = unsafe {
            (
                look_up(lookup, handle, c"vkDestroyDevice"),
                look_up(lookup, handle, c"vkQueuePresentKHR"),
            )
        };
        let device = Device {
            world: self.world,
            handle,
            destroy_device,
            queue_present,
        };
        (result, device)
    }

    pub(super) fn device(&self) -> Device {
        let chain = device_chain(Some(get_instance_proc_addr), Some(get_device_proc_addr));
        let info = vk::DeviceCreateInfo {
            p_next: chain.p_next,
            ..Default::default()
        };
        let (result, device) = self.create_device(&info, ptr::null());
        assert_eq!(result, vk::Result::SUCCESS);
        device
    }

    /// Asks the layer for the number of device extensions of a layer, or of the driver with null.
    pub(super) fn device_extensions(&self, p_layer_name: *const c_char) -> u32 {
        // SAFETY: the function has this type.
        let enumerate: vk::PFN_vkEnumerateDeviceExtensionProperties =
            unsafe { self.look_up(c"vkEnumerateDeviceExtensionProperties") };
        let mut count = u32::MAX;
        // SAFETY: the name is null or a string, and the count is valid.
        let result = unsafe {
            enumerate(
                self.physical_device(),
                p_layer_name,
                &mut count,
                ptr::null_mut(),
            )
        };
        assert_eq!(result, vk::Result::SUCCESS);
        count
    }

    pub(super) fn destroy(&self) {
        self.destroy_handle(self.handle);
    }

    /// Calls the layer's `vkDestroyInstance` with another handle.
    pub(super) fn destroy_handle(&self, handle: vk::Instance) {
        // SAFETY: the handle is null or was valid, and the tests never free an object.
        unsafe { self.destroy_instance.unwrap()(handle, ptr::null()) };
    }

    fn physical_device(&self) -> vk::PhysicalDevice {
        self.world.object(object(self.handle).dispatch)
    }
}

/// A device as the application sees it. It keeps its functions, as applications do, so they can
/// still be called when the device is gone.
pub(super) struct Device {
    world: &'static World,
    pub(super) handle: vk::Device,
    destroy_device: Option<vk::PFN_vkDestroyDevice>,
    queue_present: Option<vk::PFN_vkQueuePresentKHR>,
}

impl Device {
    /// What the layer returns for this name.
    pub(super) fn function(&self, name: &CStr) -> vk::PFN_vkVoidFunction {
        // SAFETY: the handle is valid, and the name is a string.
        unsafe { (self.world.device_lookup)(self.handle, name.as_ptr()) }
    }

    /// Tells whether the layer returns the same as the driver for this name.
    pub(super) fn passes(&self, name: &CStr) -> bool {
        // SAFETY: the handle is valid, and the name is a string.
        let driver = unsafe { get_device_proc_addr(self.handle, name.as_ptr()) };
        address(self.function(name)) == address(driver)
    }

    /// Another queue of this device.
    pub(super) fn queue(&self) -> vk::Queue {
        self.world.object(object(self.handle).dispatch)
    }

    pub(super) fn present(&self, queue: vk::Queue) -> vk::Result {
        self.present_info(queue, &vk::PresentInfoKHR::default())
    }

    pub(super) fn present_info(
        &self,
        queue: vk::Queue,
        info: &vk::PresentInfoKHR<'_>,
    ) -> vk::Result {
        // SAFETY: the arguments are valid, and the tests never free an object.
        unsafe { self.queue_present.unwrap()(queue, info) }
    }

    pub(super) fn destroy(&self) {
        self.destroy_handle(self.handle);
    }

    /// Calls the layer's `vkDestroyDevice` with another handle.
    pub(super) fn destroy_handle(&self, handle: vk::Device) {
        // SAFETY: the handle is null or was valid, and the tests never free an object.
        unsafe { self.destroy_device.unwrap()(handle, ptr::null()) };
    }
}

/// A limiter that notes each wait and its own end.
struct NotingLimiter {
    world: &'static World,
    number: u32,
}

impl Limiter for NotingLimiter {
    fn wait(&mut self) {
        self.world.note(Event::Wait(self.number));
    }
}

impl Drop for NotingLimiter {
    fn drop(&mut self) {
        self.world.note(Event::LimiterGone(self.number));
    }
}

thread_local! {
    /// What the next instance created on this thread asks for.
    static LIMITERS: RefCell<Option<LimiterFactory>> = const { RefCell::new(None) };
}

/// Takes the place of the environment, which all tests share.
struct TestOptIn;

impl OptIn for TestOptIn {
    fn limiters() -> Option<LimiterFactory> {
        LIMITERS.with_borrow(Clone::clone)
    }
}

/// What the loader hands to the negotiation.
pub(super) fn negotiation(version: u32) -> NegotiateLayerInterface {
    NegotiateLayerInterface {
        s_type: INTERFACE_STRUCT,
        p_next: ptr::null_mut(),
        loader_layer_interface_version: version,
        pfn_get_instance_proc_addr: None,
        pfn_get_device_proc_addr: None,
        pfn_get_physical_device_proc_addr: None,
    }
}

/// A `pNext` chain for the layer and one more behind it.
pub(super) struct Chain<T> {
    pub(super) p_next: *const c_void,
    /// The link that belongs to the layer behind.
    pub(super) next_link: *mut T,
    pub(super) structures: usize,
}

/// The chain of `vkCreateInstance`. The layer finds this lookup in its link.
pub(super) fn instance_chain(
    instance_lookup: Option<vk::PFN_vkGetInstanceProcAddr>,
) -> Chain<InstanceLink> {
    let link = |p_next| {
        leak(InstanceLink {
            p_next,
            pfn_next_get_instance_proc_addr: instance_lookup,
            pfn_next_get_physical_device_proc_addr: None,
        })
    };
    let next_link = link(ptr::null_mut());
    chain(
        vk::StructureType::LOADER_INSTANCE_CREATE_INFO,
        link(next_link),
        next_link,
        // `VK_LOADER_DATA_CALLBACK`, `VK_LOADER_LAYER_CREATE_DEVICE_CALLBACK`, `VK_LOADER_FEATURES`
        &[1, 2, 3],
    )
}

/// The chain of `vkCreateDevice`. The layer finds these lookups in its link.
pub(super) fn device_chain(
    instance_lookup: Option<vk::PFN_vkGetInstanceProcAddr>,
    device_lookup: Option<vk::PFN_vkGetDeviceProcAddr>,
) -> Chain<DeviceLink> {
    let link = |p_next| {
        leak(DeviceLink {
            p_next,
            pfn_next_get_instance_proc_addr: instance_lookup,
            pfn_next_get_device_proc_addr: device_lookup,
        })
    };
    let next_link = link(ptr::null_mut());
    chain(
        vk::StructureType::LOADER_DEVICE_CREATE_INFO,
        link(next_link),
        next_link,
        // `VK_LOADER_DATA_CALLBACK`
        &[1],
    )
}

/// Builds a chain from its end: a structure of the application, the loader's structure with the
/// link, the loader's others in front of it and one that another layer has put before them.
fn chain<T>(
    s_type: vk::StructureType,
    link: *mut T,
    next_link: *mut T,
    others: &[i32],
) -> Chain<T> {
    let foreign = vk::StructureType::VALIDATION_FEATURES_EXT;
    let mut p_next = structure::<T>(foreign, ptr::null(), LINK_INFO, untouchable());
    p_next = structure(s_type, p_next, LINK_INFO, link);
    for &function in others {
        p_next = structure::<T>(s_type, p_next, function, untouchable());
    }
    Chain {
        p_next: structure::<T>(foreign, p_next, LINK_INFO, untouchable()),
        next_link,
        structures: others.len() + 3,
    }
}

/// One structure of a chain, with the ones behind it.
pub(super) fn structure<T>(
    s_type: vk::StructureType,
    p_next: *const c_void,
    function: i32,
    p_layer_info: *mut T,
) -> *const c_void {
    let info = leak(LayerCreateInfo {
        s_type,
        p_next,
        function,
        p_layer_info,
    });
    info.cast_const().cast()
}

/// Something that is no link. Whoever takes it for one crashes.
pub(super) fn untouchable<T>() -> *mut T {
    ptr::without_provenance_mut(8)
}

fn leak<T>(value: T) -> *mut T {
    Box::into_raw(Box::new(value))
}

/// The address of a function, or 0 without one.
fn address(function: vk::PFN_vkVoidFunction) -> usize {
    function.map_or(0, |function| (function as *const ()).addr())
}

/// A dispatchable object the way the loader and the layers see it.
#[repr(C)]
struct Object {
    dispatch: *const u8,
    world: &'static World,
}

/// A dispatch pointer that no other object has yet.
fn new_dispatch() -> *const u8 {
    leak(0_u8)
}

fn object(handle: impl Handle) -> &'static Object {
    // SAFETY: every handle in the tests that is not null comes from `World::object`. Nobody asks
    // for the object of a null handle.
    unsafe { &*(handle.as_raw() as usize as *const Object) }
}

/// The lookup of a next layer that has no functions.
pub(super) unsafe extern "system" fn no_functions(
    _instance: vk::Instance,
    _p_name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    None
}

/// `vkGetInstanceProcAddr` of the driver.
pub(super) unsafe extern "system" fn get_instance_proc_addr(
    instance: vk::Instance,
    p_name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    // SAFETY: the name is a string.
    let name = unsafe { CStr::from_ptr(p_name) };
    if name == c"vkCreateInstance" {
        return untyped!(create_instance, vk::PFN_vkCreateInstance);
    }
    if instance.is_null() || !object(instance).world.has(name) {
        return None;
    }
    match name.to_bytes() {
        b"vkDestroyInstance" => untyped!(destroy_instance, vk::PFN_vkDestroyInstance),
        b"vkEnumeratePhysicalDevices" => untyped!(
            enumerate_physical_devices,
            vk::PFN_vkEnumeratePhysicalDevices
        ),
        b"vkEnumerateDeviceExtensionProperties" => untyped!(
            enumerate_device_extension_properties,
            vk::PFN_vkEnumerateDeviceExtensionProperties
        ),
        b"vkCreateDevice" => untyped!(create_device, vk::PFN_vkCreateDevice),
        b"vkGetDeviceProcAddr" => untyped!(get_device_proc_addr, vk::PFN_vkGetDeviceProcAddr),
        b"vkDestroyDevice" => untyped!(destroy_device, vk::PFN_vkDestroyDevice),
        b"vkQueuePresentKHR" => untyped!(queue_present, vk::PFN_vkQueuePresentKHR),
        _ => None,
    }
}

/// `vkGetDeviceProcAddr` of the driver.
pub(super) unsafe extern "system" fn get_device_proc_addr(
    device: vk::Device,
    p_name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    // SAFETY: the name is a string.
    let name = unsafe { CStr::from_ptr(p_name) };
    if !object(device).world.has(name) {
        return None;
    }
    match name.to_bytes() {
        b"vkGetDeviceProcAddr" => untyped!(get_device_proc_addr, vk::PFN_vkGetDeviceProcAddr),
        b"vkDestroyDevice" => untyped!(destroy_device, vk::PFN_vkDestroyDevice),
        b"vkGetDeviceQueue" => untyped!(get_device_queue, vk::PFN_vkGetDeviceQueue),
        b"vkQueuePresentKHR" => untyped!(queue_present, vk::PFN_vkQueuePresentKHR),
        _ => None,
    }
}

unsafe extern "system" fn create_instance(
    p_create_info: *const vk::InstanceCreateInfo<'_>,
    p_allocator: *const vk::AllocationCallbacks<'_>,
    p_instance: *mut vk::Instance,
) -> vk::Result {
    // The loader's own object leads its end of the chain back to the loader. It is also the new
    // handle.
    // SAFETY: the arguments are valid.
    let (instance, p_next) = unsafe { (p_instance.read(), (*p_create_info).p_next) };
    let world = object(instance).world;
    // SAFETY: this is the chain of an instance.
    let result = unsafe {
        world.create::<InstanceLink>(
            p_create_info.addr(),
            p_allocator.addr(),
            p_next,
            vk::StructureType::LOADER_INSTANCE_CREATE_INFO,
        )
    };
    if result == vk::Result::SUCCESS {
        world.note(Event::CreateInstance);
    }
    result
}

unsafe extern "system" fn destroy_instance(
    instance: vk::Instance,
    _p_allocator: *const vk::AllocationCallbacks<'_>,
) {
    let world = object(instance).world;
    // SAFETY: the handle is valid, and the name is a string.
    let known = unsafe { (world.instance_lookup)(instance, c"vkDestroyInstance".as_ptr()) };
    world.note(Event::DestroyInstance {
        known: known.is_some(),
    });
}

/// Never called. It stands for the functions that the layer does not know.
unsafe extern "system" fn enumerate_physical_devices(
    _instance: vk::Instance,
    _p_physical_device_count: *mut u32,
    _p_physical_devices: *mut vk::PhysicalDevice,
) -> vk::Result {
    vk::Result::ERROR_UNKNOWN
}

unsafe extern "system" fn enumerate_device_extension_properties(
    _physical_device: vk::PhysicalDevice,
    _p_layer_name: *const c_char,
    p_property_count: *mut u32,
    _p_properties: *mut vk::ExtensionProperties,
) -> vk::Result {
    // SAFETY: the count is valid.
    unsafe { p_property_count.write(DRIVER_EXTENSIONS) };
    vk::Result::SUCCESS
}

unsafe extern "system" fn create_device(
    physical_device: vk::PhysicalDevice,
    p_create_info: *const vk::DeviceCreateInfo<'_>,
    p_allocator: *const vk::AllocationCallbacks<'_>,
    p_device: *mut vk::Device,
) -> vk::Result {
    let world = object(physical_device).world;
    // SAFETY: the create info is valid, and this is the chain of a device.
    let result = unsafe {
        world.create::<DeviceLink>(
            p_create_info.addr(),
            p_allocator.addr(),
            (*p_create_info).p_next,
            vk::StructureType::LOADER_DEVICE_CREATE_INFO,
        )
    };
    if result == vk::Result::SUCCESS {
        // The end of the chain gives the driver's device its dispatch pointer before it returns.
        // SAFETY: there is room for the handle.
        unsafe { p_device.write(world.object(new_dispatch())) };
        world.note(Event::CreateDevice);
    }
    result
}

unsafe extern "system" fn destroy_device(
    device: vk::Device,
    _p_allocator: *const vk::AllocationCallbacks<'_>,
) {
    let world = object(device).world;
    // SAFETY: the handle is valid, and the name is a string.
    let known = unsafe { (world.device_lookup)(device, c"vkDestroyDevice".as_ptr()) };
    world.note(Event::DestroyDevice {
        device,
        known: known.is_some(),
    });
}

/// Never called. It stands for the functions that the layer does not know.
unsafe extern "system" fn get_device_queue(
    _device: vk::Device,
    _queue_family_index: u32,
    _queue_index: u32,
    _p_queue: *mut vk::Queue,
) {
}

unsafe extern "system" fn queue_present(
    queue: vk::Queue,
    p_present_info: *const vk::PresentInfoKHR<'_>,
) -> vk::Result {
    let world = object(queue).world;
    world
        .present_info
        .store(p_present_info.addr(), Ordering::Relaxed);
    world.note(Event::Present(queue));
    world.result()
}
