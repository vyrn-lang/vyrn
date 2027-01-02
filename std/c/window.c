/* Windows and what a person does in them: the C of `std/graphics/window`. SDL 3 is opened at run time,
   first from beside the program, so a build needs no SDL and a machine without one still runs
   every program that opens no window. All of it runs on the program's main thread, as every
   system asks of its windows. */
#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <dlfcn.h>
#include <unistd.h>
#ifdef __APPLE__
#include <mach-o/dyld.h>
#endif
#endif
#include "window_sdl.h"
#include "window.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define X(result, name, takes) static result(SDLCALL* name) takes;
SDL_FUNCTIONS
#undef X

struct window {
    struct window* next;
    uint32_t id;
    SDL_Window* on;
    /* What shows the program's pictures, from the first on, or the view another library shows
       its own in. */
    SDL_Renderer* renderer;
    void* view;
    bool lent;
    /* The renderers of `scene.c` that draw into it, and whether the program let go of it. It lives
       until both are over. */
    int32_t renderers;
    bool left;
    /* The picture it shows, and its size. */
    SDL_Texture* picture;
    int32_t wide, high;
    /* The program is still to be told its size, or that the user wants it closed. */
    bool fresh, closing;
};
static struct window* g_windows;
static const char* g_why = "";
/* The kind of the events this file sends itself. */
static uint32_t g_own;
static char* g_text;

static void* symbol(void* lib, const char* name) {
#ifdef _WIN32
    return (void*)GetProcAddress((HMODULE)lib, name);
#else
    return dlsym(lib, name);
#endif
}

static void* library(void) {
#ifdef _WIN32
    /* Windows looks beside the program first. */
    return (void*)LoadLibraryA("SDL3.dll");
#else
#ifdef __APPLE__
    static const char* const names[] = {"libSDL3.0.dylib", "/opt/homebrew/lib/libSDL3.0.dylib", "/usr/local/lib/libSDL3.0.dylib"};
#else
    static const char* const names[] = {"libSDL3.so.0"};
#endif
    char path[4096 + 32];
#ifdef __APPLE__
    uint32_t room = 4096;
    ssize_t len = _NSGetExecutablePath(path, &room) ? -1 : (ssize_t)strlen(path);
#else
    ssize_t len = readlink("/proc/self/exe", path, 4096);
#endif
    while (len > 0 && path[len - 1] != '/') len--;
    void* lib = NULL;
    if (len > 0) {
        strcpy(path + len, names[0]);
        lib = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    }
    for (size_t i = 0; !lib && i < sizeof names / sizeof *names; i++) lib = dlopen(names[i], RTLD_NOW | RTLD_LOCAL);
    return lib;
#endif
}

int32_t vyrn_window_start(void) {
    static int32_t state;
    if (state > 0) return state;
    if (!SDL_Init) {
        void* lib = library();
        if (!lib) return 0;
        bool all = true;
#define X(result, name, takes) all &= (*(void**)&name = symbol(lib, #name)) != NULL;
        SDL_FUNCTIONS
#undef X
        if (!all) {
            SDL_Init = NULL;
            return 0;
        }
    }
    /* A finger or a pen is told as itself, never as a mouse too. */
    SDL_SetHint("SDL_TOUCH_MOUSE_EVENTS", "0");
    SDL_SetHint("SDL_PEN_MOUSE_EVENTS", "0");
    SDL_SetHint("SDL_PEN_TOUCH_EVENTS", "0");
    SDL_SetHint("SDL_MOUSE_FOCUS_CLICKTHROUGH", "1");
    SDL_SetHint("SDL_QUIT_ON_LAST_WINDOW_CLOSE", "0");
    SDL_SetHint("SDL_VIDEO_ALLOW_SCREENSAVER", "1");
    /* The program draws what is being composed. */
    SDL_SetHint("SDL_IME_IMPLEMENTED_UI", "composition");
    if (!SDL_Init(SDL_INIT_VIDEO)) {
        g_why = SDL_GetError();
        return -1;
    }
    g_own = SDL_RegisterEvents(1);
    return state = 1;
}

