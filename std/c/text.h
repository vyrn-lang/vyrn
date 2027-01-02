/* How `std/runtime/c` reads a text that a library hands back. */
#include <stdint.h>
#include <string.h>

static inline int64_t vyrn_text_length(int64_t at) {
    return (int64_t)strlen((const char*)(uintptr_t)at);
}

static inline void vyrn_text_copy(int64_t at, uint8_t* to, unsigned _BitInt(31) n) {
    memcpy(to, (const void*)(uintptr_t)at, (size_t)n);
}
