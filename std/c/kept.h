/* How `std/runtime/foreign` takes what a library hands back. */
#include <stdint.h>
#include <string.h>

/* Copies the `n` bytes at `at` and gives the memory there back to its library:
   `release`, if it is one, takes the address, how many elements stand there and `number`. */
static inline void vyrn_take(int64_t at, int64_t count, int64_t release, int64_t number, uint8_t* to,
                             unsigned _BitInt(31) n) {
    if (n) memcpy(to, (const void*)(uintptr_t)at, (size_t)n);
    if (release) ((void (*)(void*, uint64_t, uint64_t))(uintptr_t)release)(
        (void*)(uintptr_t)at, (uint64_t)count, (uint64_t)number);
}
