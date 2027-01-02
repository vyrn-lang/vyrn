/* The WASI host of the wasm2c route. `vyrn build --route wasm2c` translates
   the program's wasm to C with wasm2c and links it with this file, wasm-rt and
   a C compiler. The host is the `wasi_snapshot_preview1` imports
   `vyrn_codegen::WASI_IMPORTS` lists and nothing else; a test in
   `toolchain.rs` compares the two.

   Each import does what `vyrn-cli/src/wasmrun.rs` does, byte for byte, because
   `tests/route.rs` compares this binary's stdout, stderr and exit code with the
   wasm engine's on every corpus program. Where a choice has a reason it is
   written beside the code. `toolchain::wasi_host_c` puts the header wasm2c
   wrote at its marker line. The module name is `prog`, fixed by the driver. */
#ifdef _WIN32
#define _CRT_SECURE_NO_WARNINGS
#define _CRT_NONSTDC_NO_DEPRECATE
#endif
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#ifdef _WIN32
#include <windows.h>
#include <bcrypt.h>
#include <direct.h>
#include <io.h>
#include <malloc.h>
#define vh_read _read
#define vh_write _write
#define vh_close _close
#define vh_lstat vh_stat
typedef struct _stat64 vh_stat_t;
#define VH_BINARY _O_BINARY
#else
#include <dirent.h>
#ifdef __APPLE__
#include <sys/random.h>
#endif
#include <unistd.h>
#define vh_open open
#define vh_read read
#define vh_write write
#define vh_close close
#define vh_mkdir(p) mkdir(p, 0777)
#define vh_rmdir rmdir
#define vh_unlink unlink
#define vh_stat stat
#define vh_lstat lstat
typedef struct stat vh_stat_t;
#define VH_BINARY 0
#endif
#include "wasm-rt.h"
#include "wasm-rt-impl.h"
/* @VYRN_W2C_HEADER@ */
/* `guest`, which `toolchain::wasi_host_c` declares there, is an address of the module: a u32,
   or a u64 where its memory has 64-bit addresses. What WASI calls a `size_t` is one too. */

/* WASI preview1 errno values and flag bits, by name, from the witx. */
#define E_SUCCESS 0
#define E_ACCES 2
#define E_BADF 8
#define E_EXIST 20
#define E_IO 29
#define E_ISDIR 31
#define E_NOENT 44
#define E_NOTDIR 54
#define E_XDEV 75
#define E_NOTCAPABLE 76
#define OFLAGS_CREAT 1
#define OFLAGS_DIRECTORY 2
#define OFLAGS_EXCL 4
#define OFLAGS_TRUNC 8
#define RIGHT_FD_READ (1ull << 1)
#define RIGHT_FD_WRITE (1ull << 6)
#define FDFLAGS_APPEND 1
#define LOOKUP_SYMLINK_FOLLOW 1
/* The preopened directory: the working directory, as fd 3, named `.`. */
#define PREOPEN_FD 3
#define FILETYPE_UNKNOWN 0
#define FILETYPE_DIRECTORY 3
#define FILETYPE_REGULAR_FILE 4
#define FILETYPE_SYMBOLIC_LINK 7

struct w2c_wasi__snapshot__preview1 {
    int unused;
};

static struct w2c_wasi__snapshot__preview1 g_wasi__snapshot__preview1;

/* The host's waits, `vyrn_wait`. */
struct w2c_vyrn__wait {
    int unused;
};
static struct w2c_vyrn__wait g_vyrn__wait;

/* The worker instances of `std/parallel`, `vyrn_par`. */
struct w2c_vyrn__par {
    int unused;
};
static struct w2c_vyrn__par g_vyrn__par;

/* The GPU of `std/gpu`, `vyrn_gpu`. */
struct w2c_vyrn__gpu {
    int unused;
};
static struct w2c_vyrn__gpu g_vyrn__gpu;

/* The extern `vyrn` namespace. Only a browser page implements it, so a binary
   answers every name in it with the one refusal the interpreter and the
   embedded engine give - `extern \`name\` is not available on this target` on
   fd 2, exit 1 - and a program that never calls one never reaches a stub. The
   driver writes this block from the header wasm2c just produced, so the
   signatures cannot disagree with the module's imports. It defines
   `VYRN_INSTANTIATE`, whose arguments are the namespaces the module imports,
   `VYRN_WAKE` when the module waits, `VYRN_OPS` when it starts operations of
   the host, each an `OP(name)`, `VYRN_SOCKET` when it opens sockets, and `VYRN_PAR` when it
   starts jobs on workers. */
/*@VYRN_EXTERN_STUBS@*/

/* One open descriptor above the preopen: a file, or a directory listing read
   once at the open for `fd_readdir`. The number of a closed one is handed out again. */
struct dent {
    char* name;
    uint8_t kind;
};
struct desc {
    int kind; /* 0 closed, 1 file, 2 directory */
    int fd;
    struct dent* ents;
    uint32_t nents;
};
static struct desc* g_desc;
static uint32_t g_ndesc;
static w2c_prog g_inst;
/* The module's libraries, `vyrn_foreign`: a call per function it imports, on the memory of the
   instance that calls, `caller`. */
#ifdef VYRN_FOREIGN
static w2c_prog* caller(void);
/* How many calls of this thread run that lent a function of the program to a library. A trap then
   jumps over the library's own functions, which may not go on after it, so it ends the whole
   program. */
static WASM_RT_THREAD_LOCAL uint32_t t_lent;
uint32_t* vyrn_lent(void) { return &t_lent; }
#define LENT t_lent
/* Whether a thread of `beside` was started, which may call a library too. */
uint32_t vyrn_beside;
#else
#define LENT 0
#endif
/*@VYRN_FOREIGN_CALLS@*/
static char** g_argv;
static uint64_t g_started;
/* Whether this thread is a worker. Its instance prints nothing and ends no
   process: a job that traps is run again by the program, which says so. */
static WASM_RT_THREAD_LOCAL int t_worker;
#ifdef VYRN_PAR
/* A worker's own instance. */
static WASM_RT_THREAD_LOCAL w2c_prog t_inst;
/* The end of its line that a thread of `hostBeside` holds, or 0. */
static WASM_RT_THREAD_LOCAL uint32_t t_line;
#endif

/* The instance this thread runs, whose memory the addresses of its calls lie in. */
static w2c_prog* mine(void) {
#ifdef VYRN_PAR
    if (t_line) return &t_inst;
#endif
    return &g_inst;
}

/* What a turn this thread runs in the program's memory says as it traps, and
   how much of it; NULL outside such a turn. */
struct said {
    char* text;
    size_t len;
    uint32_t code;
    int trap;
};
static WASM_RT_THREAD_LOCAL struct said* t_said;

static uint64_t mono_ns(void) {
#ifdef _WIN32
    LARGE_INTEGER f, c;
    QueryPerformanceFrequency(&f);
    QueryPerformanceCounter(&c);
    return (uint64_t)((double)c.QuadPart * 1e9 / (double)f.QuadPart);
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
#endif
}

/* Each pending timer's deadline, in milliseconds since the start, and its id,
   on the logical clock of `vyrn-cli/src/wasmrun.rs`'s `Waits`: `g_now` is the
   deadline of the wake the module runs in, 0 before the first, so the time the
   module computes never moves a later deadline. The timers are a heap: the one at
   `k` is due no later than those at `2 * k + 1` and `2 * k + 2`. */
struct timer {
    uint64_t at;
    int64_t id;
};
static struct timer* g_due;
static uint32_t g_ndue, g_room_due;
static int64_t g_next_wait = 1;
static uint64_t g_now;

/* The real time since the start, which a timer waits out. */
static uint64_t real_ms(void) {
    return (mono_ns() - g_started) / 1000000ull;
}

static int sooner(struct timer a, struct timer b) {
    return a.at < b.at || (a.at == b.at && a.id < b.id);
}

/* Puts `t` into the free place `k`, or where it belongs above or below it. */
static void settle(uint32_t k, struct timer t) {
    for (uint32_t up; k && sooner(t, g_due[up = (k - 1) / 2]); k = up) g_due[k] = g_due[up];
    for (uint32_t down; (down = 2 * k + 1) < g_ndue; k = down) {
        if (down + 1 < g_ndue && sooner(g_due[down + 1], g_due[down])) down++;
        if (!sooner(g_due[down], t)) break;
        g_due[k] = g_due[down];
    }
    g_due[k] = t;
}

/* Takes the timer at `k` out. */
static struct timer timer_out(uint32_t k) {
    struct timer t = g_due[k];
    if (k < --g_ndue) settle(k, g_due[g_ndue]);
    return t;
}

/* A timer due `ms` after `g_now`; a negative `ms` is due now. */
u64 w2c_vyrn__wait_sleep(struct w2c_vyrn__wait* w, u64 ms) {
    (void)w;
    if (g_ndue == g_room_due) {
        g_room_due = g_room_due * 2 + 16;
        g_due = realloc(g_due, g_room_due * sizeof *g_due);
        if (!g_due) {
            fputs("host: out of memory\n", stderr);
            exit(1);
        }
    }
    const struct timer t = {g_now + ((int64_t)ms > 0 ? ms : 0), g_next_wait++};
    settle(g_ndue++, t);
    return (u64)t.id;
}

#ifdef VYRN_OPS
/* `wasi_ops.c`, linked beside this host when the module starts an operation. */
struct op;
void vyrn_op_start(int64_t id, const uint8_t* bytes, size_t len, int (*now)(struct op*), void (*run)(struct op*));
int vyrn_op_cancel(int64_t id);
int vyrn_op_wait(int64_t ms, int64_t* id, uint8_t** reply, size_t* len);
void vyrn_say(void);
static uint32_t g_ops;
static void* mem_at(guest off, uint64_t len);

/* An operation: the packed fields at `at` are copied and started. */
static u64 start_op(guest at, u64 len, int (*now)(struct op*), void (*run)(struct op*)) {
    const uint8_t* p = mem_at(at, len);
    if (!p) {
        fputs("host: a request outside memory\n", stderr);
        exit(1);
    }
    int64_t id = g_next_wait++;
    g_ops++;
    vyrn_op_start(id, p, (size_t)len, now, run);
    return (u64)id;
}

/* The import `vyrn_wait.x` of each operation `x`, whose own object defines
   `vyrn_x_now`, what it can do at once, and `vyrn_x_run`, the rest. */
#define OP(x)                                                             \
    int vyrn_##x##_now(struct op*);                                       \
    void vyrn_##x##_run(struct op*);                                      \
    u64 w2c_vyrn__wait_##x(struct w2c_vyrn__wait* w, guest at, u64 len) { \
        (void)w;                                                          \
        return start_op(at, len, vyrn_##x##_now, vyrn_##x##_run);         \
    }