const char* vyrn_window_error(void) { return g_why; }

/* Whether `good`, keeping why not. */
static bool ok(bool good) {
    if (!good) g_why = SDL_GetError();
    return good;
}

static struct window* find(int64_t id) {
    struct window* w = g_windows;
    while (w && w->id != id) w = w->next;
    return w;
}

static void destroy(struct window* w) {
    if (w->picture) SDL_DestroyTexture(w->picture);
    if (w->renderer) SDL_DestroyRenderer(w->renderer);
    if (w->view) SDL_Metal_DestroyView(w->view);
    if (w->on) SDL_DestroyWindow(w->on);
    free(w);
}

static double units(const struct window* w);

int64_t vyrn_window_open(const char* title, int32_t w, int32_t h, bool resizable) {
    struct window* it = calloc(1, sizeof *it);
    if (!it) return 0;
    it->on = SDL_CreateWindow(title, w, h, SDL_WINDOW_HIDDEN | SDL_WINDOW_HIGH_PIXEL_DENSITY | (resizable ? SDL_WINDOW_RESIZABLE : 0));
    if (!ok(it->on != NULL)) {
        destroy(it);
        return 0;
    }
    SDL_StartTextInput(it->on);
    const double per = units(it);
    if (per != 1) SDL_SetWindowSize(it->on, (int)(w / per + 0.5), (int)(h / per + 0.5));
    it->id = SDL_GetWindowID(it->on);
    it->fresh = true;
    it->next = g_windows;
    g_windows = it;
    return it->id;
}

void vyrn_window_close(int64_t id) {
    for (struct window** at = &g_windows; *at; at = &(*at)->next)
        if ((*at)->id == id) {
            struct window* w = *at;
            if (w->renderers) {
                w->left = true;
                SDL_HideWindow(w->on);
                return;
            }
            *at = w->next;
            destroy(w);
            return;
        }
}

void vyrn_window_keep(int64_t id, bool on) {
    struct window* w = find(id);
    if (!w) return;
    w->renderers += on ? 1 : -1;
    if (!w->renderers && w->left) vyrn_window_close(id);
}

/* How many units a coordinate of SDL is: a system counts places in pixels or in units. */
static double units(const struct window* w) {
    const float scale = SDL_GetWindowDisplayScale(w->on);
    return scale > 0 ? SDL_GetWindowPixelDensity(w->on) / scale : 1;
}

static bool present(struct window* w) {
    if (!w->renderer) return true;
    return SDL_RenderClear(w->renderer) && (!w->picture || SDL_RenderTexture(w->renderer, w->picture, NULL, NULL)) &&
           SDL_RenderPresent(w->renderer);
}

bool vyrn_window_show(int64_t id, const uint32_t* pixels, int64_t n, int32_t wide, int32_t high) {
    struct window* w = find(id);
    if (!w || wide < 1 || high < 1 || n < (int64_t)wide * high) {
        g_why = "the picture has too few pixels";
        return false;
    }
    if (w->lent) {
        g_why = "a renderer of `std/graphics/scene` shows its pictures in this window";
        return false;
    }
    if (!w->renderer) {
        w->renderer = SDL_CreateRenderer(w->on, NULL);
        if (!ok(w->renderer != NULL)) return false;
        /* A picture waits for the screen, so an animation runs at its speed. */
        SDL_SetRenderVSync(w->renderer, 1);
    }
    if (!w->picture || w->wide != wide || w->high != high) {
        if (w->picture) SDL_DestroyTexture(w->picture);
        w->picture = SDL_CreateTexture(w->renderer, SDL_PIXELFORMAT_XRGB8888, SDL_TEXTUREACCESS_STREAMING, wide, high);
        w->wide = wide;
        w->high = high;
    }
    /* Showing a window that is seen does nothing. */
    return ok(w->picture && SDL_UpdateTexture(w->picture, NULL, pixels, wide * 4) && present(w) && SDL_ShowWindow(w->on));
}

