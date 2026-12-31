/* The part of SDL 3.4 `window.c` calls, taken from SDL's headers, so a build needs no SDL.
   Copyright (C) 1997-2026 Sam Lantinga <slouken@libsdl.org>
   SPDX-License-Identifier: Zlib */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#ifdef _WIN32
#define SDLCALL __cdecl
#else
#define SDLCALL
#endif

typedef struct SDL_Window SDL_Window;
typedef struct SDL_Renderer SDL_Renderer;
typedef struct SDL_Texture SDL_Texture;
typedef struct SDL_Surface SDL_Surface;
typedef struct SDL_Cursor SDL_Cursor;
typedef struct SDL_Rect { int x, y, w, h; } SDL_Rect;
typedef struct SDL_FRect SDL_FRect;

#define SDL_INIT_VIDEO 0x20u
#define SDL_WINDOW_FULLSCREEN 0x1u
#define SDL_WINDOW_HIDDEN 0x8u
#define SDL_WINDOW_BORDERLESS 0x10u
#define SDL_WINDOW_RESIZABLE 0x20u
#define SDL_WINDOW_HIGH_PIXEL_DENSITY 0x2000u
#define SDL_PIXELFORMAT_XRGB8888 0x16161804u
#define SDL_PIXELFORMAT_ARGB8888 0x16362004u
#define SDL_TEXTUREACCESS_STREAMING 1
#define SDL_SYSTEM_THEME_DARK 2
#define SDL_PEN_AXIS_PRESSURE 0
#define SDLK_SCANCODE_MASK (1u << 30)

#define SDL_KMOD_SHIFT 0x3u
#define SDL_KMOD_CTRL 0xc0u
#define SDL_KMOD_ALT 0x300u
#define SDL_KMOD_GUI 0xc00u

enum {
    SDL_EVENT_QUIT = 0x100,
    SDL_EVENT_SYSTEM_THEME_CHANGED = 0x108,
    SDL_EVENT_WINDOW_EXPOSED = 0x204,
    SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED = 0x207,
    SDL_EVENT_WINDOW_MOUSE_LEAVE = 0x20d,
    SDL_EVENT_WINDOW_FOCUS_GAINED = 0x20e,
    SDL_EVENT_WINDOW_FOCUS_LOST = 0x20f,
    SDL_EVENT_WINDOW_CLOSE_REQUESTED = 0x210,
    SDL_EVENT_WINDOW_DISPLAY_SCALE_CHANGED = 0x214,
    SDL_EVENT_KEY_DOWN = 0x300,
    SDL_EVENT_KEY_UP,
    SDL_EVENT_TEXT_EDITING,
    SDL_EVENT_TEXT_INPUT,
    SDL_EVENT_MOUSE_MOTION = 0x400,
    SDL_EVENT_MOUSE_BUTTON_DOWN,
    SDL_EVENT_MOUSE_BUTTON_UP,
    SDL_EVENT_MOUSE_WHEEL,
    SDL_EVENT_FINGER_DOWN = 0x700,
    SDL_EVENT_FINGER_UP,
    SDL_EVENT_FINGER_MOTION,
    SDL_EVENT_FINGER_CANCELED,
    SDL_EVENT_DROP_FILE = 0x1000,
    SDL_EVENT_DROP_TEXT,
    SDL_EVENT_PEN_PROXIMITY_OUT = 0x1301,
    SDL_EVENT_PEN_DOWN,
    SDL_EVENT_PEN_UP,
    SDL_EVENT_PEN_MOTION = 0x1306,
    SDL_EVENT_PEN_AXIS,
    SDL_EVENT_RENDER_DEVICE_RESET = 0x2001
};

/* Every event begins with these two. */
#define HEAD uint32_t type, reserved; uint64_t timestamp
typedef struct { HEAD; uint32_t windowID; int32_t data1, data2; } SDL_WindowEvent;
typedef struct { HEAD; uint32_t windowID, which, scancode, key; uint16_t mod, raw; bool down, repeat; } SDL_KeyboardEvent;
typedef struct { HEAD; uint32_t windowID; const char* text; int32_t start, length; } SDL_TextEditingEvent;
typedef struct { HEAD; uint32_t windowID; const char* text; } SDL_TextInputEvent;
typedef struct { HEAD; uint32_t windowID, which, state; float x, y, xrel, yrel; } SDL_MouseMotionEvent;
typedef struct { HEAD; uint32_t windowID, which; uint8_t button; bool down; uint8_t clicks, padding; float x, y; } SDL_MouseButtonEvent;
typedef struct { HEAD; uint32_t windowID, which; float x, y; uint32_t direction; float mouse_x, mouse_y; int32_t integer_x, integer_y; } SDL_MouseWheelEvent;
typedef struct { HEAD; uint64_t touchID, fingerID; float x, y, dx, dy, pressure; uint32_t windowID; } SDL_TouchFingerEvent;
/* What the events of a pen share. */
typedef struct { HEAD; uint32_t windowID, which, pen_state; float x, y; } SDL_PenMotionEvent;
typedef struct { HEAD; uint32_t windowID, which, pen_state; float x, y; uint32_t axis; float value; } SDL_PenAxisEvent;
typedef struct { HEAD; uint32_t windowID; float x, y; const char *source, *data; } SDL_DropEvent;
#undef HEAD

