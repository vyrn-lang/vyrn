/* The helpers of the C that calls a library (`std/foreign/c`). */
#include <errno.h>
#include <setjmp.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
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
/* Compiles only if the struct `record` has no field besides those that the values start. */
#define VYRN_HAS_NO_MORE_FIELDS(record, ...) \
    _Pragma("clang diagnostic push") \
    _Pragma("clang diagnostic error \"-Wmissing-field-initializers\"") \
    _Pragma("clang diagnostic ignored \"-Wexcess-initializers\"") \
    _Static_assert(sizeof((record){__VA_ARGS__}) != 0, "") \
    _Pragma("clang diagnostic pop")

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
   end with the call, so it is a copy that `vyrn_free` frees; 0 if there is no memory for it. */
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

/* A call that another thread makes, as `ForeignCall` of `std/foreign` says. `error` takes `errno`,
   which is a thread's own, there and back. */
struct vyrn_job {
    void (*run)(void*, uint64_t);
    void (*give)(void*, uint64_t, uint64_t);
    const char* why;
    uint64_t slot;
    const char* (*call)(unsigned char*, uint64_t*);
    unsigned char* memory;
    int error;
    uint64_t slots[];
};

VYRN_UNUSED static void vyrn_run(void* p, uint64_t zero) {
    struct vyrn_job* job = p;
    (void)zero;
    errno = job->error;
    job->why = job->call(job->memory, job->slots);
    job->error = errno;
    job->slot = job->slots[0];
}

VYRN_UNUSED static void vyrn_ran(void* slot, uint64_t one, uint64_t number) {
    struct vyrn_job* job = (void*)(uintptr_t)number;
    int error = job->error;
    (void)slot;
    (void)one;
    free(job);
    errno = error;
}

/* The address of a job that makes `call` with the `n` `slots`, or 0 if there is no memory. */
VYRN_UNUSED static uint64_t vyrn_later(const char* (*call)(unsigned char*, uint64_t*),
                                       unsigned char* memory, const uint64_t* slots, size_t n) {
    struct vyrn_job* job = calloc(1, sizeof *job + 8 * (n ? n : 1));
    if (!job) return 0;
    job->run = vyrn_run;
    job->give = vyrn_ran;
    job->call = call;
    job->memory = memory;
    job->error = errno;
    memcpy(job->slots, slots, 8 * n);
    return (uint64_t)(uintptr_t)job;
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

/* A function of the program that the library may call until its own call ends. */
struct vyrn_lent {
    const void* call; /* 0 if no call lends one */
    void* program;
    uint64_t at;
    uint64_t number;
};

/* Where the thread that last lent a function has its own `vyrn_here`. */
static _Thread_local char vyrn_here;
static const char* vyrn_lender;

VYRN_UNUSED static void vyrn_leave(const char* why);

/* Ends the program because a function of it is called where none is lent. Another thread may not
   run the program's code, which writes what it has printed. */
VYRN_UNUSED static void vyrn_stray(const char* why) {
    if (&vyrn_here == vyrn_lender) vyrn_leave(why);
    fprintf(stderr, "error: %s\n", why);
    exit(1);
}

#ifdef VYRN_LOADED
typedef int vyrn_call(uint64_t number, uint64_t* slots);
static vyrn_call* vyrn_program;

VYRN_UNUSED static void vyrn_leave(const char* why) {
    uint64_t s[] = {(uint64_t)(uintptr_t)why};
    vyrn_program(UINT64_MAX, s);
}

/* Where a call goes on whose function of the program ended it. */
static _Thread_local jmp_buf* vyrn_out;

VYRN_UNUSED static struct vyrn_lent vyrn_lend(uint64_t* s, int slot, uint64_t number) {
    vyrn_lender = &vyrn_here;
    vyrn_program = (vyrn_call*)(uintptr_t)s[-1];
    struct vyrn_lent l = {(const void*)(uintptr_t)s[-1], 0, s[slot], number};
    return l;
}

VYRN_UNUSED static void vyrn_back(const struct vyrn_lent* l, uint64_t* slots) {
    slots[0] = l->at;
    if (((vyrn_call*)(uintptr_t)l->call)(l->number, slots)) longjmp(*vyrn_out, 1);
}
#else
const void* vyrn_callback(uint64_t number, void** program);
uint32_t* vyrn_lent(void);
void vyrn_wait(uint32_t* busy);
void vyrn_wake(uint32_t* busy);
extern uint32_t vyrn_beside;

/* One thread at a time is in this library. Until the program starts a second one no call waits. A
   function that the library calls may call it again, which `vyrn_depth` counts. */
static uint32_t vyrn_busy;
static _Thread_local uint32_t vyrn_depth;

VYRN_UNUSED static inline void vyrn_enter(void) {
    if (vyrn_depth++) return;
    if (vyrn_beside) vyrn_wait(&vyrn_busy);
    else vyrn_busy = 1;
}

VYRN_UNUSED static inline void vyrn_exit(void) {
    if (--vyrn_depth) return;
    if (vyrn_beside) vyrn_wake(&vyrn_busy);
    else vyrn_busy = 0;
}

VYRN_UNUSED static void vyrn_leave(const char* why) {
    ++*vyrn_lent();
    vyrn_stop(why);
}

VYRN_UNUSED static struct vyrn_lent vyrn_lend(uint64_t* s, int slot, uint64_t number) {
    vyrn_lender = &vyrn_here;
    struct vyrn_lent l = {0, 0, s[slot], number};
    l.call = vyrn_callback(number, &l.program);
    return l;
}
#endif
