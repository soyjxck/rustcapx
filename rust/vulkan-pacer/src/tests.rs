//! The layer between the loader and the driver of `chain`. No test loads or links Vulkan, needs a
//! GPU or changes the environment.

mod chain;

use crate::interface::{INTERFACE_VERSION, InstanceLink, LINK_INFO};
use crate::layer::{API_VERSION, DESCRIPTION, IMPLEMENTATION_VERSION, LAYER_NAME};
use crate::limit::{Limiter, LimiterFactory, limiters_for, requested_rate};
use crate::vkNegotiateLoaderLayerInterfaceVersion;
use ash::vk;
use chain::{
    Creation, DRIVER_EXTENSIONS, Event, World, device_chain, get_device_proc_addr,
    get_instance_proc_addr, instance_chain, negotiation, no_functions, structure, untouchable,
};
use std::ffi::OsStr;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use std::{ptr, thread};

/// Only a test that would otherwise hang waits this long.
const PATIENCE: Duration = Duration::from_secs(10);

#[test]
fn the_negotiation_settles_on_version_2() {
    for offered in [2, 3, u32::MAX] {
        let mut interface = negotiation(offered);
        // SAFETY: the structure outlives the call.
        let result = unsafe { vkNegotiateLoaderLayerInterfaceVersion(&mut interface) };
        assert_eq!(result, vk::Result::SUCCESS);
        assert_eq!(interface.loader_layer_interface_version, INTERFACE_VERSION);
        assert!(interface.pfn_get_instance_proc_addr.is_some());
        assert!(interface.pfn_get_device_proc_addr.is_some());
        assert!(interface.pfn_get_physical_device_proc_addr.is_none());
    }
}

#[test]
fn a_loader_without_version_2_is_refused() {
    let mut old = negotiation(1);
    let mut unknown = negotiation(INTERFACE_VERSION);
    unknown.s_type = 2;
    for interface in [&mut old, &mut unknown] {
        let offered = interface.loader_layer_interface_version;
        // SAFETY: the structure outlives the call.
        let result = unsafe { vkNegotiateLoaderLayerInterfaceVersion(interface) };
        assert_eq!(result, vk::Result::ERROR_INITIALIZATION_FAILED);
        assert_eq!(interface.loader_layer_interface_version, offered);
        assert!(interface.pfn_get_instance_proc_addr.is_none());
        assert!(interface.pfn_get_device_proc_addr.is_none());
    }
    // SAFETY: null is allowed.
    let result = unsafe { vkNegotiateLoaderLayerInterfaceVersion(ptr::null_mut()) };
    assert_eq!(result, vk::Result::ERROR_INITIALIZATION_FAILED);
}

#[test]
fn creating_an_instance_hands_on_the_arguments_and_the_next_link() {
    let world = World::new();
    let chain = instance_chain(Some(get_instance_proc_addr));
    let info = vk::InstanceCreateInfo {
        p_next: chain.p_next,
        ..Default::default()
    };
    let allocator = vk::AllocationCallbacks::default();
    let (result, _) = world.create_instance(None, &info, &allocator);
    assert_eq!(result, vk::Result::SUCCESS);
    let expected = Creation {
        info: ptr::from_ref(&info).addr(),
        allocator: ptr::from_ref(&allocator).addr(),
        link: chain.next_link.addr(),
        structures: chain.structures,
    };
    assert_eq!(world.creations(), [expected]);
}

#[test]
fn creating_a_device_hands_on_the_arguments_and_the_next_link() {
    let world = World::new();
    let instance = world.instance(None);
    let chain = device_chain(Some(get_instance_proc_addr), Some(get_device_proc_addr));
    let info = vk::DeviceCreateInfo {
        p_next: chain.p_next,
        ..Default::default()
    };
    let allocator = vk::AllocationCallbacks::default();
    let (result, _) = instance.create_device(&info, &allocator);
    assert_eq!(result, vk::Result::SUCCESS);
    let expected = Creation {
        info: ptr::from_ref(&info).addr(),
        allocator: ptr::from_ref(&allocator).addr(),
        link: chain.next_link.addr(),
        structures: chain.structures,
    };
    assert_eq!(world.creations().last(), Some(&expected));
}

