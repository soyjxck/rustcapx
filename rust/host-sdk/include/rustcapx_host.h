/*
 * rustcapx_host.h: the RustCapX frame limiter and HUD texture for C and C++ programs.
 *
 * The library works for the program that calls it and for no other. It opens no window, device or
 * network connection and calls no graphics API. Only a HUD explicitly set to use RustBurner reads
 * its local shared memory. README.md shows where the calls go in a frame.
 *
 * The developer kit is for Windows x64 and the Microsoft compiler (MSVC). Its check compiles this
 * header as C17 and as C++17. C++ programs include it as it is, because it brings its own
 * extern "C". No object of a runtime library crosses the interface, so /MD and /MT are both fine.
 *
 * Rules for every function:
 *
 * - One that can fail returns a rustcapx_host_status. Everything but RUSTCAPX_HOST_OK is a failure,
 *   and rustcapx_host_last_error has the reason. No C++ exception and no Rust panic comes out of a
 *   call.
 * - A handle takes one call at a time. The calls may come from different threads, but keeping them
 *   apart is up to the program. Calls with different handles may overlap.
 * - The program owns the memory it passes. The library uses it during the call only, keeps no
 *   pointer to it and expects nobody to change it meanwhile. Nothing that a function returns has
 *   to be freed.
 * - A structure starts with its size. Initialize it with its _INIT macro.
 * - Threads need the floating-point settings a program starts with: exceptions masked, rounding to
 *   the nearest value.
 * - No calls from DllMain. Leave the library loaded until the process ends.
 *
 * SPDX-License-Identifier: MIT
 */
#ifndef RUSTCAPX_HOST_H
#define RUSTCAPX_HOST_H

#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32)
#if (!defined(_M_X64) && !defined(__x86_64__)) || defined(_M_ARM64EC)
#error Build the Windows host for x64 and link the matching x64 developer kit.
#endif
#define RUSTCAPX_HOST_CALL __cdecl
#define RUSTCAPX_HOST_API __declspec(dllimport)
#else /* Only for a library built from source. The developer kit has none for other systems. */
#define RUSTCAPX_HOST_CALL
#define RUSTCAPX_HOST_API
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* ---- Versions and errors ------------------------------------------------------------------- */

/*
 * The version of this header, for the functions that create a handle. A library serves programs
 * that were built with its own version of the header or any older one.
 */
#define RUSTCAPX_HOST_ABI_VERSION 1u

typedef int32_t rustcapx_host_status;

/* Later versions may add failures. */
enum {
    RUSTCAPX_HOST_OK = 0,
    /* A null or misaligned pointer, a rate out of range, an unknown id or flag, unusable JSON. */
    RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT = -1,
    /* The handle is null, destroyed or of the other kind. */
    RUSTCAPX_HOST_ERROR_INVALID_HANDLE = -2,
    /*
     * Another thread is in a call with this handle. The refused call did nothing. A limiter is in
     * its wait for most of a frame, so change it on the thread that waits: see "Frame limiter".
     */
    RUSTCAPX_HOST_ERROR_BUSY = -3,
    /* The header is newer than the library, or a struct_size is not that of the header. */
    RUSTCAPX_HOST_ERROR_ABI_MISMATCH = -4,
    /* This build has no HUD, the design is unsupported or RustBurner needs Windows. */
    RUSTCAPX_HOST_ERROR_UNSUPPORTED = -5,
    /* Too many handles, intervals, readings or bytes of a layout. See the limits below. */
    RUSTCAPX_HOST_ERROR_LIMIT = -6,
    /* The HUD picture would be too large, or the requested sensor status is unavailable. */
    RUSTCAPX_HOST_ERROR_FAILED = -7,
    /* A defect in the library. The handle can only be destroyed now. */
    RUSTCAPX_HOST_ERROR_INTERNAL = -8
};

/* The newest version of this header that the library serves. */
RUSTCAPX_HOST_API uint32_t RUSTCAPX_HOST_CALL rustcapx_host_abi_version(void);

/* The release of the library, such as "0.2.0". */
RUSTCAPX_HOST_API const char *RUSTCAPX_HOST_CALL rustcapx_host_version(void);

/*
 * Why the last failure of this thread happened: English text in UTF-8 for a log, empty before the
 * first one. A success does not clear it. The next failure of the thread replaces it, and the
 * pointer ends with the thread. The wording may change with every release.
 */
RUSTCAPX_HOST_API const char *RUSTCAPX_HOST_CALL rustcapx_host_last_error(void);

