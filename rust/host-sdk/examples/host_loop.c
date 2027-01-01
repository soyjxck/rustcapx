/*
 * A frame loop with the frame limiter and the HUD, without a game or a graphics API.
 *
 *     host_loop [frames per second] [frames] [picture.bmp]
 *
 * "Drawing" fills a picture in memory and "presenting" does nothing. The comments say what a
 * renderer does at the same places. The defaults are 120 frames per second and 240 frames, which
 * take two seconds. With a file name, the last frame becomes a picture. A file that exists is left
 * alone. README.md has the command to build this.
 */
#if defined(_MSC_VER)
#define _CRT_SECURE_NO_WARNINGS /* For fopen. */
#endif

#include "rustcapx_host.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define WIDTH 640u /* A multiple of 4, so that the rows of a BMP need no padding. */
#define HEIGHT 360u
#define HUD_LEFT 16u
#define HUD_TOP 16u

/* What the HUD shows. A program can also read a file that the RustCapX app exported. */
static const char LAYOUT[] =
    "{\"format\": \"rustcapx-layout\", \"version\": 1, \"layout\": {\"items\": ["
    "{\"metric\": \"fps\", \"show\": true}, {\"metric\": \"low1\", \"show\": true},"
    "{\"metric\": \"frame_time\", \"show\": true}, {\"metric\": \"graph\", \"show\": true},"
    "{\"metric\": \"cpu_busy\", \"show\": true}, {\"metric\": \"gpu_busy\", \"show\": true}"
    "]}}";

/* Stands for the back buffer: red, green and blue. */
static uint8_t screen[HEIGHT][WIDTH][3];

/* Stands for the texture of the HUD. While it has no size, there is nothing to draw. */
static struct {
    uint32_t width;
    uint32_t height;
    uint8_t *pixels;
} texture;

/* The latest frame times, oldest first. */
static double intervals[RUSTCAPX_HOST_MAX_INTERVALS];
static size_t interval_count;

/* Stands for the scene. Every fourth frame takes four times the work of the others. */
static void draw_scene(long frame)
{
    const unsigned shift = (unsigned)(frame % 80);
    const int passes = frame % 4 == 3 ? 4 : 1;
    int pass;
    unsigned x, y;

    for (pass = 0; pass < passes; pass++) {
        for (y = 0; y < HEIGHT; y++) {
            for (x = 0; x < WIDTH; x++) {
                const int is_light = (x + y + shift) / 40u % 2u == 0;
                screen[y][x][0] = (uint8_t)(is_light ? 64 : 48);
                screen[y][x][1] = (uint8_t)(is_light ? 96 : 72);
                screen[y][x][2] = (uint8_t)(is_light ? 144 : 112);
            }
        }
    }
}

/* Stands for a quad with the blend factors ONE and INV_SRC_ALPHA, at the size of the texture. */
static void draw_hud(void)
{
    unsigned x, y;
    int color;

    for (y = 0; y < texture.height && HUD_TOP + y < HEIGHT; y++) {
        for (x = 0; x < texture.width && HUD_LEFT + x < WIDTH; x++) {
            const uint8_t *from = texture.pixels + 4 * ((size_t)y * texture.width + x);
            uint8_t *to = screen[HUD_TOP + y][HUD_LEFT + x];
            for (color = 0; color < 3; color++) {
                to[color] = (uint8_t)(from[color] + to[color] * (255 - from[3]) / 255);
            }
        }
    }
}

/* Stands for an upload. It copies, because the next call with the HUD takes the pixels back. */
static int update_texture(const rustcapx_host_image *image)
{
    if (image->width != texture.width || image->height != texture.height) {
        /* A renderer creates another texture here. */
        uint8_t *pixels = (uint8_t *)realloc(texture.pixels, image->size);
        if (pixels == NULL) {
            return 0;
        }
        texture.pixels = pixels;
        texture.width = image->width;
        texture.height = image->height;
    }
    memcpy(texture.pixels, image->pixels, image->size);
    return 1;
}

/* Takes the HUD off the frames to come. A renderer stops drawing its quad here. */
static void clear_texture(void)
{
    free(texture.pixels);
    texture.pixels = NULL;
    texture.width = 0;
    texture.height = 0;
}

/* Makes a new picture of the HUD. If that fails, none is left: old numbers would pass for new. */
static int render_hud(rustcapx_host_hud *hud)
{
    /* Invented numbers. A program takes them from its own timers and queries. */
    static const rustcapx_host_reading readings[] = {
        {RUSTCAPX_HOST_READING_CPU_BUSY_MS, 0, 2.5},
        {RUSTCAPX_HOST_READING_GPU_BUSY_MS, 0, 6.5},
    };
    rustcapx_host_readout readout = RUSTCAPX_HOST_READOUT_INIT;
    rustcapx_host_image image = RUSTCAPX_HOST_IMAGE_INIT;
    const char *reason;

    readout.intervals_ms = intervals;
    readout.interval_count = interval_count;
    readout.readings = readings;
    readout.reading_count = sizeof(readings) / sizeof(readings[0]);
    if (rustcapx_host_hud_render(hud, &readout, &image) != RUSTCAPX_HOST_OK) {
        reason = rustcapx_host_last_error();
    } else if (!update_texture(&image)) {
        reason = "No memory for its texture";
    } else {
        return 1;
    }
    fprintf(stderr, "The HUD is gone: %s\n", reason);
    clear_texture();
    return 0;
}