VYRN_OPS(OP)
#undef OP
#endif

#ifdef VYRN_SOCKET
int vyrn_serving(void); /* wasi_socket.c */

/* Whether a wake runs that a trap or an exit gives up instead of the process
   (`guarded_wake`), and the exit's code. */
static int g_guarded;
static int g_exit;
/* What `proc_exit` jumps out with: no `wasm_rt_trap_t`. */
#define EXITED 1000
#endif

/* No wait waits for operation `id`, so its timer never fires and its request
   is aborted. */
void w2c_vyrn__wait_cancel(struct w2c_vyrn__wait* w, u64 id) {
    (void)w;
#ifdef VYRN_OPS
    if (vyrn_op_cancel((int64_t)id)) {
        g_ops--;
        return;
    }
#endif
    for (uint32_t i = 0; i < g_ndue; i++) {
        if (g_due[i].id == (int64_t)id) {
            timer_out(i);
            return;
        }
    }
}

/* A binary runs only `_start` and starts no task through an export, so no
   task of this host's can end: a call is a defect of the module. */
void w2c_vyrn__wait_done(struct w2c_vyrn__wait* w, u64 task, u32 status, u64 result) {
    (void)w;
    (void)status;
    (void)result;
    fprintf(stderr, "host: task %lld, which this host never started, ended\n", (long long)task);
    exit(1);
}

/* The earliest pending timer, ties by id, once its deadline has come in real
   time, or 0 when none is pending. `g_now` moves to its deadline. */
static int64_t fire(void) {
    if (!g_ndue) return 0;
    const struct timer t = timer_out(0);
    for (uint64_t now = real_ms(); t.at > now; now = real_ms()) {
        uint64_t left = t.at - now;
#ifdef _WIN32
        Sleep(left > 1u << 30 ? 1u << 30 : (DWORD)left);
#else
        struct timespec ts = {(time_t)(left / 1000), (long)(left % 1000) * 1000000L};
        nanosleep(&ts, NULL);
#endif
    }
    g_now = t.at;
    return t.id;
}

/* A guest pointer checked against the memory's size, or NULL when it is out of
   bounds; every import answers EBADF to NULL, the way the wasm engine's host
   answers a slice it cannot take. */
static void* mem_at(guest off, uint64_t len) {
    wasm_rt_memory_t* m = &mine()->w2c_memory;
    if (off > m->size || len > m->size - off) return NULL;
    return m->data + off;
}

static int wr32(guest at, uint32_t v) {
    void* p = mem_at(at, 4);
    if (!p) return 0;
    memcpy(p, &v, 4);
    return 1;
}

/* Writes the address or the size `v`. */
static int wr(guest at, uint64_t v) {
    const guest word = (guest)v;
    void* p = mem_at(at, sizeof word);
    if (!p) return 0;
    memcpy(p, &word, sizeof word);
    return 1;
}

/* A buffer of a transfer. */
struct iov {
    guest at, len;
};

static int wasi_errno(int e) {
    switch (e) {
        case ENOENT: return E_NOENT;
        case EACCES: case EPERM: return E_ACCES;
        case EXDEV: return E_XDEV;
        case EEXIST: return E_EXIST;
        case EISDIR: return E_ISDIR;
        case ENOTDIR: return E_NOTDIR;
        default: return E_IO;
    }
}

static struct desc* desc_of(uint32_t fd) {
    if (fd < PREOPEN_FD + 1 || fd - (PREOPEN_FD + 1) >= g_ndesc) return NULL;
    struct desc* d = &g_desc[fd - (PREOPEN_FD + 1)];
    return d->kind ? d : NULL;
}

static uint32_t desc_new(void) {
    for (uint32_t i = 0; i < g_ndesc; i++)
        if (!g_desc[i].kind) return PREOPEN_FD + 1 + i;
    g_desc = realloc(g_desc, (g_ndesc + 1) * sizeof *g_desc);
    if (!g_desc) {
        fputs("host: out of memory\n", stderr);
        exit(1);
    }
    memset(&g_desc[g_ndesc], 0, sizeof *g_desc);
    return PREOPEN_FD + 1 + g_ndesc++;
}

/* The path bytes at `at`, NUL-terminated in a fresh buffer, or NULL when they
   are out of bounds or hold a NUL, which would cut the path short. */
static char* path_at(guest at, uint32_t len) {
    const char* raw = mem_at(at, len);
    if (!raw || memchr(raw, 0, len)) return NULL;
    char* s = malloc(len + 1);
    if (!s) return NULL;
    memcpy(s, raw, len);
    s[len] = 0;
    return s;
}

#ifdef _WIN32
/* `s` as UTF-8, which every string of the module is. */
static char* utf8(const WCHAR* s) {
    int n = WideCharToMultiByte(CP_UTF8, 0, s, -1, NULL, 0, NULL, NULL);
    char* out = malloc((size_t)n);
    if (!out) {
        fputs("host: out of memory\n", stderr);
        exit(1);
    }
    WideCharToMultiByte(CP_UTF8, 0, s, -1, out, n, NULL, NULL);
    return out;
}

/* `s`, which is UTF-8, for the calls that take any letter: those that take bytes read
   them in the machine's code page. */
static WCHAR* wide(const char* s) {
    int n = MultiByteToWideChar(CP_UTF8, 0, s, -1, NULL, 0);
    WCHAR* out = malloc((size_t)n * sizeof *out);
    if (!out) {
        fputs("host: out of memory\n", stderr);
        exit(1);
    }
    MultiByteToWideChar(CP_UTF8, 0, s, -1, out, n);
    return out;
}

/* Returns what `call` answers about the path `p`, which it has as `w`. */
#define ON_PATH(p, call)   \
    WCHAR* w = wide(p);    \
    int answer = (call);   \
    int why = errno;       \
    free(w);               \
    errno = why;           \
    return answer

static int vh_open(const char* p, int flags, int mode) { ON_PATH(p, _wopen(w, flags, mode)); }
static int vh_mkdir(const char* p) { ON_PATH(p, _wmkdir(w)); }
static int vh_rmdir(const char* p) { ON_PATH(p, _wrmdir(w)); }
static int vh_unlink(const char* p) { ON_PATH(p, _wunlink(w)); }
static int vh_stat(const char* p, vh_stat_t* st) { ON_PATH(p, _wstat64(w, st)); }
#endif

static int is_dir(const char* path) {
    vh_stat_t st;
    return vh_stat(path, &st) == 0 && (st.st_mode & S_IFMT) == S_IFDIR;
}

/* The folder the program is locked into, from `--dir` of its build, as the program head
   names it, or an empty text for none. */
#ifndef VYRN_DIR
extern const char vyrn_dir[];
#define VYRN_DIR vyrn_dir
#endif

/* That folder with every link resolved, or NULL. `main` sets it before the program starts. */
static char* g_lock;

int vyrn_locked(void) { return g_lock != NULL; }

static int is_sep(char c) {
#ifdef _WIN32
    if (c == '\\') return 1;
#endif
    return c == '/';
}

/* What is at `path`, with every link and `..` resolved, in a fresh buffer; NULL with
   `errno` if nothing is. */