/* ---- Limits -------------------------------------------------------------------------------- */

/* Frame rates of a limiter. 0 is none: rustcapx_host_pacer_set_enabled takes the limit away. */
#define RUSTCAPX_HOST_MIN_FPS 1.0
#define RUSTCAPX_HOST_MAX_FPS 1000.0
/* Handles of both kinds that exist at a time. */
#define RUSTCAPX_HOST_MAX_HANDLES 64u
/* What one call takes. */
#define RUSTCAPX_HOST_MAX_INTERVALS 1500u
#define RUSTCAPX_HOST_MAX_READINGS 64u
#define RUSTCAPX_HOST_MAX_LAYOUT_BYTES 2097152u
/* Pixels of a picture: on a side and in all, which is a 4K screen. */
#define RUSTCAPX_HOST_MAX_IMAGE_SIDE 8192u
#define RUSTCAPX_HOST_MAX_IMAGE_PIXELS 8294400u

/* ---- Frame limiter ------------------------------------------------------------------------- */

/*
 * A limiter divides time into slots of 1 / rate seconds and lets one frame go per slot. It sleeps
 * until a millisecond before the slot begins and watches the clock for the rest, because Windows
 * wakes a sleeping thread up to that much late. It changes no timer, priority or power setting. A
 * frame that takes too long goes at once. Slots that it used up are skipped, so no burst of frames
 * follows.
 *
 * Make all calls with a limiter on the thread that waits. During a wait, which is most of the time,
 * they fail with RUSTCAPX_HOST_ERROR_BUSY on every other thread. Do not repeat them there in a loop,
 * and hold no lock around the wait. Store the new rate where both threads can read it, such as in
 * an atomic variable, and set it right before the next wait. The waiting thread may do so in every
 * frame, because a value that is already set changes nothing.
 */
typedef struct rustcapx_host_pacer rustcapx_host_pacer;

/* What follows a frame that went late: it took too long, or the system woke the thread late. */
enum {
    /*
     * The slots stay where they are. The next frame may follow sooner than a slot later, and the
     * average rate keeps to the limit. A new limiter does this.
     */
    RUSTCAPX_HOST_POLICY_CADENCE = 0,
    /*
     * A whole slot follows every frame, so no two are closer than the rate allows. What a frame is
     * late is never made up for. So the average rate stays just below the limit while the frames
     * are in time, and every late one takes it further down.
     */
    RUSTCAPX_HOST_POLICY_STRICT = 1,
    /*
     * The slots stay where they are as long as frames are in time and the thread wakes less than a
     * quarter of a slot late, so the usual small delays do not add up. After a longer delay or a
     * frame that took too long, a whole slot follows, and new slots count from there. No two frames
     * are closer than three quarters of a slot.
     */
    RUSTCAPX_HOST_POLICY_BALANCED = 2
};

/*
 * How one wait went. Everything is 0 for a first wait: the one after the limiter was created, was
 * reset or went on or off. While it is off, the other waits only have an interval_ms.
 */
typedef struct rustcapx_host_pace_sample {
    uint32_t struct_size;
    uint32_t reserved;
    /* Time in the call. It is 0 if the slot had begun already. */
    double wait_ms;
    /* Time since the last wait returned. The 0 of a first wait is no interval: leave it out. */
    double interval_ms;
    /*
     * From the beginning of the next slot until the call returned. With a wait_ms of 0, the frame
     * took this much too long. Otherwise the system woke the thread this late.
     */
    double late_ms;
    /* Slots without a frame since the last wait. Their time is in late_ms. */
    uint64_t skipped_slots;
} rustcapx_host_pace_sample;

#define RUSTCAPX_HOST_PACE_SAMPLE_INIT \
    {(uint32_t)sizeof(rustcapx_host_pace_sample), 0, 0.0, 0.0, 0.0, 0}