/* Adds a frame time. When there is no room left, the oldest one goes. */
static void keep_interval(double interval_ms)
{
    if (interval_count == RUSTCAPX_HOST_MAX_INTERVALS) {
        interval_count--;
        memmove(intervals, intervals + 1, interval_count * sizeof(intervals[0]));
    }
    intervals[interval_count++] = interval_ms;
}

/* The loop of a program. hud may be null. */
static int run(rustcapx_host_pacer *pacer, rustcapx_host_hud *hud, double rate, long frames)
{
    const long hud_period = (long)(rate / 8.0) + 1; /* Eight pictures per second. */
    double total_ms = 0.0, waited_ms = 0.0, latest_ms = 0.0;
    unsigned long long skipped = 0;
    long frame, measured = 0;

    for (frame = 0; frame < frames; frame++) {
        rustcapx_host_pace_sample sample = RUSTCAPX_HOST_PACE_SAMPLE_INIT;

        /* Read the input, simulate and draw. The last picture of the HUD goes over every frame. */
        draw_scene(frame);
        draw_hud();
        /* A renderer submits the frame here, so that the GPU works while this thread waits. */

        /*
         * A new picture for the frames to come. Here its time comes out of the wait. After a
         * failure, the loop goes on without a HUD.
         */
        if (hud != NULL && frame % hud_period == 0 && !render_hud(hud)) {
            hud = NULL;
        }

        if (rustcapx_host_pacer_wait(pacer, &sample) != RUSTCAPX_HOST_OK) {
            fprintf(stderr, "The limiter failed: %s\n", rustcapx_host_last_error());
            return 0;
        }
        /* A renderer presents the frame here. */

        /* A first wait has no interval: after the start, a reset, or the limit going on or off. */
        if (sample.interval_ms > 0.0) {
            keep_interval(sample.interval_ms);
            total_ms += sample.interval_ms;
            waited_ms += sample.wait_ms;
            skipped += sample.skipped_slots;
            if (sample.late_ms > latest_ms) {
                latest_ms = sample.late_ms;
            }
            measured++;
        }
    }

    if (measured > 0) {
        printf("%ld intervals with a limit of %.2f frames per second:\n", measured, rate);
        printf("%.3f ms on average, %.3f ms of it waiting\n", total_ms / (double)measured,
               waited_ms / (double)measured);
        printf("%.3f ms late at most, %llu slots skipped\n", latest_ms, skipped);
    }
    return 1;
}

static void put32(uint8_t *to, uint32_t value)
{
    int i;

    for (i = 0; i < 4; i++) {
        to[i] = (uint8_t)(value >> (8 * i));
    }
}

/* Saves the back buffer as a BMP with 24 bits per pixel: blue first, from the bottom row up. */
static int save_screen(const char *path)
{
    const uint32_t size = WIDTH * HEIGHT * 3u;
    uint8_t header[54] = {0};
    uint8_t row[WIDTH * 3u];
    unsigned x, y;
    int is_written;
    FILE *file = fopen(path, "wbx"); /* x: only a new file. */

    if (file == NULL) {
        return 0;
    }
    header[0] = 'B';
    header[1] = 'M';
    put32(header + 2, (uint32_t)sizeof(header) + size);
    put32(header + 10, (uint32_t)sizeof(header));
    put32(header + 14, 40);
    put32(header + 18, WIDTH);
    put32(header + 22, HEIGHT);
    header[26] = 1;
    header[28] = 24;
    put32(header + 34, size);
    is_written = fwrite(header, sizeof(header), 1, file) == 1;
    for (y = HEIGHT; is_written && y > 0; y--) {
        for (x = 0; x < WIDTH; x++) {
            row[3 * x] = screen[y - 1][x][2];
            row[3 * x + 1] = screen[y - 1][x][1];
            row[3 * x + 2] = screen[y - 1][x][0];
        }
        is_written = fwrite(row, sizeof(row), 1, file) == 1;
    }
    return fclose(file) == 0 && is_written;
}

int main(int argc, char **argv)
{
    const double rate = argc > 1 ? atof(argv[1]) : 120.0;
    const long frames = argc > 2 ? atol(argv[2]) : 240;
    rustcapx_host_pacer *pacer = NULL;
    rustcapx_host_hud *hud = NULL;
    int is_done;

    printf("rustcapx_host %s\n", rustcapx_host_version());
    if (rustcapx_host_pacer_create(RUSTCAPX_HOST_ABI_VERSION, rate, &pacer) != RUSTCAPX_HOST_OK) {
        fprintf(stderr, "No limiter: %s\n", rustcapx_host_last_error());
        return EXIT_FAILURE;
    }
    /* A program can do without a HUD. Some builds of the library have none. */
    if (rustcapx_host_hud_create(RUSTCAPX_HOST_ABI_VERSION, &hud) != RUSTCAPX_HOST_OK) {
        fprintf(stderr, "No HUD: %s\n", rustcapx_host_last_error());
    } else if (rustcapx_host_hud_set_layout(hud, LAYOUT, sizeof(LAYOUT) - 1) != RUSTCAPX_HOST_OK) {
        fprintf(stderr, "The HUD has its standard layout: %s\n", rustcapx_host_last_error());
    }

    is_done = run(pacer, hud, rate, frames);
    if (is_done && argc > 3) {
        is_done = save_screen(argv[3]);
        if (!is_done) {
            fprintf(stderr, "Cannot write %s, or it exists already\n", argv[3]);
        }
    }

    rustcapx_host_hud_destroy(hud);
    rustcapx_host_pacer_destroy(pacer);
    free(texture.pixels);
    return is_done ? EXIT_SUCCESS : EXIT_FAILURE;
}
