# RustCapX host interface

`rustcapx_host.dll` brings two parts of RustCapX into the render loop of a program that calls them:

- A **frame limiter**. It lets one frame go per slot and tells how each one went.
- The **HUD** as a picture with transparency. The program puts it into a texture and draws that over its own
  frame, so it shows in every window mode.

Nothing happens without these calls. The library loads into no other program, hooks nothing and uses no
graphics API. It is for applications you develop. In the folder of somebody else's game it does nothing.

[rustcapx_host.h](include/rustcapx_host.h) describes every function, and this page how they go together.
[host_loop.c](examples/host_loop.c) is a whole program with a synthetic renderer.

## Get the library

The developer kit has `rustcapx_host.dll` and its import library `rustcapx_host.dll.lib` beside this page. In the source
tree, this puts both into `target\release`:

```powershell
cargo build --release --locked -j 1 --package rustcapx-host
```

Add `include` to the include path and `rustcapx_host.dll.lib` to the input of the linker, and ship the DLL beside your
program. The DLL of the kit needs nothing but Windows x64. One from the command above also needs the Visual C++
runtime.

The kit is made for one platform:

- **Windows x64.** There is no library for 32-bit or Arm64 programs, nor for other systems.
- **The Microsoft compiler (MSVC).** The import library is for its linker. [abi.c](tests/abi.c) compiles as C17 and as
  C++17 without a warning (`/W4 /WX`). Other compilers are not checked.
- **C and C++.** A C++ program includes `rustcapx_host.h` as it is, because the header brings its own `extern "C"`. No
  exception comes out of a call, and no object of a runtime library crosses the interface. So `/MD` and `/MT` are both
  fine.

The default `hud` feature produces the offscreen texture with `epaint`. It does not open a GPUI window or initialize Direct3D.
With `--no-default-features` the library only limits frames. It omits the HUD renderer and fonts. It still
exports the same functions, but `rustcapx_host_hud_create` and the two RustBurner functions return
`RUSTCAPX_HOST_ERROR_UNSUPPORTED`. A program can go on without a HUD then.

## One frame

```c
rustcapx_host_pacer *pacer;
rustcapx_host_hud *hud;
rustcapx_host_pacer_create(RUSTCAPX_HOST_ABI_VERSION, 120.0, &pacer); /* Check every result, see "Errors". */
rustcapx_host_hud_create(RUSTCAPX_HOST_ABI_VERSION, &hud);

while (running) {
    rustcapx_host_pace_sample sample = RUSTCAPX_HOST_PACE_SAMPLE_INIT;

    read_input();
    draw_scene();
    draw_hud_texture();                 /* The last picture, in every frame. */
    submit_to_gpu();                    /* The GPU works while the CPU waits. */

    if (hud_is_due()) {                 /* 5 to 10 times per second. */
        rustcapx_host_readout readout = RUSTCAPX_HOST_READOUT_INIT;
        rustcapx_host_image image = RUSTCAPX_HOST_IMAGE_INIT;
        readout.intervals_ms = intervals; /* The latest ones, oldest first. */
        readout.interval_count = interval_count;
        if (rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_OK) {
            update_hud_texture(&image); /* Copies the pixels. */
        } else {
            clear_hud_texture();        /* Old numbers would pass for new ones. */
        }
    }

    rustcapx_host_pacer_wait(pacer, &sample);
    present();
    if (sample.interval_ms > 0.0) {
        remember_interval(sample.interval_ms);
    }
}

rustcapx_host_hud_destroy(hud);
rustcapx_host_pacer_destroy(pacer);
```

## Frame limiter