typedef union SDL_Event {
    uint32_t type;
    SDL_WindowEvent window;
    SDL_KeyboardEvent key;
    SDL_TextEditingEvent edit;
    SDL_TextInputEvent text;
    SDL_MouseMotionEvent motion;
    SDL_MouseButtonEvent button;
    SDL_MouseWheelEvent wheel;
    SDL_TouchFingerEvent tfinger;
    SDL_PenMotionEvent pmotion;
    SDL_PenAxisEvent paxis;
    SDL_DropEvent drop;
    uint8_t padding[128];
} SDL_Event;

/* Each function `window.c` calls: its result, name and parameters. */
#define SDL_FUNCTIONS \
    X(bool, SDL_Init, (uint32_t)) \
    X(const char*, SDL_GetError, (void)) \
    X(bool, SDL_SetHint, (const char*, const char*)) \
    X(SDL_Window*, SDL_CreateWindow, (const char*, int, int, uint64_t)) \
    X(void, SDL_DestroyWindow, (SDL_Window*)) \
    X(bool, SDL_ShowWindow, (SDL_Window*)) \
    X(uint32_t, SDL_GetWindowID, (SDL_Window*)) \
    X(float, SDL_GetWindowPixelDensity, (SDL_Window*)) \
    X(float, SDL_GetWindowDisplayScale, (SDL_Window*)) \
    X(bool, SDL_GetWindowSizeInPixels, (SDL_Window*, int*, int*)) \
    X(bool, SDL_SetWindowSize, (SDL_Window*, int, int)) \
    X(bool, SDL_SetWindowTitle, (SDL_Window*, const char*)) \
    X(bool, SDL_SetWindowFullscreen, (SDL_Window*, bool)) \
    X(bool, SDL_SetWindowIcon, (SDL_Window*, SDL_Surface*)) \
    X(bool, SDL_StartTextInput, (SDL_Window*)) \
    X(bool, SDL_StopTextInput, (SDL_Window*)) \
    X(bool, SDL_SetTextInputArea, (SDL_Window*, const SDL_Rect*, int)) \
    X(SDL_Renderer*, SDL_CreateRenderer, (SDL_Window*, const char*)) \
    X(void, SDL_DestroyRenderer, (SDL_Renderer*)) \
    X(bool, SDL_SetRenderVSync, (SDL_Renderer*, int)) \
    X(SDL_Texture*, SDL_CreateTexture, (SDL_Renderer*, uint32_t, int, int, int)) \
    X(void, SDL_DestroyTexture, (SDL_Texture*)) \
    X(bool, SDL_UpdateTexture, (SDL_Texture*, const SDL_Rect*, const void*, int)) \
    X(bool, SDL_RenderClear, (SDL_Renderer*)) \
    X(bool, SDL_RenderTexture, (SDL_Renderer*, SDL_Texture*, const SDL_FRect*, const SDL_FRect*)) \
    X(bool, SDL_RenderPresent, (SDL_Renderer*)) \
    X(bool, SDL_PollEvent, (SDL_Event*)) \
    X(bool, SDL_WaitEventTimeout, (SDL_Event*, int32_t)) \
    X(uint32_t, SDL_GetKeyFromScancode, (uint32_t, uint16_t, bool)) \
    X(bool, SDL_SetClipboardText, (const char*)) \
    X(char*, SDL_GetClipboardText, (void)) \
    X(void, SDL_free, (void*)) \
    X(SDL_Cursor*, SDL_CreateSystemCursor, (int)) \
    X(bool, SDL_SetCursor, (SDL_Cursor*)) \
    X(int, SDL_GetSystemTheme, (void)) \
    X(SDL_Surface*, SDL_CreateSurfaceFrom, (int, int, uint32_t, void*, int)) \
    X(void, SDL_DestroySurface, (SDL_Surface*))
