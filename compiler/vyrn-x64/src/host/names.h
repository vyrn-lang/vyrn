/* Where each function of the host is, by its name, for `src/pe.rs`: a Windows linker keeps
   no names in the file it writes. It stands behind `wasi_host.c`, which defines most. */
#ifdef VYRN_LIBS
#define LIBS(X) X(vyrn_x64_c_vyrn_take) X(vyrn_x64_c_vyrn_give) X(vyrn_x64_c_vyrn_fail) X(vyrn_x64_c_vyrn_adopt) X(vyrn_x64_c_vyrn_disown) X(w2c_vyrn__wait_foreign)
#else
#define LIBS(X)
#endif
#ifdef VYRN_FULL
#define FULL(X) X(vyrn_x64_c_vyrn_gpu_work) X(w2c_vyrn__wait_tls)
#else
#define FULL(X)
#endif
#define HOST(X)                                         \
    FULL(X)                                             \
    LIBS(X)                                             \
    X(vyrn_x64_program)                                 \
    X(vyrn_x64_missing)                                 \
    X(vyrn_x64_grow)                                    \
    X(wasm_rt_trap)                                     \
    X(w2c_vyrn__wait_sleep)                             \
    X(w2c_vyrn__wait_cancel)                            \
    X(w2c_vyrn__wait_done)                              \
    X(w2c_vyrn__wait_socket)                            \
    X(w2c_vyrn__wait_process)                           \
    X(w2c_vyrn__par_hostHalt)                           \
    X(w2c_vyrn__par_hostWorkers)                        \
    X(w2c_vyrn__par_hostTurns)                          \
    X(w2c_vyrn__par_hostStart)                          \
    X(w2c_vyrn__par_hostJoin)                           \
    X(w2c_vyrn__par_hostTake)                           \
    X(w2c_vyrn__par_hostBeside)                         \
    X(w2c_vyrn__par_hostLine)                           \
    X(w2c_vyrn__par_hostSend)                           \
    X(w2c_vyrn__par_hostReceive)                        \
    X(w2c_vyrn__par_hostHangUp)                         \
    X(w2c_wasi__snapshot__preview1_args_get)            \
    X(w2c_wasi__snapshot__preview1_args_sizes_get)      \
    X(w2c_wasi__snapshot__preview1_clock_time_get)      \
    X(w2c_wasi__snapshot__preview1_environ_get)         \
    X(w2c_wasi__snapshot__preview1_environ_sizes_get)   \
    X(w2c_wasi__snapshot__preview1_fd_close)            \
    X(w2c_wasi__snapshot__preview1_fd_prestat_get)      \
    X(w2c_wasi__snapshot__preview1_fd_read)             \
    X(w2c_wasi__snapshot__preview1_fd_readdir)          \
    X(w2c_wasi__snapshot__preview1_fd_sync)             \
    X(w2c_wasi__snapshot__preview1_fd_write)            \
    X(w2c_wasi__snapshot__preview1_path_create_directory) \
    X(w2c_wasi__snapshot__preview1_path_filestat_get)   \
    X(w2c_wasi__snapshot__preview1_path_open)           \
    X(w2c_wasi__snapshot__preview1_path_remove_directory) \
    X(w2c_wasi__snapshot__preview1_path_rename)         \
    X(w2c_wasi__snapshot__preview1_path_unlink_file)    \
    X(w2c_wasi__snapshot__preview1_proc_exit)           \
    X(w2c_wasi__snapshot__preview1_random_get)

uint64_t vyrn_x64_grow(wasm_rt_memory_t*, uint64_t);
#define ROW(f) {#f, (const void*)&f},
const struct {
    char mark[16];
    struct {
        const char* name;
        const void* at;
    } rows[64];
} vyrn_x64_host = {"vyrn ready host", {HOST(ROW)}};