/*
 * Creates a limiter, which is on. abi_version is RUSTCAPX_HOST_ABI_VERSION. No time counts before
 * the first wait. After a failure, *pacer is null.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_pacer_create(uint32_t abi_version, double frames_per_second,
                          rustcapx_host_pacer **pacer);

/*
 * Blocks the thread until the next frame may go: for one slot at most, and the time the system
 * takes to wake it. A first wait returns at once and starts the slots. While the limiter is off,
 * every wait returns at once. Call it once per frame and always at the same place. sample may be
 * null.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_pacer_wait(rustcapx_host_pacer *pacer, rustcapx_host_pace_sample *sample);

/*
 * Forgets the slots and the last wait, so that the next one is a first wait again. Call it after a
 * break such as a loading screen or a minimized window, which counts as one long frame otherwise.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_pacer_reset(rustcapx_host_pacer *pacer);

/*
 * Turns the limiter off with 0, to present as fast as the program can, and on again with 1. Any
 * other number is refused.
 *
 * Go on calling rustcapx_host_pacer_wait while it is off. The call never sleeps then and measures
 * the interval_ms since the last wait, so the HUD goes on with real frame times. If the program
 * leaves the waits out instead, the first one after them counts as one long frame.
 *
 * Going on or off starts over like rustcapx_host_pacer_reset: the next wait is a first one, and
 * nothing from before the change counts after it. The rate and the policy stay and can be changed
 * in both modes. The mode that is already set changes nothing, and neither does a call that fails.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_pacer_set_enabled(rustcapx_host_pacer *pacer, uint32_t enabled);

/*
 * Changes the rate. Call it on the thread that waits: any other one gets RUSTCAPX_HOST_ERROR_BUSY
 * during a wait. The next frame may go one new slot after the last one did. The rate that is
 * already set changes nothing, and neither does a call that fails.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_pacer_set_rate(rustcapx_host_pacer *pacer, double frames_per_second);

/*
 * Changes the policy to one of RUSTCAPX_HOST_POLICY_... The next frame may go one slot after the
 * last one did. The policy that is already set changes nothing, and neither does a call that fails.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_pacer_set_policy(rustcapx_host_pacer *pacer, uint32_t policy);

/* Destroys a limiter. Null does nothing. A handle in the middle of a call stays. */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_pacer_destroy(rustcapx_host_pacer *pacer);

/* ---- HUD texture --------------------------------------------------------------------------- */

/*
 * A HUD draws readings into memory, as a picture for a texture of the program. A new one has the
 * standard layout: frame rate, P1 and frame time above their graph.
 */
typedef struct rustcapx_host_hud rustcapx_host_hud;

/* The id of a reading, with its unit. */
enum {
    RUSTCAPX_HOST_READING_FPS = 1,
    /* 1 % percentile of the frame rates. */
    RUSTCAPX_HOST_READING_P1_FPS = 2,
    /* Averages of the slowest 1 % and 0.1 % of the frames. */
    RUSTCAPX_HOST_READING_LOW1_FPS = 3,
    RUSTCAPX_HOST_READING_LOW01_FPS = 4,
    /* Share of the time that went into stutters. */
    RUSTCAPX_HOST_READING_STUTTER_PERCENT = 5,
    RUSTCAPX_HOST_READING_CPU_BUSY_MS = 6,
    RUSTCAPX_HOST_READING_GPU_BUSY_MS = 7,
    RUSTCAPX_HOST_READING_LATENCY_MS = 8,
    RUSTCAPX_HOST_READING_ANIMATION_ERROR_MS = 9,
    RUSTCAPX_HOST_READING_GPU_LOAD_PERCENT = 10,
    RUSTCAPX_HOST_READING_GPU_CELSIUS = 11,
    RUSTCAPX_HOST_READING_GPU_WATTS = 12,
    RUSTCAPX_HOST_READING_GPU_MHZ = 13,
    RUSTCAPX_HOST_READING_GPU_MEMORY_MHZ = 14,
    /* Memory in use, in units of 1024^3 bytes. */
    RUSTCAPX_HOST_READING_GPU_MEMORY_GB = 15,
    RUSTCAPX_HOST_READING_CPU_LOAD_PERCENT = 16,
    RUSTCAPX_HOST_READING_CPU_CELSIUS = 17,
    RUSTCAPX_HOST_READING_CPU_WATTS = 18,
    RUSTCAPX_HOST_READING_CPU_MHZ = 19,
    RUSTCAPX_HOST_READING_MEMORY_GB = 20
};

typedef struct rustcapx_host_reading {
    /* RUSTCAPX_HOST_READING_... */
    uint32_t id;
    /* 0 */
    uint32_t reserved;
    /* A NaN, an infinity or a number beyond a million, either way, counts as not available. */
    double value;
} rustcapx_host_reading;

/* A capture runs: colors the dot of the capture timer. */
#define RUSTCAPX_HOST_READOUT_RECORDING 1u