static char* resolved(const char* path) {
#ifdef _WIN32
    WCHAR* w = wide(path);
    HANDLE h = CreateFileW(w, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                           OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    DWORD e = GetLastError();
    free(w);
    if (h == INVALID_HANDLE_VALUE) {
        errno = e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND ? ENOENT : EACCES;
        return NULL;
    }
    DWORD n = GetFinalPathNameByHandleW(h, NULL, 0, 0);
    WCHAR* out = n ? malloc(n * sizeof *out) : NULL;
    if (out) n = GetFinalPathNameByHandleW(h, out, n, 0);
    CloseHandle(h);
    char* real = out && n ? utf8(out) : NULL;
    free(out);
    errno = EACCES;
    return real;
#else
    return realpath(path, NULL);
#endif
}

/* Whether a link is at `path`, to something or to nothing. */
static int is_link(const char* path) {
#ifdef _WIN32
    WCHAR* w = wide(path);
    DWORD a = GetFileAttributesW(w);
    free(w);
    return a != INVALID_FILE_ATTRIBUTES && (a & FILE_ATTRIBUTE_REPARSE_POINT);
#else
    struct stat st;
    return lstat(path, &st) == 0 && S_ISLNK(st.st_mode);
#endif
}

/* The length of `p` up to its last part, whose own length is in `part`, with no separator at
   the end but the one that names a root. */
static size_t before_last(const char* p, size_t n, size_t* part) {
    while (n && is_sep(p[n - 1])) n--;
    size_t at = n;
    while (at && !is_sep(p[at - 1])) at--;
    *part = n - at;
    size_t up = at;
    while (up && is_sep(p[up - 1])) up--;
#ifdef _WIN32
    if (up == 2 && p[1] == ':') return at > up ? up + 1 : up;
#endif
    return up ? up : at ? 1 : 0;
}

/* `n` bytes of `a`, a separator and `m` bytes of `b`, in a fresh buffer. */
static char* joined(const char* a, size_t n, const char* b, size_t m) {
    char* out = malloc(n + m + 2);
    if (!out) {
        fputs("host: out of memory\n", stderr);
        exit(1);
    }
    memcpy(out, a, n);
#ifdef _WIN32
    /* The resolved path starts with a mark after which `/` is a letter. */
    if (n && !is_sep(out[n - 1])) out[n++] = '\\';
#else
    if (n && !is_sep(out[n - 1])) out[n++] = '/';
#endif
    memcpy(out + n, b, m);
    out[n + m] = 0;
    return out;
}

/* The first `n` bytes of `path` with every link and `..` resolved, in a fresh buffer; NULL
   with the refusal in `rc`. What does not exist stands after the part that does, as it was
   written. A link to nothing is refused: a call that creates a file would create the one it
   names. The twin is `real` in `wasi.rs`. */
static char* real_path(const char* path, size_t n, uint32_t* rc) {
    size_t part, up = before_last(path, n, &part);
    while (n > 1 && is_sep(path[n - 1]) && part) n--;
    char* here = joined("", 0, n ? path : ".", n ? n : 1);
    char* real = resolved(here);
    int e = real ? 0 : errno;
    int link = e && is_link(here);
    free(here);
    if (real) return real;
    *rc = wasi_errno(e);
    if (e != ENOENT && e != ENOTDIR) return NULL;
    if (link || !part) {
        *rc = E_NOTCAPABLE;
        return NULL;
    }
    size_t end = n;
    while (end && is_sep(path[end - 1])) end--;
    const char* last = path + end - part;
    char* dir = real_path(path, up, rc);
    if (!dir || (part == 1 && *last == '.')) return dir;
    /* No system goes back out of a directory that is not there, but Windows takes the two
       parts out of the path. */
    if (part == 2 && last[0] == '.' && last[1] == '.') {
        free(dir);
        *rc = E_NOENT;
        return NULL;
    }
    char* out = joined(dir, strlen(dir), last, part);
    free(dir);
    return out;
}

/* The path a call uses for `name`, which it frees: `name` itself, or in a locked program one
   with no link in it, so the call stays in the folder. `follow` says whether the call would
   follow a link at the end. NULL with the refusal in `rc` if it leaves the folder. The twin
   is `Reach::path` in `wasi.rs`. */
static char* reach(char* name, int follow, uint32_t* rc) {
    if (!g_lock || !*name) return name;
    size_t n = strlen(name), part, up = before_last(name, n, &part), end = n;
    while (end && is_sep(name[end - 1])) end--;
    const char* last = name + end - part;
    int dots = (part == 1 && *last == '.') || (part == 2 && last[0] == '.' && last[1] == '.');
    int whole = follow || !part || dots;
    char* at = real_path(name, whole ? n : up, rc);
    size_t k = strlen(g_lock);
    if (at && (strncmp(at, g_lock, k) || (at[k] && !is_sep(at[k]) && !is_sep(g_lock[k - 1])))) {
        free(at);
        at = NULL;
        *rc = E_NOTCAPABLE;
    }
    if (at && !whole) {
        char* all = joined(at, strlen(at), last, part);
        free(at);
        at = all;
    }
    /* A separator at the end asks for a directory. */
    if (at && is_sep(name[n - 1])) {
        char* all = joined(at, strlen(at), "", 0);
        free(at);
        at = all;
    }
    free(name);
    return at;
}

int vyrn_reaches(const char* path) {
    uint32_t rc;
    char* at = reach(joined("", 0, path, strlen(path)), 1, &rc);
    free(at);
    return at != NULL;
}

/* Locks the program into the folder its build names, if any. */
static void lock_in(void) {
    if (!*VYRN_DIR) return;
    g_lock = resolved(VYRN_DIR);
    if (g_lock && is_dir(g_lock)) return;
    fprintf(stderr, "error: cannot lock the program into %s: %s\n", VYRN_DIR,
            g_lock ? "it is no folder" : strerror(errno));
    exit(1);
}

static uint8_t filetype(unsigned mode) {
    switch (mode & S_IFMT) {
        case S_IFDIR: return FILETYPE_DIRECTORY;
        case S_IFREG: return FILETYPE_REGULAR_FILE;
#ifdef S_IFLNK
        case S_IFLNK: return FILETYPE_SYMBOLIC_LINK;
#endif
        default: return FILETYPE_UNKNOWN;
    }
}

/* The bytes of the UTF-8 character at `s`, or 0 if there is none. */
static size_t utf8_len(const uint8_t* s) {
    if (s[0] < 0x80) return 1;
    size_t n = s[0] >= 0xC2 && s[0] < 0xE0 ? 2 : (s[0] & 0xF0) == 0xE0 ? 3
             : s[0] >= 0xF0 && s[0] < 0xF5 ? 4 : 0;
    for (size_t i = 1; i < n; i++)
        if ((s[i] & 0xC0) != 0x80) return 0;
    /* Too long a form, a surrogate, or past U+10FFFF. */
    if ((s[0] == 0xE0 && s[1] < 0xA0) || (s[0] == 0xED && s[1] > 0x9F) ||
        (s[0] == 0xF0 && s[1] < 0x90) || (s[0] == 0xF4 && s[1] > 0x8F))
        return 0;
    return n;
}

/* A copy of `name` with U+FFFD for each byte that is not UTF-8, because the guest's
   Strings are UTF-8 and a system's names need not be. */
static char* utf8_name(const char* name) {
    char* out = malloc(3 * strlen(name) + 1);
    if (!out) exit(1);
    char* to = out;
    for (const char* at = name; *at;) {
        size_t n = utf8_len((const uint8_t*)at);
        memcpy(to, n ? at : "\xEF\xBF\xBD", n ? n : 3);
        to += n ? n : 3;
        at += n ? n : 1;
    }
    *to = 0;
    return out;
}

/* Closes the file or frees the listing of `d`, whose number is then free. A disk of the
   network may say only here that it is full. */
static int desc_end(struct desc* d) {
    int rc = d->kind == 1 && vh_close(d->fd) != 0 ? wasi_errno(errno) : E_SUCCESS;
    for (uint32_t i = 0; i < d->nents; i++) free(d->ents[i].name);
    free(d->ents);
    memset(d, 0, sizeof *d);
    return rc;
}

static void push_ent(struct desc* d, const char* name, uint8_t kind) {
    d->ents = realloc(d->ents, (d->nents + 1) * sizeof *d->ents);
    if (!d->ents) exit(1);
    d->ents[d->nents].name = utf8_name(name);
    d->ents[d->nents].kind = kind;
    d->nents++;
}

/* The listing the wasm engine's host takes at the open: `.` and `..` first,
   then the entries in the operating system's order; the guest sorts. */
static int list_dir(struct desc* d, const char* path) {
    if (!*path) return E_NOENT;
    push_ent(d, ".", FILETYPE_DIRECTORY);
    push_ent(d, "..", FILETYPE_DIRECTORY);
#ifdef _WIN32
    char* all = malloc(strlen(path) + 3);
    if (!all) return E_IO;
    sprintf(all, "%s\\*", path);
    WCHAR* pat = wide(all);
    WIN32_FIND_DATAW fd;
    HANDLE h = FindFirstFileW(pat, &fd);
    free(pat);
    free(all);
    if (h == INVALID_HANDLE_VALUE) return is_dir(path) ? E_IO : E_NOENT;
    do {
        if (!wcscmp(fd.cFileName, L".") || !wcscmp(fd.cFileName, L"..")) continue;
        uint8_t kind = (fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) ? FILETYPE_SYMBOLIC_LINK
                     : (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)   ? FILETYPE_DIRECTORY
                                                                          : FILETYPE_REGULAR_FILE;
        char* name = utf8(fd.cFileName);
        push_ent(d, name, kind);
        free(name);
    } while (FindNextFileW(h, &fd));
    FindClose(h);
#else
    DIR* dir = opendir(path);
    if (!dir) return wasi_errno(errno);
    struct dirent* e;
    while (errno = 0, e = readdir(dir)) {
        if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, "..")) continue;
        unsigned mode = DTTOIF(e->d_type);
        /* Some file systems do not say the type in the listing. */
        struct stat st;
        if (!mode && fstatat(dirfd(dir), e->d_name, &st, AT_SYMLINK_NOFOLLOW) == 0)
            mode = st.st_mode;
        push_ent(d, e->d_name, filetype(mode));
    }
    int failed = errno;
    closedir(dir);
    if (failed) return wasi_errno(failed);
#endif
    return E_SUCCESS;
}

/* Write all of `len` bytes to an operating-system descriptor. */
static int write_all(int fd, const uint8_t* p, size_t len) {
    while (len) {
        int n = vh_write(fd, p, len > 1 << 30 ? 1 << 30 : (unsigned)len);
        if (n <= 0) return 0;
        p += n;
        len -= (size_t)n;
    }
    return 1;
}

uint32_t w2c_wasi__snapshot__preview1_fd_write(struct w2c_wasi__snapshot__preview1* w,
                                               uint32_t fd, guest iovs, uint32_t n,
                                               guest nwritten) {
    (void)w;
    if (t_worker && !t_said) return E_BADF;
    /* The chunks are gathered before anything is written, so an out-of-bounds
       chunk refuses the whole call and writes nothing, as the engine's host. */
    size_t total = 0;
    for (uint32_t i = 0; i < n; i++) {
        const struct iov* iov = mem_at(iovs + i * sizeof *iov, sizeof *iov);
        if (!iov || !mem_at(iov->at, iov->len)) return E_BADF;
        total += iov->len;
    }
    if (t_said) {
        /* A trap of a turn: the program says it once it knows which is first. */
        char* more = realloc(t_said->text, t_said->len + total + 1);
        for (uint32_t i = 0; more && i < n; i++) {
            const struct iov* iov = mem_at(iovs + i * sizeof *iov, sizeof *iov);
            memcpy(more + t_said->len, mem_at(iov->at, iov->len), iov->len);
            t_said->len += iov->len;
        }
        if (more) t_said->text = more;
        wr(nwritten, total);
        return E_SUCCESS;
    }
#ifdef VYRN_OPS
    vyrn_say();
#endif
    int os = fd == 1 ? 1 : fd == 2 ? 2 : -1;
    if (os < 0) {
        struct desc* d = desc_of(fd);
        if (!d || d->kind != 1) return E_BADF;
        os = d->fd;
    }
    for (uint32_t i = 0; i < n; i++) {
        const struct iov* iov = mem_at(iovs + i * sizeof *iov, sizeof *iov);
        if (iov->len && !write_all(os, mem_at(iov->at, iov->len), iov->len)) return E_IO;
    }
    return wr(nwritten, total) ? E_SUCCESS : E_BADF;
}

uint32_t w2c_wasi__snapshot__preview1_fd_read(struct w2c_wasi__snapshot__preview1* w,
                                              uint32_t fd, guest iovs, uint32_t n,
                                              guest nread) {
    (void)w;
    /* One read into the first buffer with room, as a read syscall does; the
       guest loops until it has what it wants. */
    guest at = 0, len = 0;
    for (uint32_t i = 0; i < n; i++) {
        const struct iov* iov = mem_at(iovs + i * sizeof *iov, sizeof *iov);
        if (!iov) return E_BADF;
        if (iov->len) {
            at = iov->at;
            len = iov->len;
            break;
        }
    }
    if (!len) return wr(nread, 0) ? E_SUCCESS : E_BADF;
    uint8_t* buf = mem_at(at, len);
    if (!buf) return E_BADF;
    int os = 0;
    if (fd != 0) {
        struct desc* d = desc_of(fd);
        if (!d || d->kind != 1) return E_BADF;
        os = d->fd;
    }
    int got = vh_read(os, buf, len > 1 << 30 ? 1 << 30 : (unsigned)len);
    if (got < 0) return wasi_errno(errno);
    return wr(nread, (uint64_t)got) ? E_SUCCESS : E_BADF;
}