int32_t vyrn_window_native(int64_t id, int64_t* at, int64_t n) {
    static const struct {
        int32_t system;
        const char *display, *window;
    } of[] = {{VYRN_SYSTEM_WINDOWS, "SDL.window.win32.instance", "SDL.window.win32.hwnd"},
              {VYRN_SYSTEM_WAYLAND, "SDL.window.wayland.display", "SDL.window.wayland.surface"},
              {VYRN_SYSTEM_X11, "SDL.window.x11.display", NULL}};
    struct window* w = find(id);
    if (!w || n < 2 || w->renderer) {
        g_why = "the window already shows the program's own pictures";
        return 0;
    }
    /* Wayland has no surface before the window is shown. */
    if (!ok(SDL_ShowWindow(w->on))) return 0;
    const uint32_t props = SDL_GetWindowProperties(w->on);
    w->lent = true;
    for (size_t i = 0; i < sizeof of / sizeof *of; i++) {
        void* display = SDL_GetPointerProperty(props, of[i].display, NULL);
        if (!display) continue;
        at[0] = (int64_t)(intptr_t)display;
        /* A window of X11 is a number. */
        at[1] = of[i].window ? (int64_t)(intptr_t)SDL_GetPointerProperty(props, of[i].window, NULL) : SDL_GetNumberProperty(props, "SDL.window.x11.window", 0);
        return of[i].system;
    }
    if (SDL_GetPointerProperty(props, "SDL.window.cocoa.window", NULL)) {
        if (!w->view) w->view = SDL_Metal_CreateView(w->on);
        at[0] = w->view ? (int64_t)(intptr_t)SDL_Metal_GetLayer(w->view) : 0;
        at[1] = 0;
        if (at[0]) return VYRN_SYSTEM_MACOS;
    }
    w->lent = false;
    g_why = "this window system shows no picture of a GPU";
    return 0;
}

double vyrn_window_tell(int64_t id, int32_t what) {
    struct window* w = find(id);
    int wide = 0, high = 0;
    if (!w) return 0;
    if (what == VYRN_WINDOW_SCALE) return SDL_GetWindowDisplayScale(w->on);
    if (what == VYRN_WINDOW_WHITE) return SDL_GetFloatProperty(SDL_GetWindowProperties(w->on), "SDL.window.SDR_white_level", 1);
    if (what == VYRN_WINDOW_HEADROOM) return SDL_GetFloatProperty(SDL_GetWindowProperties(w->on), "SDL.window.HDR_headroom", 1);
    /* No one sees a window the program let go of. */
    if (w->left) return 0;
    SDL_GetWindowSizeInPixels(w->on, &wide, &high);
    return (what == VYRN_WINDOW_WIDE ? wide : high) / SDL_GetWindowDisplayScale(w->on);
}

bool vyrn_window_title(int64_t id, const char* title) {
    struct window* w = find(id);
    return w && ok(SDL_SetWindowTitle(w->on, title));
}

bool vyrn_window_full(int64_t id, bool on) {
    struct window* w = find(id);
    return w && ok(SDL_SetWindowFullscreen(w->on, on));
}

bool vyrn_window_typing(int64_t id, bool on) {
    struct window* w = find(id);
    return w && ok(on ? SDL_StartTextInput(w->on) : SDL_StopTextInput(w->on));
}

bool vyrn_window_caret(int64_t id, double x, double y, double wide, double high) {
    struct window* w = find(id);
    if (!w) return false;
    const double per = units(w);
    const SDL_Rect at = {(int)(x / per), (int)(y / per), (int)(wide / per), (int)(high / per)};
    return ok(SDL_SetTextInputArea(w->on, &at, 0));
}

bool vyrn_window_icon(int64_t id, const uint32_t* pixels, int64_t n, int32_t wide, int32_t high) {
    struct window* w = find(id);
    if (!w || wide < 1 || high < 1 || n < (int64_t)wide * high) return false;
    /* SDL copies the pixels and does not write them. */
    SDL_Surface* of = SDL_CreateSurfaceFrom(wide, high, SDL_PIXELFORMAT_ARGB8888, (void*)(uintptr_t)pixels, wide * 4);
    const bool set = ok(of && SDL_SetWindowIcon(w->on, of));
    if (of) SDL_DestroySurface(of);
    return set;
}