A limiter takes any rate from 1 to 1000 frames per second, also a fraction such as `60000.0 / 1001.0`. 0 is refused
and does not stand for "no limit": [turn the limiter off](#without-a-limit) instead. `rustcapx_host_pacer_set_rate`
changes the rate at any time, but only [on the thread that waits](#change-a-running-limiter).

Wait once per frame and always at the same place. Everything between two waits counts as the work of a frame,
also a `Present` that blocks.

| Place of the wait | Presents | Input |
|---|---|---|
| Right before `Present`, as above | Evenly spaced | Older by the wait |
| Before the frame reads its input | As uneven as the work | Fresh |

- **Use one limiter.** Turn off those of the driver, of RTSS and of the engine. Latency SDKs such as Reflex sleep
  at the start of a frame and have a limit of their own: use that one instead.
- **VSync** already sets a pace. A limit only helps below the refresh rate, and with a variable refresh rate a
  little below its maximum.
- **Frame generation** adds its frames after your `Present`. The limit applies to the frames you render.
- **After a break**, such as a loading screen, a minimized window or a lost device, call `rustcapx_host_pacer_reset`.
- **One limiter handle per swap chain** if several present at their own pace.

The sample of a wait tells what became of the frame:

| `wait_ms` | The frame | `late_ms` |
|---|---|---|
| Above 0 | Was in time | How late the system woke the thread |
| 0 | Took too long | By how much, with the slots in `skipped_slots` |

Everything in it is 0 for a first wait: the one after the limiter was created, was reset or went on or off. That is no
frame time, so leave it out as above.

The thread sleeps until a millisecond before its slot and watches the clock for the rest. Windows wakes a sleeping
thread up to that much late, which alone would take a tenth off 240 FPS with a whole slot after every frame. So a frame
goes within microseconds of its slot, and a wait costs about 0.7 ms of CPU time, a millisecond at most. `late_ms` shows
how exact it was.

Two things can still wake the thread later: other threads that keep all processors busy, and a Windows before version
10 1803. That one has no high-resolution timer, and a thread can wake a whole tick of about 15 ms late.

### Late frames

A frame is late if it took too long or if the system woke the thread late. The policy decides when the next one may
go, and `rustcapx_host_pacer_set_policy` changes it:

| Policy | After a small wake-up delay | After a frame that took too long | Average rate |
|---|---|---|---|
| `RUSTCAPX_HOST_POLICY_CADENCE`, the one of a new limiter | The slots stay where they are | The slots stay where they are, so the next frame may follow sooner | Keeps to the limit |
| `RUSTCAPX_HOST_POLICY_BALANCED` | The slots stay where they are | A whole slot follows, and new slots count from there | Keeps to the limit while the frames are in time |
| `RUSTCAPX_HOST_POLICY_STRICT` | A whole slot follows | A whole slot follows | Just below the limit while the frames are in time |

At 100 FPS, frames that work for 4, 25, 4 and 4 ms get intervals of 10, 25, 5 and 10 ms with the first policy and of
10, 25, 10 and 10 ms with the other two.

For `RUSTCAPX_HOST_POLICY_BALANCED`, a small delay is one of less than a quarter of a slot. A longer one counts like a
frame that took too long. So no two frames are closer than three quarters of a slot. With `RUSTCAPX_HOST_POLICY_STRICT`
it is a whole one.

Take the first policy if the average rate matters most, `RUSTCAPX_HOST_POLICY_BALANCED` if the short interval after a
late frame disturbs, and `RUSTCAPX_HOST_POLICY_STRICT` if frames need a minimum distance.

### Without a limit

```c
rustcapx_host_pacer_set_enabled(pacer, 0); /* 1 turns the limiter on again. */
```

Go on calling `rustcapx_host_pacer_wait` in every frame. While the limiter is off, the call never sleeps. It measures the
`interval_ms` since the last wait, and the rest of the sample is 0. So the HUD shows real frame times with and without
a limit. If you leave the calls out instead, the first one after them counts as one long frame with many skipped slots.

Going off or on starts over like `rustcapx_host_pacer_reset`. The next wait returns at once with an `interval_ms` of 0,
and no slot or time from before the change counts after it. The rate and the policy stay, and you can change them in
both modes. To start without a limit, turn the limiter off before the first wait.

The library does not know the frame times you keep for the HUD. Clear them at the change if P1 and the lows should not
cover both modes.

### Change a running limiter

Make all calls with a limiter on the thread that waits. On another thread, such as the one of a settings window, they
fail with `RUSTCAPX_HOST_ERROR_BUSY` during a wait, and that is most of the time. A refused call did nothing. Repeating
it in a loop only burns CPU time, and a lock around the wait would block the window for up to a slot. Let the window
store the new value and let the render loop set it right before the wait. It may do so in every frame, because a value
that is already set changes nothing:

```cpp
std::atomic<double> wanted_rate{120.0}; // From 1 to 1000. Any thread may store another one.
std::atomic<bool> is_limited{true};

// In the render loop:
rustcapx_host_pacer_set_rate(pacer, wanted_rate);
rustcapx_host_pacer_set_enabled(pacer, is_limited ? 1 : 0);
rustcapx_host_pacer_wait(pacer, &sample);
```

After a new rate or policy, the next frame may go one slot after the last one did.

## HUD texture

### Upload and blend

Create a texture of `width` x `height` pixels, and a new one when they change. Draw it at its own size and on whole
pixels, or the text gets blurry. The place is up to the program.

| | Texture | Upload | Blend factors |
|---|---|---|---|
| Direct3D 11 | `DXGI_FORMAT_R8G8B8A8_UNORM` | `UpdateSubresource(..., image.pixels, image.row_pitch, 0)` | `ONE`, `INV_SRC_ALPHA` |
| Direct3D 12 | `DXGI_FORMAT_R8G8B8A8_UNORM` | Copy each row into an upload buffer whose rows are aligned to 256 bytes | `ONE`, `INV_SRC_ALPHA` |
| Vulkan | `VK_FORMAT_R8G8B8A8_UNORM` | Staging buffer with a `bufferRowLength` of 0 | `ONE`, `ONE_MINUS_SRC_ALPHA` |
| OpenGL | `GL_RGBA8` | `glTexSubImage2D(..., GL_RGBA, GL_UNSIGNED_BYTE, image.pixels)` | `GL_ONE`, `GL_ONE_MINUS_SRC_ALPHA` |

Use the same factors for color and alpha. The colors are sRGB values, multiplied by alpha already, and blend as they
are. So draw the HUD after tone mapping, and give neither the texture nor the view of the render target an `_SRGB`
format. A target in linear light or HDR needs a conversion in the shader: divide the color by alpha where that is
not 0, decode it, scale it to the brightness of your interface and multiply it by alpha again.

### When to draw it

Numbers change faster than anybody reads. Draw the texture in every frame, but render a new picture only 5 to 10
times per second. The first one takes the longest, because it sets up the fonts: render it while the program loads.

`rustcapx_host_hud_render` works on the calling thread, which needs the stack of a normal thread and not of a small
fiber. Right before the wait, as above, its time comes out of the wait. If your frames leave no time to wait, render
the HUD on another thread and copy the pixels there.

### Readings

The frame times in `intervals_ms` are enough for the standard layout. The library computes these metrics from them the
way the RustCapX app does:

| Metric | Covers | Needs |
|---|---|---|
| `fps` | The last 1000 ms | 1 frame |
| `frame_time` | The last 500 ms, at most 240 frames | 1 frame |
| `graph` | The latest frames, at most 240 | 1 frame |
| `p1`, `low1` | All frames you pass | 100 frames |
| `low01` | All frames you pass | 1000 frames |
| `stuttering` | All frames you pass | 1 frame |

So the frame rate follows a change within a second, while P1, the lows and the stutters look back as far as your array
does. The 1500 frames that a call takes are 25 s at 60 FPS. Pass fewer to cover less, but at least the last second and
100 frames. A rate without the frames it needs shows as a dash. A frame that reaches back beyond the 1000 or 500 ms
counts as a whole, so a long hitch is never left out.

By default, your program supplies the other readings.

```c
rustcapx_host_reading readings[2] = {
    {RUSTCAPX_HOST_READING_GPU_BUSY_MS, 0, 0.0},
    {RUSTCAPX_HOST_READING_GPU_CELSIUS, 0, 0.0},
};
readings[0].value = gpu_busy_ms; /* From your timestamp queries. */
readings[1].value = gpu_celsius; /* A NaN if there is none. It shows as a dash. */
readout.readings = readings;
readout.reading_count = 2;
```

### RustBurner sensors in fullscreen

For an application you develop, draw the HUD texture over the scene before presenting each frame, including in
exclusive fullscreen. The application controls the draw. RustCapX never attaches to a running game.

On Windows, enable sharing under **Settings → Integrations** in RustBurner in the same account and desktop session.
After creating the HUD, load a layout with hardware metrics such as the [example below](#layout) and select the GPU
number shown in RustBurner (0 to 31). Each HUD has its own selection.

```c
/* Once, after setting the layout. */
if (rustcapx_host_hud_set_rustburner(hud, 0) != RUSTCAPX_HOST_OK) {
    fprintf(stderr, "%s\n", rustcapx_host_last_error());
}

/* On each HUD update, with the program's frame intervals and timing readings in readout. */
rustcapx_host_image image = RUSTCAPX_HOST_IMAGE_INIT;
if (rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_OK) {
    update_hud_texture(&image);  /* Copy all pixels before the next call with hud. */
    rustcapx_host_status status = rustcapx_host_hud_rustburner_status(hud);
    show_sensor_status(status == RUSTCAPX_HOST_OK ? "" : rustcapx_host_last_error());
} else {
    clear_hud_texture();
}
```

The setter accepts a selection without opening the feed. Only a render reads local shared memory, on the first
update and then at most once every 250 ms. The status call reports the last poll. It returns
`RUSTCAPX_HOST_ERROR_FAILED` while disabled, before the first poll or after a failed poll. A successful poll can
still have missing sensors.

RustBurner replaces **all** GPU, CPU and memory readings (IDs 10–20). Omit them from your array. The program
still supplies frame timing, including CPU and GPU busy times, and the capture timer. If sharing stops, the data
expires or the GPU identity changes, the next failed poll clears every hardware value. The HUD keeps drawing
timing and retries on later updates. Missing readings show dashes, so values from different GPUs never mix.

Pass `-1` to `rustcapx_host_hud_set_rustburner` to resume using your program's sensors. Changing the selection clears
the cache. To accept a replacement GPU at the same number, disable RustBurner and select that number again.
After a switch, refresh or clear the application's texture before drawing it again.

### Layout

The desktop app exports a layout as JSON on its overlay page (**Export layout**). Pass the contents of the file to
`rustcapx_host_hud_set_layout`, or write a layout yourself. What is left out has its standard value:

```json
{
  "format": "rustcapx-layout",
  "version": 1,
  "layout": {
    "arrangement": "tiles",
    "scale": 1.5,
    "items": [
      { "metric": "fps", "show": true },
      { "metric": "graph", "show": true },
      { "metric": "low1", "show": true },
      { "metric": "frame_time", "show": true },
      { "metric": "cpu_busy", "show": true, "color": "#FFC857" },
      { "metric": "gpu_busy", "show": true, "color": "#FFC857" },
      { "metric": "gpu_load", "show": true },
      { "metric": "gpu_temp", "show": true },
      { "metric": "gpu_fan_rpm", "show": true },
      { "metric": "cpu_load", "show": true },
      { "metric": "ram", "show": true }
    ],
    "graph": { "target_fps": 120.0 }
  }
}
```

| Metrics | Come from |
|---|---|
| `frame_time`, `graph` | `intervals_ms` |
| `fps`, `p1`, `low1`, `low01`, `stuttering` | `intervals_ms`, unless there is a reading |
| `cpu_busy`, `gpu_busy`, `latency`, `animation_error` | A reading from the program |
| `gpu_load`, `gpu_temp`, `gpu_power`, `gpu_clock`, `memory_clock`, `vram`, `cpu_load`, `cpu_temp`, `cpu_power`, `cpu_clock`, `ram` | The program by default, or RustBurner when selected |
| `gpu_hotspot`, `vram_temp`, `gpu_fan_rpm`, `gpu_fan_percent` (target), `vram_total`, `ram_total`, `ram_load` | RustBurner, when available |
| `capture` | `elapsed_s` and `RUSTCAPX_HOST_READOUT_RECORDING` |
| `history` | Nothing in version 1. It shows dashes. |

`arrangement` is `list`, `tiles` or `strip`. The picture does not know the size of the screen or its scaling, so set
`scale` from 0.5 to 3.0. The monitor, the anchor, the offset and the pixel orbit of an exported layout only place the
window of the desktop app. Tile designs and the overlay files of CapFrameX are refused.

The length may count one terminating zero, so `strlen(json)` works, and `sizeof(json)` for an array. A layout that is
refused leaves the one before in place. If its JSON is broken or has a metric that does not exist,
`rustcapx_host_last_error` says in which line and column. For a metric, that is where its name ends.

## Threads, memory and errors

- **Threads.** A handle takes one call at a time, from any thread. The library refuses the second of two overlapping
  calls with `RUSTCAPX_HOST_ERROR_BUSY`, and that call did nothing. Keep a limiter
  [on one thread](#change-a-running-limiter). If two threads use the same HUD, put a lock around the calls, and around
  the pixels while they are copied: the library does not see who reads them. Different handles need no lock.
- **Handles** are numbers and not addresses. The library looks them up and refuses one that is destroyed, null or of
  the other kind.
- **Memory.** `image.pixels` belongs to the HUD and is valid until the next call with its handle. The library frees
  what it allocated and never touches yours after a call.
- **Errors.** Everything but `RUSTCAPX_HOST_OK` is a failure, and `rustcapx_host_last_error` has the reason for your log.
  If rendering fails, remove the old texture so its numbers do not appear current. A failed sensor poll alone still
  gives you a fresh picture with frame timing.
- **Defects.** A Rust panic ends in `RUSTCAPX_HOST_ERROR_INTERNAL`. The handle then takes no call but its destruction.
  Running out of memory ends the process, as in every Rust program.
- **Not checked:** whether a pointer leads to as much memory as your program says it does.

In C++, a deleter destroys the handles:

```cpp
struct RustCapXDelete {
    void operator()(rustcapx_host_pacer *pacer) const { rustcapx_host_pacer_destroy(pacer); }
    void operator()(rustcapx_host_hud *hud) const { rustcapx_host_hud_destroy(hud); }
};
using Pacer = std::unique_ptr<rustcapx_host_pacer, RustCapXDelete>;
using Hud = std::unique_ptr<rustcapx_host_hud, RustCapXDelete>;
```

## Versions

`RUSTCAPX_HOST_ABI_VERSION` is the version of the interface, which changes less often than that of the library. What
a version has stays as it is. Something new is another function, another id or a larger structure, and raises the
number. So a newer DLL serves an older program without a new build. A program with a newer header than its DLL gets
`RUSTCAPX_HOST_ERROR_ABI_MISMATCH` from the functions that create a handle.

All of this holds from the first release on. The kit is still a preview, in which version 1 itself takes additions. Use
the header, the import library and the DLL of the same kit until then.

## Check a build

[abi.c](tests/abi.c) compares sizes, offsets and numbers with the header, calls every function of the DLL and tries
the mistakes above. It never sleeps. Open the *x64 Native Tools Command Prompt for Visual Studio* in the folder with
the DLL. `SDK` is the folder of this page: `.` in the kit and `..\..\rust\host-sdk` from `target\release`.

```bat
set SDK=..\..\rust\host-sdk
cl /nologo /std:c17 /W4 /WX /I %SDK%\include /Tc%SDK%\tests\abi.c /Fe:abi_c.exe /link rustcapx_host.dll.lib
cl /nologo /std:c++17 /EHsc /W4 /WX /I %SDK%\include /Tp%SDK%\tests\abi.c /Fe:abi_cpp.exe /link rustcapx_host.dll.lib
cl /nologo /std:c17 /W4 /WX /I %SDK%\include %SDK%\examples\host_loop.c /Fe:host_loop.exe /link rustcapx_host.dll.lib
abi_c
abi_cpp
host_loop 120 240 hud.bmp
```

The last line really waits, for two seconds, and saves its last frame with the HUD as `hud.bmp`.

In the source tree, `cargo test --locked -j 1 --package rustcapx-host` checks the Rust side without sleeping and compares
the header with the library.

None of this involves a renderer, a game or a display. Record your program to see how evenly its frames reach the
screen and what the HUD costs.

## License

The RustCapX host interface uses the MIT license. The default HUD build includes Rust dependencies and
fonts from `epaint_default_fonts`. Include their notices when distributing it. The developer kit carries
`THIRD-PARTY-LICENSES.txt` and `RUST-STD-COPYRIGHT.html`. Review the kit's own `SDK-DEPENDENCIES.tsv`
and notices against the libraries you distribute. The desktop inventory covers a different build.