#[test]
fn a_chain_that_leads_nowhere_ends_the_creation() {
    let world = World::new();
    let loader = vk::StructureType::LOADER_INSTANCE_CREATE_INFO;
    let callback = structure::<InstanceLink>(loader, ptr::null(), 1, untouchable());
    let no_link = structure::<InstanceLink>(loader, ptr::null(), LINK_INFO, ptr::null_mut());
    for (case, p_next) in [
        ("no chain", ptr::null()),
        ("a callback alone", callback),
        ("no link", no_link),
        ("no lookup", instance_chain(None).p_next),
        ("no function", instance_chain(Some(no_functions)).p_next),
    ] {
        let info = vk::InstanceCreateInfo {
            p_next,
            ..Default::default()
        };
        let (result, _) = world.create_instance(None, &info, ptr::null());
        assert_eq!(result, vk::Result::ERROR_INITIALIZATION_FAILED, "{case}");
    }

    let instance = world.instance(None);
    let of_instances = Some(get_instance_proc_addr as vk::PFN_vkGetInstanceProcAddr);
    let of_devices = Some(get_device_proc_addr as vk::PFN_vkGetDeviceProcAddr);
    for (case, p_next) in [
        ("no chain", ptr::null()),
        (
            "no lookup for instances",
            device_chain(None, of_devices).p_next,
        ),
        (
            "no lookup for devices",
            device_chain(of_instances, None).p_next,
        ),
        (
            "no function",
            device_chain(Some(no_functions), of_devices).p_next,
        ),
    ] {
        let info = vk::DeviceCreateInfo {
            p_next,
            ..Default::default()
        };
        let (result, _) = instance.create_device(&info, ptr::null());
        assert_eq!(result, vk::Result::ERROR_INITIALIZATION_FAILED, "{case}");
    }
    assert_eq!(world.take_events(), [Event::CreateInstance]);
}

#[test]
fn a_failure_below_is_returned_and_nothing_is_remembered() {
    let world = World::new();
    world.return_next(vk::Result::ERROR_INCOMPATIBLE_DRIVER);
    let info = vk::InstanceCreateInfo {
        p_next: instance_chain(Some(get_instance_proc_addr)).p_next,
        ..Default::default()
    };
    let (result, instance) = world.create_instance(Some(world.limiters()), &info, ptr::null());
    assert_eq!(result, vk::Result::ERROR_INCOMPATIBLE_DRIVER);
    assert!(instance.function(c"vkDestroyInstance").is_none());
    assert!(instance.function(c"vkEnumeratePhysicalDevices").is_none());
    // No layer can create a device for an instance that it does not know.
    let info = vk::DeviceCreateInfo {
        p_next: device_chain(Some(get_instance_proc_addr), Some(get_device_proc_addr)).p_next,
        ..Default::default()
    };
    let (result, _) = instance.create_device(&info, ptr::null());
    assert_eq!(result, vk::Result::ERROR_INITIALIZATION_FAILED);

    let instance = world.instance(Some(world.limiters()));
    world.return_next(vk::Result::ERROR_FEATURE_NOT_PRESENT);
    let (result, device) = instance.create_device(&info, ptr::null());
    assert_eq!(result, vk::Result::ERROR_FEATURE_NOT_PRESENT);
    assert!(device.function(c"vkDestroyDevice").is_none());
    assert!(device.function(c"vkGetDeviceQueue").is_none());
    assert_eq!(world.take_events(), [Event::CreateInstance]);
}

