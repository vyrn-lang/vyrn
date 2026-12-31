/* Traps, for the host that is ready before any program is. An access outside the memory
   and a stack that ran out both fault. The handler runs on a stack of its own. */
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "wasm-rt.h"

WASM_RT_THREAD_LOCAL wasm_rt_jmp_buf g_wasm_rt_jmp_buf;

void wasm_rt_trap(wasm_rt_trap_t code) {
    WASM_RT_LONGJMP(g_wasm_rt_jmp_buf, code);
}

/* The room around the memory is mapped and closed. The page below a stack is not mapped. */
static void fault(int sig, siginfo_t* at, void* unused) {
    (void)sig;
    (void)unused;
    wasm_rt_trap(at->si_code == SEGV_ACCERR ? WASM_RT_TRAP_OOB : WASM_RT_TRAP_EXHAUSTION);
}

void wasm_rt_init_thread(void) {
    stack_t s;
    memset(&s, 0, sizeof s);
    s.ss_size = SIGSTKSZ;
    s.ss_sp = malloc(s.ss_size);
    if (!s.ss_sp || sigaltstack(&s, NULL)) {
        fputs("host: no stack for a trap\n", stderr);
        exit(1);
    }
}

void wasm_rt_init(void) {
    wasm_rt_init_thread();
    struct sigaction a;
    memset(&a, 0, sizeof a);
    a.sa_flags = SA_SIGINFO | SA_ONSTACK;
    a.sa_sigaction = fault;
    sigemptyset(&a.sa_mask);
    sigaction(SIGSEGV, &a, NULL);
    sigaction(SIGBUS, &a, NULL);
}

/* The words of wabt's runtime, which every route prints. */
const char* wasm_rt_strerror(wasm_rt_trap_t trap) {
    switch (trap) {
        case WASM_RT_TRAP_NONE: return "No error";
        case WASM_RT_TRAP_OOB: return "Out-of-bounds access in linear memory or a table";
        case WASM_RT_TRAP_EXHAUSTION: return "Call stack exhausted";
        case WASM_RT_TRAP_INT_OVERFLOW: return "Integer overflow on divide or truncation";
        case WASM_RT_TRAP_DIV_BY_ZERO: return "Integer divide by zero";
        case WASM_RT_TRAP_INVALID_CONVERSION: return "Conversion from NaN to integer";
        case WASM_RT_TRAP_UNREACHABLE: return "Unreachable instruction executed";
    }
    return "invalid trap code";
}
