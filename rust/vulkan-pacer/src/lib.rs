//! An explicit Vulkan layer that limits how often an application presents.
//!
//! The application asks for it twice. It enables `VK_LAYER_RUSTCAPX_frame_pacer` by name when it
//! creates its instance, and at that moment its environment holds a valid `RUSTCAPX_VULKAN_FPS`.
//! Then every `vkQueuePresentKHR` waits for the pacer of its queue before it goes on to the next
//! layer. Without a valid rate the application gets the next layer's present function, and nothing
//! waits.
//!
//! - `interface` is the loader's side: the structures of `vk_layer.h` and typed lookups.
//! - `layer` has the functions in the call chains, and what they remember.
//! - `limit` reads the rate and keeps a pacer for each queue.
//!
//! README.md tells how an application uses the layer and what the layer cannot do.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(panic = "abort")]
compile_error!("The frame pacing layer requires panic=unwind for limiter failure isolation.");

#[macro_use]
mod interface;
mod layer;
mod limit;
#[cfg(test)]
mod tests;

use ash::vk;
use interface::NegotiateLayerInterface;
use limit::Environment;

/// The only export. The loader calls it first, and it returns the layer's lookups.
///
/// # Safety
///
/// `p_version_struct` is null or points to a `VkNegotiateLayerInterface` that nothing else uses
/// during the call.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vkNegotiateLoaderLayerInterfaceVersion(
    p_version_struct: *mut NegotiateLayerInterface,
) -> vk::Result {
    // SAFETY: the caller makes the same promise.
    unsafe { layer::negotiate::<Environment>(p_version_struct) }
}
