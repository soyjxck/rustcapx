/*
 * Checks version 1 of the interface from the side of a program. Compile this file as C and as C++,
 * link it with the library and run it. README.md has the commands. It never sleeps: a limiter that
 * is on only gets first waits, which return at once.
 *
 * It stands for the programs that were built with version 1. Later versions have to pass it as it
 * is, so what they add belongs in another file.
 */
#include "rustcapx_host.h"

#include <stdio.h>
#include <string.h>

/* What those programs pass, whatever version the header has by now. */
#define VERSION 1u

/* ---- Numbers that are compiled into a program ---------------------------------------------- */

/* Does not compile if the condition is wrong. Works in every C and C++. */
#define STATIC_CHECK(name, condition) typedef char check_##name[(condition) ? 1 : -1]

#define WORD sizeof(void *)

STATIC_CHECK(word, sizeof(size_t) == WORD);
STATIC_CHECK(status, sizeof(rustcapx_host_status) == 4);

STATIC_CHECK(sample, sizeof(rustcapx_host_pace_sample) == 40);
STATIC_CHECK(sample_struct_size, offsetof(rustcapx_host_pace_sample, struct_size) == 0);
STATIC_CHECK(sample_reserved, offsetof(rustcapx_host_pace_sample, reserved) == 4);
STATIC_CHECK(sample_wait_ms, offsetof(rustcapx_host_pace_sample, wait_ms) == 8);
STATIC_CHECK(sample_interval_ms, offsetof(rustcapx_host_pace_sample, interval_ms) == 16);
STATIC_CHECK(sample_late_ms, offsetof(rustcapx_host_pace_sample, late_ms) == 24);
STATIC_CHECK(sample_skipped_slots, offsetof(rustcapx_host_pace_sample, skipped_slots) == 32);

STATIC_CHECK(reading, sizeof(rustcapx_host_reading) == 16);
STATIC_CHECK(reading_id, offsetof(rustcapx_host_reading, id) == 0);
STATIC_CHECK(reading_reserved, offsetof(rustcapx_host_reading, reserved) == 4);
STATIC_CHECK(reading_value, offsetof(rustcapx_host_reading, value) == 8);

STATIC_CHECK(readout, sizeof(rustcapx_host_readout) == 16 + 4 * WORD);
STATIC_CHECK(readout_struct_size, offsetof(rustcapx_host_readout, struct_size) == 0);
STATIC_CHECK(readout_flags, offsetof(rustcapx_host_readout, flags) == 4);
STATIC_CHECK(readout_elapsed_s, offsetof(rustcapx_host_readout, elapsed_s) == 8);
STATIC_CHECK(readout_intervals_ms, offsetof(rustcapx_host_readout, intervals_ms) == 16);
STATIC_CHECK(readout_interval_count, offsetof(rustcapx_host_readout, interval_count) == 16 + WORD);
STATIC_CHECK(readout_readings, offsetof(rustcapx_host_readout, readings) == 16 + 2 * WORD);
STATIC_CHECK(readout_reading_count, offsetof(rustcapx_host_readout, reading_count) == 16 + 3 * WORD);

STATIC_CHECK(image, sizeof(rustcapx_host_image) == 16 + 2 * WORD);
STATIC_CHECK(image_struct_size, offsetof(rustcapx_host_image, struct_size) == 0);
STATIC_CHECK(image_width, offsetof(rustcapx_host_image, width) == 4);
STATIC_CHECK(image_height, offsetof(rustcapx_host_image, height) == 8);
STATIC_CHECK(image_row_pitch, offsetof(rustcapx_host_image, row_pitch) == 12);
STATIC_CHECK(image_pixels, offsetof(rustcapx_host_image, pixels) == 16);
STATIC_CHECK(image_size, offsetof(rustcapx_host_image, size) == 16 + WORD);

STATIC_CHECK(statuses, RUSTCAPX_HOST_OK == 0 && RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT == -1 &&
    RUSTCAPX_HOST_ERROR_INVALID_HANDLE == -2 && RUSTCAPX_HOST_ERROR_BUSY == -3 &&
    RUSTCAPX_HOST_ERROR_ABI_MISMATCH == -4 && RUSTCAPX_HOST_ERROR_UNSUPPORTED == -5 &&
    RUSTCAPX_HOST_ERROR_LIMIT == -6 && RUSTCAPX_HOST_ERROR_FAILED == -7 &&
    RUSTCAPX_HOST_ERROR_INTERNAL == -8);

