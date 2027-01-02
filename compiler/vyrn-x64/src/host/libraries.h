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
    unsigned char* memory = enter_c();
    leave_c();
    if (n) memcpy(memory + to, (const void*)(uintptr_t)at, n);
    if (release) ((void (*)(void*, u64, u64))(uintptr_t)release)((void*)(uintptr_t)at, count, number);
}
#endif
#ifdef VYRN_FULL
int32_t vyrn_gpu_work(const int64_t* table, int32_t words);

u32 vyrn_x64_c_vyrn_gpu_work(const void* none, guest at, u32 words) {
    (void)none;
    const int64_t* table = (const int64_t*)(enter_c() + at);
    u32 done = (u32)vyrn_gpu_work(table, (int32_t)words);
    leave_c();
    return done;
}
#endif
