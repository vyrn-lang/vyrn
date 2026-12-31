#ifndef VYRN_WINDOW_H
#define VYRN_WINDOW_H
/* What `std/window` passes `window.c`. A window is a number above 0. A length or place is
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
enum { VYRN_WINDOW_WIDE, VYRN_WINDOW_HIGH, VYRN_WINDOW_SCALE };
double vyrn_window_tell(int64_t id, int32_t what);
bool vyrn_window_title(int64_t id, const char* title);
bool vyrn_window_full(int64_t id, bool on);
bool vyrn_window_typing(int64_t id, bool on);
/* Where the text is being written, so the list of an input method stands beside it. */
bool vyrn_window_caret(int64_t id, double x, double y, double w, double h);
/* Pixels of `0xAARRGGBB`. */
bool vyrn_window_icon(int64_t id, const uint32_t* pixels, int64_t n, int32_t w, int32_t h);

/* The next event within `wait` milliseconds, or whenever one comes if `wait` is below 0: its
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
    VYRN_TEXT_DROPPED  /* the text; at: 0 x, 1 y */
};
int32_t vyrn_window_next(int64_t wait, int64_t* words, int64_t n, double* at, int64_t m);
/* The text of the event `vyrn_window_next` gave last. */
const char* vyrn_window_text(void);

/* The pointer's shape, by its number in SDL. */
bool vyrn_window_cursor(int32_t shape);
bool vyrn_window_dark(void);
bool vyrn_window_copy(const char* text);
/* The clipboard's text, until the next call. */
const char* vyrn_window_paste(void);
#endif
