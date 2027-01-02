/* How `std/runtime/foreign` takes what a library hands back. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* Copies the `n` bytes at `at` and gives the memory there back to its library:
   `release`, if it is one, takes the address, how many elements stand there and `number`. */
static inline void vyrn_take(int64_t at, int64_t count, int64_t release, int64_t number, uint8_t* to,
                             unsigned _BitInt(31) n) {
    if (n) memcpy(to, (const void*)(uintptr_t)at, (size_t)n);
    if (release) ((void (*)(void*, uint64_t, uint64_t))(uintptr_t)release)(
        (void*)(uintptr_t)at, (uint64_t)count, (uint64_t)number);
}

/* clang's code reads the program's memory alone, so the program copies what it gets. */
static inline int64_t vyrn_adopt(int64_t at, int64_t count, int64_t release, int64_t number) {
    (void)at, (void)count, (void)release, (void)number;
    return 0;
}
static inline void vyrn_disown(int64_t block) { (void)block; }

/* Ends the program because of `why`, a text of a call that another thread made. */
void vyrn_stop(const char* why);
static inline void vyrn_fail(int64_t why) {
    vyrn_stop((const char*)(uintptr_t)why);
}

/* Copies `n` bytes for the library that called a function of the program, which gives them back
   with the function that stands first. 0 if there is no memory. */
static inline int64_t vyrn_give(const uint8_t* from, unsigned _BitInt(31) n) {
    struct { void (*give)(void*); uint64_t n; uint8_t bytes[]; }* to = malloc(16 + (size_t)n);
    if (!to) return 0;
    to->give = free;
    to->n = n;
    memcpy(to->bytes, from, (size_t)n);
    return (int64_t)(uintptr_t)to;
}