static void keep(const char* text) {
    const size_t len = text ? strlen(text) : 0;
    char* to = realloc(g_text, len + 1);
    if (!to) return;
    if (len) memcpy(to, text, len);
    to[len] = 0;
    g_text = to;
}

const char* vyrn_window_text(void) { return g_text ? g_text : ""; }

/* The size and scale of `w`, as an event. */
static int32_t sized(const struct window* w, double* at) {
    int wide = 0, high = 0;
    SDL_GetWindowSizeInPixels(w->on, &wide, &high);
    at[2] = SDL_GetWindowDisplayScale(w->on);
    at[0] = wide / at[2];
    at[1] = high / at[2];
    return VYRN_RESIZED;
}

/* Keeps the character `c` as UTF-8, or nothing for one that is not seen. */
static void keep_character(uint32_t c) {
    char to[5] = {0};
    if (c < 0x20 || c == 0x7f || c > 0x10ffff) c = 0;
    if (c < 0x80) to[0] = (char)c;
    else {
        const int more = c < 0x800 ? 1 : c < 0x10000 ? 2 : 3;
        for (int i = more; i > 0; i--, c >>= 6) to[i] = (char)(0x80 | (c & 0x3f));
        to[0] = (char)((0xff00 >> (more + 1) & 0xff) | c);
    }
    keep(to);
}

/* The paths of the last `VYRN_CHOSEN`, each with its NUL. */
static char* g_paths;
static int64_t g_paths_count;

const char* vyrn_window_path(int64_t i) {
    const char* at = g_paths;
    if (i < 0 || i >= g_paths_count) return "";
    while (i-- > 0) at += strlen(at) + 1;
    return at;
}

/* What this file sends itself: `code` is the kind. */
static int32_t own(const SDL_UserEvent* e, int64_t* words) {
    words[0] = e->windowID;
    if (e->code == VYRN_CHOSEN) {
        free(g_paths);
        g_paths = e->data1;
        g_paths_count = words[1] = (int64_t)(intptr_t)e->data2;
    } else {
        words[1] = (int64_t)(intptr_t)e->data1;
        words[2] = (int64_t)(intptr_t)e->data2;
    }
    return e->code;
}

/* What a gamepad did, or 0. */
static int32_t pad(const SDL_Event* e, int64_t* words, double* at) {
    /* Every event of one names it in the same place. */
    words[1] = e->gdevice.which;
    switch (e->type) {
    case SDL_EVENT_GAMEPAD_ADDED: {
        SDL_Gamepad* it = SDL_OpenGamepad(e->gdevice.which);
        keep(it ? SDL_GetGamepadName(it) : "");
        return it ? VYRN_PAD_ADDED : 0;
    }
    case SDL_EVENT_GAMEPAD_REMOVED: {
        SDL_Gamepad* it = SDL_GetGamepadFromID(e->gdevice.which);
        if (it) SDL_CloseGamepad(it);
        return VYRN_PAD_REMOVED;
    }
    case SDL_EVENT_GAMEPAD_BUTTON_DOWN:
    case SDL_EVENT_GAMEPAD_BUTTON_UP:
        words[2] = e->gbutton.button;
        words[3] = e->gbutton.down;
        return VYRN_PAD_PRESSED;
    case SDL_EVENT_GAMEPAD_AXIS_MOTION:
        words[2] = e->gaxis.axis;
        at[0] = e->gaxis.value < 0 ? e->gaxis.value / 32768.0 : e->gaxis.value / 32767.0;
        return VYRN_PAD_MOVED;
    case SDL_EVENT_GAMEPAD_TOUCHPAD_DOWN:
    case SDL_EVENT_GAMEPAD_TOUCHPAD_MOTION:
    case SDL_EVENT_GAMEPAD_TOUCHPAD_UP:
        words[2] = e->gtouchpad.finger;
        words[3] = e->type != SDL_EVENT_GAMEPAD_TOUCHPAD_UP;
        at[0] = e->gtouchpad.x;
        at[1] = e->gtouchpad.y;
        at[2] = e->gtouchpad.pressure;
        return VYRN_PAD_TOUCHED;
    case SDL_EVENT_GAMEPAD_SENSOR_UPDATE:
        if (e->gsensor.sensor != SDL_SENSOR_GYRO && e->gsensor.sensor != SDL_SENSOR_ACCEL) return 0;
        words[2] = e->gsensor.sensor == SDL_SENSOR_GYRO;
        for (int i = 0; i < 3; i++) at[i] = e->gsensor.data[i];
        return VYRN_PAD_TILTED;
    }
    return 0;
}