uint32_t w2c_wasi__snapshot__preview1_fd_close(struct w2c_wasi__snapshot__preview1* w,
                                               uint32_t fd) {
    (void)w;
    if (fd <= PREOPEN_FD) return E_SUCCESS;
    struct desc* d = desc_of(fd);
    if (!d) return E_BADF;
    return desc_end(d);
}

uint32_t w2c_wasi__snapshot__preview1_fd_readdir(struct w2c_wasi__snapshot__preview1* w,
                                                 uint32_t fd, guest buf, uint32_t buf_len,
                                                 uint64_t cookie, guest bufused) {
    (void)w;
    struct desc* d = desc_of(fd);
    if (!d || d->kind != 2) return E_BADF;
    /* Entries from the cookie on, laid end to end: a dirent header (`d_next:
       u64, d_ino: u64, d_namlen: u32, d_type: u8`, three bytes of padding) and
       the name. The last is cut where the buffer ends, which is how the guest
       learns to ask again from that entry's predecessor. */
    uint8_t* out = malloc(buf_len + 24 + 4096);
    if (!out) return E_IO;
    uint32_t used = 0;
    for (uint64_t i = cookie; i < d->nents && used < buf_len; i++) {
        uint64_t next = i + 1, ino = 0;
        uint32_t namlen = (uint32_t)strlen(d->ents[i].name);
        uint8_t* p = realloc(out, used + 24 + namlen);
        if (!p) {
            free(out);
            return E_IO;
        }
        out = p;
        memcpy(out + used, &next, 8);
        memcpy(out + used + 8, &ino, 8);
        memcpy(out + used + 16, &namlen, 4);
        out[used + 20] = d->ents[i].kind;
        memset(out + used + 21, 0, 3);
        memcpy(out + used + 24, d->ents[i].name, namlen);
        used += 24 + namlen;
    }
    if (used > buf_len) used = buf_len;
    void* slot = mem_at(buf, used);
    if (!slot) {
        free(out);
        return E_BADF;
    }
    memcpy(slot, out, used);
    free(out);
    return wr(bufused, used) ? E_SUCCESS : E_BADF;
}

uint32_t w2c_wasi__snapshot__preview1_fd_sync(struct w2c_wasi__snapshot__preview1* w,
                                              uint32_t fd) {
    (void)w;
    struct desc* d = desc_of(fd);
#ifdef _WIN32
    /* Windows has no flush of a directory. */
    if (d && d->kind == 2) return E_SUCCESS;
#endif
    if (!d || d->kind != 1) return E_BADF;
#ifdef _WIN32
    return FlushFileBuffers((HANDLE)_get_osfhandle(d->fd)) ? E_SUCCESS : E_IO;
#else
    return fsync(d->fd) == 0 ? E_SUCCESS : wasi_errno(errno);
#endif
}

/* Ends the program, or what this thread or this server's task runs of it. */
static void leave(uint32_t code) {
    if (t_said) t_said->code = code;
    if (t_worker || t_said) wasm_rt_trap(WASM_RT_TRAP_UNREACHABLE);
#ifdef VYRN_SOCKET
    if (g_guarded && !LENT) {
        g_exit = (int)code;
        WASM_RT_LONGJMP(g_wasm_rt_jmp_buf, EXITED);
    }
#endif
    exit((int)code);
}

void w2c_wasi__snapshot__preview1_proc_exit(struct w2c_wasi__snapshot__preview1* w,
                                            uint32_t code) {
    (void)w;
    leave(code);
}

#ifndef _WIN32
/* The files `path_open` created with OFLAGS_EXCL, which WASI gives no mode: each
   is a temp that only its owner reads. `path_rename` gives it the owner and the
   mode of the file it replaces, or the usual mode, through `fd`: the name may be
   another file by then. The twin is `Wasi::temps` in `wasi.rs`.
   A new file on Windows has the rights of its directory, and a temp too. */
struct temp {
    char* name;
    int fd;
};
static struct temp* g_temps;
static size_t g_ntemps;

static int temp_new(const char* name, int fd) {
    struct temp* all = realloc(g_temps, (g_ntemps + 1) * sizeof *g_temps);
    if (!all) return 0;
    g_temps = all;
    struct temp t = {strdup(name), fcntl(fd, F_DUPFD_CLOEXEC, 0)};
    if (!t.name || t.fd < 0) {
        free(t.name);
        if (t.fd >= 0) close(t.fd);
        return 0;
    }
    g_temps[g_ntemps++] = t;
    return 1;
}

/* The descriptor of the temp `name`, which is no temp after this, or -1. */
static int temp_take(const char* name) {
    for (size_t i = 0; i < g_ntemps; i++) {
        if (strcmp(g_temps[i].name, name) != 0) continue;
        int fd = g_temps[i].fd;
        free(g_temps[i].name);
        g_temps[i] = g_temps[--g_ntemps];
        return fd;
    }
    return -1;
}

/* Gives the temp `fd` what it has to have at `to`. */
static int temp_mode(int fd, const char* to) {
    struct stat st;
    mode_t mode;
    if (stat(to, &st) == 0) {
        mode = st.st_mode & 0777;
        /* Only root gives a file away. Without the group of the old file, what that
           group may do is not for the group this one has. */
        if (fchown(fd, st.st_uid, st.st_gid) && fchown(fd, (uid_t)-1, st.st_gid)) mode &= ~070;
    } else {
        /* The mask can only be read by a write. 077 in between takes rights from
           a file another thread creates, and gives none. */
        mode_t mask = umask(077);
        umask(mask);
        mode = 0666 & ~mask;
    }
    return fchmod(fd, mode);
}
#endif

/* The path at `at` under the preopen `fd`, in a buffer the caller frees, or
   NULL with the errno that refuses it in `rc` (`reach`). */
static char* named(uint32_t fd, guest at, uint32_t len, int follow, uint32_t* rc) {
    *rc = E_BADF;
    if (fd != PREOPEN_FD) return NULL;
    char* name = path_at(at, len);
    return name ? reach(name, follow, rc) : NULL;
}

uint32_t w2c_wasi__snapshot__preview1_path_open(struct w2c_wasi__snapshot__preview1* w,
                                                uint32_t dirfd, uint32_t dirflags,
                                                guest path, uint32_t path_len,
                                                uint32_t oflags, uint64_t rights,
                                                uint64_t rights_inheriting, uint32_t fdflags,
                                                guest out) {
    (void)w;
    (void)dirflags;
    uint32_t refused;
    char* name = named(dirfd, path, path_len, 1, &refused);
    if (!name) return refused;
    int rc;
    if (oflags & OFLAGS_DIRECTORY) {
        uint32_t fd = desc_new();
        struct desc* d = &g_desc[fd - (PREOPEN_FD + 1)];
        rc = list_dir(d, name);
        if (rc == E_SUCCESS) {
            d->kind = 2;
            rc = wr32(out, fd) ? E_SUCCESS : E_BADF;
        } else {
            desc_end(d);
        }
        free(name);
        return rc;
    }
    int r = (rights & RIGHT_FD_READ) != 0, wr = (rights & RIGHT_FD_WRITE) != 0;
    /* A directory opens on some hosts; the guest asked for a file, and the
       engine's host refuses it with EISDIR. It opens to be flushed alone. */
    if (is_dir(name)) {
        int file = r || wr;
#ifdef _WIN32
        uint32_t fd = file ? 0 : desc_new();
        if (!file) g_desc[fd - (PREOPEN_FD + 1)].kind = 2;
        free(name);
        return file ? E_ISDIR : wr32(out, fd) ? E_SUCCESS : E_BADF;
#else
        if (file) {
            free(name);
            return E_ISDIR;
        }
#endif
    }
    int flags = (r && wr) ? O_RDWR : wr ? O_WRONLY : O_RDONLY;
    if (fdflags & FDFLAGS_APPEND) flags |= O_APPEND;
    if (oflags & OFLAGS_CREAT) flags |= O_CREAT;
    if (oflags & OFLAGS_EXCL) flags |= O_CREAT | O_EXCL;
    if (oflags & OFLAGS_TRUNC) flags |= O_TRUNC;
#ifdef _WIN32
    int mode = 0666;
#else
    /* `openLike` in std/runtime: the new file gets the mode of an open one. */
    struct desc* like = desc_of((uint32_t)rights_inheriting);
    struct stat st;
    int mode = oflags & OFLAGS_EXCL ? 0600
             : like && like->kind == 1 && fstat(like->fd, &st) == 0 ? (int)(st.st_mode & 0777)
                                                                    : 0666;
#endif
    int fd = vh_open(name, flags | VH_BINARY, mode);
    int failed = fd < 0 ? wasi_errno(errno) : E_SUCCESS;
#ifndef _WIN32
    if (fd >= 0 && (oflags & OFLAGS_EXCL) && !temp_new(name, fd)) {
        vh_close(fd);
        failed = E_IO;
    }
#endif
    free(name);
    if (failed) return failed;
    uint32_t g = desc_new();
    g_desc[g - (PREOPEN_FD + 1)].kind = 1;
    g_desc[g - (PREOPEN_FD + 1)].fd = fd;
    return wr32(out, g) ? E_SUCCESS : E_BADF;
}

uint32_t w2c_wasi__snapshot__preview1_path_rename(struct w2c_wasi__snapshot__preview1* w,
                                                  uint32_t old_fd, guest old,
                                                  uint32_t old_len, uint32_t new_fd,
                                                  guest new_, uint32_t new_len) {
    (void)w;
    uint32_t rc;
    char* from = named(old_fd, old, old_len, 0, &rc);
    char* to = from ? named(new_fd, new_, new_len, 0, &rc) : NULL;
    if (to) {
#ifdef _WIN32
        /* `rename` refuses an existing target on Windows; the engine's host
           replaces it, as POSIX does. */
        WCHAR *before = wide(from), *after = wide(to);
        rc = MoveFileExW(before, after, MOVEFILE_REPLACE_EXISTING) ? E_SUCCESS : E_IO;
        DWORD e = GetLastError();
        free(before);
        free(after);
        if (rc != E_SUCCESS) {
            rc = e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND ? E_NOENT
               : e == ERROR_ACCESS_DENIED                               ? E_ACCES
                                                                        : E_IO;
        }
#else
        int temp = temp_take(from);
        int bad = temp >= 0 && temp_mode(temp, to) != 0;
        rc = bad || rename(from, to) != 0 ? wasi_errno(errno) : E_SUCCESS;
        if (temp >= 0) close(temp);
#endif
    }
    free(from);
    free(to);
    return rc;
}