STATIC_CHECK(readings, RUSTCAPX_HOST_READING_FPS == 1 && RUSTCAPX_HOST_READING_P1_FPS == 2 &&
    RUSTCAPX_HOST_READING_LOW1_FPS == 3 && RUSTCAPX_HOST_READING_LOW01_FPS == 4 &&
    RUSTCAPX_HOST_READING_STUTTER_PERCENT == 5 && RUSTCAPX_HOST_READING_CPU_BUSY_MS == 6 &&
    RUSTCAPX_HOST_READING_GPU_BUSY_MS == 7 && RUSTCAPX_HOST_READING_LATENCY_MS == 8 &&
    RUSTCAPX_HOST_READING_ANIMATION_ERROR_MS == 9 && RUSTCAPX_HOST_READING_GPU_LOAD_PERCENT == 10 &&
    RUSTCAPX_HOST_READING_GPU_CELSIUS == 11 && RUSTCAPX_HOST_READING_GPU_WATTS == 12 &&
    RUSTCAPX_HOST_READING_GPU_MHZ == 13 && RUSTCAPX_HOST_READING_GPU_MEMORY_MHZ == 14 &&
    RUSTCAPX_HOST_READING_GPU_MEMORY_GB == 15 && RUSTCAPX_HOST_READING_CPU_LOAD_PERCENT == 16 &&
    RUSTCAPX_HOST_READING_CPU_CELSIUS == 17 && RUSTCAPX_HOST_READING_CPU_WATTS == 18 &&
    RUSTCAPX_HOST_READING_CPU_MHZ == 19 && RUSTCAPX_HOST_READING_MEMORY_GB == 20);
STATIC_CHECK(recording, RUSTCAPX_HOST_READOUT_RECORDING == 1);
STATIC_CHECK(policies, RUSTCAPX_HOST_POLICY_CADENCE == 0 && RUSTCAPX_HOST_POLICY_STRICT == 1 &&
    RUSTCAPX_HOST_POLICY_BALANCED == 2);

/* The library may take more one day, but its pictures have to fit into what a program prepared. */
STATIC_CHECK(limits, RUSTCAPX_HOST_MAX_HANDLES >= 64 && RUSTCAPX_HOST_MAX_INTERVALS >= 1500 &&
    RUSTCAPX_HOST_MAX_READINGS >= 64 && RUSTCAPX_HOST_MAX_LAYOUT_BYTES >= 2097152);
STATIC_CHECK(image_limits, RUSTCAPX_HOST_MAX_IMAGE_SIDE == 8192 &&
    RUSTCAPX_HOST_MAX_IMAGE_PIXELS == 8294400);

/* ---- Calls --------------------------------------------------------------------------------- */

static int failures;

static void check(int holds, const char *condition, int line)
{
    if (!holds) {
        printf("abi.c:%d: %s\n    Last error: %s\n", line, condition, rustcapx_host_last_error());
        failures++;
    }
}

#define CHECK(condition) check((condition) ? 1 : 0, #condition, __LINE__)

static void check_versions(void)
{
    CHECK(rustcapx_host_last_error()[0] == '\0');
    CHECK(rustcapx_host_abi_version() >= VERSION);
    CHECK(strchr(rustcapx_host_version(), '.') != NULL);
}

/* Whether the next wait is a first one: it returns at once, and all that it measured is 0. */
static int is_first_wait(rustcapx_host_pacer *pacer)
{
    rustcapx_host_pace_sample sample = RUSTCAPX_HOST_PACE_SAMPLE_INIT;

    sample.wait_ms = -1.0;
    sample.interval_ms = -1.0;
    sample.late_ms = -1.0;
    sample.skipped_slots = 9;
    return rustcapx_host_pacer_wait(pacer, &sample) == RUSTCAPX_HOST_OK &&
        sample.struct_size == sizeof(sample) && sample.wait_ms == 0.0 &&
        sample.interval_ms == 0.0 && sample.late_ms == 0.0 && sample.skipped_slots == 0;
}