/* A key, whose character is the one the key makes with shift and without control. */
static int32_t pressed(const SDL_KeyboardEvent* e, int64_t* words) {
    const uint32_t key = SDL_GetKeyFromScancode(e->scancode, (uint16_t)(e->mod & ~SDL_KMOD_CTRL), false);
    words[1] = e->scancode;
    keep_character(key & SDLK_SCANCODE_MASK ? 0 : key);
    words[3] = !!(e->mod & SDL_KMOD_SHIFT) | !!(e->mod & SDL_KMOD_CTRL) << 1 | !!(e->mod & SDL_KMOD_ALT) << 2 | !!(e->mod & SDL_KMOD_GUI) << 3;
    words[4] = e->repeat;
    return e->down ? VYRN_KEY_DOWN : VYRN_KEY_UP;
}

/* What `e` says to the program: its kind, or 0 for an event it is not told. */
static int32_t told(const SDL_Event* e, int64_t* words, double* at) {
    if (e->type == SDL_EVENT_QUIT || e->type == SDL_EVENT_RENDER_DEVICE_RESET) {
        /* The user ends the program, or the screen lost each picture. */
        for (struct window* w = g_windows; w; w = w->next) {
            if (e->type == SDL_EVENT_QUIT) w->closing = true;
            else w->fresh = true;
            if (e->type == SDL_EVENT_QUIT || !w->picture) continue;
            SDL_DestroyTexture(w->picture);
            w->picture = NULL;
        }
        return 0;
    }
    if (e->type == SDL_EVENT_SYSTEM_THEME_CHANGED) {
        words[1] = vyrn_window_dark();
        return VYRN_THEMED;
    }
    if (e->type == g_own) return own(&e->user, words);
    if (e->type >= SDL_EVENT_GAMEPAD_AXIS_MOTION && e->type <= SDL_EVENT_GAMEPAD_SENSOR_UPDATE) return pad(e, words, at);
    const bool finger = e->type >= SDL_EVENT_FINGER_DOWN && e->type <= SDL_EVENT_FINGER_CANCELED;
    /* Every other event has its window in one place. */
    struct window* w = find(finger ? e->tfinger.windowID : e->window.windowID);
    if (!w) return 0;
    words[0] = w->id;
    const double per = units(w);
    switch (e->type) {
    case SDL_EVENT_WINDOW_CLOSE_REQUESTED: return VYRN_CLOSED;
    case SDL_EVENT_WINDOW_EXPOSED: present(w); return 0;
    case SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED:
    case SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED: return sized(w, at);
    case SDL_EVENT_WINDOW_FOCUS_GAINED: words[1] = 1; return VYRN_FOCUSED;
    case SDL_EVENT_WINDOW_FOCUS_LOST: return VYRN_FOCUSED;
    case SDL_EVENT_WINDOW_MOUSE_LEAVE: return VYRN_POINTER_LEFT;
    case SDL_EVENT_KEY_DOWN:
    case SDL_EVENT_KEY_UP: return pressed(&e->key, words);
    case SDL_EVENT_TEXT_INPUT: keep(e->text.text); return VYRN_TYPED;
    case SDL_EVENT_TEXT_EDITING:
        keep(e->edit.text);
        words[1] = e->edit.start;
        words[2] = e->edit.length;
        return VYRN_COMPOSING;
    case SDL_EVENT_MOUSE_MOTION:
        at[0] = e->motion.x * per;
        at[1] = e->motion.y * per;
        at[2] = e->motion.state ? 0.5 : 0;
        return VYRN_POINTER_MOVED;
    case SDL_EVENT_MOUSE_BUTTON_DOWN:
    case SDL_EVENT_MOUSE_BUTTON_UP:
        at[0] = e->button.x * per;
        at[1] = e->button.y * per;
        at[2] = e->button.down ? 0.5 : 0;
        words[3] = e->button.button;
        words[4] = e->button.clicks;
        return e->button.down ? VYRN_POINTER_DOWN : VYRN_POINTER_UP;
    case SDL_EVENT_MOUSE_WHEEL:
        at[0] = e->wheel.mouse_x * per;
        at[1] = e->wheel.mouse_y * per;
        at[2] = e->wheel.x;
        at[3] = -e->wheel.y;
        return VYRN_SCROLLED;
    case SDL_EVENT_FINGER_DOWN:
    case SDL_EVENT_FINGER_UP:
    case SDL_EVENT_FINGER_CANCELED:
    case SDL_EVENT_FINGER_MOTION: {
        int wide = 0, high = 0;
        SDL_GetWindowSizeInPixels(w->on, &wide, &high);
        words[1] = (int64_t)e->tfinger.fingerID;
        words[2] = 1;
        words[3] = 1;
        words[4] = 1;
        const float scale = SDL_GetWindowDisplayScale(w->on);
        at[0] = e->tfinger.x * wide / scale;
        at[1] = e->tfinger.y * high / scale;
        at[2] = e->tfinger.pressure;
        if (e->type == SDL_EVENT_FINGER_CANCELED) return VYRN_POINTER_LEFT;
        return e->type == SDL_EVENT_FINGER_DOWN ? VYRN_POINTER_DOWN : e->type == SDL_EVENT_FINGER_UP ? VYRN_POINTER_UP : VYRN_POINTER_MOVED;
    }
    case SDL_EVENT_PEN_DOWN:
    case SDL_EVENT_PEN_UP:
    case SDL_EVENT_PEN_PROXIMITY_OUT:
    case SDL_EVENT_PEN_MOTION:
    case SDL_EVENT_PEN_AXIS: {
        /* A pen tells its pressure apart from its place. */
        static float pressure;
        words[1] = e->pmotion.which;
        words[2] = 2;
        words[3] = 1;
        words[4] = 1;
        if (e->type == SDL_EVENT_PEN_PROXIMITY_OUT) return VYRN_POINTER_LEFT;
        if (e->type == SDL_EVENT_PEN_AXIS) {
            if (e->paxis.axis != SDL_PEN_AXIS_PRESSURE) return 0;
            pressure = e->paxis.value;
        }
        if (e->type == SDL_EVENT_PEN_UP) pressure = 0;
        at[0] = e->pmotion.x * per;
        at[1] = e->pmotion.y * per;
        at[2] = pressure;
        return e->type == SDL_EVENT_PEN_DOWN ? VYRN_POINTER_DOWN : e->type == SDL_EVENT_PEN_UP ? VYRN_POINTER_UP : VYRN_POINTER_MOVED;
    }
    case SDL_EVENT_DROP_FILE:
    case SDL_EVENT_DROP_TEXT:
        keep(e->drop.data);
        at[0] = e->drop.x * per;
        at[1] = e->drop.y * per;
        return e->type == SDL_EVENT_DROP_FILE ? VYRN_FILE_DROPPED : VYRN_TEXT_DROPPED;
    }
    return 0;
}

