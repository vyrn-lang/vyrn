/* What the objects of the native host's operations share: the sockets of each
   system, the packed fields that cross the host boundary, and the operations of
   `wasi_ops.c`. The driver writes this text before `wasi_ops.c` and before the
   source of each operation. */
#ifdef _WIN32
#define _CRT_SECURE_NO_WARNINGS
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <winternl.h>
typedef SOCKET sock_t;
#define NO_SOCK INVALID_SOCKET
#define sock_close closesocket
#define SHUT_BOTH SD_BOTH
#define SHUT_SEND SD_SEND
#else
#include <arpa/inet.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <pthread.h>
#ifdef __linux__
#include <sys/epoll.h>
#else
#include <sys/event.h>
#endif
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>
typedef int sock_t;
#define NO_SOCK (-1)
#define sock_close close
#define SHUT_BOTH SHUT_RDWR
#define SHUT_SEND SHUT_WR
#endif
/* A write to a peer that left fails instead of raising SIGPIPE. */
#ifdef MSG_NOSIGNAL
#define SEND_FLAGS MSG_NOSIGNAL
#else
#define SEND_FLAGS 0
#endif
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
/* Each object has its own copy; an unused one is no warning. */
#define SHARED static inline

/* A growable byte buffer; `oom` ends the process, as the host's other
   allocations do. */
struct buf {
    uint8_t* p;
    size_t n, cap;
};

SHARED void oom(void) {
    fputs("host: out of memory\n", stderr);
    exit(1);
}

SHARED void put(struct buf* b, const void* p, size_t n) {
    if (b->n + n > b->cap) {
        size_t cap = b->cap ? b->cap : 256;
        while (cap < b->n + n) cap *= 2;
        b->p = realloc(b->p, cap);
        if (!b->p) oom();
        b->cap = cap;
    }
    if (n) memcpy(b->p + b->n, p, n);
    b->n += n;
}

SHARED void put_s(struct buf* b, const char* s) {
    put(b, s, strlen(s));
}

/* One field of the host boundary's encoding. */
SHARED void field(struct buf* b, const void* p, size_t n) {
    char len[24];
    size_t at = sizeof len, left = n;
    len[--at] = ':';
    do len[--at] = (char)('0' + left % 10);
    while (left /= 10);
    put(b, len + at, sizeof len - at);
    put(b, p, n);
}

/* A slice of the request. */
struct span {
    const uint8_t* p;
    size_t n;
};

/* Splits `p` into its fields, in `*out`, which the caller frees; 0 when it
   is not a list of fields. */
SHARED size_t fields(const uint8_t* p, size_t n, struct span** out) {
    size_t k = 0, i = 0;
    *out = NULL;
    while (i < n) {
        size_t len = 0, j = i;
        while (j < n && p[j] >= '0' && p[j] <= '9') {
            if (len > (SIZE_MAX - 9) / 10) return 0;
            len = len * 10 + (size_t)(p[j++] - '0');
        }
        if (j == i || j == n || p[j] != ':' || len > n - j - 1) return 0;
        if (k % 8 == 0 && !(*out = realloc(*out, (k + 8) * sizeof **out))) oom();
        (*out)[k].p = p + j + 1;
        (*out)[k++].n = len;
        i = j + 1 + len;
    }
    return k;
}

/* How far an operation came without waiting: it is done, it has to block on a
   thread, or it waits for its socket and is asked again when that is ready. */
enum { OP_BLOCKS, OP_DONE, OP_WAITS };

/* One operation: the event loop's id for it, its packed bytes, what a
   cancellation does while it blocks (`vyrn_op_blocks`), and the reply once it
   finished. `now` runs it as far as it can on the event loop and answers one of
   the three above; `run` answers it on a thread. Both fill `reply`. */
struct op {
    int64_t id;
    uint8_t* bytes;
    size_t len;
    struct span* f; /* the fields of `bytes`, once `now` split them */
    size_t nf;
    int (*now)(struct op*);
    void (*run)(struct op*);
    /* Answers with the system's error, for one that waits for a socket. Returns OP_DONE. */
    int (*fail)(struct op*, int);
    /* What an operation that waits keeps between two calls of `now`. */
    size_t sent;       /* how much of a write went out */
    int began;         /* whether `now` ran before */
    int wrote;         /* whether an exchange sent its bytes and reads */
    uint64_t deadline; /* when what it does ends, in `vyrn_ms` */
    /* What it waits for: `at` becomes ready for `events`, where `at` is one, or
       the time is `until`, where that is not 0. `of` is the number it is on. */
    sock_t at;
    short events;
    uint64_t until;
    size_t of;
    size_t place;             /* where it is parked, from 1 */
    struct op *kin, *beside; /* the next that is parked on `of`, and on `at` */
    struct news* asked;      /* what it asked of Windows while it is parked */
    void (*stop)(intptr_t);
    void (*end)(intptr_t);
    intptr_t on;
    /* What keeps the reply of an operation that is cancelled when it is done, so
       that no byte and no connection is lost. */
    void (*undo)(struct op*);
    int cancelled;
    int finished;
    struct buf reply;
    struct op *before, *next; /* in flight, in start order */
    struct op* then;          /* the next that waits for a thread, or that finished */
};

/* Operation `q` blocks on `on` from here: a cancellation calls `stop(on)`,
   which unblocks it, and `end(on)`, where there is one, runs once `run`
   returned. The two never overlap, so `end` may free what `stop` reaches.
   Returns 0 when the operation was cancelled already. */
int vyrn_op_blocks(struct op* q, void (*stop)(intptr_t), void (*end)(intptr_t), intptr_t on);

/* `vyrn_op_blocks` on the connection `s`, which a cancellation shuts down and
   which is closed at the end where `close` says so. */
int vyrn_op_on(struct op* q, sock_t s, int close);

/* Asks each operation that waits on the number `of` again: it was closed, or got
   back what a cancelled operation took. */
void vyrn_ops_again(size_t of);

/* The parked `q` is due at the event loop's next look. */
void vyrn_op_due(struct op* q);

/* A read of `s` filled its room, so more may be there. */
void vyrn_sock_more(sock_t s);

/* Milliseconds that only grow. */
uint64_t vyrn_ms(void);

/* Keeps `n` bytes for standard error until the event loop waits, and writes those
   it keeps. What else writes there calls `vyrn_say` first, so the order holds. */
void vyrn_keep(const void* p, size_t n);
void vyrn_say(void);

/* Whether the program is locked into a folder, and whether it reaches `path`
   (wasi_host.c). */
int vyrn_locked(void);
int vyrn_reaches(const char* path);

/* No call on `s` waits from here, and no child process inherits it. */
void vyrn_sock_open(sock_t s);

/* Whether the last call on a socket would have had to wait, or was interrupted:
   it is asked again either way. */
int vyrn_sock_waits(void);
