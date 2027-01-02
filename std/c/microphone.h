#ifndef VYRN_MICROPHONE_H
#define VYRN_MICROPHONE_H
/* What `std/sound/microphone` passes `microphone.c`, or `web/vyrn-microphone.js` in a page. */
#include <stdint.h>

/* Opens the default microphone for `rate` samples a second and returns its number, above 0.
   Otherwise 0 where the machine has no SDL 3, -1 where the system refused, or -2 while it is open. */
int64_t vyrn_microphone_open(int32_t rate);
/* 1 if it records, 0 while the user is asked, or -1 if the user or the system refused. */
int64_t vyrn_microphone_state(int64_t id);
/* Why the system refused: up to `n` bytes of it, and how many. */
int64_t vyrn_microphone_error(uint8_t* text, int64_t n);
/* How many samples nobody took yet: those of the last ten seconds at most. */
int64_t vyrn_microphone_ready(int64_t id);
/* Takes the oldest samples, `n` at most, and returns how many. */
int64_t vyrn_microphone_take(int64_t id, float* samples, int64_t n);
void vyrn_microphone_close(int64_t id);
#endif
