# Vulkan frame pacer layer

`rustcapx_vulkan_pacer.dll` is an explicit Vulkan layer for Windows x64. An application can use it to wait before forwarding each `vkQueuePresentKHR` call. The timing comes from `rustcapx::pacer`, the same limiter as in the rest of the kit.

**Experimental.** The automated tests simulate the loader and driver. A Windows x64 smoke test before the rename used the system Vulkan 1.4.357 loader and a GeForce RTX 4090. A small application explicitly requested this layer in both runs. With no target set, the device returned the NVIDIA Present function and the application measured 24.26 returns per second. With a strict 10 FPS target, the device returned the pacing layer’s function and the application measured 9.97 returns per second. The test covered one 400 × 240 FIFO swapchain and 36 successful calls per run. It does not establish game compatibility or display timing.

The layer is for applications you develop, or whose developer lets you add layers. It is not an implicit layer, so it never loads by itself. It has no installer, writes no registry entries, starts no programs and changes nothing in the memory of an application. Do not force it on other programs. Games with anti-cheat protection may treat an added layer as tampering.

## Turn it on

Without all three steps, presents are not limited.

1. Keep `rustcapx_vulkan_pacer.dll` and [rustcapx_vulkan_pacer.json](rustcapx_vulkan_pacer.json) in one folder. The manifest points to the DLL beside it.

2. Enable the layer in the application when constructing its instance. The layer checks for its exact name in this list. Loader settings alone leave presentation untouched.

   ```c
   const char *layers[] = { "VK_LAYER_RUSTCAPX_frame_pacer" };
   VkInstanceCreateInfo info = { .sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO };
   info.enabledLayerCount = 1;
   info.ppEnabledLayerNames = layers;
   ```

   If the loader cannot find a requested layer, `vkCreateInstance` fails with `VK_ERROR_LAYER_NOT_PRESENT`. An application that should also run without the layer looks for the name with `vkEnumerateInstanceLayerProperties` first.

3. Pass the variables to your own application. This example leaves the PowerShell session unchanged.

   ```powershell
   $app = [System.Diagnostics.ProcessStartInfo]::new()
   $app.FileName = (Resolve-Path -LiteralPath '.\your-app.exe').Path
   $app.WorkingDirectory = Split-Path -LiteralPath $app.FileName
   $app.UseShellExecute = $false
   $app.EnvironmentVariables['VK_ADD_LAYER_PATH'] = 'C:\path\to\the\folder'
   $app.EnvironmentVariables['RUSTCAPX_VULKAN_FPS'] = '60000/1001'
   $app.EnvironmentVariables['RUSTCAPX_VULKAN_POLICY'] = 'strict'
   [System.Diagnostics.Process]::Start($app)
   ```

   The application can also set them itself before it creates its instance.

| Variable | Meaning |
|---|---|
| `RUSTCAPX_VULKAN_FPS` | The limit from 1 to 1000. Accepts `60`, `59.94` or a fraction such as `60000/1001`. It is read once, when the application creates its instance. Missing or invalid rates leave pacing disabled. |
| `RUSTCAPX_VULKAN_POLICY` | Optional. `cadence` keeps an absolute schedule. `balanced` starts a fresh schedule after late work or a wake-up at least a quarter of a period late. `strict` requires at least a full period between releases. Unsupported values disable pacing. |
| `VK_ADD_LAYER_PATH` | Additional folders with explicit layers for the Vulkan loader. It needs loader 1.3.207 or newer. The loader ignores it in a process with administrator rights. |

To see whether the loader uses the layer, also set `VK_LOADER_DEBUG` to `layer`. The loader then lists the layers of each instance on the standard error output.

## What it cannot do

- **Display timing.** V-Sync, queued GPU work and the compositor still decide when a frame appears. A slower application stays slower.
- **Late frames.** In cadence mode a late frame can shorten the next interval. In strict mode late wake-ups reduce average throughput. Balanced shortens the next interval only for small wake-up delays. All three skip missed slots after a long pause.
- **CPU time.** Windows wakes a sleeping thread up to a millisecond late, so the wait watches the clock for that last millisecond. That takes about 0.7 ms of CPU time per present.
- **Each queue has a limit of its own.** One call that presents several swapchains counts once. Two windows that present one after the other on the same queue share its rate.
- **Every present counts.** That includes the frames that frame generation in the application presents through Vulkan.
- **The wait is inside the call.** Locks that the application holds around its present stay locked, and the finished frame shows input that is older by the wait. If you can change the render loop, call `rustcapx::pacer` there instead, before the frame reads its input. Use only one limiter at a time.
- **Without presents there is no limit,** for example while a minimized application skips them.

