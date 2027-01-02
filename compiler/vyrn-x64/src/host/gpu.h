/* The C function of `std/gpu` as a program calls it, in the host that holds the library. It
   stands behind `wasi_host.c`, as `toolchain::foreign_call` writes it for a program. */
#ifdef VYRN_FULL
int32_t vyrn_gpu_work(const int64_t* table, int32_t words);

u32 vyrn_x64_c_vyrn_gpu_work(const void* none, guest at, u32 words) {
    (void)none;
    const int64_t* table = (const int64_t*)(enter_c(0) + at);
    u32 done = (u32)vyrn_gpu_work(table, (int32_t)words);
    leave_c(0);
    return done;
}
#endif
