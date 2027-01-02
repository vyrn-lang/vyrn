/* The memory of a program whose code vyrn-x64 wrote, and with VYRN_WASM2C of one that clang
   compiled.

   The code of vyrn-x64 tests no address. All the memory a program can ever use is reserved at
   its start, with room before and after it that nothing may touch, so an address
   outside faults and wasm-rt's handler ends the program. The memory never moves: a library
   may hold an address of it while it calls a function of the program, which may grow it. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#else
#include <sys/mman.h>
#endif

#include "wasm-rt.h"

#define PAGE 65536ull
/* What a shadow stack that wraps below 0 may reach, and what an offset past the end. */
#define ROOM (1ull << 32)
/* The most a 64-bit program reserves; a machine with less gives what it can. Windows
   gives out no more memory than it can back, so there a smaller room is enough. On a Mac
   each program took 60 ms longer with the larger one. In clang's each thread that runs jobs
   has a memory of its own. */
#if defined(_WIN32) || defined(__APPLE__) || defined(VYRN_WASM2C)
#define WIDEST (1ull << 40)
#else
#define WIDEST (1ull << 45)
#endif

/* Reserves `n` bytes that nothing may touch, or gives NULL. */
static unsigned char* reserve(uint64_t n) {
#ifdef _WIN32
    return VirtualAlloc(NULL, n, MEM_RESERVE, PAGE_NOACCESS);
#else
    void* p = mmap(NULL, n, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
    return p == MAP_FAILED ? NULL : p;
#endif
}

/* Opens `n` reserved bytes at `p`, and gives whether it could. */
static int open_up(unsigned char* p, uint64_t n) {
#ifdef _WIN32
    return !n || VirtualAlloc(p, n, MEM_COMMIT, PAGE_READWRITE);
#else
    return !n || !mprotect(p, n, PROT_READ | PROT_WRITE);
#endif
}

static void fail(const char* what) {
    fprintf(stderr, "host: %s\n", what);
    exit(1);
}

/* Makes the memory of `pages` pages, which may grow to `most`. */
static void make(wasm_rt_memory_t* m, uint64_t pages, uint64_t most, int wide) {
    uint64_t bytes = wide ? (most > WIDEST / PAGE ? WIDEST : most * PAGE) : ROOM;
    unsigned char* all = NULL;
    for (; bytes >= pages * PAGE; bytes /= 2) {
        all = reserve(bytes + 2 * ROOM);
        if (all) break;
    }
    if (!all || !open_up(all + ROOM, pages * PAGE))
        fail("out of memory");
    if (most > bytes / PAGE) most = bytes / PAGE;
    m->data = all + ROOM;
    m->data_end = m->data + bytes;
    m->page_size = PAGE;
    m->pages = pages;
    m->max_pages = most;
    m->size = pages * PAGE;
    m->is64 = wide;
}

#ifndef VYRN_WASM2C
void vyrn_x64_start(wasm_rt_memory_t* m, uint64_t pages, uint64_t most, int wide,
                    const unsigned char* data) {
    make(m, pages, most, wide);
    for (;;) {
        uint64_t at, len;
        memcpy(&at, data, 8);
        if (at == ~0ull) return;
        memcpy(&len, data + 8, 8);
        memcpy(m->data + at, data + 16, len);
        data += 16 + len;
    }
}
#endif

/* `memory.grow`: the size before in pages, or -1 if there is no room. */
uint64_t vyrn_x64_grow(wasm_rt_memory_t* m, uint64_t more) {
    uint64_t old = m->pages;
    if (!m->is64) more = (uint32_t)more;
    if (more > m->max_pages - old) return ~0ull;
    if (!open_up(m->data + m->size, more * PAGE)) return ~0ull;
    m->pages = old + more;
    m->size = m->pages * PAGE;
    return old;
}

static void give_back(wasm_rt_memory_t* m) {
#ifdef _WIN32
    VirtualFree(m->data - ROOM, 0, MEM_RELEASE);
#else
    munmap(m->data - ROOM, (size_t)(m->data_end - m->data) + 2 * ROOM);
#endif
}

#ifdef VYRN_WASM2C
void wasm_rt_allocate_memory(wasm_rt_memory_t* m, uint64_t pages, uint64_t most, bool wide,
                             uint32_t page) {
    (void)page;
    make(m, pages, most, wide);
}

uint64_t wasm_rt_grow_memory(wasm_rt_memory_t* m, uint64_t more) { return vyrn_x64_grow(m, more); }

void wasm_rt_free_memory(wasm_rt_memory_t* m) { give_back(m); }
#else
struct w2c_prog;
void wasm2c_prog_free(struct w2c_prog* p) { give_back((wasm_rt_memory_t*)p); }
#endif