/* What a HUD shows. A reading that is not available shows as a dash, never as 0. */
typedef struct rustcapx_host_readout {
    uint32_t struct_size;
    /* RUSTCAPX_HOST_READOUT_RECORDING or 0. */
    uint32_t flags;
    /* For the capture timer, which the standard layout does not show. */
    double elapsed_s;
    /*
     * The latest frame times, oldest first, such as the interval_ms of a limiter. At most
     * RUSTCAPX_HOST_MAX_INTERVALS. Those that are not above 0 count as gaps.
     *
     * The frame time, its graph and the readings 1 to 5 come from them, computed as in the RustCapX
     * app. The frame rate covers the last 1000 ms, with the whole of the frame that reaches back
     * beyond them. P1, the averages of the slowest 1 % and 0.1 % and the stutters cover all frames
     * passed here. The first two need 100 of them, the slowest 0.1 % need 1000.
     */
    const double *intervals_ms;
    size_t interval_count;
    /*
     * All other readings, in any order. At most RUSTCAPX_HOST_MAX_READINGS. One with an id from 1 to
     * 5 replaces the computed one, and of several with the same id the last one counts. A HUD
     * using RustBurner ignores values for ids 10 through 20 but still validates the array.
     */
    const rustcapx_host_reading *readings;
    size_t reading_count;
} rustcapx_host_readout;

#define RUSTCAPX_HOST_READOUT_INIT {(uint32_t)sizeof(rustcapx_host_readout), 0, 0.0, NULL, 0, NULL, 0}

/*
 * A picture. Each pixel has 4 bytes: red, green, blue and alpha. The colors are sRGB values that
 * are multiplied by alpha already. The first row is the top one. The outermost pixels are
 * transparent.
 */
typedef struct rustcapx_host_image {
    uint32_t struct_size;
    uint32_t width;
    uint32_t height;
    /* Bytes from one row to the next: 4 * width. */
    uint32_t row_pitch;
    /* Belongs to the HUD and is valid until the next call with its handle, even one that fails. */
    const uint8_t *pixels;
    /* Bytes in all: height * row_pitch. */
    size_t size;
} rustcapx_host_image;

#define RUSTCAPX_HOST_IMAGE_INIT {(uint32_t)sizeof(rustcapx_host_image), 0, 0, 0, NULL, 0}

/* Creates a HUD. abi_version is RUSTCAPX_HOST_ABI_VERSION. After a failure, *hud is null. */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_hud_create(uint32_t abi_version, rustcapx_host_hud **hud);

/*
 * Changes what the HUD shows. json is a layout that the RustCapX app exported or one like in
 * README.md, in UTF-8. length is its size in bytes and may count one terminating zero: strlen(json)
 * works, and so does sizeof(json) for an array. Null with a length of 0 brings back the standard
 * layout.
 *
 * A call that fails changes nothing. For JSON that is broken or has a metric that does not exist,
 * rustcapx_host_last_error says in which line and column.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_hud_set_layout(rustcapx_host_hud *hud, const char *json, size_t length);

/*
 * Selects RustBurner's read-only GPU, CPU and memory readings for this HUD on Windows. Pass the
 * GPU index in RustBurner (0 through 31), or -1 to use the program's readings again (the default).
 * A different selection clears the cache. The same selection or a failed call changes nothing.
 *
 * OK accepts the selection. Only render polls the feed, once on the next picture and then at
 * most once every 250 ms. A missing or stale feed or a change of GPU identity leaves dashes for
 * all hardware readings. To accept a different GPU at the same index, disable and select again.
 * All frame timing, including GPU busy time, still comes from the program.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_hud_set_rustburner(rustcapx_host_hud *hud, int32_t gpu_index);

/*
 * Reports the last poll without reading the feed. OK means a sample was received, even if some
 * sensors were missing. ERROR_FAILED means disabled, awaiting the first render or a failed poll.
 * rustcapx_host_last_error gives the reason. Copy image.pixels before calling this function.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_hud_rustburner_status(rustcapx_host_hud *hud);

/*
 * Draws the readings. This is work for the CPU, most of all the first time, and the numbers change
 * faster than anybody reads: a few times per second is enough. The size of the picture may change
 * with the layout and with numbers that need more room. After a failure, *image is empty.
 */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_hud_render(rustcapx_host_hud *hud, const rustcapx_host_readout *readout,
                        rustcapx_host_image *image);

/* Destroys a HUD with its pixels. Null does nothing. A handle in the middle of a call stays. */
RUSTCAPX_HOST_API rustcapx_host_status RUSTCAPX_HOST_CALL
rustcapx_host_hud_destroy(rustcapx_host_hud *hud);

#ifdef __cplusplus
}
#endif

#endif