#[test]
fn without_an_instance_only_the_layers_own_functions_are_found() {
    let nobody = World::new().no_instance();
    for name in [
        c"vkGetInstanceProcAddr",
        c"vkCreateInstance",
        c"vkCreateDevice",
        c"vkEnumerateInstanceLayerProperties",
        c"vkEnumerateInstanceExtensionProperties",
    ] {
        assert!(nobody.function(name).is_some(), "{name:?}");
    }
    for name in [
        c"vkDestroyInstance",
        c"vkEnumeratePhysicalDevices",
        c"vkGetDeviceProcAddr",
        c"vkQueuePresentKHR",
    ] {
        assert!(nobody.function(name).is_none(), "{name:?}");
    }
}

#[test]
fn without_a_valid_rate_presents_do_not_pass_through_the_layer() {
    for limiters in [
        None,
        limiters_for(OsStr::new("fast"), None),
        limiters_for(OsStr::new("60"), Some(OsStr::new("invalid"))),
    ] {
        let world = World::new();
        let instance = world.instance(limiters);
        let device = instance.device();
        assert!(instance.passes(c"vkQueuePresentKHR"));
        assert!(device.passes(c"vkQueuePresentKHR"));
        let queue = device.queue();
        assert_eq!(device.present(queue), vk::Result::SUCCESS);
        assert_eq!(
            world.take_events(),
            [
                Event::CreateInstance,
                Event::CreateDevice,
                Event::Present(queue),
            ]
        );
    }
}

#[test]
fn with_a_limit_only_the_layers_functions_differ_from_the_drivers() {
    let world = World::new();
    let instance = world.instance(Some(world.limiters()));
    let device = instance.device();
    for name in [
        c"vkGetDeviceProcAddr",
        c"vkDestroyDevice",
        c"vkQueuePresentKHR",
    ] {
        assert!(instance.function(name).is_some(), "{name:?}");
        assert!(!instance.passes(name), "{name:?}");
        assert!(device.function(name).is_some(), "{name:?}");
        assert!(!device.passes(name), "{name:?}");
    }
    assert!(instance.function(c"vkEnumeratePhysicalDevices").is_some());
    assert!(instance.passes(c"vkEnumeratePhysicalDevices"));
    assert!(device.function(c"vkGetDeviceQueue").is_some());
    assert!(device.passes(c"vkGetDeviceQueue"));
    // What nobody below has stays unknown.
    assert!(instance.function(c"vkNoSuchFunction").is_none());
    assert!(device.function(c"vkNoSuchFunction").is_none());
}

#[test]
fn a_device_without_a_swapchain_gets_no_present() {
    let world = World::new();
    world.remove(c"vkQueuePresentKHR");
    let instance = world.instance(Some(world.limiters()));
    assert!(instance.function(c"vkQueuePresentKHR").is_none());
    assert!(instance.device().function(c"vkQueuePresentKHR").is_none());
}

#[test]
fn the_next_functions_are_looked_up_during_the_creation() {
    let world = World::new();
    let instance = world.instance(Some(world.limiters()));
    let device = instance.device();
    let queue = device.queue();
    for name in [
        c"vkEnumerateDeviceExtensionProperties",
        c"vkDestroyInstance",
        c"vkDestroyDevice",
        c"vkQueuePresentKHR",
    ] {
        world.remove(name);
    }
    assert_eq!(instance.device_extensions(ptr::null()), DRIVER_EXTENSIONS);
    assert_eq!(device.present(queue), vk::Result::SUCCESS);
    device.destroy();
    instance.destroy();
    assert_eq!(
        world.take_events(),
        [
            Event::CreateInstance,
            Event::CreateDevice,
            Event::Wait(0),
            Event::Present(queue),
            Event::LimiterGone(0),
            Event::DestroyDevice {
                device: device.handle,
                known: false,
            },
            Event::DestroyInstance { known: false },
        ]
    );
}

