#ifndef VYRN_WINDOW_H
#define VYRN_WINDOW_H
/* What `std/graphics/window` passes `window.c`. A window is a number above 0. A length or place is
   in units, and a picture's in pixels: the scale says how many a unit takes. */
#include <stdbool.h>
#include <stdint.h>

/* Opens SDL: 1, or 0 where the machine has none, or -1 where it has no screen. */
int32_t vyrn_window_start(void);
/* Why the last call failed. */
const char* vyrn_window_error(void);

/* A window whose inside is `w` by `h` units; 0 if the system refused it. It is
   seen from its first picture on. */
int64_t vyrn_window_open(const char* title, int32_t w, int32_t h, bool resizable);
void vyrn_window_close(int64_t id);
/* Shows `w` by `h` pixels, each `0xRRGGBB`, and keeps them for when the window is uncovered. */
bool vyrn_window_show(int64_t id, const uint32_t* pixels, int64_t n, int32_t w, int32_t h);

/* What the window is asked. */
/* The last two are of the screen it is on: how bright white is, where 1 is that of a screen
   without HDR, and how many times brighter than white it can be. */
enum { VYRN_WINDOW_WIDE, VYRN_WINDOW_HIGH, VYRN_WINDOW_SCALE, VYRN_WINDOW_WHITE, VYRN_WINDOW_HEADROOM };
double vyrn_window_tell(int64_t id, int32_t what);
/* The window as its system names it, for a library that shows its own pictures there (`scene.c`).
   Answers the kind of the system, and puts its numbers into `at`: the display or, on macOS, the
   layer, and then the window, which is seen from here on. From here on `vyrn_window_show` fails. 0 where it cannot. */
enum { VYRN_SYSTEM_WINDOWS = 1, VYRN_SYSTEM_X11, VYRN_SYSTEM_WAYLAND, VYRN_SYSTEM_MACOS };
int32_t vyrn_window_native(int64_t id, int64_t* at, int64_t n);
/* One renderer more, or one less, draws into the window. While there is one, `vyrn_window_close` only
   hides it. */
void vyrn_window_keep(int64_t id, bool on);
bool vyrn_window_title(int64_t id, const char* title);
bool vyrn_window_full(int64_t id, bool on);
bool vyrn_window_typing(int64_t id, bool on);
/* Where the text is being written, so the list of an input method stands beside it. */
bool vyrn_window_caret(int64_t id, double x, double y, double w, double h);
/* Pixels of `0xAARRGGBB`. */
bool vyrn_window_icon(int64_t id, const uint32_t* pixels, int64_t n, int32_t w, int32_t h);

/* The next event within `wait` milliseconds: its
   kind, or 0. Its window and its numbers go to `words` and `at`, as the kinds below say. */
enum { VYRN_WINDOW_WORDS = 6, VYRN_WINDOW_PLACES = 5 };
enum {
    /* `words[0]` is the window, or 0 where the event is of none. */
    VYRN_CLOSED = 1,
    VYRN_RESIZED, /* at: 0 wide, 1 high, 2 scale */
    VYRN_FOCUSED, /* words: 1 whether it is */
    VYRN_THEMED,  /* words: 1 whether it is dark */
    /* The text is the key's character, if it has one; words: 1 the key's place as a USB usage,
       3 the modifiers, a bit each for shift, control, alt and the system's key, 4 whether it
       repeats */
    VYRN_KEY_DOWN,
    VYRN_KEY_UP,
    VYRN_TYPED,     /* the text */
    VYRN_COMPOSING, /* the text; words: 1 where the caret is and 2 how much is chosen, or -1 */
    /* words: 1 the pointer, 2 0 for a mouse, 1 for a finger, 2 for a pen, 3 the button, 4 the
       clicks; at: 0 x, 1 y, 2 pressure */
    VYRN_POINTER_MOVED,
    VYRN_POINTER_DOWN,
    VYRN_POINTER_UP,
    VYRN_POINTER_LEFT,
    VYRN_SCROLLED,    /* at: 0 x, 1 y, 2 the lines to the right, 3 the lines down */
    VYRN_FILE_DROPPED, /* the path; at: 0 x, 1 y */
    VYRN_TEXT_DROPPED, /* the text; at: 0 x, 1 y */
    /* `words[1]` is the gamepad. */
    VYRN_PAD_ADDED, /* its name */
    VYRN_PAD_REMOVED,
    VYRN_PAD_PRESSED, /* words: 2 the button in SDL's order, 3 whether it is down */
    VYRN_PAD_MOVED,   /* words: 2 the axis in SDL's order; at: 0 where it is, -1 to 1 */
    VYRN_PAD_TOUCHED, /* words: 2 the finger, 3 whether it is down; at: 0 x, 1 y, of 1, 2 pressure */
    VYRN_PAD_TILTED,  /* words: 2 whether it is a turn; at: 0 to 2 */
    VYRN_CHOSEN,      /* words: 1 how many paths, or -1 where the system showed no dialog */
    VYRN_TRAY_CHOSEN  /* words: 1 the entry's place, 2 whether it is checked */
};
int32_t vyrn_window_next(int64_t wait, int64_t* words, int64_t n, double* at, int64_t m);
/* The text of the event `vyrn_window_next` gave last. */
const char* vyrn_window_text(void);

/* The path `i` of the event `VYRN_CHOSEN`. */
const char* vyrn_window_path(int64_t i);

/* Tells of gamepads from here on, first of each there is. */
bool vyrn_window_pads(void);
/* Shakes a gamepad for `ms` milliseconds: its heavy motor and its light one, of 1. */
bool vyrn_window_rumble(int64_t pad, double heavy, double light, int64_t ms);
/* Tells how a gamepad is moved; false for one that cannot say. */
bool vyrn_window_tilts(int64_t pad, bool on);

/* Asks the user for a file to open, for one to save or for a folder. A line of `kinds` is a
   name, a tab and the endings with a `;` between. `at` is a path to begin with, or empty. */
enum { VYRN_ASK_OPEN, VYRN_ASK_SAVE, VYRN_ASK_FOLDER };
bool vyrn_window_ask(int64_t id, int32_t what, const char* kinds, const char* at, bool many);

/* Shows an icon of `0xAARRGGBB` pixels in the system's tray in place of the one before, and gives
   its number, or 0 if it cannot. The other two do nothing for an icon that another one replaced. A
   line of `entries` is `-` for a rule, or a mark and a name: ` ` for a plain entry, `o` and `x`
   for one that may be checked and is not or is, and `.` for one that cannot be chosen. */
int64_t vyrn_window_tray(const uint32_t* pixels, int64_t n, int32_t w, int32_t h, const char* tip, const char* entries);
bool vyrn_window_tray_menu(int64_t tray, const char* entries);
void vyrn_window_tray_end(int64_t tray);

/* The pointer's shape, by its number in SDL. */
bool vyrn_window_cursor(int32_t shape);
bool vyrn_window_dark(void);
bool vyrn_window_copy(const char* text);
/* The clipboard's text, until the next call. */
const char* vyrn_window_paste(void);
#endif