static void check_pacer(void)
{
    rustcapx_host_pacer *pacer = NULL;
    rustcapx_host_pace_sample sample = RUSTCAPX_HOST_PACE_SAMPLE_INIT;

    CHECK(rustcapx_host_pacer_create(VERSION, 60.0, &pacer) == RUSTCAPX_HOST_OK);
    CHECK(pacer != NULL);
    CHECK(is_first_wait(pacer));

    CHECK(rustcapx_host_pacer_set_rate(pacer, RUSTCAPX_HOST_MIN_FPS) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_rate(pacer, RUSTCAPX_HOST_MAX_FPS) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_rate(pacer, 0.0) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_last_error()[0] != '\0');
    CHECK(rustcapx_host_pacer_set_policy(pacer, RUSTCAPX_HOST_POLICY_STRICT) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_policy(pacer, RUSTCAPX_HOST_POLICY_BALANCED) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_policy(pacer, RUSTCAPX_HOST_POLICY_CADENCE) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_policy(pacer, 1000) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);

    /* After a reset comes another first wait, this time without a sample. */
    CHECK(rustcapx_host_pacer_reset(pacer) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_wait(pacer, NULL) == RUSTCAPX_HOST_OK);

    /* A second one would sleep, but the mistake is found before that. */
    sample.struct_size = 0;
    CHECK(rustcapx_host_pacer_wait(pacer, &sample) == RUSTCAPX_HOST_ERROR_ABI_MISMATCH);

    CHECK(rustcapx_host_pacer_destroy(pacer) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_destroy(pacer) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_pacer_reset(pacer) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_pacer_set_rate(pacer, 60.0) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_pacer_set_policy(pacer, RUSTCAPX_HOST_POLICY_STRICT)
          == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_pacer_wait(pacer, NULL) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_pacer_wait(NULL, NULL) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_pacer_destroy(NULL) == RUSTCAPX_HOST_OK);

    /* The handle of a limiter that could not be created is null. */
    CHECK(rustcapx_host_pacer_create(VERSION, 0.0, &pacer) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(pacer == NULL);
    CHECK(rustcapx_host_pacer_create(0, 60.0, &pacer) == RUSTCAPX_HOST_ERROR_ABI_MISMATCH);
    CHECK(rustcapx_host_pacer_create(rustcapx_host_abi_version() + 1, 60.0, &pacer)
          == RUSTCAPX_HOST_ERROR_ABI_MISMATCH);
    CHECK(rustcapx_host_pacer_create(VERSION, 60.0, NULL) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
}

static void check_pacer_without_limit(void)
{
    rustcapx_host_pacer *pacer = NULL;
    rustcapx_host_pace_sample sample = RUSTCAPX_HOST_PACE_SAMPLE_INIT;
    double total_ms = 0.0;
    int is_off = 1;
    int i;

    /* A slot lasts a second. A wait for one, or a slot from before a change, would show. */
    CHECK(rustcapx_host_pacer_create(VERSION, RUSTCAPX_HOST_MIN_FPS, &pacer) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_enabled(pacer, 1) == RUSTCAPX_HOST_OK);
    CHECK(is_first_wait(pacer));

    /*
     * While it is off, the waits after the first one have an interval and nothing else. The mode
     * that is already set changes nothing. Otherwise, each of them would be a first one again.
     */
    CHECK(rustcapx_host_pacer_set_enabled(pacer, 0) == RUSTCAPX_HOST_OK);
    CHECK(is_first_wait(pacer));
    for (i = 0; i < 1000 && is_off; i++) {
        is_off = rustcapx_host_pacer_set_enabled(pacer, 0) == RUSTCAPX_HOST_OK &&
            rustcapx_host_pacer_wait(pacer, &sample) == RUSTCAPX_HOST_OK && sample.wait_ms == 0.0 &&
            sample.late_ms == 0.0 && sample.skipped_slots == 0;
        total_ms += sample.interval_ms;
    }
    CHECK(is_off);
    CHECK(total_ms > 0.0);

    /* The rate and the policy can change meanwhile. What is refused leaves the limiter off. */
    CHECK(rustcapx_host_pacer_set_rate(pacer, 2.0) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_policy(pacer, RUSTCAPX_HOST_POLICY_BALANCED) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_rate(pacer, 0.0) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_pacer_set_enabled(pacer, 2) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_pacer_wait(pacer, &sample) == RUSTCAPX_HOST_OK && sample.wait_ms == 0.0);

    /* A reset starts over, and so does the limit when it comes back. */
    CHECK(rustcapx_host_pacer_reset(pacer) == RUSTCAPX_HOST_OK);
    CHECK(is_first_wait(pacer));
    CHECK(rustcapx_host_pacer_set_enabled(pacer, 1) == RUSTCAPX_HOST_OK);
    CHECK(is_first_wait(pacer));

    CHECK(rustcapx_host_pacer_destroy(pacer) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_pacer_set_enabled(pacer, 0) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_pacer_set_enabled(NULL, 0) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
}

static void check_handle_limit(void)
{
    rustcapx_host_pacer *pacers[RUSTCAPX_HOST_MAX_HANDLES];
    rustcapx_host_pacer *one_more = NULL;
    size_t i;

    for (i = 0; i < RUSTCAPX_HOST_MAX_HANDLES; i++) {
        CHECK(rustcapx_host_pacer_create(VERSION, 60.0, &pacers[i]) == RUSTCAPX_HOST_OK);
    }
    CHECK(rustcapx_host_pacer_create(VERSION, 60.0, &one_more) == RUSTCAPX_HOST_ERROR_LIMIT);
    CHECK(one_more == NULL);
    for (i = 0; i < RUSTCAPX_HOST_MAX_HANDLES; i++) {
        CHECK(rustcapx_host_pacer_destroy(pacers[i]) == RUSTCAPX_HOST_OK);
    }
}

/* Whether something is drawn, every color is multiplied by its alpha and the corner is empty. */
static int is_picture(const rustcapx_host_image *image)
{
    int is_drawn = 0;
    size_t i;

    if (image->pixels == NULL || image->pixels[3] != 0) {
        return 0;
    }
    for (i = 0; i < image->size; i += 4) {
        const uint8_t *pixel = image->pixels + i;
        if (pixel[0] > pixel[3] || pixel[1] > pixel[3] || pixel[2] > pixel[3]) {
            return 0;
        }
        if (pixel[3] != 0) {
            is_drawn = 1;
        }
    }
    return is_drawn;
}

#define LAYOUT(settings) \
    "{\"format\": \"rustcapx-layout\", \"version\": 1, \"layout\": " settings "}"

static void check_hud(void)
{
    static const char large[] = LAYOUT("{\"scale\": 2.0}");
    static const char two_zeros[] = LAYOUT("{\"scale\": 2.0}") "\0";
    static const char wrong_metric[] = LAYOUT("{\"items\": [{\"metric\": \"gpu_tmp\"}]}");
    rustcapx_host_hud *hud = NULL;
    rustcapx_host_readout readout = RUSTCAPX_HOST_READOUT_INIT;
    rustcapx_host_image image = RUSTCAPX_HOST_IMAGE_INIT;
    rustcapx_host_reading readings[2] = {
        {RUSTCAPX_HOST_READING_FPS, 0, 125.0},
        {RUSTCAPX_HOST_READING_GPU_BUSY_MS, 0, 6.5},
    };
    double intervals[240];
    rustcapx_host_status status;
    uint32_t width, large_width;
    size_t i;

    status = rustcapx_host_hud_create(VERSION, &hud);
    if (status == RUSTCAPX_HOST_ERROR_UNSUPPORTED) {
        CHECK(hud == NULL);
        CHECK(rustcapx_host_hud_set_rustburner(hud, 0) == RUSTCAPX_HOST_ERROR_UNSUPPORTED);
        CHECK(rustcapx_host_hud_rustburner_status(hud) == RUSTCAPX_HOST_ERROR_UNSUPPORTED);
        CHECK(rustcapx_host_hud_destroy(hud) == RUSTCAPX_HOST_OK);
        printf("This build has no HUD.\n");
        return;
    }
    CHECK(status == RUSTCAPX_HOST_OK && hud != NULL);

    /* Select a feed without polling. Disable it again before drawing any synthetic pictures. */
    CHECK(rustcapx_host_hud_rustburner_status(hud) == RUSTCAPX_HOST_ERROR_FAILED);
    CHECK(rustcapx_host_hud_set_rustburner(hud, 32) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
#ifdef _WIN32
    CHECK(rustcapx_host_hud_set_rustburner(hud, 0) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_hud_rustburner_status(hud) == RUSTCAPX_HOST_ERROR_FAILED);
    CHECK(rustcapx_host_last_error()[0] != '\0');
#else
    CHECK(rustcapx_host_hud_set_rustburner(hud, 0) == RUSTCAPX_HOST_ERROR_UNSUPPORTED);
#endif
    CHECK(rustcapx_host_hud_set_rustburner(hud, -1) == RUSTCAPX_HOST_OK);

    for (i = 0; i < 240; i++) {
        intervals[i] = 8.0;
    }
    readout.flags = RUSTCAPX_HOST_READOUT_RECORDING;
    readout.elapsed_s = 75.0;
    readout.intervals_ms = intervals;
    readout.interval_count = 240;
    readout.readings = readings;
    readout.reading_count = 2;
    CHECK(rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_OK);
    CHECK(image.struct_size == sizeof(image));
    CHECK(image.width > 0 && image.width <= RUSTCAPX_HOST_MAX_IMAGE_SIDE);
    CHECK(image.height > 0 && image.height <= RUSTCAPX_HOST_MAX_IMAGE_SIDE);
    CHECK(image.row_pitch == 4 * image.width);
    CHECK(image.size == (size_t)image.row_pitch * image.height);
    CHECK(is_picture(&image));

    /* Another layout, whose length counts the zero behind it, and back to the standard one. */
    width = image.width;
    CHECK(rustcapx_host_hud_set_layout(hud, large, sizeof(large)) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_OK);
    CHECK(image.width > width && is_picture(&image));
    large_width = image.width;
    CHECK(rustcapx_host_hud_set_layout(hud, NULL, 0) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_OK);
    CHECK(image.width == width);

    /* The same without that zero. One that is refused changes nothing. */
    CHECK(rustcapx_host_hud_set_layout(hud, large, strlen(large)) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_hud_set_layout(hud, two_zeros, sizeof(two_zeros))
          == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_hud_set_layout(hud, wrong_metric, sizeof(wrong_metric))
          == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_hud_set_layout(hud, "{}", sizeof("{}"))
          == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_hud_set_layout(hud, "", sizeof("")) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_hud_set_layout(hud, NULL, 2) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_OK);
    CHECK(image.width == large_width);

    /* After a failure there is no picture. */
    readout.interval_count = RUSTCAPX_HOST_MAX_INTERVALS + 1u;
    CHECK(rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_ERROR_LIMIT);
    CHECK(image.pixels == NULL && image.width == 0 && image.height == 0 && image.size == 0);
    readout.interval_count = 240;
    readings[1].id = 0;
    CHECK(rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    readout.reading_count = 0;
    readout.struct_size = 8;
    CHECK(rustcapx_host_hud_render(hud, &readout, &image) == RUSTCAPX_HOST_ERROR_ABI_MISMATCH);
    CHECK(rustcapx_host_hud_render(hud, NULL, &image) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);
    CHECK(rustcapx_host_hud_render(hud, &readout, NULL) == RUSTCAPX_HOST_ERROR_INVALID_ARGUMENT);

    /* A handle of the other kind. */
    CHECK(rustcapx_host_pacer_reset((rustcapx_host_pacer *)hud) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);

    CHECK(rustcapx_host_hud_destroy(hud) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_hud_destroy(hud) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_hud_set_layout(hud, NULL, 0) == RUSTCAPX_HOST_ERROR_INVALID_HANDLE);
    CHECK(rustcapx_host_hud_destroy(NULL) == RUSTCAPX_HOST_OK);
    CHECK(rustcapx_host_hud_create(0, &hud) == RUSTCAPX_HOST_ERROR_ABI_MISMATCH);
    CHECK(hud == NULL);
}

int main(void)
{
    check_versions();
    check_pacer();
    check_pacer_without_limit();
    check_handle_limit();
    check_hud();
    printf("rustcapx_host %s, interface %u: %s\n", rustcapx_host_version(),
           (unsigned)rustcapx_host_abi_version(), failures == 0 ? "passed" : "FAILED");
    return failures == 0 ? 0 : 1;
}
