/* A tiny SDL 1.2 look-alike that draws into a TinyOS program window (kernel/src/gfx.rs).
 *
 * Alpine's netsurf-framebuffer talks to SDL 1.2 through just fourteen calls, so this library
 * replaces libSDL-1.2.so.0 (and the SDL2 stack behind sdl12-compat) with those fourteen.
 *
 * Build on Alpine, with the SDL 1.2 headers from the sdl12-compat-dev package:
 *   gcc -O2 -shared -fPIC -Wl,-soname,libSDL-1.2.so.0 -I<include>/SDL sdl_shim.c -o libSDL-1.2.so.0
 */
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/syscall.h>

#include "SDL.h"

#define GFX_OPEN 520
#define GFX_UPDATE 521
#define GFX_EVENT 522
#define GFX_CLOSE 523

#define EVENT_KEY 1
#define EVENT_MOTION 2
#define EVENT_BUTTON 3
#define EVENT_CLOSE 4

#define QUEUE 128
#define TIMERS 16

static SDL_Surface screen;
static SDL_PixelFormat format;
static char error_text[64];

static SDL_Event queue[QUEUE];
static int queue_head, queue_tail;

static struct {
    Uint32 id, interval;
    unsigned long long due;
    SDL_NewTimerCallback callback;
    void *param;
    int active;
} timers[TIMERS];
static Uint32 next_timer_id = 1;

static int mouse_x, mouse_y;
static Uint8 mouse_buttons;

static unsigned long long now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (unsigned long long)t.tv_sec * 1000ULL + t.tv_nsec / 1000000;
}

static void enqueue(const SDL_Event *event) {
    int next = (queue_tail + 1) % QUEUE;
    if (next != queue_head) {
        queue[queue_tail] = *event;
        queue_tail = next;
    }
}

static void enqueue_key(Uint8 type, SDLKey sym, SDLMod mod, Uint16 unicode) {
    SDL_Event event;
    memset(&event, 0, sizeof event);
    event.key.type = type;
    event.key.state = type == SDL_KEYDOWN ? SDL_PRESSED : SDL_RELEASED;
    event.key.keysym.sym = sym;
    event.key.keysym.mod = mod;
    event.key.keysym.unicode = unicode;
    enqueue(&event);
}

static const struct { char shifted, base; } shifted_keys[] = {
    {'!', '1'}, {'@', '2'}, {'#', '3'}, {'$', '4'}, {'%', '5'}, {'^', '6'}, {'&', '7'}, {'*', '8'}, {'(', '9'},
    {')', '0'}, {'_', '-'}, {'+', '='}, {'{', '['}, {'}', ']'}, {'|', '\\'}, {':', ';'}, {'"', '\''},
    {'<', ','}, {'>', '.'}, {'?', '/'}, {'~', '`'},
};

/* The kernel delivers typed characters; SDL wants key presses with modifiers. */
static void translate_key(unsigned code) {
    SDLKey sym = SDLK_UNKNOWN;
    int shift = 0, ctrl = 0;
    switch (code) {
    case 0x81: sym = SDLK_UP; break;
    case 0x82: sym = SDLK_DOWN; break;
    case 0x83: sym = SDLK_LEFT; break;
    case 0x84: sym = SDLK_RIGHT; break;
    case '\n': case '\r': sym = SDLK_RETURN; break;
    case 8: sym = SDLK_BACKSPACE; break;
    case 9: sym = SDLK_TAB; break;
    case 27: sym = SDLK_ESCAPE; break;
    case 127: sym = SDLK_DELETE; break;
    default:
        if (code >= 1 && code <= 26) {
            sym = (SDLKey)('a' + code - 1);
            ctrl = 1;
        } else if (code >= 'A' && code <= 'Z') {
            sym = (SDLKey)(code - 'A' + 'a');
            shift = 1;
        } else if (code >= 32 && code < 127) {
            sym = (SDLKey)code;
            for (unsigned i = 0; i < sizeof shifted_keys / sizeof shifted_keys[0]; i++) {
                if (shifted_keys[i].shifted == (char)code) {
                    sym = (SDLKey)shifted_keys[i].base;
                    shift = 1;
                }
            }
        }
    }
    if (sym == SDLK_UNKNOWN) return;
    SDLMod mod = (SDLMod)((shift ? KMOD_LSHIFT : 0) | (ctrl ? KMOD_LCTRL : 0));
    Uint16 unicode = code >= 32 && code < 127 ? (Uint16)code : 0;
    if (shift) enqueue_key(SDL_KEYDOWN, SDLK_LSHIFT, KMOD_NONE, 0);
    if (ctrl) enqueue_key(SDL_KEYDOWN, SDLK_LCTRL, KMOD_NONE, 0);
    enqueue_key(SDL_KEYDOWN, sym, mod, unicode);
    enqueue_key(SDL_KEYUP, sym, mod, 0);
    if (ctrl) enqueue_key(SDL_KEYUP, SDLK_LCTRL, KMOD_NONE, 0);
    if (shift) enqueue_key(SDL_KEYUP, SDLK_LSHIFT, KMOD_NONE, 0);
}

