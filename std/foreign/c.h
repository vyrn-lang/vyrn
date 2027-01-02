/* The helpers of the C that calls a library (`std/foreign/c`). */
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#define VYRN_UNUSED __attribute__((unused))
#ifdef _WIN32
#define VYRN_EXPORT __declspec(dllexport)
#else
#define VYRN_EXPORT __attribute__((visibility("default")))
#endif
#define VYRN_MEMORY "out of memory"
#define VYRN_LONG "an Array passed to C holds more than 2147483647 elements"
#define VYRN_IS_TEXT(e) \
    _Generic((e), char*: 1, const char*: 1, unsigned char*: 1, const unsigned char*: 1, \
             signed char*: 1, const signed char*: 1, default: 0)
/* What a member of a record is. An enum is an integer, and so is a pointer: a program that holds
   one as an `Int64` can only hand it back. */
#define VYRN_CLASS(e) __builtin_classify_type(e)
#define VYRN_IS_BOOL(e) __builtin_types_compatible_p(__typeof__(e), _Bool)
#define VYRN_IS_FLOAT(e) (VYRN_CLASS(e) == 8)
#define VYRN_IS_INTEGER(e, is_signed) \
    (VYRN_CLASS(e) == 5 || \
     (VYRN_CLASS(e) >= 1 && VYRN_CLASS(e) <= 3 && !VYRN_IS_BOOL(e) && \
      ((__typeof__(e))-1 < (__typeof__(e))1) == (is_signed)))

_Static_assert(sizeof(void*) == 8, "a C pointer crosses as 64 bits");

/* A text of the module as C takes one: in `small`, 256 bytes, where it fits,
   else in a block `vyrn_drop_text` frees; NULL where there is no memory for
   it. The byte before the text says which it is. It holds no NUL. */
VYRN_UNUSED static const char* vyrn_text(const unsigned char* p, uint64_t n, char* small) {
    char* to = n < 255 ? small : malloc(n + 2);
    if (!to) return 0;
    *to = to != small;
    to++;
    memcpy(to, p, n);
    to[n] = 0;
    return to;
}

VYRN_UNUSED static void vyrn_drop_text(const char** p) {
    if (*p && (*p)[-1]) free((char*)*p - 1);
}

void vyrn_stop(const char* why);

/* Ends the program if `why` says that the call could not be made. */
VYRN_UNUSED static inline void vyrn_made(const char* why) {
    if (__builtin_expect(why != 0, 0)) {
        vyrn_stop(why);
        __builtin_unreachable();
    }
}

VYRN_UNUSED static void vyrn_free(void* p, uint64_t count, uint64_t number) {
    (void)count;
    (void)number;
    free(p);
}

/* Says at `to` where the text `p` stands, for the module to copy it. With `copied` the text may
   lie in an argument that ends with the call, so it is a copy that `vyrn_free` frees; 0 if there
   is no memory for it. */
VYRN_UNUSED static int vyrn_keep(const char* p, int copied, uint64_t* to) {
    size_t n = strlen(p);
    if (copied && n) {
        char* q = malloc(n);
        if (!q) return 0;
        p = memcpy(q, p, n);
    }
    to[0] = (uint64_t)(uintptr_t)p;
    to[1] = to[2] = n;
    to[3] = copied && n ? (uint64_t)(uintptr_t)vyrn_free : 0;
    to[4] = 0;
    return 1;
}

VYRN_UNUSED static double vyrn_float64(uint64_t s) {
    double d;
    memcpy(&d, &s, 8);
    return d;
}

VYRN_UNUSED static float vyrn_float32(uint64_t s) {
    uint32_t w = (uint32_t)s;
    float f;
    memcpy(&f, &w, 4);
    return f;
}

VYRN_UNUSED static uint64_t vyrn_bits64(double d) {
    uint64_t s;
    memcpy(&s, &d, 8);
    return s;
}

VYRN_UNUSED static uint64_t vyrn_bits32(float f) {
    uint32_t w;
    memcpy(&w, &f, 4);
    return w;
}