int32_t vyrn_window_next(int64_t wait, int64_t* words, int64_t n, double* at, int64_t m) {
    if (n < VYRN_WINDOW_WORDS || m < VYRN_WINDOW_PLACES) return 0;
    for (;;) {
        memset(words, 0, (size_t)n * sizeof *words);
        memset(at, 0, (size_t)m * sizeof *at);
        for (struct window* w = g_windows; w; w = w->next) {
            words[0] = w->id;
            if (w->fresh) {
                w->fresh = false;
                return sized(w, at);
            }
            if (w->closing) {
                w->closing = false;
                return VYRN_CLOSED;
            }
        }
        words[0] = 0;
        SDL_Event e;
        /* SDL waits 24 days at most, and the program may ask for more. */
        const int32_t most = wait > INT32_MAX ? INT32_MAX : (int32_t)wait;
        if (!(most > 0 ? SDL_WaitEventTimeout(&e, most) : SDL_PollEvent(&e))) {
            if (wait <= INT32_MAX) return 0;
            wait -= INT32_MAX;
            continue;
        }
        const int32_t kind = told(&e, words, at);
        if (kind) return kind;
    }
}

bool vyrn_window_cursor(int32_t shape) {
    /* SDL's own shapes; each is made once. */
    static SDL_Cursor* made[20];
    if (shape < 0 || shape >= 20) return false;
    if (!made[shape]) made[shape] = SDL_CreateSystemCursor(shape);
    return ok(made[shape] && SDL_SetCursor(made[shape]));
}

