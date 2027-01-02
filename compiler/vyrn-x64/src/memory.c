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
   each program took 60 ms longer with the larger one. */
#if defined(_WIN32) || defined(__APPLE__)
#define WIDEST (1ull << 40)
#else
#define WIDEST (1ull << 45)
#endif
/* The most a worker of `std/parallel` reserves, and the least it runs with: its memory is
   for one job, and a machine may have hundreds of them. */
#define WORKER (1ull << 36)
#define LEAST (1ull << 32)

/* Reserves `n` bytes that nothing may touch, or gives NULL. */
static unsigned char* reserve(uint64_t n) {
#ifdef _WIN32
    return VirtualAlloc(NULL, n, MEM_RESERVE, PAGE_NOACCESS);
#else
    void* p = mmap(NULL, n, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
    return p == MAP_FAILED ? NULL : p;
#endif
}

static void release(unsigned char* p, uint64_t n) {
#ifdef _WIN32
    (void)n;
    VirtualFree(p, 0, MEM_RELEASE);
#else
    munmap(p, n);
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

/* Makes the memory of `pages` pages, which grows to at most `widest` bytes, or gives 0. Where
   the system refuses that much, half of it will do, and then as much again must stay for the
   workers and for the C library. */
static int make(wasm_rt_memory_t* m, uint64_t pages, uint64_t most, int wide, uint64_t widest,
                uint64_t least) {
    const uint64_t first = wide ? (most > widest / PAGE ? widest : most * PAGE) : ROOM;
    uint64_t bytes = first;
    unsigned char* all = NULL;
    for (; bytes >= pages * PAGE && (bytes >= least || bytes == first); bytes /= 2) {
        all = reserve(bytes + 2 * ROOM);
        if (!all) continue;
        if (bytes == first) break;
        unsigned char* spare = reserve(2 * bytes);
        if (spare) {
            release(spare, 2 * bytes);
            break;
        }
        release(all, bytes + 2 * ROOM);
        all = NULL;
    }
    if (!all) return 0;
    if (!open_up(all + ROOM, pages * PAGE)) {
        release(all, bytes + 2 * ROOM);
        return 0;
    }
    if (most > bytes / PAGE) most = bytes / PAGE;
    m->data = all + ROOM;
    m->data_end = m->data + bytes;
    m->page_size = PAGE;
    m->pages = pages;
    m->max_pages = most;
    m->size = pages * PAGE;
    m->is64 = wide;
    return 1;
}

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
    release(m->data - ROOM, (uint64_t)(m->data_end - m->data) + 2 * ROOM);
}

#ifdef VYRN_WASM2C
/* The program's own memory is the first. Each other one is a worker's, and a trap says that
   there is none for it. */
void wasm_rt_allocate_memory(wasm_rt_memory_t* m, uint64_t pages, uint64_t most, bool wide,
                             uint32_t page) {
    static bool worker;
    (void)page;
    if (worker) {
        if (!make(m, pages, most, wide, WORKER, LEAST)) wasm_rt_trap(WASM_RT_TRAP_OOB);
        return;
    }
    worker = true;
    if (!make(m, pages, most, wide, WIDEST, 0)) fail("out of memory");
}

uint64_t wasm_rt_grow_memory(wasm_rt_memory_t* m, uint64_t more) { return vyrn_x64_grow(m, more); }

void wasm_rt_free_memory(wasm_rt_memory_t* m) { give_back(m); }
#else
/* Puts each piece of `data` in its place: where it goes, its length, its bytes. */
static void fill(wasm_rt_memory_t* m, const unsigned char* data) {
    for (;;) {
        uint64_t at, len;
        memcpy(&at, data, 8);
        if (at == ~0ull) return;
        memcpy(&len, data + 8, 8);
        memcpy(m->data + at, data + 16, len);
        data += 16 + len;
    }
}

void vyrn_x64_start(wasm_rt_memory_t* m, uint64_t pages, uint64_t most, int wide,
                    const unsigned char* data) {
    if (!make(m, pages, most, wide, WIDEST, 0)) fail("out of memory");
    fill(m, data);
}

/* The same for a worker, or 0 if there is no memory for it. */
int vyrn_x64_worker(wasm_rt_memory_t* m, uint64_t pages, uint64_t most, int wide,
                    const unsigned char* data) {
    if (!make(m, pages, most, wide, WORKER, LEAST)) return 0;
    fill(m, data);
    return 1;
}

struct w2c_prog;
void wasm2c_prog_free(struct w2c_prog* p) { give_back((wasm_rt_memory_t*)p); }
#endif