static void translate(const unsigned *raw) {
    SDL_Event event;
    memset(&event, 0, sizeof event);
    switch (raw[0]) {
    case EVENT_KEY:
        translate_key(raw[1]);
        return;
    case EVENT_MOTION:
        event.motion.type = SDL_MOUSEMOTION;
        event.motion.state = mouse_buttons;
        event.motion.x = (Uint16)raw[1];
        event.motion.y = (Uint16)raw[2];
        event.motion.xrel = (Sint16)((int)raw[1] - mouse_x);
        event.motion.yrel = (Sint16)((int)raw[2] - mouse_y);
        mouse_x = (int)raw[1];
        mouse_y = (int)raw[2];
        break;
    case EVENT_BUTTON: {
        int down = (raw[3] & 0x100) != 0;
        int button = raw[3] & 0xFF;
        event.button.type = down ? SDL_MOUSEBUTTONDOWN : SDL_MOUSEBUTTONUP;
        event.button.button = (Uint8)button;
        event.button.state = down ? SDL_PRESSED : SDL_RELEASED;
        event.button.x = (Uint16)raw[1];
        event.button.y = (Uint16)raw[2];
        if (button <= 3) {
            Uint8 bit = (Uint8)(1 << (button - 1));
            mouse_buttons = down ? (mouse_buttons | bit) : (mouse_buttons & ~bit);
        }
        break;
    }
    case EVENT_CLOSE:
        event.quit.type = SDL_QUIT;
        break;
    default:
        return;
    }
    enqueue(&event);
}

/* Reads kernel events: waits up to timeout_ms for the first, then takes whatever else is waiting. */
static void pump(int timeout_ms) {
    unsigned raw[4];
    long got = syscall(GFX_EVENT, raw, (long)timeout_ms);
    while (got > 0) {
        translate(raw);
        got = syscall(GFX_EVENT, raw, 0L);
    }
}

static void run_timers(void) {
    unsigned long long now = now_ms();
    for (int i = 0; i < TIMERS; i++) {
        if (timers[i].active && timers[i].due <= now) {
            Uint32 next = timers[i].callback(timers[i].interval, timers[i].param);
            if (next == 0) {
                timers[i].active = 0;
            } else {
                timers[i].interval = next;
                timers[i].due = now + next;
            }
        }
    }
}

/* Milliseconds until the next timer is due, or -1 when there are none. */
static int next_timeout(void) {
    unsigned long long now = now_ms(), best = 0;
    int found = 0;
    for (int i = 0; i < TIMERS; i++) {
        if (timers[i].active && (!found || timers[i].due < best)) {
            best = timers[i].due;
            found = 1;
        }
    }
    if (!found) return -1;
    return best <= now ? 0 : (int)(best - now);
}

int SDL_Init(Uint32 flags) {
    (void)flags;
    return 0;
}

void SDL_Quit(void) {
    syscall(GFX_CLOSE);
}

char *SDL_GetError(void) {
    return error_text;
}