void vyrn_window_woke(void) {}

bool vyrn_window_dark(void) { return SDL_GetSystemTheme() == SDL_SYSTEM_THEME_DARK; }

bool vyrn_window_copy(const char* text) { return ok(SDL_SetClipboardText(text)); }

const char* vyrn_window_paste(void) {
    static char* held;
    if (held) SDL_free(held);
    held = SDL_GetClipboardText();
    return held ? held : "";
}

bool vyrn_window_pads(void) { return ok(SDL_InitSubSystem(SDL_INIT_GAMEPAD)); }

/* A part of 1 as SDL's motors take it. */
static uint16_t strength(double part) { return part > 0 ? (uint16_t)(part < 1 ? part * 65535 : 65535) : 0; }

bool vyrn_window_rumble(int64_t pad, double heavy, double light, int64_t ms) {
    SDL_Gamepad* it = SDL_GetGamepadFromID((uint32_t)pad);
    return it && ok(SDL_RumbleGamepad(it, strength(heavy), strength(light), ms < 0 ? 0 : ms > 60000 ? 60000 : (uint32_t)ms));
}

bool vyrn_window_tilts(int64_t pad, bool on) {
    SDL_Gamepad* it = SDL_GetGamepadFromID((uint32_t)pad);
    const bool turns = it && SDL_SetGamepadSensorEnabled(it, SDL_SENSOR_GYRO, on);
    return (it && SDL_SetGamepadSensorEnabled(it, SDL_SENSOR_ACCEL, on)) || turns;
}

/* Tells the program of `kind`, from any thread. */
static bool send(int32_t kind, uint32_t window, void* data1, intptr_t data2) {
    SDL_Event e;
    memset(&e, 0, sizeof e);
    e.type = g_own;
    e.user.windowID = window;
    e.user.code = kind;
    e.user.data1 = data1;
    e.user.data2 = (void*)data2;
    return SDL_PushEvent(&e);
}

/* A dialog that is open: what SDL reads until it answers. */
struct ask {
    uint32_t window;
    char *kinds, *at;
    SDL_DialogFileFilter filters[32];
};

static void SDLCALL answered(void* with, const char* const* files, int filter) {
    struct ask* a = with;
    size_t len = 0, count = 0;
    (void)filter;
    for (; files && files[count]; count++) len += strlen(files[count]) + 1;
    char* paths = malloc(len + 1);
    char* to = paths;
    for (size_t i = 0; paths && i < count; i++) {
        const size_t one = strlen(files[i]) + 1;
        memcpy(to, files[i], one);
        to += one;
    }
    if (!send(VYRN_CHOSEN, a->window, paths, !files || !paths ? -1 : (intptr_t)count)) free(paths);
    free(a->kinds);
    free(a->at);
    free(a);
}