## What it does with each call

The only export is `vkNegotiateLoaderLayerInterfaceVersion`. It accepts version 2 of the loader's layer interface and refuses a loader that offers less. The loader gets everything else through the two lookups.

| Function | What the layer does |
|---|---|
| `vkGetInstanceProcAddr`, `vkGetDeviceProcAddr` | Return the layer's functions for the names in this table and the next layer's answer for all others. |
| `vkCreateInstance`, `vkCreateDevice` | Find the layer's link among the loader's `pNext` structures, leave the next link in its place and call the next layer. Its result is returned. Without a usable link the result is `VK_ERROR_INITIALIZATION_FAILED`, and nothing is created. |
| `vkQueuePresentKHR` | Waits for the limiter of the queue, passes the arguments on unchanged and returns the next layer's result. The application must finish all calls before destroying the device. |
| `vkDestroyInstance`, `vkDestroyDevice` | Forget the object and its limiters, then call the next layer. |
| `vkEnumerateInstanceLayerProperties`, `vkEnumerateInstanceExtensionProperties`, `vkEnumerateDeviceExtensionProperties` | List this layer and its extensions, of which there are none. For other layers and the driver, the last one asks the next layer. |

- **Without a valid rate, presents bypass the layer.** The lookups return the next layer's `vkQueuePresentKHR`. A device without `VK_KHR_swapchain` has no such function, and its lookup returns null with or without a rate.
- **Handles are never wrapped.** The layer finds its state through the loader's dispatch pointer at the start of each handle, as the loader's documentation recommends.
- **Nothing waits with a lock that others need.** The state of instances and devices is unlocked before a wait and before the next layer is called. Only a second present on the same queue has to wait for the first.
- **A limiter that fails does not stop the application.** Its queue goes on without a limit.

## Build and test

From the root of the source tree:

```powershell
cargo test --locked -j 1 -p rustcapx-vulkan-pacer
cargo build --locked -j 1 --release -p rustcapx-vulkan-pacer
```

The build writes `target\release\rustcapx_vulkan_pacer.dll`. Copy the manifest beside it. ash is only used for the types of Vulkan, so neither command links or loads a Vulkan loader. The tests need no GPU, no driver and no Vulkan SDK.

They cover the negotiation, the loader's `pNext` chain, failed creations, lookups with and without a limit, several instances, devices and queues, results of presents, the order of a teardown, locks during a wait and limiters that fail.

## Loader interface credits

RustCapX adapts selected declarations in the Khronos
[`vk_layer.h` header](https://github.com/KhronosGroup/Vulkan-Headers/blob/b5c8f996196ba4aa6d8f97e52b5d3b6e70f7e4e2/include/vulkan/vk_layer.h)
to Rust using ash types, Rust field names and a shared structure for the two
link-info prefixes. The reference matches the Vulkan SDK 1.4.341.1 header
after line-ending normalization. Retain these credits and the
[Apache License 2.0](../notices/vulkan-headers-LICENSE.txt) with the layer.

- Copyright 2015-2023 The Khronos Group Inc.
- Copyright 2015-2023 Valve Corporation
- Copyright 2015-2023 LunarG, Inc.

## Sources

- [LoaderLayerInterface.md](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderLayerInterface.md): the rules for layers, their manifest and the negotiation
- [LoaderApplicationInterface.md](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderApplicationInterface.md) and [LoaderInterfaceArchitecture.md](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderInterfaceArchitecture.md): explicit layers and the loader's variables
- [loader.c](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/loader/loader.c) and [trampoline.c](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/loader/trampoline.c): the chains that the tests imitate, and when the dispatch pointers are set
- [Vulkan specification](https://registry.khronos.org/vulkan/specs/latest/html/vkspec.html): `vkQueuePresentKHR`, and what the two lookups return
- [ash 0.38](https://docs.rs/ash/0.38.0+1.3.281/ash/): the bindings