uint32_t w2c_wasi__snapshot__preview1_path_create_directory(
    struct w2c_wasi__snapshot__preview1* w, uint32_t fd, guest path, uint32_t len) {
    (void)w;
    uint32_t rc;
    char* name = named(fd, path, len, 0, &rc);
    if (!name) return rc;
    rc = vh_mkdir(name) == 0 ? E_SUCCESS : wasi_errno(errno);
#ifdef _WIN32
    /* The C library says of a path that is too long what it says of a missing directory,
       and `createDir` would then make each directory above it. A directory's whole path has
       at most 247 characters, and one past 32,767 has no length here. */
    WCHAR* wname = wide(name);
    DWORD whole = rc == E_NOENT ? GetFullPathNameW(wname, 0, NULL, NULL) : 1;
    free(wname);
    if (!whole || whole > 248) rc = E_IO;
#endif
    free(name);
    return rc;
}

uint32_t w2c_wasi__snapshot__preview1_path_remove_directory(
    struct w2c_wasi__snapshot__preview1* w, uint32_t fd, guest path, uint32_t len) {
    (void)w;
    uint32_t rc;
    char* name = named(fd, path, len, 0, &rc);
    if (!name) return rc;
    rc = vh_rmdir(name) == 0 ? E_SUCCESS : wasi_errno(errno);
    free(name);
    return rc;
}

uint32_t w2c_wasi__snapshot__preview1_path_unlink_file(struct w2c_wasi__snapshot__preview1* w,
                                                       uint32_t fd, guest path,
                                                       uint32_t len) {
    (void)w;
    uint32_t rc;
    char* name = named(fd, path, len, 0, &rc);
    if (!name) return rc;
#ifndef _WIN32
    int temp = temp_take(name);
    if (temp >= 0) close(temp);
#endif
    rc = vh_unlink(name) == 0 ? E_SUCCESS : wasi_errno(errno);
    free(name);
    return rc;
}

/* A time of a file in nanoseconds since 1970, which WASI counts without a sign: an
   earlier one is 0, as the wasm engine's host answers. */
static uint64_t nanos(int64_t seconds, int64_t rest) {
    return seconds < 0 ? 0 : (uint64_t)seconds * 1000000000ull + (uint64_t)rest;
}

uint32_t w2c_wasi__snapshot__preview1_path_filestat_get(struct w2c_wasi__snapshot__preview1* w,
                                                        uint32_t fd, uint32_t flags,
                                                        guest path, uint32_t len,
                                                        guest out) {
    (void)w;
    uint32_t rc;
    char* name = named(fd, path, len, flags & LOOKUP_SYMLINK_FOLLOW, &rc);
    if (!name) return rc;
    vh_stat_t st;
    int bad = flags & LOOKUP_SYMLINK_FOLLOW ? vh_stat(name, &st) : vh_lstat(name, &st);
    rc = bad ? wasi_errno(errno) : E_SUCCESS;
    free(name);
    if (bad) return rc;
#ifdef _WIN32
    uint64_t atim = nanos(st.st_atime, 0), mtim = nanos(st.st_mtime, 0);
#elif defined(__APPLE__)
    uint64_t atim = nanos(st.st_atimespec.tv_sec, st.st_atimespec.tv_nsec);
    uint64_t mtim = nanos(st.st_mtimespec.tv_sec, st.st_mtimespec.tv_nsec);
#else
    uint64_t atim = nanos(st.st_atim.tv_sec, st.st_atim.tv_nsec);
    uint64_t mtim = nanos(st.st_mtim.tv_sec, st.st_mtim.tv_nsec);
#endif
    /* filestat { dev, ino, filetype, nlink, size, atim, mtim, ctim }, eight
       bytes each. The device, the inode and the change time are 0, as the wasm
       engine's host answers. */
    uint64_t words[8] = {0, 0, filetype(st.st_mode), 1, (uint64_t)st.st_size, atim, mtim, 0};
    void* p = mem_at(out, sizeof words);
    if (!p) return E_BADF;
    memcpy(p, words, sizeof words);
    return E_SUCCESS;
}

uint32_t w2c_wasi__snapshot__preview1_fd_prestat_get(struct w2c_wasi__snapshot__preview1* w,
                                                     uint32_t fd, guest buf) {
    (void)w;
    if (fd != PREOPEN_FD) return E_BADF;
    /* prestat { tag: u8 = dir, pr_name_len: size_t }: the name is `.`. */
    return wr(buf, 0) && wr(buf + sizeof(guest), 1) ? E_SUCCESS : E_BADF;
}

/* `args_sizes_get` and `environ_sizes_get`, and `args_get` and `environ_get`:
   how many strings and the bytes they take with their terminators; then the
   strings laid end to end at `buf` with a pointer to each at `ptrs`. */
static uint32_t sizes(char** strings, guest count, guest size) {
    size_t n = 0, bytes = 0;
    for (; strings[n]; n++) bytes += strlen(strings[n]) + 1;
    return wr(count, n) && wr(size, bytes) ? E_SUCCESS : E_BADF;
}

static uint32_t fill(char** strings, guest ptrs, guest buf) {
    guest at = buf;
    for (uint32_t i = 0; strings[i]; i++) {
        uint32_t len = (uint32_t)strlen(strings[i]) + 1;
        void* slot = mem_at(at, len);
        if (!slot) return E_BADF;
        memcpy(slot, strings[i], len);
        if (!wr(ptrs + i * sizeof(guest), at)) return E_BADF;
        at += len;
    }
    return E_SUCCESS;
}

#ifdef _WIN32
/* This program's variables as UTF-8, which `wmain` fills. */
static char** g_environ;
#else
extern char** environ;
#define g_environ environ
#endif

uint32_t w2c_wasi__snapshot__preview1_args_sizes_get(struct w2c_wasi__snapshot__preview1* w,
                                                     guest count, guest size) {
    (void)w;
    return sizes(g_argv, count, size);
}
uint32_t w2c_wasi__snapshot__preview1_args_get(struct w2c_wasi__snapshot__preview1* w,
                                               guest ptrs, guest buf) {
    (void)w;
    return fill(g_argv, ptrs, buf);
}
uint32_t w2c_wasi__snapshot__preview1_environ_sizes_get(struct w2c_wasi__snapshot__preview1* w,
                                                        guest count, guest size) {
    (void)w;
    return sizes(g_environ, count, size);
}
uint32_t w2c_wasi__snapshot__preview1_environ_get(struct w2c_wasi__snapshot__preview1* w,
                                                  guest ptrs, guest buf) {
    (void)w;
    return fill(g_environ, ptrs, buf);
}