#[test]
fn a_present_waits_and_then_returns_the_drivers_result() {
    let world = World::new();
    let device = world.instance(Some(world.limiters())).device();
    let queue = device.queue();
    world.take_events();
    for result in [
        vk::Result::SUCCESS,
        vk::Result::SUBOPTIMAL_KHR,
        vk::Result::ERROR_OUT_OF_DATE_KHR,
        vk::Result::ERROR_SURFACE_LOST_KHR,
        vk::Result::ERROR_DEVICE_LOST,
    ] {
        world.return_next(result);
        let info = vk::PresentInfoKHR::default();
        assert_eq!(device.present_info(queue, &info), result);
        assert_eq!(world.present_info(), ptr::from_ref(&info).addr());
        assert_eq!(world.take_events(), [Event::Wait(0), Event::Present(queue)]);
    }
}

#[test]
fn every_queue_keeps_its_own_limiter() {
    let world = World::new();
    let first = world.instance(Some(world.limiters()));
    let second = world.instance(Some(world.limiters()));
    let (a, b, c) = (first.device(), first.device(), second.device());
    let (a1, a2, b1, c1) = (a.queue(), a.queue(), b.queue(), c.queue());
    world.take_events();
    for (device, queue, limiter) in [
        (&a, a1, 0),
        (&a, a2, 1),
        (&b, b1, 2),
        (&c, c1, 3),
        (&b, b1, 2),
        (&a, a1, 0),
        (&c, c1, 3),
        (&a, a2, 1),
    ] {
        assert_eq!(device.present(queue), vk::Result::SUCCESS);
        assert_eq!(
            world.take_events(),
            [Event::Wait(limiter), Event::Present(queue)]
        );
    }
}

/// Holds a present back until the test lets it go.
struct Gate {
    entered: mpsc::Sender<()>,
    open: mpsc::Receiver<()>,
}

impl Limiter for Gate {
    fn wait(&mut self) {
        self.entered.send(()).unwrap();
        self.open.recv_timeout(PATIENCE).unwrap();
    }
}

#[test]
fn a_waiting_present_holds_nothing_else_up() {
    let world = World::new();
    let (entered, waiting) = mpsc::channel();
    let (release, open) = mpsc::channel();
    // The first queue that presents gets the gate, and the others have no limiter.
    let gate = Mutex::new(Some(Gate { entered, open }));
    let limiters: LimiterFactory = Arc::new(move || {
        let gate = gate.lock().unwrap().take()?;
        Some(Box::new(gate) as Box<dyn Limiter>)
    });
    let device = world.instance(Some(limiters)).device();
    let (held, free) = (device.queue(), device.queue());
    world.take_events();
    thread::scope(|scope| {
        let present = scope.spawn(|| device.present(held));
        waiting.recv_timeout(PATIENCE).unwrap();
        // These use the limiters of the same device and what the layer knows about all devices and
        // instances. With a lock of theirs held, they would run only after the present.
        assert_eq!(device.present(free), vk::Result::SUCCESS);
        assert!(device.function(c"vkQueuePresentKHR").is_some());
        let other = world.instance(None);
        other.device().destroy();
        other.destroy();
        assert!(!world.take_events().contains(&Event::Present(held)));
        release.send(()).unwrap();
        assert_eq!(present.join().unwrap(), vk::Result::SUCCESS);
    });
    assert_eq!(world.take_events(), [Event::Present(held)]);
}

/// Fails at every wait.
struct Broken;

impl Limiter for Broken {
    fn wait(&mut self) {
        panic!("this limiter is broken on purpose");
    }
}

#[test]
fn a_queue_without_a_working_limiter_presents_at_once() {
    let none: LimiterFactory = Arc::new(|| None);
    let broken: LimiterFactory = Arc::new(|| Some(Box::new(Broken) as Box<dyn Limiter>));
    for limiters in [none, broken] {
        let world = World::new();
        let device = world.instance(Some(limiters)).device();
        let queue = device.queue();
        world.take_events();
        assert_eq!(device.present(queue), vk::Result::SUCCESS);
        assert_eq!(device.present(queue), vk::Result::SUCCESS);
        assert_eq!(
            world.take_events(),
            [Event::Present(queue), Event::Present(queue)]
        );
    }
}

