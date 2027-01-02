/* The program as the ready host sees it. `wasi_host.c` calls a program by the names
   `wasm2c` gives, which here go through a table: the host is built before any program is,
   and `src/program.rs` puts the program behind it. */
#include <stddef.h>
#include <string.h>

typedef uint8_t u8;
typedef uint32_t u32;
typedef uint64_t u64;
#ifdef VYRN_WIDE
typedef u64 guest;
#else
typedef u32 guest;
#endif

/* An instance: `GLOBALS` of `func.rs` is where its words start. */
#define WORDS 8
typedef struct w2c_prog {
    wasm_rt_memory_t w2c_memory;
    u64 globals[WORDS];
} w2c_prog;
_Static_assert(offsetof(w2c_prog, w2c_memory.pages) == 24, "PAGES");
_Static_assert(offsetof(w2c_prog, globals) == 56, "GLOBALS");

/* What the host calls, in the order of `program::ENTRIES`. */
enum { START, STOP, WAKE, TRAPPED, MALLOC, TURNS, PAR_ROOM, PAR_RUN, PAR_END, ENTRIES };

/* The head of the program, as `program::head` writes it. Each place is counted from it. */
struct program {
    u64 pages, most;
    u64 stack;             /* what a worker's stack holds */
    u64 words[WORDS];      /* the globals at the start */
    u32 wide;
    u32 stack_pointer;     /* the global that is one */
    u32 nesting;
    u32 data;
    u32 entries[ENTRIES];  /* 0 for one the program does not have */
    u32 callbacks;         /* where the places of the functions stand that a library calls */
    u32 dir;               /* the folder the program is locked into, "" for none */
};

#ifdef _WIN32
#define FILE_START __ImageBase
#elif defined(__APPLE__)
#define FILE_START _mh_execute_header
/* The part of the file the program takes. */
__attribute__((used, section("__VYRN,__program"))) static const char vyrn_x64_room[16384] = {1};
#else
#define FILE_START __ehdr_start
#endif
extern const char FILE_START[];
/* Where the head lies, counted from the start of the file in memory. The writer of the
   program fills it in, so the compiler may not assume its value. */
const volatile u64 vyrn_x64_program = 1;

static const struct program* program(void) {
    return (const struct program*)(FILE_START + vyrn_x64_program);
}

#define CALL(entry, ...) ((__VA_ARGS__)((const char*)program() + program()->entries[entry]))

static inline void w2c_prog_0x5Fstart(w2c_prog* i) {
    CALL(START, void (*)(w2c_prog*))(i);
}
static inline void w2c_prog_0x5F_vyrn_stop(w2c_prog* i, guest why) {
    CALL(STOP, void (*)(w2c_prog*, guest))(i, why);
}
static inline void w2c_prog_0x5F_vyrn_wake(w2c_prog* i, u64 id, u32 status, u64 payload) {
    CALL(WAKE, void (*)(w2c_prog*, u64, u32, u64))(i, id, status, payload);
}
static inline u64 w2c_prog_0x5F_vyrn_trapped(w2c_prog* i) {
    return CALL(TRAPPED, u64 (*)(w2c_prog*))(i);
}
static inline guest w2c_prog_0x5F_vyrn_malloc(w2c_prog* i, u64 bytes) {
    return CALL(MALLOC, guest (*)(w2c_prog*, u64))(i, bytes);
}
static inline void w2c_prog_0x5F_vyrn_turns(w2c_prog* i, guest block, u64 from, u64 to) {
    CALL(TURNS, void (*)(w2c_prog*, guest, u64, u64))(i, block, from, to);
}
static inline guest w2c_prog_parRoom(w2c_prog* i, guest bytes) {
    return CALL(PAR_ROOM, guest (*)(w2c_prog*, guest))(i, bytes);
}
static inline guest w2c_prog_parRun(w2c_prog* i, guest at, guest by) {
    return CALL(PAR_RUN, guest (*)(w2c_prog*, guest, guest))(i, at, by);
}
static inline guest w2c_prog_parEnd(w2c_prog* i) {
    return CALL(PAR_END, guest (*)(w2c_prog*))(i);
}
static inline guest* w2c_prog_0x5F_stack_pointer(w2c_prog* i) {
    return (guest*)&i->globals[program()->stack_pointer];
}
static inline guest* w2c_prog_0x5F_vyrn_nesting(w2c_prog* i) {
    return (guest*)&i->globals[program()->nesting];
}

void vyrn_x64_start(wasm_rt_memory_t*, u64, u64, int, const unsigned char*);
int vyrn_x64_worker(wasm_rt_memory_t*, u64, u64, int, const unsigned char*);
void wasm2c_prog_free(w2c_prog*);

static void instantiate(w2c_prog* i) {
    const struct program* p = program();
    memcpy(i->globals, p->words, sizeof i->globals);
    vyrn_x64_start(&i->w2c_memory, p->pages, p->most, (int)p->wide,
                   (const unsigned char*)p + p->data);
}

/* The instance of a worker, or 0 if there is no memory for it. */
static int instantiate_worker(w2c_prog* i) {
    const struct program* p = program();
    memcpy(i->globals, p->words, sizeof i->globals);
    return vyrn_x64_worker(&i->w2c_memory, p->pages, p->most, (int)p->wide,
                           (const unsigned char*)p + p->data);
}

/* What `toolchain::wasi_host_c` defines for a program that uses all of it. */
#define VYRN_INSTANTIATE(inst) instantiate(inst)
#define VYRN_INSTANTIATE_WORKER(inst) instantiate_worker(inst)
#define VYRN_WAKE 1
#define VYRN_STOPS 1
static void stop(const char* why);
#ifdef VYRN_FULL
#define VYRN_LIBS 1
#define VYRN_OPS(OP) OP(socket) OP(process) OP(tls) OP(foreign)
#elif defined(VYRN_LIBS)
#define VYRN_OPS(OP) OP(socket) OP(process) OP(foreign)
#else
#define VYRN_OPS(OP) OP(socket) OP(process)
#endif
#ifdef VYRN_LIBS
#define VYRN_FOREIGN 1
#endif
#define VYRN_SOCKET 1
#define VYRN_PAR 1
#define VYRN_TURNS 1
#define VYRN_STACK program()->stack
#define VYRN_DIR ((const char*)program() + program()->dir)
