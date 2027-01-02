#ifndef VYRN_SOUND_H
#define VYRN_SOUND_H
/* What `std/sound/speakers` passes `sound.c`, or `web/vyrn-sound.js` in a page. A frame is a sample
   for the left and one for the right, and frames are numbered from 0 as the speakers opened. */
#include <stdbool.h>
#include <stdint.h>

/* Opens the default speakers for `rate` frames a second and returns their number, above 0. Otherwise
   0 where the machine has no SDL 3, -1 where the system refused, or -2 while others are open. */
int64_t vyrn_sound_open(int32_t rate);
/* Why the system refused: up to `n` bytes of it, and how many. */
int64_t vyrn_sound_error(uint8_t* text, int64_t n);
void vyrn_sound_close(int64_t id);

/* In a page, starts a second instance that mixes and returns this side's end of the channel to it.
   0 elsewhere. */
int32_t vyrn_sound_beside(int64_t id);

/* Waits until fewer than two blocks of the device are mixed ahead, and returns how many frames to
   mix, a multiple of 64. 0 after 20 ms without need of more, in which the program may have asked
   for something. */
int64_t vyrn_sound_wait(int64_t id);
/* Whether frames passed that nobody had mixed, since it was last asked. */
bool vyrn_sound_gap(int64_t id);
/* Puts the `n` samples after all others. */
void vyrn_sound_add(int64_t id, const float* samples, int64_t n);

/* The first frame that can still change while the program mixes, a multiple of 64. */
int64_t vyrn_sound_next(int64_t id);
/* Where the last `put` began. */
int64_t vyrn_sound_since(int64_t id);
/* Puts the `n` samples at frame `from`, in place of what was there and after it. */
void vyrn_sound_put(int64_t id, int64_t from, const float* samples, int64_t n);

/* Where the frames that are mixed end, and where those that were heard do. */
int64_t vyrn_sound_end(int64_t id);
int64_t vyrn_sound_heard(int64_t id);
#endif