#[test]
fn a_device_is_forgotten_before_it_is_gone() {
    let world = World::new();
    let instance = world.instance(Some(world.limiters()));
    let (first, second) = (instance.device(), instance.device());
    let (queue, other) = (first.queue(), second.queue());
    assert_eq!(first.present(queue), vk::Result::SUCCESS);
    assert_eq!(second.present(other), vk::Result::SUCCESS);
    world.take_events();

    first.destroy();
    let gone = Event::DestroyDevice {
        device: first.handle,
        known: false,
    };
    assert_eq!(world.take_events(), [Event::LimiterGone(0), gone]);
    // Calls that come too late reach nobody.
    assert!(first.function(c"vkQueuePresentKHR").is_none());
    assert_eq!(first.present(queue), vk::Result::ERROR_UNKNOWN);
    first.destroy();
    assert!(world.take_events().is_empty());

    assert_eq!(second.present(other), vk::Result::SUCCESS);
    assert_eq!(world.take_events(), [Event::Wait(1), Event::Present(other)]);
}

#[test]
fn destroying_a_null_handle_does_nothing() {
    let world = World::new();
    let instance = world.instance(None);
    let device = instance.device();
    world.take_events();
    device.destroy_handle(vk::Device::null());
    instance.destroy_handle(vk::Instance::null());
    assert!(world.take_events().is_empty());
}

#[test]
fn the_layer_lists_itself_and_no_extensions() {
    let world = World::new();
    let (result, count, _) = world.no_instance().layers(None);
    assert_eq!((result, count), (vk::Result::SUCCESS, 1));
    let (result, ..) = world.no_instance().layers(Some(0));
    assert_eq!(result, vk::Result::INCOMPLETE);
    let (result, count, properties) = world.no_instance().layers(Some(2));
    assert_eq!((result, count), (vk::Result::SUCCESS, 1));
    assert_eq!(properties.layer_name_as_c_str(), Ok(LAYER_NAME));
    assert_eq!(properties.description_as_c_str(), Ok(DESCRIPTION));
    assert_eq!(properties.spec_version, API_VERSION);
    assert_eq!(properties.implementation_version, IMPLEMENTATION_VERSION);

    let validation = c"VK_LAYER_KHRONOS_validation".as_ptr();
    let own = world.no_instance().extensions(LAYER_NAME.as_ptr());
    assert_eq!(own, Ok(0));
    for other in [ptr::null(), validation] {
        let result = world.no_instance().extensions(other);
        assert_eq!(result, Err(vk::Result::ERROR_LAYER_NOT_PRESENT));
    }
    let instance = world.instance(None);
    assert_eq!(instance.device_extensions(LAYER_NAME.as_ptr()), 0);
    for other in [ptr::null(), validation] {
        assert_eq!(instance.device_extensions(other), DRIVER_EXTENSIONS);
    }
}

#[test]
fn a_rate_is_a_number_or_a_fraction_from_1_to_1000() {
    for (text, fps) in [
        ("1", 1.0),
        (" 60 ", 60.0),
        ("59.94", 59.94),
        ("60000/1001", 60_000.0 / 1001.0),
        ("1000", 1000.0),
    ] {
        assert_eq!(requested_rate(OsStr::new(text)), Ok(fps), "{text}");
    }
    for text in [
        "", "off", "59,94", "0", "0.5", "-60", "1001", "60/0", "inf", "NaN",
    ] {
        assert!(requested_rate(OsStr::new(text)).is_err(), "{text}");
    }
}