uint32_t w2c_wasi__snapshot__preview1_clock_time_get(struct w2c_wasi__snapshot__preview1* w,
                                                     uint32_t id, uint64_t precision,
                                                     guest out) {
    (void)w;
    (void)precision;
    uint64_t nanos;
    if (id == 0) {
        struct timespec ts;
        timespec_get(&ts, TIME_UTC);
        nanos = (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
    } else {
        /* monotonic, process_cputime, thread_cputime: one steady clock. */
        nanos = mono_ns() - g_started;
    }
    void* p = mem_at(out, 8);
    if (!p) return E_BADF;
    memcpy(p, &nanos, 8);
    return E_SUCCESS;
}

uint32_t w2c_wasi__snapshot__preview1_random_get(struct w2c_wasi__snapshot__preview1* w,
                                                 guest buf, uint32_t len) {
    (void)w;
    uint8_t* p = mem_at(buf, len);
    if (!p) return E_BADF;
#ifdef _WIN32
    return BCryptGenRandom(NULL, p, len, BCRYPT_USE_SYSTEM_PREFERRED_RNG) == 0 ? E_SUCCESS : E_IO;
#else
    /* No file is opened, so a program that has no descriptor left gets bytes too. */
    for (size_t got = 0; got < len; got += 256) {
        size_t n = len - got < 256 ? len - got : 256;
        if (getentropy(p + got, n) != 0) return E_IO;
    }
    return E_SUCCESS;
#endif
}

/* Whether `trap` is a stack overflow: the C stack's, or the shadow stack's, an
   out-of-bounds access with the stack pointer past the end of memory, where a
   frame push that wrapped below 0 leaves it. On macOS wasm-rt reports both kinds
   of trap as one code, so there an out-of-bounds access, which only a compiler
   defect makes, reads as an overflow too. */
static int overflowed(int trap) {
    return trap == WASM_RT_TRAP_EXHAUSTION ||
           (trap == WASM_RT_TRAP_OOB &&
            *w2c_prog_0x5F_stack_pointer(mine()) >= mine()->w2c_memory.size);
}

#ifdef VYRN_WAKE
#ifdef VYRN_SOCKET
/* The shadow stack's pointer and the nesting of regions before the last wake. */
static guest g_top;
static u32 g_depth;
#endif

static void wake(int64_t id, u64 payload) {
#ifdef VYRN_SOCKET
    if (vyrn_serving()) {
        g_top = *w2c_prog_0x5F_stack_pointer(&g_inst);
        g_depth = *(u32*)mem_at(*w2c_prog_0x5F_vyrn_nesting(&g_inst), 4);
        g_guarded = 1;
        w2c_prog_0x5F_vyrn_wake(&g_inst, (u64)id, 0, payload);
        g_guarded = 0;
        return;
    }
#endif
    w2c_prog_0x5F_vyrn_wake(&g_inst, (u64)id, 0, payload);
}
#endif

#ifdef VYRN_OPS
/* How many replies may come before a timer that is due. They come first, because
   a reply that arrived in time is no timeout. But one client that sends without
   a stop would hold up every timer. After as many, replies and overdue timers
   take turns. The twin is `LATE` in `wasmrun.rs`. */
#define LATE 128
static uint32_t g_late;

/* Waits for the first reply until the earliest timer is due; with one, `now`
   becomes its arrival and the module gets it as a String it owns. Returns 0
   when the timer came first. */
static int deliver_reply(void) {
    int64_t ms = -1;
    if (g_ndue) {
        const uint64_t at = g_due[0].at, real = real_ms();
        ms = at > real ? (int64_t)(at - real) : 0;
    }
    if (ms != 0) {
        g_late = 0;
    } else if (g_late == LATE) {
        g_late--;
        return 0;
    }
    int64_t id;
    uint8_t* reply;
    size_t len;
    if (!vyrn_op_wait(ms, &id, &reply, &len)) return 0;
    g_ops--;
    if (ms == 0) g_late++;
    g_now = real_ms();
    /* A String is an `Array<UInt8>` block: `len` and `cap`, then the bytes. */
    guest base = w2c_prog_0x5F_vyrn_malloc(&g_inst, (u64)len + 16);
    uint8_t* p = mem_at(base, (uint64_t)len + 16);
    if (!p) {
        fputs("host: the module's memory is too small for a reply\n", stderr);
        exit(1);
    }
    uint64_t n = (uint64_t)len;
    memcpy(p, &n, 8);
    memcpy(p + 8, &n, 8);
    memcpy(p + 16, reply, len);
    free(reply);
    wake(id, (u64)base);
    return 1;
}
#endif

#ifdef VYRN_WAKE
/* Delivers the next reply as it arrives, or the next timer as it comes due, to
   `__vyrn_wake`, as `settle_waits` in `wasmrun.rs` does. Returns 0 when nothing waits. */
static int turn(void) {
#ifdef VYRN_OPS
    if (g_ops && deliver_reply()) return 1;
#endif
    int64_t id = fire();
    if (id) wake(id, 0);
    return id != 0;
}

#ifdef VYRN_SOCKET
/* The turns once the module listens: a trap ends the task it came in, and the rest
   run on, as `settle_waits` and `guarded` in `wasmrun.rs` do. One in `main`'s
   task, or in the last, ends the process. One `setjmp` serves every wake up to the
   next trap, because each saves the signal mask with system calls. */
static void guarded_turns(void) {
    static int trapped;
    for (;; trapped = 1) {
        WASM_RT_SAVE_STACK_DEPTH();
        int trap = WASM_RT_SETJMP(g_wasm_rt_jmp_buf);
        if (!trap) {
            /* A wake of no operation runs the tasks the trap left ready. */
            if (trapped) {
                trapped = 0;
                wake(0, 0);
            }
            while (turn()) {
            }
            return;
        }
        guest* sp = w2c_prog_0x5F_stack_pointer(&g_inst);
        if (trap != EXITED && overflowed(trap)) {
#ifdef _WIN32
            _resetstkoflw();
#endif
            *sp = g_top;
            trap = WASM_RT_SETJMP(g_wasm_rt_jmp_buf);
            if (!trap) w2c_prog_0x5F_vyrn_stop(&g_inst, 0);
        }
        g_guarded = 0;
        if (trap != EXITED) {
            vyrn_say();
            fprintf(stderr, "error: %s\n", wasm_rt_strerror((wasm_rt_trap_t)trap));
            g_exit = 1;
        }
        if (LENT) exit(1);
        *sp = g_top;
        *(u32*)mem_at(*w2c_prog_0x5F_vyrn_nesting(&g_inst), 4) = g_depth;
        /* A trap in this call would jump into the setjmp above, again and again. */
        if (WASM_RT_SETJMP(g_wasm_rt_jmp_buf)) exit(1);
        if ((int64_t)w2c_prog_0x5F_vyrn_trapped(&g_inst) < 0) exit(g_exit);
    }
}
#endif
#endif

#if defined VYRN_FOREIGN && !defined VYRN_PAR
static w2c_prog* caller(void) { return &g_inst; }
void vyrn_wait(uint32_t* busy) { *busy = 1; }
void vyrn_wake(uint32_t* busy) { *busy = 0; }
#endif

#ifdef VYRN_PAR
/* The worker instances of `std/parallel`, as `vyrn-cli/src/workers.rs` runs them:
   threads that each hold an instance of the module. A job and its result cross
   as images, the bytes `std/parallel` lays out. Only the turns of a loop that reach no
   allocator run in one memory (`hostTurns`). */
#ifdef _WIN32
static SRWLOCK g_board = SRWLOCK_INIT;
static CONDITION_VARIABLE g_queued = CONDITION_VARIABLE_INIT;
static CONDITION_VARIABLE g_ended = CONDITION_VARIABLE_INIT;
static CONDITION_VARIABLE g_told = CONDITION_VARIABLE_INIT;
#ifdef VYRN_FOREIGN
static CONDITION_VARIABLE g_left = CONDITION_VARIABLE_INIT;
#endif
#define LOCK() AcquireSRWLockExclusive(&g_board)
#define UNLOCK() ReleaseSRWLockExclusive(&g_board)
#define WAIT(c) SleepConditionVariableSRW(&(c), &g_board, INFINITE, 0)
#define WAKE_ONE(c) WakeConditionVariable(&(c))
#define WAKE_ALL(c) WakeAllConditionVariable(&(c))
#else
#include <pthread.h>
static pthread_mutex_t g_board = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_queued = PTHREAD_COND_INITIALIZER;
static pthread_cond_t g_ended = PTHREAD_COND_INITIALIZER;
static pthread_cond_t g_told = PTHREAD_COND_INITIALIZER;
#ifdef VYRN_FOREIGN
static pthread_cond_t g_left = PTHREAD_COND_INITIALIZER;
#endif
#define LOCK() pthread_mutex_lock(&g_board)
#define UNLOCK() pthread_mutex_unlock(&g_board)
#define WAIT(c) pthread_cond_wait(&(c), &g_board)
#define WAKE_ONE(c) pthread_cond_signal(&(c))
#define WAKE_ALL(c) pthread_cond_broadcast(&(c))
#endif

/* A job, then its result: a span of one instance's memory, by the address it
   had there. Only a worker touches a running job. A value sent on a line is a
   job that is done. */
struct job {
    struct job* next;
    uint32_t id;
    enum { QUEUED, RUNNING, DONE, FAILED } state;
    guest at, len;
    uint8_t* bytes;
};
/* Jobs, oldest first. */
struct jobs {
    struct job *first, *last;
};
/* Every job the program has not taken back. */
static struct jobs g_jobs;
static uint32_t g_next_job = 1;
static uint32_t g_hired;

#ifdef VYRN_TURNS
/* The loop whose turns run in the program's memory, one at a time. `want` and
   `in`, how many threads may still join it and how many are in, are under the
   lock; `next`, the first turn nobody took, and `failed`, the first turn of the
   earliest run that trapped, are atomic. */
static struct {
    uint32_t want, in, joined;
    guest block;
    /* The program's stack pointer where it met the loop. */
    guest top;
    uint32_t room;
    int64_t n, size;
    int64_t next, failed;
    struct said said;
} g_turns = {.failed = INT64_MAX};
/* Held from the first thing a trapping turn does to its end. */
#ifdef _WIN32
static SRWLOCK g_halt = SRWLOCK_INIT;
#define HALT() AcquireSRWLockExclusive(&g_halt)
#define UNHALT() ReleaseSRWLockExclusive(&g_halt)
#else
static pthread_mutex_t g_halt = PTHREAD_MUTEX_INITIALIZER;
#define HALT() pthread_mutex_lock(&g_halt)
#define UNHALT() pthread_mutex_unlock(&g_halt)
#endif
static WASM_RT_THREAD_LOCAL int t_halting;

uint32_t w2c_vyrn__par_hostHalt(struct w2c_vyrn__par* w) {
    (void)w;
    if (t_said && !t_halting) {
        HALT();
        t_halting = 1;
    }
    return 0;
}

/* Runs the turns from `lo` up to `hi` on `inst`. A trap is kept where no
   earlier run of turns trapped. */
static void run_turns(w2c_prog* inst, int64_t lo, int64_t hi) {
    struct said said = {0};
    wasm_rt_jmp_buf outer;
    memcpy(&outer, &g_wasm_rt_jmp_buf, sizeof outer);
    guest* sp = w2c_prog_0x5F_stack_pointer(inst);
    const guest top = *sp;
    t_said = &said;
    int trap = WASM_RT_SETJMP(g_wasm_rt_jmp_buf);
    if (!trap) w2c_prog_0x5F_vyrn_turns(inst, g_turns.block, (u64)lo, (u64)hi);
    memcpy(&g_wasm_rt_jmp_buf, &outer, sizeof outer);
    t_said = NULL;
    if (!trap) return;
    said.trap = trap;
    *sp = top;
    if (!t_halting) HALT();
    t_halting = 0;
    if (lo < g_turns.failed) {
        free(g_turns.said.text);
        g_turns.said = said;
        __atomic_store_n(&g_turns.failed, lo, __ATOMIC_RELAXED);
    } else {
        free(said.text);
    }
    UNHALT();
}

/* Takes runs of turns until none is left. One after a run that trapped is not
   run: in order it is never reached. */
static void take_turns(w2c_prog* inst) {
    for (;;) {
        int64_t lo = __atomic_fetch_add(&g_turns.next, g_turns.size, __ATOMIC_RELAXED);
        if (lo >= g_turns.n || lo > __atomic_load_n(&g_turns.failed, __ATOMIC_RELAXED)) return;
        int64_t hi = g_turns.n - lo > g_turns.size ? lo + g_turns.size : g_turns.n;
        run_turns(inst, lo, hi);
    }
}

/* A worker's part of the loop, with the lock held on both ends: an instance
   that shares the program's memory, whose stack lies below the program's. */
static void join_turns(void) {
    g_turns.want--;
    g_turns.in++;
    const uint32_t k = ++g_turns.joined;
    UNLOCK();
    w2c_prog here = g_inst;
    /* Not the pointer of `g_inst`, which moves with the turns the program runs meanwhile. */
    *w2c_prog_0x5F_stack_pointer(&here) = g_turns.top - (guest)k * g_turns.room;
    WASM_RT_SAVE_STACK_DEPTH();
    take_turns(&here);
    LOCK();
    if (!--g_turns.in) WAKE_ALL(g_ended);
}
#endif

static struct job* job_of(uint32_t id) {
    struct job* j = g_jobs.first;
    while (j && j->id != id) j = j->next;
    return j;
}

static void append(struct jobs* to, struct job* j) {
    j->next = NULL;
    *(to->last ? &to->last->next : &to->first) = j;
    to->last = j;
}

static struct job* first_out(struct jobs* from) {
    struct job* j = from->first;
    if (j && !(from->first = j->next)) from->last = NULL;
    return j;
}

/* Frees `j`, which is in no list. */
static void forget(struct job* j) {
    if (j) free(j->bytes);
    free(j);
}

/* Takes `j` out of `g_jobs` and frees it. */
static void drop_job(struct job* j) {
    struct job* before = NULL;
    for (struct job* i = g_jobs.first; i != j; i = i->next) before = i;
    *(before ? &before->next : &g_jobs.first) = j->next;
    if (g_jobs.last == j) g_jobs.last = before;
    forget(j);
}

/* Whether `t_inst` is made: one that trapped is made again for the next job. */
static WASM_RT_THREAD_LOCAL int t_made;

#ifdef VYRN_FOREIGN
static w2c_prog* caller(void) { return t_worker ? &t_inst : &g_inst; }

/* Waits until no thread is in the library whose word is `busy`, and takes it for this one
   (`std/foreign/c.h`). */
void vyrn_wait(uint32_t* busy) {
    LOCK();
    while (*busy) WAIT(g_left);
    *busy = 1;
    UNLOCK();
}

/* This thread left the library whose word is `busy`. */
void vyrn_wake(uint32_t* busy) {
    LOCK();
    *busy = 0;
    WAKE_ALL(g_left);
    UNLOCK();
}
#endif

/* Whether the instance of a worker could be made. wasm2c's says nothing of it. */
#ifndef VYRN_INSTANTIATE_WORKER
#define VYRN_INSTANTIATE_WORKER(inst) (VYRN_INSTANTIATE(inst), 1)
#endif

/* Makes this thread's instance. Returns 0 where the machine has no memory for one. */
static int make_instance(void) {
    if ((wasm_rt_trap_t)WASM_RT_SETJMP(g_wasm_rt_jmp_buf) != WASM_RT_TRAP_NONE) return 0;
    return t_made = VYRN_INSTANTIATE_WORKER(&t_inst);
}

/* Runs `j` on this thread's instance and puts its result in the job's place.
   Returns 0 for a trap. */
static int run_job(struct job* j) {
    if ((wasm_rt_trap_t)WASM_RT_SETJMP(g_wasm_rt_jmp_buf) != WASM_RT_TRAP_NONE) return 0;
    guest at = w2c_prog_parRoom(&t_inst, j->len);
    memcpy(t_inst.w2c_memory.data + at, j->bytes, j->len);
    const guest from = w2c_prog_parRun(&t_inst, at, at - j->at);
    const guest len = w2c_prog_parEnd(&t_inst) - from;
    uint8_t* bytes = malloc(len);
    if (!bytes) return 0;
    memcpy(bytes, t_inst.w2c_memory.data + from, len);
    free(j->bytes);
    j->bytes = bytes;
    j->at = from;
    j->len = len;
    return 1;
}

#ifdef _WIN32
static DWORD WINAPI work(void* unused) {
    ULONG guarantee = 64 * 1024;
    SetThreadStackGuarantee(&guarantee);
#else
static void* work(void* unused) {
#endif
    (void)unused;
    t_worker = 1;
    wasm_rt_init_thread();
    LOCK();
    for (;;) {
#ifdef VYRN_TURNS
        if (g_turns.want) {
            join_turns();
            continue;
        }
#endif
        struct job* j = g_jobs.first;
        while (j && j->state != QUEUED) j = j->next;
        if (!j) {
            WAIT(g_queued);
            continue;
        }
        if (!t_made) {
            UNLOCK();
            WASM_RT_SAVE_STACK_DEPTH();
            const int made = make_instance();
            LOCK();
            if (made) continue;
            /* One worker fewer: another may take the job, else `join` hands it back. */
            WAKE_ONE(g_queued);
            break;
        }
        j->state = RUNNING;
        UNLOCK();
        WASM_RT_SAVE_STACK_DEPTH();
        int done = run_job(j);
        if (!done) {
            wasm2c_prog_free(&t_inst);
            t_made = 0;
        }
        LOCK();
        j->state = done ? DONE : FAILED;
        WAKE_ALL(g_ended);
    }
    UNLOCK();
    return 0;
}

#ifdef _WIN32
typedef DWORD(WINAPI* life)(void*);
#else
typedef void* (*life)(void*);
#endif

/* Starts a thread of a worker's stack; 0 where the machine gives none. */
static int begin(life f, void* of) {
#ifdef _WIN32
    HANDLE t = CreateThread(NULL, VYRN_STACK, f, of, STACK_SIZE_PARAM_IS_A_RESERVATION, NULL);
    if (!t) return 0;
    CloseHandle(t);
    return 1;
#else
    pthread_t t;
    pthread_attr_t a;
    pthread_attr_init(&a);
    pthread_attr_setstacksize(&a, VYRN_STACK);
    pthread_attr_setdetachstate(&a, PTHREAD_CREATE_DETACHED);
    int refused = pthread_create(&t, &a, f, of);
    pthread_attr_destroy(&a);
    return !refused;
#endif
}

/* Starts one more worker. A machine that gives no thread leaves its jobs
   queued, where `join` hands them back. */
static void hire(void) { g_hired += begin(work, NULL); }

uint32_t w2c_vyrn__par_hostWorkers(struct w2c_vyrn__par* w) {
    (void)w;
    if (t_worker) return 1;
    static uint32_t known;
    if (known) return known;
    const char* said = getenv("VYRN_WORKERS");
    long n = said ? strtol(said, NULL, 10) : 0;
    if (n > 0) return known = (uint32_t)n;
#ifdef _WIN32
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    n = (long)info.dwNumberOfProcessors;
#else
    n = sysconf(_SC_NPROCESSORS_ONLN);
#endif
    return known = n > 0 ? (uint32_t)n : 1;
}

#ifdef VYRN_TURNS
/* What waking a thread must save to be worth it, in nanoseconds. */
#define WAKE_NS 20000
/* The least time of some turns that says what others take. */
#define PROBE_NS 2000

uint32_t w2c_vyrn__par_hostTurns(struct w2c_vyrn__par* w, guest block, uint64_t turns, uint64_t jobs, uint32_t room, uint32_t own) {
    if (t_worker || t_said || (int64_t)turns < 2) return 0;
#ifdef VYRN_SOCKET
    /* A trap ends one task of a program that serves, and what the later turns
       wrote would stay. */
    if (vyrn_serving() && (room & 1)) return 2;
#endif
    const int64_t n = (int64_t)turns;
    room &= ~(uint32_t)1;
    uint64_t most = w2c_vyrn__par_hostWorkers(w);
    if (jobs < most) most = jobs;
    /* Half of what is left of the stack may go to the threads. */
    const guest sp = *w2c_prog_0x5F_stack_pointer(&g_inst);
    if (sp > g_inst.w2c_memory.size) return 2;
    if (most < 2) return 0;
    if (most > sp / 2 / room) most = sp / 2 / room;
    if (most < 2) return 2;
    g_turns.block = block;
    g_turns.top = sp;
    g_turns.room = room;
    g_turns.n = n;
    g_turns.joined = 0;
    /* The first turns say what the rest costs: more of them each time, until the
       clock can tell. */
    int64_t some = 0;
    uint64_t rest = 0;
    for (int64_t more = n / 1024 + 1; some < n && g_turns.failed == INT64_MAX; more *= 4) {
        if (more > n - some) more = n - some;
        const uint64_t began = mono_ns();
        run_turns(&g_inst, some, some + more);
        const uint64_t took = mono_ns() - began;
        some += more;
        rest = (uint64_t)((double)took * (double)(n - some) / (double)more);
        if (took >= PROBE_NS) break;
    }
    /* A thread also fills `own` bytes, and the program adds them up. */
    const uint64_t cost = WAKE_NS + own / 4;
    if (rest / cost + 1 < most) most = rest / cost + 1;
    g_turns.next = some;
    g_turns.size = (n - some) / (int64_t)(most * 4) + 1;
    if (most > 1 && g_turns.failed == INT64_MAX) {
        while (g_hired + 1 < most) {
            const uint32_t was = g_hired;
            hire();
            if (g_hired == was) break;
        }
        LOCK();
        g_turns.want = (uint32_t)most - 1;
        WAKE_ALL(g_queued);
        UNLOCK();
        take_turns(&g_inst);
        LOCK();
        g_turns.want = 0;
        while (g_turns.in) WAIT(g_ended);
        UNLOCK();
    } else {
        take_turns(&g_inst);
    }
    if (g_turns.failed != INT64_MAX) {
        g_turns.failed = INT64_MAX;
        fflush(stderr);
        fwrite(g_turns.said.text, 1, g_turns.said.len, stderr);
        fflush(stderr);
        free(g_turns.said.text);
        const uint32_t code = g_turns.said.code;
        const int trap = g_turns.said.trap;
        /* One the module did not spell. */
        if (!code) wasm_rt_trap((wasm_rt_trap_t)trap);
        memset(&g_turns.said, 0, sizeof g_turns.said);
        leave(code);
    }
    return 1;
}
#endif

/* A job of the image from `at` to `end`, or NULL. */
static struct job* imaged(guest at, guest end) {
    struct job* j = calloc(1, sizeof *j);
    uint8_t* bytes = malloc(end - at);
    const uint8_t* from = mem_at(at, end - at);
    if (!j || !bytes || !from) {
        free(j);
        free(bytes);
        return NULL;
    }
    memcpy(bytes, from, end - at);
    j->at = at;
    j->len = end - at;
    j->bytes = bytes;
    return j;
}

/* Puts `j` behind every other job, with the lock held. Its number is one that an `i32` of the
   module holds above 0. */
static void enlist(struct job* j) {
    j->id = g_next_job;
    g_next_job = g_next_job % INT32_MAX + 1;
    append(&g_jobs, j);
}

uint32_t w2c_vyrn__par_hostStart(struct w2c_vyrn__par* w, guest at, guest end) {
    if (t_worker) return 0;
    struct job* j = imaged(at, end);
    if (!j) return 0;
    LOCK();
    enlist(j);
    WAKE_ONE(g_queued);
    UNLOCK();
    if (g_hired < w2c_vyrn__par_hostWorkers(w)) hire();
    return j->id;
}

guest w2c_vyrn__par_hostJoin(struct w2c_vyrn__par* w, uint32_t id) {
    (void)w;
    LOCK();
    struct job* j = job_of(id);
    while (j && j->state == RUNNING) WAIT(g_ended);
    guest len = (guest)-1;
    if (j && j->state == DONE) {
        len = j->len;
    } else if (j) {
        drop_job(j);
    }
    UNLOCK();
    return len;
}

guest w2c_vyrn__par_hostTake(struct w2c_vyrn__par* w, uint32_t id, guest to) {
    (void)w;
    LOCK();
    struct job* j = job_of(id);
    guest from = 0;
    if (j) {
        from = j->at;
        void* room = mem_at(to, j->len);
        if (room) memcpy(room, j->bytes, j->len);
        drop_job(j);
    }
    UNLOCK();
    return from;
}

/* A line between two threads, whose ends are `2 * k` and `2 * k + 1`. An end
   that is gone sends and receives no more. */
struct line {
    struct line* next;
    uint32_t k;
    int gone[2];
    /* What was sent to each end and waits there. */
    struct jobs sent[2];
    /* What the thread says as it traps, which the program then ends with. */
    struct job* trap;
    /* The thread's job. */
    struct job* body;
};
static struct line* g_lines;
static uint32_t g_next_line = 1;

static struct line* line_of(uint32_t end) {
    struct line* l = g_lines;
    while (l && l->k != end / 2) l = l->next;
    return l;
}

/* Ends `end`, with the lock held: nobody receives what was sent to it. */
static void hang_up(uint32_t end) {
    struct line* l = line_of(end);
    if (!l || l->gone[end & 1]) return;
    l->gone[end & 1] = 1;
    for (struct job* j; (j = first_out(&l->sent[end & 1]));) forget(j);
    if (l->gone[0] && l->gone[1]) {
        struct line** at = &g_lines;
        while (*at != l) at = &(*at)->next;
        *at = l->next;
        forget(l->trap);
        free(l);
    }
    WAKE_ALL(g_told);
}

/* The life of the thread of a line: its job, and its words if that traps. */
#ifdef _WIN32
static DWORD WINAPI stay(void* of) {
    ULONG guarantee = 64 * 1024;
    SetThreadStackGuarantee(&guarantee);
#else
static void* stay(void* of) {
#endif
    struct line* l = of;
    struct job* j = l->body;
    struct said said = {0};
    l->body = NULL;
    t_worker = 1;
    t_line = l->k * 2 + 1;
    t_said = &said;
    wasm_rt_init_thread();
    WASM_RT_SAVE_STACK_DEPTH();
    static WASM_RT_THREAD_LOCAL guest top;
    const wasm_rt_trap_t trap = (wasm_rt_trap_t)WASM_RT_SETJMP(g_wasm_rt_jmp_buf);
    if (trap == WASM_RT_TRAP_NONE) {
        VYRN_INSTANTIATE(&t_inst);
        t_made = 1;
        top = *w2c_prog_0x5F_stack_pointer(&t_inst);
        guest at = w2c_prog_parRoom(&t_inst, j->len);
        memcpy(t_inst.w2c_memory.data + at, j->bytes, j->len);
        w2c_prog_parRun(&t_inst, at, at - j->at);
    } else if (overflowed(trap) && !said.code) {
        /* The module says it, and traps again. */
        *w2c_prog_0x5F_stack_pointer(&t_inst) = top;
        if (!WASM_RT_SETJMP(g_wasm_rt_jmp_buf)) w2c_prog_0x5F_vyrn_stop(&t_inst, 0);
    }
    if (trap != WASM_RT_TRAP_NONE && !said.code) {
        /* One the module did not spell. */
        const char* why = wasm_rt_strerror(trap);
        free(said.text);
        said.len = strlen(why) + 8;
        said.text = malloc(said.len + 1);
        if (said.text) snprintf(said.text, said.len + 1, "error: %s\n", why);
    }
    if (trap != WASM_RT_TRAP_NONE && LENT) {
        if (said.text) fwrite(said.text, 1, said.len, stderr);
        exit(said.code ? (int)said.code : 1);
    }
    forget(j);
    LOCK();
    if (trap != WASM_RT_TRAP_NONE && (l = line_of(t_line)) && (j = calloc(1, sizeof *j))) {
        j->bytes = (uint8_t*)said.text;
        j->len = said.text ? (guest)said.len : 0;
        j->state = DONE;
        l->trap = j;
        said.text = NULL;
    }
    hang_up(t_line);
    UNLOCK();
    free(said.text);
    if (t_made) wasm2c_prog_free(&t_inst);
    return 0;
}

/* Runs the image from `at` to `end` on a thread of its own, and returns this
   side's end of the line to it, or 0. */
uint32_t w2c_vyrn__par_hostBeside(struct w2c_vyrn__par* w, guest at, guest end) {
    (void)w;
    if (t_worker && !t_line) return 0;
    struct line* l = calloc(1, sizeof *l);
    struct job* j = imaged(at, end);
    if (!l || !j) {
        free(l);
        forget(j);
        return 0;
    }
    l->body = j;
    LOCK();
    l->k = g_next_line++;
    l->next = g_lines;
    g_lines = l;
    const uint32_t mine = l->k * 2;
#ifdef VYRN_FOREIGN
    vyrn_beside = 1;
#endif
    if (!begin(stay, l)) {
        g_lines = l->next;
        forget(j);
        free(l);
        UNLOCK();
        return 0;
    }
    UNLOCK();
    return mine;
}

/* The end of the line that this thread was started with. */
uint32_t w2c_vyrn__par_hostLine(struct w2c_vyrn__par* w) {
    (void)w;
    return t_line;
}

/* What a call at `end` answers once the thread at the other one trapped: below
   -1, minus the job that holds its words, less 1. */
static int32_t told(struct line* l) {
    struct job* j = l->trap;
    l->trap = NULL;
    enlist(j);
    return -1 - (int32_t)j->id;
}

/* Sends the image from `at` to `to`: 1, 0 if the other end is gone, or `told`. */
uint32_t w2c_vyrn__par_hostSend(struct w2c_vyrn__par* w, uint32_t end, guest at, guest to) {
    (void)w;
    struct job* j = imaged(at, to);
    int32_t said = 0;
    LOCK();
    struct line* l = line_of(end);
    if (l && l->trap) {
        said = told(l);
    } else if (l && j && !l->gone[(end & 1) ^ 1]) {
        j->state = DONE;
        append(&l->sent[(end & 1) ^ 1], j);
        j = NULL;
        said = 1;
        WAKE_ALL(g_told);
    }
    UNLOCK();
    forget(j);
    return (uint32_t)said;
}

/* The oldest value sent to `end`, as a job that is done: 0 for none yet, -1 for
   none any more, or `told`. Waits for one if `patient`. */
uint32_t w2c_vyrn__par_hostReceive(struct w2c_vyrn__par* w, uint32_t end, uint32_t patient) {
    (void)w;
    int32_t said = -1;
    LOCK();
    for (struct line* l; (l = line_of(end));) {
        struct job* j = first_out(&l->sent[end & 1]);
        if (j) {
            enlist(j);
            said = (int32_t)j->id;
        } else if (l->trap) {
            said = told(l);
        } else if (!l->gone[(end & 1) ^ 1]) {
            said = 0;
            if (patient) {
                WAIT(g_told);
                continue;
            }
        }
        break;
    }
    UNLOCK();
    return (uint32_t)said;
}

uint32_t w2c_vyrn__par_hostHangUp(struct w2c_vyrn__par* w, uint32_t end) {
    (void)w;
    LOCK();
    hang_up(end);
    UNLOCK();
    return 0;
}
#endif

#ifdef VYRN_STOPS
static void stop(const char* why) {
#ifdef VYRN_PAR
    w2c_prog* i = t_worker ? &t_inst : &g_inst;
#else
    w2c_prog* i = &g_inst;
#endif
    /* The line as a String: `len` and `cap`, then the bytes. */
    const u64 n = strlen(why) + 8;
    const guest at = w2c_prog_0x5F_vyrn_malloc(i, n + 16);
    char* p = (char*)i->w2c_memory.data + at;
    memcpy(p, &n, 8);
    memcpy(p + 8, &n, 8);
    memcpy(p + 16, "error: ", 7);
    memcpy(p + 23, why, n - 8);
    p[15 + n] = '\n';
    w2c_prog_0x5F_vyrn_stop(i, at);
}
#endif

#ifdef _WIN32
/* The strings of `from` as UTF-8, with a NULL after them. */
static char** utf8_all(WCHAR** from) {
    size_t n = 0;
    while (from[n]) n++;
    char** out = calloc(n + 1, sizeof *out);
    if (!out) {
        fputs("host: out of memory\n", stderr);
        exit(1);
    }
    for (size_t i = 0; i < n; i++) out[i] = utf8(from[i]);
    return out;
}

/* The C runtime's narrow `argv` and `environ` are in the machine's code page. */
int wmain(int argc, WCHAR** argv, WCHAR** variables) {
#else
int main(int argc, char** argv) {
#endif
    /* Bytes pass through unchanged: no CRLF, no ^Z, as under the wasm engine. */
#ifdef _WIN32
    _setmode(0, _O_BINARY);
    _setmode(1, _O_BINARY);
    _setmode(2, _O_BINARY);
#endif
    (void)argc;
    g_started = mono_ns();
#ifdef _WIN32
    g_argv = utf8_all(argv);
    g_environ = utf8_all(variables);
#else
    for (int i = 0; i < argc; i++) argv[i] = utf8_name(argv[i]);
    g_argv = argv;
    /* The first file a program opens takes the number of a standard stream that is
       closed, and with it what the program prints. */
    int fd;
    do fd = open("/dev/null", O_RDWR);
    while (fd >= 0 && fd < 3);
    if (fd >= 0) close(fd);
#endif
#ifdef _WIN32
    /* The overflow trap runs on the overflowed stack. Windows writes the
       exception frame there, and the frame holds the thread's XSAVE context,
       whose size the CPU decides: 3.2 KiB with AVX-512, 8 KiB more with AMX.
       Without a guarantee about 4 KiB is left after wasm-rt's handler, and a
       larger frame ends the process with an access violation and no output.
       Do not remove. */
    ULONG guarantee = 64 * 1024;
    SetThreadStackGuarantee(&guarantee);
#endif
    lock_in();
    wasm_rt_init();
    VYRN_INSTANTIATE(&g_inst);
    /* `wasm_rt_impl_try` spelled out, without the exceptions runtime it pulls
       in: the same save and setjmp. */
    guest* sp = w2c_prog_0x5F_stack_pointer(&g_inst);
    guest top = *sp;
    WASM_RT_SAVE_STACK_DEPTH();
    wasm_rt_trap_t trap = (wasm_rt_trap_t)WASM_RT_SETJMP(g_wasm_rt_jmp_buf);
    if (trap == WASM_RT_TRAP_NONE) {
        w2c_prog_0x5Fstart(&g_inst);
#ifdef VYRN_WAKE
        /* A `main` that waits returns from `_start` and ends in a wake. */
#ifdef VYRN_SOCKET
        while (!vyrn_serving())
            if (!turn()) return 0;
        guarded_turns();
#else
        while (turn()) {
        }
#endif
#endif
        /* `_start` ends in `proc_exit`; a plain return is exit 0 too. */
        return 0;
    }
    /* A stack overflow goes back to the module, whose stop export flushes
       stdout and traps with Vyrn's sentence, then exits. */
    if (overflowed(trap)) {
        *sp = top;
        trap = (wasm_rt_trap_t)WASM_RT_SETJMP(g_wasm_rt_jmp_buf);
        if (trap == WASM_RT_TRAP_NONE) w2c_prog_0x5F_vyrn_stop(&g_inst, 0);
    }
    /* A trap the program did not spell: a wasm `unreachable`, an out-of-bounds
       access. Not program output, so the wording is this host's, in the shape
       the engine's host gives (`error: ..`, exit 1). */
    fprintf(stderr, "error: %s\n", wasm_rt_strerror(trap));
    return 1;
}
