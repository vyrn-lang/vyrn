/* The memory of a program whose code vyrn-x64 wrote.

   The code tests no address. All the memory a program can ever use is reserved at
   its start, with room before and after it that nothing may touch, so an address
   outside faults and wasm-rt's handler ends the program. The memory never moves. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

#include "wasm-rt.h"

#define PAGE 65536ull
/* What a shadow stack that wraps below 0 may reach, and what an offset past the end. */
#define ROOM (1ull << 32)
/* The most a 64-bit program reserves; a machine with less gives what it can. */
#define WIDEST (1ull << 45)

static void fail(const char* what) {
    fprintf(stderr, "host: %s\n", what);
    exit(1);
}

void vyrn_x64_start(wasm_rt_memory_t* m, uint64_t pages, uint64_t most, int wide,
                    const unsigned char* data) {
    uint64_t bytes = wide ? (most > WIDEST / PAGE ? WIDEST : most * PAGE) : ROOM;
    unsigned char* all = MAP_FAILED;
    for (; bytes >= pages * PAGE; bytes /= 2) {
        all = mmap(NULL, bytes + 2 * ROOM, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE,
                   -1, 0);
        if (all != MAP_FAILED) break;
    }
    if (all == MAP_FAILED || mprotect(all + ROOM, pages * PAGE, PROT_READ | PROT_WRITE))
        fail("out of memory");
    if (most > bytes / PAGE) most = bytes / PAGE;
    m->data = all + ROOM;
    m->data_end = m->data + bytes;
    m->page_size = PAGE;
    m->pages = pages;
    m->max_pages = most;
    m->size = pages * PAGE;
    m->is64 = wide;
    for (;;) {
        uint64_t at, len;
        memcpy(&at, data, 8);
        if (at == ~0ull) return;
        memcpy(&len, data + 8, 8);
        memcpy(m->data + at, data + 16, len);
        data += 16 + len;
    }
}

/* `memory.grow`: the size before in pages, or -1 if there is no room. */
uint64_t vyrn_x64_grow(wasm_rt_memory_t* m, uint64_t more) {
    uint64_t old = m->pages;
    if (!m->is64) more = (uint32_t)more;
    if (more > m->max_pages - old) return ~0ull;
    if (more && mprotect(m->data + m->size, more * PAGE, PROT_READ | PROT_WRITE)) return ~0ull;
    m->pages = old + more;
    m->size = m->pages * PAGE;
    return old;
}

struct w2c_prog;
void wasm2c_prog_free(struct w2c_prog* p) {
    wasm_rt_memory_t* m = (wasm_rt_memory_t*)p;
    munmap(m->data - ROOM, (size_t)(m->data_end - m->data) + 2 * ROOM);
}
