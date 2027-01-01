/* What `wasi_host.c` takes from wabt's wasm-rt, for the host that is ready before any
   program is: the same names, without wabt. `runtime.c` has the functions. */
#ifndef VYRN_X64_WASM_RT_H
#define VYRN_X64_WASM_RT_H
#include <setjmp.h>
#include <stdbool.h>
#include <stdint.h>

#define WASM_RT_THREAD_LOCAL _Thread_local

typedef enum {
    WASM_RT_TRAP_NONE,
    WASM_RT_TRAP_OOB,
    WASM_RT_TRAP_INT_OVERFLOW,
    WASM_RT_TRAP_DIV_BY_ZERO,
    WASM_RT_TRAP_INVALID_CONVERSION,
    WASM_RT_TRAP_UNREACHABLE,
    WASM_RT_TRAP_EXHAUSTION = 10,
} wasm_rt_trap_t;

/* The code reads `data` and `pages` by their places, which wabt's own type has too. */
typedef struct {
    uint8_t* data;
    uint8_t* data_end;
    uint32_t page_size;
    uint64_t pages;
    uint64_t max_pages;
    uint64_t size;
    bool is64;
} wasm_rt_memory_t;

#ifdef _WIN32
typedef jmp_buf wasm_rt_jmp_buf;
#define WASM_RT_SETJMP(buf) setjmp(buf)
#ifdef _M_ARM64
/* `longjmp` walks the stack there, through functions of the program, which Windows knows
   nothing of. This one only fills the registers again. */
__declspec(noreturn) void vyrn_x64_leave(const _JUMP_BUFFER*, int);
#define WASM_RT_LONGJMP(buf, code) vyrn_x64_leave((const _JUMP_BUFFER*)&(buf), code)
#else
#define WASM_RT_LONGJMP(buf, code) longjmp(buf, code)
#endif
#else
/* The signals a trap's handler blocked are open again after the jump. */
typedef sigjmp_buf wasm_rt_jmp_buf;
#define WASM_RT_SETJMP(buf) sigsetjmp(buf, 1)
#define WASM_RT_LONGJMP(buf, code) siglongjmp(buf, code)
#endif
/* Where a trap of this thread goes. */
extern WASM_RT_THREAD_LOCAL wasm_rt_jmp_buf g_wasm_rt_jmp_buf;
#define WASM_RT_SAVE_STACK_DEPTH() (void)0

void wasm_rt_init(void);
void wasm_rt_init_thread(void);
_Noreturn void wasm_rt_trap(wasm_rt_trap_t code);
const char* wasm_rt_strerror(wasm_rt_trap_t trap);
#endif