#[test]
fn policy_defaults_to_cadence_and_accepts_strict_without_changing_the_environment() {
    use crate::limit::requested_policy;
    use rustcapx::pacer::Policy;
    assert_eq!(requested_policy(None), Ok(Policy::Cadence));
    assert_eq!(
        requested_policy(Some(OsStr::new("cadence"))),
        Ok(Policy::Cadence)
    );
    assert_eq!(
        requested_policy(Some(OsStr::new(" Strict "))),
        Ok(Policy::Strict)
    );
    assert_eq!(
        requested_policy(Some(OsStr::new(" BALANCED "))),
        Ok(Policy::Balanced)
    );
    for name in ["unknown", "", "1", "adaptive"] {
        assert!(requested_policy(Some(OsStr::new(name))).is_err());
    }
}

#[test]
fn loader_settings_alone_cannot_activate_a_limit() {
    let other = [c"VK_LAYER_RUSTCAPX_frame_pacer_extra".as_ptr()];
    for names in [&[][..], &other[..]] {
        let world = World::new();
        let info = vk::InstanceCreateInfo {
            p_next: instance_chain(Some(get_instance_proc_addr)).p_next,
            ..Default::default()
        }
        .enabled_layer_names(names);
        let (result, instance) = world.create_instance(Some(world.limiters()), &info, ptr::null());
        assert_eq!(result, vk::Result::SUCCESS);
        assert!(instance.passes(c"vkQueuePresentKHR"));
        let device = instance.device();
        assert!(device.passes(c"vkQueuePresentKHR"));
        let queue = device.queue();
        assert_eq!(device.present(queue), vk::Result::SUCCESS);
        assert_eq!(
            world.take_events(),
            [
                Event::CreateInstance,
                Event::CreateDevice,
                Event::Present(queue)
            ]
        );
    }
}

#[test]
fn a_valid_rate_lets_no_present_go_early() {
    let limiters = limiters_for(OsStr::new("200"), None);
    let device = World::new().instance(limiters).device();
    let queue = device.queue();
    let start = Instant::now();
    for _ in 0..5 {
        assert_eq!(device.present(queue), vk::Result::SUCCESS);
    }
    // The first one goes at once. The fifth is due four periods of 5 ms later.
    assert!(start.elapsed() >= Duration::from_millis(20));
}

#[test]
fn strict_still_waits_a_full_period_after_a_late_present() {
    let device = World::new()
        .instance(limiters_for(OsStr::new("200"), Some(OsStr::new("strict"))))
        .device();
    let queue = device.queue();
    assert_eq!(device.present(queue), vk::Result::SUCCESS);
    std::thread::sleep(Duration::from_micros(7500));
    let late = Instant::now();
    assert_eq!(device.present(queue), vk::Result::SUCCESS);
    assert_eq!(device.present(queue), vk::Result::SUCCESS);
    assert!(late.elapsed() >= Duration::from_millis(5));
}

#[test]
fn the_manifest_describes_this_layer_and_keeps_it_explicit() {
    let manifest = include_str!("../rustcapx_vulkan_pacer.json");
    let major = vk::api_version_major(API_VERSION);
    let minor = vk::api_version_minor(API_VERSION);
    let patch = vk::api_version_patch(API_VERSION);
    for line in [
        format!(r#""name": "{}""#, LAYER_NAME.to_str().unwrap()),
        format!(r#""description": "{}""#, DESCRIPTION.to_str().unwrap()),
        format!(r#""api_version": "{major}.{minor}.{patch}""#),
        format!(r#""implementation_version": "{IMPLEMENTATION_VERSION}""#),
        r#""library_path": ".\\rustcapx_vulkan_pacer.dll""#.to_owned(),
    ] {
        assert!(manifest.contains(&line), "{line}");
    }
    // Only an implicit layer has these.
    for key in [
        "enable_environment",
        "disable_environment",
        "pre_instance_functions",
    ] {
        assert!(!manifest.contains(key), "{key}");
    }
}
