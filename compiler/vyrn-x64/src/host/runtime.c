/* Traps, for the host that is ready before any program is. An access outside the memory
   and a stack that ran out both fault. The handler runs on a stack of its own. */
#define _GNU_SOURCE
#ifdef _WIN32
#include <windows.h>
#else
#include <pthread.h>
#include <signal.h>
#endif
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "wasm-rt.h"

WASM_RT_THREAD_LOCAL wasm_rt_jmp_buf g_wasm_rt_jmp_buf;

void wasm_rt_trap(wasm_rt_trap_t code) {
    WASM_RT_LONGJMP(g_wasm_rt_jmp_buf, code);
}

#ifdef _WIN32
/* The handler runs on the stack that ran out, and `longjmp` walks it, which takes more
   room than may be left. So the thread goes on from the saved registers instead. */
static LONG WINAPI fault(EXCEPTION_POINTERS* at) {
    const _JUMP_BUFFER* to = (const _JUMP_BUFFER*)&g_wasm_rt_jmp_buf;
    CONTEXT* c = at->ContextRecord;
#ifdef _M_ARM64
    DWORD64* result = &c->X0;
#else
    DWORD64* result = &c->Rax;
#endif
    switch (at->ExceptionRecord->ExceptionCode) {
        case EXCEPTION_ACCESS_VIOLATION: *result = WASM_RT_TRAP_OOB; break;
        case EXCEPTION_STACK_OVERFLOW: *result = WASM_RT_TRAP_EXHAUSTION; break;
        default: return EXCEPTION_CONTINUE_SEARCH;
    }
#ifdef _M_ARM64
    memcpy(&c->X19, &to->X19, 10 * sizeof c->X19);
    c->Fp = to->Fp;
    c->Sp = to->Sp;
    c->Pc = to->Lr;
    c->Fpcr = to->Fpcr;
    for (int k = 0; k < 8; k++) c->V[8 + k].D[0] = to->D[k];
#else
    c->Rbx = to->Rbx;
    c->Rsp = to->Rsp;
    c->Rbp = to->Rbp;
    c->Rsi = to->Rsi;
    c->Rdi = to->Rdi;
    c->R12 = to->R12;
    c->R13 = to->R13;
    c->R14 = to->R14;
    c->R15 = to->R15;
    c->Rip = to->Rip;
    c->MxCsr = to->MxCsr;
    memcpy(&c->Xmm6, &to->Xmm6, 10 * sizeof c->Xmm6);
#endif
    return EXCEPTION_CONTINUE_EXECUTION;
}

#ifdef _M_ARM64
_Static_assert(offsetof(_JUMP_BUFFER, X19) == 16 && offsetof(_JUMP_BUFFER, Fp) == 96 &&
                   offsetof(_JUMP_BUFFER, Sp) == 112 && offsetof(_JUMP_BUFFER, D) == 128,
               "the places `vyrn_x64_leave` reads");
__attribute__((naked, noreturn)) void vyrn_x64_leave(const _JUMP_BUFFER* to, int code) {
    __asm__(
        "ldp x19, x20, [x0, #16]\n"
        "ldp x21, x22, [x0, #32]\n"
        "ldp x23, x24, [x0, #48]\n"
        "ldp x25, x26, [x0, #64]\n"
        "ldp x27, x28, [x0, #80]\n"
        "ldp x29, x30, [x0, #96]\n"
        "ldr x2, [x0, #112]\n"
        "ldp d8, d9, [x0, #128]\n"
        "ldp d10, d11, [x0, #144]\n"
        "ldp d12, d13, [x0, #160]\n"
        "ldp d14, d15, [x0, #176]\n"
        "mov sp, x2\n"
        "mov w0, w1\n"
        "ret\n");
}
#endif

/* `wasi_host.c` leaves each thread's stack room for the handler. */
void wasm_rt_init_thread(void) {}

void wasm_rt_init(void) {
    AddVectoredExceptionHandler(1, fault);
}
#else
#ifndef __APPLE__
/* Whether the first thread is set up. */
static int g_ready;
/* The low end of this thread's stack; 0 in the first thread. */
static _Thread_local uintptr_t t_low;
#endif

/* Whether the thread ran out of stack at `at`. */
static int ran_out(const siginfo_t* at) {
#ifdef __APPLE__
    /* The pages below a stack are mapped and closed, as the room around the memory is. */
    const char* top = pthread_get_stackaddr_np(pthread_self());
    const char* end = top - pthread_get_stacksize_np(pthread_self());
    const char* p = at->si_addr;
    return p < top && p >= end - (1 << 20);
#else
    /* The room around the memory is mapped and closed. The page below the first thread's stack
       is not mapped, and the one below another thread's is closed too. */
    if (at->si_code != SEGV_ACCERR) return 1;
    const uintptr_t p = (uintptr_t)at->si_addr;
    return t_low && p >= t_low - (1 << 16) && p < t_low + (1 << 16);
#endif
}

static void fault(int sig, siginfo_t* at, void* unused) {
    (void)sig;
    (void)unused;
    wasm_rt_trap(ran_out(at) ? WASM_RT_TRAP_EXHAUSTION : WASM_RT_TRAP_OOB);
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
#ifndef __APPLE__
    pthread_attr_t a;
    void* low;
    size_t size;
    if (!g_ready || pthread_getattr_np(pthread_self(), &a)) return;
    if (!pthread_attr_getstack(&a, &low, &size)) t_low = (uintptr_t)low;
    pthread_attr_destroy(&a);
#endif
}

void wasm_rt_init(void) {
    wasm_rt_init_thread();
#ifndef __APPLE__
    g_ready = 1;
#endif
    struct sigaction a;
    memset(&a, 0, sizeof a);
    a.sa_flags = SA_SIGINFO | SA_ONSTACK;
    a.sa_sigaction = fault;
    sigemptyset(&a.sa_mask);
    sigaction(SIGSEGV, &a, NULL);
    sigaction(SIGBUS, &a, NULL);
}
#endif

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
