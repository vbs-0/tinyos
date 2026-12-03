/* Exercises the TinyOS program-window syscalls (see kernel/src/gfx.rs): opens a 320x200 window,
 * paints a gradient, then draws a square wherever the pointer goes and reports every event.
 * Build on Alpine: gcc -O2 -static-pie gfxtest.c -o gfxtest */
#include <stdint.h>
#include <stdio.h>
#include <unistd.h>
#include <sys/syscall.h>

#define GFX_OPEN 520
#define GFX_UPDATE 521
#define GFX_EVENT 522
#define GFX_CLOSE 523

#define W 320
#define H 200

static uint32_t *pixels;

static void fill(int x0, int y0, int w, int h, uint32_t color) {
    for (int y = y0; y < y0 + h && y < H; y++)
        for (int x = x0; x < x0 + w && x < W; x++)
            if (x >= 0 && y >= 0) pixels[y * W + x] = color;
}

int main(void) {
    long result = syscall(GFX_OPEN, W, H);
    if (result < 0) {
        printf("gfxtest: open failed (%ld)\n", result);
        return 1;
    }
    pixels = (uint32_t *)result;
    for (int y = 0; y < H; y++)
        for (int x = 0; x < W; x++)
            pixels[y * W + x] = ((x * 255 / W) << 16) | ((y * 255 / H) << 8) | 0x40;
    syscall(GFX_UPDATE, 0, 0, W, H);
    printf("gfxtest: window open at %p\n", (void *)pixels);

    uint32_t event[4];
    int idle = 0;
    while (idle < 300) {
        long got = syscall(GFX_EVENT, event, 100);
        if (got == 0) {
            idle++;
            continue;
        }
        idle = 0;
        printf("gfxtest: event kind=%u x=%d y=%d value=%u\n", event[0], (int)event[1], (int)event[2], event[3]);
        if (event[0] == 4) break;
        if (event[0] == 2 || event[0] == 3) {
            fill((int)event[1] - 4, (int)event[2] - 4, 8, 8, event[0] == 3 && (event[3] & 0x100) ? 0x00FFFFFF : 0x00FFD166);
            syscall(GFX_UPDATE, 0, 0, W, H);
        }
    }
    syscall(GFX_CLOSE);
    printf("gfxtest: closed\n");
    return 0;
}