SDL_Surface *SDL_SetVideoMode(int width, int height, int bpp, Uint32 flags) {
    (void)bpp;
    (void)flags;
    if (width < 64) width = 64;
    if (width > 1272) width = 1272;
    if (height < 64) height = 64;
    if (height > 728) height = 728;
    long pixels = syscall(GFX_OPEN, (long)width, (long)height);
    if (pixels < 0) {
        strcpy(error_text, "cannot open a TinyOS program window");
        return NULL;
    }
    memset(&format, 0, sizeof format);
    format.BitsPerPixel = 32;
    format.BytesPerPixel = 4;
    format.Rshift = 16;
    format.Gshift = 8;
    format.Rmask = 0x00FF0000;
    format.Gmask = 0x0000FF00;
    format.Bmask = 0x000000FF;
    memset(&screen, 0, sizeof screen);
    screen.flags = SDL_SWSURFACE;
    screen.format = &format;
    screen.w = width;
    screen.h = height;
    screen.pitch = (Uint16)(width * 4);
    screen.pixels = (void *)pixels;
    screen.clip_rect.w = (Uint16)width;
    screen.clip_rect.h = (Uint16)height;
    screen.refcount = 1;
    return &screen;
}

void SDL_UpdateRect(SDL_Surface *surface, Sint32 x, Sint32 y, Uint32 w, Uint32 h) {
    (void)surface;
    syscall(GFX_UPDATE, (long)x, (long)y, (long)w, (long)h);
}

int SDL_SetColors(SDL_Surface *surface, SDL_Color *colors, int first, int count) {
    (void)surface;
    (void)colors;
    (void)first;
    (void)count;
    return 1;
}

int SDL_ShowCursor(int toggle) {
    (void)toggle;
    return 0;
}

int SDL_EnableKeyRepeat(int delay, int interval) {
    (void)delay;
    (void)interval;
    return 0;
}

int SDL_UpperBlit(SDL_Surface *src, SDL_Rect *srcrect, SDL_Surface *dst, SDL_Rect *dstrect) {
    int sx = srcrect ? srcrect->x : 0, sy = srcrect ? srcrect->y : 0;
    int w = srcrect ? srcrect->w : src->w, h = srcrect ? srcrect->h : src->h;
    int dx = dstrect ? dstrect->x : 0, dy = dstrect ? dstrect->y : 0;
    if (sx < 0) { w += sx; dx -= sx; sx = 0; }
    if (sy < 0) { h += sy; dy -= sy; sy = 0; }
    if (dx < 0) { w += dx; sx -= dx; dx = 0; }
    if (dy < 0) { h += dy; sy -= dy; dy = 0; }
    if (sx + w > src->w) w = src->w - sx;
    if (sy + h > src->h) h = src->h - sy;
    if (dx + w > dst->w) w = dst->w - dx;
    if (dy + h > dst->h) h = dst->h - dy;
    if (w <= 0 || h <= 0) {
        if (dstrect) dstrect->w = dstrect->h = 0;
        return 0;
    }
    int backwards = src == dst && dy > sy;
    for (int i = 0; i < h; i++) {
        int row = backwards ? h - 1 - i : i;
        memmove((Uint8 *)dst->pixels + (size_t)(dy + row) * dst->pitch + (size_t)dx * 4,
                (Uint8 *)src->pixels + (size_t)(sy + row) * src->pitch + (size_t)sx * 4, (size_t)w * 4);
    }
    if (dstrect) {
        dstrect->w = (Uint16)w;
        dstrect->h = (Uint16)h;
    }
    return 0;
}

int SDL_PollEvent(SDL_Event *event) {
    run_timers();
    if (queue_head == queue_tail) pump(0);
    if (queue_head == queue_tail) return 0;
    if (event) *event = queue[queue_head];
    queue_head = (queue_head + 1) % QUEUE;
    return 1;
}

int SDL_WaitEvent(SDL_Event *event) {
    for (;;) {
        if (SDL_PollEvent(event)) return 1;
        pump(next_timeout());
    }
}

int SDL_PushEvent(SDL_Event *event) {
    enqueue(event);
    return 0;
}

SDL_TimerID SDL_AddTimer(Uint32 interval, SDL_NewTimerCallback callback, void *param) {
    for (int i = 0; i < TIMERS; i++) {
        if (!timers[i].active) {
            timers[i].id = next_timer_id++;
            timers[i].interval = interval;
            timers[i].due = now_ms() + interval;
            timers[i].callback = callback;
            timers[i].param = param;
            timers[i].active = 1;
            return (SDL_TimerID)(long)timers[i].id;
        }
    }
    return NULL;
}

SDL_bool SDL_RemoveTimer(SDL_TimerID id) {
    for (int i = 0; i < TIMERS; i++) {
        if (timers[i].active && timers[i].id == (Uint32)(long)id) {
            timers[i].active = 0;
            return SDL_TRUE;
        }
    }
    return SDL_FALSE;
}