static char* copied(const char* text) {
    const size_t len = strlen(text) + 1;
    char* to = malloc(len);
    return to ? memcpy(to, text, len) : NULL;
}

bool vyrn_window_ask(int64_t id, int32_t what, const char* kinds, const char* at, bool many) {
    struct window* w = find(id);
    struct ask* a = w ? calloc(1, sizeof *a) : NULL;
    if (!a) return false;
    a->window = w->id;
    a->kinds = copied(kinds);
    a->at = copied(at);
    if (!a->kinds || !a->at) {
        free(a->kinds);
        free(a->at);
        free(a);
        return false;
    }
    int count = 0;
    for (char* line = a->kinds; *line && count < 32; count++) {
        char* tab = strchr(line, '\t');
        char* end = strchr(line, '\n');
        if (!tab || !end) break;
        *tab = *end = 0;
        a->filters[count] = (SDL_DialogFileFilter){line, tab + 1};
        line = end + 1;
    }
    const char* from = *a->at ? a->at : NULL;
    if (what == VYRN_ASK_FOLDER) SDL_ShowOpenFolderDialog(answered, a, w->on, from, many);
    else if (what == VYRN_ASK_SAVE) SDL_ShowSaveFileDialog(answered, a, w->on, a->filters, count, from);
    else SDL_ShowOpenFileDialog(answered, a, w->on, a->filters, count, from, many);
    return true;
}

static SDL_Tray* g_tray;

static void SDLCALL chosen(void* place, SDL_TrayEntry* entry) {
    send(VYRN_TRAY_CHOSEN, 0, place, SDL_GetTrayEntryChecked(entry));
}

bool vyrn_window_tray_menu(const char* entries) {
    SDL_TrayMenu* menu = g_tray ? SDL_GetTrayMenu(g_tray) : NULL;
    if (!menu && g_tray) menu = SDL_CreateTrayMenu(g_tray);
    if (!ok(menu != NULL)) return false;
    int count = 0;
    const SDL_TrayEntry** there = SDL_GetTrayEntries(menu, &count);
    while (there && count > 0) {
        SDL_RemoveTrayEntry((SDL_TrayEntry*)(uintptr_t)there[0]);
        there = SDL_GetTrayEntries(menu, &count);
    }
    char* all = copied(entries);
    if (!all) return false;
    intptr_t place = 0;
    for (char *line = all, *end; (end = strchr(line, '\n')); line = end + 1, place++) {
        *end = 0;
        const char mark = *line;
        const uint32_t how = mark == 'o' ? SDL_TRAYENTRY_CHECKBOX : mark == 'x' ? SDL_TRAYENTRY_CHECKBOX | SDL_TRAYENTRY_CHECKED : mark == '.' ? SDL_TRAYENTRY_BUTTON | SDL_TRAYENTRY_DISABLED : SDL_TRAYENTRY_BUTTON;
        SDL_TrayEntry* entry = SDL_InsertTrayEntryAt(menu, -1, mark == '-' ? NULL : line + 1, how);
        if (entry && mark != '-') SDL_SetTrayEntryCallback(entry, chosen, (void*)place);
    }
    free(all);
    return true;
}

bool vyrn_window_tray(const uint32_t* pixels, int64_t n, int32_t wide, int32_t high, const char* tip, const char* entries) {
    if (wide < 1 || high < 1 || n < (int64_t)wide * high) return false;
    vyrn_window_tray_end();
    SDL_Surface* of = SDL_CreateSurfaceFrom(wide, high, SDL_PIXELFORMAT_ARGB8888, (void*)(uintptr_t)pixels, wide * 4);
    g_tray = of ? SDL_CreateTray(of, tip) : NULL;
    const bool made = ok(g_tray != NULL);
    if (of) SDL_DestroySurface(of);
    return made && vyrn_window_tray_menu(entries);
}

void vyrn_window_tray_end(void) {
    if (g_tray) SDL_DestroyTray(g_tray);
    g_tray = NULL;
}
