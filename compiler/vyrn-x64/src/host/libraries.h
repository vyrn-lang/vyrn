/* What the host holds besides `wasi_host.c`, behind which it stands. */

/* A function only a browser page has: its message, by its place. */
void vyrn_x64_missing(u32 at) {
    stop((const char*)program() + at);
}

/* The C functions of std that a program calls with no library to link, as
   `toolchain::foreign_call` writes such a call. */
#ifdef VYRN_LIBS
/* What a call of a library that cannot be made calls (`std/foreign`). */
void vyrn_stop(const char* why) {
    stop(why);
}

/* `vyrn_take` of `std/c/kept.h`. */
void vyrn_x64_c_vyrn_take(const void* none, u64 at, u64 count, u64 release, u64 number, guest to, u32 n) {
    (void)none;
    unsigned char* memory = caller()->w2c_memory.data;
    if (n) memcpy(memory + to, (const void*)(uintptr_t)at, n);
    if (release) ((void (*)(void*, u64, u64))(uintptr_t)release)((void*)(uintptr_t)at, count, number);
}

/* `vyrn_fail` of `std/c/kept.h`. */
void vyrn_x64_c_vyrn_fail(const void* none, u64 why) {
    (void)none;
    stop((const char*)(uintptr_t)why);
}

/* `vyrn_give` of `std/c/kept.h`. */
u64 vyrn_x64_c_vyrn_give(const void* none, guest from, u64 n) {
    (void)none;
    struct { void (*give)(void*); u64 n; u8 bytes[]; }* to = malloc(16 + n);
    unsigned char* memory = caller()->w2c_memory.data;
    if (!to) return 0;
    to->give = free;
    to->n = n;
    memcpy(to->bytes, memory + from, n);
    return (u64)(uintptr_t)to;
}

/* The function `number` of those the program lends to a library, and the `instance` it takes
   first. */
const void* vyrn_callback(u64 number, void** instance) {
    const struct program* p = program();
    const char* start = (const char*)p;
    *instance = caller();
    return start + ((const u32*)(start + p->callbacks))[number];
}
#endif
#ifdef VYRN_FULL
int32_t vyrn_gpu_work(const int64_t* table, int32_t words);

u32 vyrn_x64_c_vyrn_gpu_work(const void* none, guest at, u32 words) {
    (void)none;
    static uint32_t busy;
    const int64_t* table = (const int64_t*)(caller()->w2c_memory.data + at);
    vyrn_wait(&busy);
    u32 done = (u32)vyrn_gpu_work(table, (int32_t)words);
    vyrn_wake(&busy);
    return done;
}
#endif
