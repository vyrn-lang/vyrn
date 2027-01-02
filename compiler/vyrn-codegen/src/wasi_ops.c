/* The operations of the native host and the event loop's wait for them,
   `vyrn_op_wait`, which hands their replies over in the order they finished. One
   that waits for a socket is parked: the event loop waits for news of every parked
   one at once, so it costs no thread. One that blocks runs on a thread. The threads are
   kept: an operation takes one that is idle, and a new one only when none is.
   After a cancellation the operation's thread frees it. `vyrn-cli/src/ops.rs`
   and `poll.rs` do the same for the embedded engine. */
#ifdef _WIN32
#include <mswsock.h>
static SRWLOCK g_lock = SRWLOCK_INIT;
static CONDITION_VARIABLE g_done = CONDITION_VARIABLE_INIT;
#define LOCK() AcquireSRWLockExclusive(&g_lock)
#define UNLOCK() ReleaseSRWLockExclusive(&g_lock)
static CONDITION_VARIABLE g_work = CONDITION_VARIABLE_INIT;
#define WORK_WAIT() SleepConditionVariableSRW(&g_work, &g_lock, INFINITE, 0)
#define WORK_SIGNAL() WakeConditionVariable(&g_work)
#define DONE_SIGNAL() WakeAllConditionVariable(&g_done)
#define DONE_WAIT(ms) SleepConditionVariableSRW(&g_done, &g_lock, (ms) < 0 ? INFINITE : (DWORD)(ms), 0)
#else
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_done = PTHREAD_COND_INITIALIZER;
#define LOCK() pthread_mutex_lock(&g_lock)
#define UNLOCK() pthread_mutex_unlock(&g_lock)
static pthread_cond_t g_work = PTHREAD_COND_INITIALIZER;
#define WORK_WAIT() pthread_cond_wait(&g_work, &g_lock)
#define WORK_SIGNAL() pthread_cond_signal(&g_work)
#define DONE_SIGNAL() pthread_cond_broadcast(&g_done)
#define DONE_WAIT(ms) done_wait(ms)
/* Waits for a signal, at most `ms`, or for ever where that is negative. */
static void done_wait(int64_t ms) {
    if (ms < 0) {
        pthread_cond_wait(&g_done, &g_lock);
        return;
    }
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_sec += (time_t)(ms / 1000);
    until.tv_nsec += (long)(ms % 1000) * 1000000L;
    if (until.tv_nsec >= 1000000000L) until.tv_sec++, until.tv_nsec -= 1000000000L;
    pthread_cond_timedwait(&g_done, &g_lock, &until);
}
#endif
/* The operations not yet handed to the event loop, in start order: their ids
   count up. */
static struct op *g_first, *g_last;
/* Those that finished, in finishing order, and how many. */
static struct op *g_done_first, **g_done_end = &g_done_first;
static size_t g_ndone;
/* How many replies are handed over, beside those the last look found, before the
   parked operations are looked at while more replies are there: one that never waits
   holds up none that does. */
#define TURNS 16
static size_t g_turns = 1;
/* The parked operations, from 1, which only the event loop's thread reaches, and those
   of them that are on a number, by its lowest bits. */
static struct op** g_parked;
static size_t g_nparked, g_capparked;
static struct op* g_kin[1024];
#define KIN(of) (&g_kin[(of) % (sizeof g_kin / sizeof *g_kin)])
/* No parked operation is due before this, 0 where none has a time. One that left may
   have set it. */
static uint64_t g_soonest;
/* Whether the event loop waits for news, so that a thread that finished has to ring. */
static int g_polling;
/* The operations no thread took yet, in start order, and the threads that
   wait for one. */
static struct op *g_todo, **g_todo_end = &g_todo;
static uint32_t g_idle, g_wanted;

int vyrn_op_blocks(struct op* q, void (*stop)(intptr_t), void (*end)(intptr_t), intptr_t on) {
    LOCK();
    q->stop = stop;
    q->end = end;
    q->on = on;
    int cancelled = q->cancelled;
    UNLOCK();
    return !cancelled;
}

static void drop_op(struct op* q) {
    if (q->end) q->end(q->on);
    free(q->bytes);
    free(q->f);
    free(q->reply.p);
    free(q);
}

/* Puts `q` after those that finished before it. Under the lock. */
static void finished(struct op* q) {
    q->finished = 1;
    q->then = NULL;
    *g_done_end = q;
    g_done_end = &q->then;
    g_ndone++;
}

/* Takes `q` out of the operations in flight. Under the lock. */
static void landed(struct op* q) {
    *(q->before ? &q->before->next : &g_first) = q->next;
    *(q->next ? &q->next->before : &g_last) = q->before;
}

uint64_t vyrn_ms(void) {
#ifdef _WIN32
    return GetTickCount64();
#else
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000 + (uint64_t)t.tv_nsec / 1000000;
#endif
}

#ifdef _WIN32
/* Whether Windows is told of a socket (`g_tell`), whether that ended for good, and the
   operations that wait for its bytes so, by its number, which is a multiple of 4. */
struct watch {
    struct op* first;
    int asked, over;
};
#define ROW(s) ((size_t)(s) / 4)
#else
/* What the system tells of each socket, by its number: whether it is asked, what it said
   that no operation took yet (`SAID_..`), and the operations that wait for it. It tells
   each change once (`EPOLLET`, `EV_CLEAR`), so a socket is named to it once and a
   thousand silent ones cost a wait nothing. */
struct watch {
    struct op* first;
    int said;
    int asked;
};
#define ROW(s) ((size_t)(s))
enum { SAID_BYTES = 1, SAID_ROOM = 2, SAID_WRONG = 4, SAID_END = 8, SAID_OVER = 16 };
static int g_news = -1; /* the `epoll` or `kqueue` */
#endif
static struct watch* g_watch;
static size_t g_nwatch;

static struct watch* watch_of(sock_t s) {
    if (ROW(s) >= g_nwatch) {
        size_t n = g_nwatch ? g_nwatch : 64;
        while (n <= ROW(s)) n *= 2;
        g_watch = realloc(g_watch, n * sizeof *g_watch);
        if (!g_watch) oom();
        memset(g_watch + g_nwatch, 0, (n - g_nwatch) * sizeof *g_watch);
        g_nwatch = n;
    }
    return &g_watch[ROW(s)];
}

#ifdef _WIN32
struct watch;
static void forget_watch(sock_t s);
#endif
void vyrn_sock_open(sock_t s) {
    /* A new socket may have the number of a closed one. */
    *watch_of(s) = (struct watch){0};
#ifdef _WIN32
    u_long on = 1;
    ioctlsocket(s, FIONBIO, &on);
    forget_watch(s);
    SetHandleInformation((HANDLE)s, HANDLE_FLAG_INHERIT, 0);
#else
    fcntl(s, F_SETFL, fcntl(s, F_GETFL) | O_NONBLOCK);
    fcntl(s, F_SETFD, FD_CLOEXEC);
#endif
#ifdef SO_NOSIGPIPE
    int on = 1;
    setsockopt(s, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
#endif
}

int vyrn_sock_waits(void) {
#ifdef _WIN32
    return WSAGetLastError() == WSAEWOULDBLOCK;
#else
    return errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR;
#endif
}

#ifdef _WIN32
/* One request to the driver of Windows' sockets, "AFD", which answers once, when its
   socket is ready. An operation that waits for a socket has one, or `g_tell` tells of it,
   so a silent connection costs a wait nothing. The driver has no header of its own; every
   Windows since Vista reads this layout. */
struct news {
    IO_STATUS_BLOCK io;
    struct {
        LARGE_INTEGER until;
        ULONG n, alone;
        HANDLE of;
        ULONG events;
        NTSTATUS how;
    } ask;
    struct op* q; /* who asked, or none once it waits no more */
    struct news* next;
};
#define ASK_NEWS 0x12024
/* Bytes, room, the other side's end, a reset, a close here, a connection to accept and a
   connect that failed. */
enum { NEWS_BYTES = 1, NEWS_ROOM = 4, NEWS_END = 8, NEWS_RESET = 16, NEWS_CLOSED = 32, NEWS_ACCEPT = 128, NEWS_REFUSED = 256 };
typedef NTSTATUS(NTAPI* open_t)(PHANDLE, ACCESS_MASK, POBJECT_ATTRIBUTES, PIO_STATUS_BLOCK, PLARGE_INTEGER, ULONG, ULONG, ULONG, ULONG, PVOID, ULONG);
typedef NTSTATUS(NTAPI* ask_t)(HANDLE, HANDLE, PVOID, PVOID, PIO_STATUS_BLOCK, ULONG, PVOID, ULONG, PVOID, ULONG);
typedef NTSTATUS(NTAPI* drop_t)(HANDLE, PIO_STATUS_BLOCK, PIO_STATUS_BLOCK);
/* `ProcessSocketNotifications` and its structure, from Windows 11 on. It tells of a
   socket that has bytes at every wait, so a connection is named once and no wait for its
   next bytes is a call of its own. A change of what it tells has to wait for an answer
   that the last one is through, so it is asked for bytes alone, and never again once it
   was stopped. */
struct notice {
    SOCKET s;
    void* key;
    UINT16 events;
    UINT8 what, how;
    DWORD failed;
};
enum { TELL_BYTES = 1, TELL_START = 1, TELL_STOP = 2, TELL_ALWAYS = 2 | 4 };
typedef DWORD(WINAPI* tell_t)(HANDLE, UINT32, struct notice*, UINT32, ULONG, OVERLAPPED_ENTRY*, UINT32*);
static tell_t g_tell;
static ask_t g_ask;
static drop_t g_drop;
struct notice;
typedef DWORD(WINAPI* tell_t)(HANDLE, UINT32, struct notice*, UINT32, ULONG, OVERLAPPED_ENTRY*, UINT32*);
static tell_t g_tell;
static HANDLE g_port, g_driver;
static struct news* g_spare_news;

static void no_news(const char* what, long why) {
    fprintf(stderr, "host: no wait for a socket: %s: %lx\n", what, (unsigned long)why);
    exit(1);
}

static void* of_nt(const char* name) {
    void* f = (void*)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), name);
    if (!f) no_news(name, (long)GetLastError());
    return f;
}

static void open_news(void) {
    static WCHAR path[] = L"\\Device\\Afd\\Vyrn";
    if (g_port) return;
    UNICODE_STRING name = {sizeof path - sizeof *path, sizeof path, path};
    OBJECT_ATTRIBUTES at;
    IO_STATUS_BLOCK io;
    InitializeObjectAttributes(&at, &name, 0, NULL, NULL);
    NTSTATUS e = ((open_t)of_nt("NtCreateFile"))(&g_driver, SYNCHRONIZE, &at, &io, NULL, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN, 0, NULL, 0);
    if (e < 0) no_news("the driver", e);
    g_ask = (ask_t)of_nt("NtDeviceIoControlFile");
    g_drop = (drop_t)of_nt("NtCancelIoFileEx");
    g_port = CreateIoCompletionPort(g_driver, NULL, 0, 1);
    if (!g_port) no_news("the port", (long)GetLastError());
    g_tell = (tell_t)(void*)GetProcAddress(GetModuleHandleW(L"ws2_32.dll"), "ProcessSocketNotifications");
    SetFileCompletionNotificationModes(g_driver, FILE_SKIP_SET_EVENT_ON_HANDLE);
}

/* Windows 11 has a call that tells of a socket for as long as it is ready, so a connection
   is named to it once, and what changes goes with the next wait. `on` is what it tells of
   each socket, by its number. */
struct notice {
    SOCKET s;
    PVOID key;
    UINT16 events;
    UINT8 what, how;
    DWORD failed;
};
enum { TELL_BYTES = 1, TELL_ROOM = 2, TELL_ON = 1, TELL_OFF = 2, TELL_WHILE = 2 | 4 };
struct watch {
    struct op* first;
    uint8_t on, asked, listed, plain;
};
static struct watch* g_watch;
static size_t g_nwatch;
static struct notice* g_notices;
static UINT32 g_nnotices, g_capnotices;

static struct watch* watch_of(sock_t s) {
    size_t k = (size_t)s / 4;
    if (k >= g_nwatch) {
        size_t n = g_nwatch ? g_nwatch : 256;
        while (n <= k) n *= 2;
        g_watch = realloc(g_watch, n * sizeof *g_watch);
        if (!g_watch) oom();
        memset(g_watch + g_nwatch, 0, (n - g_nwatch) * sizeof *g_watch);
        g_nwatch = n;
    }
    return &g_watch[k];
}

static void forget_watch(sock_t s) {
    *watch_of(s) = (struct watch){.listed = watch_of(s)->listed};
}

static uint8_t wants(short events) {
    return (events & POLLIN ? TELL_BYTES : 0) | (events & POLLOUT ? TELL_ROOM : 0);
}

static struct notice notice(sock_t s, uint8_t on) {
    return (struct notice){s, (PVOID)s, on, on ? TELL_ON : TELL_OFF, TELL_WHILE, 0};
}

/* The next wait has the system tell what `on` says of `s`. */
static void list(sock_t s, struct watch* w) {
    if (w->listed) return;
    w->listed = 1;
    if (g_nnotices == g_capnotices) {
        g_capnotices = g_capnotices ? g_capnotices * 2 : 64;
        if (!(g_notices = realloc(g_notices, g_capnotices * sizeof *g_notices))) oom();
    }
    g_notices[g_nnotices++].s = s;
}

/* Ends the event loop's wait, from another thread. */
static void ring(void) {
    PostQueuedCompletionStatus(g_port, 0, 0, NULL);
}

/* The driver says what came before it was asked. */
static int came(struct op* q) {
    (void)q;
    return 0;
}

static NTSTATUS ask(struct news* a) {
    a->ask.how = 0;
    a->io.Status = STATUS_PENDING;
    return g_ask(g_driver, NULL, NULL, a, &a->io, ASK_NEWS, &a->ask, sizeof a->ask, &a->ask, sizeof a->ask);
}

/* Starts or stops the telling of `s`. Returns whether Windows took it. */
static int tell_of(sock_t s, UINT8 what) {
    struct notice n = {s, (void*)s, TELL_BYTES, what, TELL_ALWAYS, 0};
    return g_tell && !g_tell(g_port, 1, &n, 0, 0, NULL, NULL) && !n.failed;
}

static void watch(struct op* q) {
    if (q->at == NO_SOCK) return;
    struct watch* w = watch_of(q->at);
    if (q->events == POLLIN && !w->over) {
        if (!w->asked) {
            w->asked = 1;
            w->over = !tell_of(q->at, TELL_START);
        }
        if (!w->over) {
            q->beside = w->first;
            w->first = q;
            return;
        }
    }
    struct news* a = g_spare_news;
    if (a) g_spare_news = a->next;
    else if (!(a = malloc(sizeof *a))) oom();
    a->q = q;
    a->ask.until.QuadPart = INT64_MAX;
    a->ask.n = 1;
    a->ask.alone = 0;
    a->ask.of = (HANDLE)q->at;
    a->ask.events = NEWS_RESET | NEWS_CLOSED;
    if (q->events & POLLIN) a->ask.events |= NEWS_BYTES | NEWS_END | NEWS_ACCEPT;
    if (q->events & POLLOUT) a->ask.events |= NEWS_ROOM | NEWS_REFUSED;
    q->asked = a;
    NTSTATUS e = ask(a);
    if (e >= 0) return;
    /* A program that sits between Windows and its sockets gives each a second handle,
       which the driver does not know. */
    SOCKET base;
    DWORD n;
    if (!WSAIoctl(q->at, SIO_BASE_HANDLE, NULL, 0, &base, sizeof base, &n, NULL, NULL)) {
        a->ask.of = (HANDLE)base;
        e = ask(a);
    }
    if (e < 0) no_news("the request", e);
}

/* A request answers all the same, to nobody. */
static void unwatch(struct op* q) {
    if (q->at == NO_SOCK) return;
    if (!q->asked) {
        struct op** at = &watch_of(q->at)->first;
        while (*at && *at != q) at = &(*at)->beside;
        if (*at) *at = q->beside;
        return;
    }
    IO_STATUS_BLOCK io;
    q->asked->q = NULL;
    g_drop(g_driver, &q->asked->io, &io);
    q->asked = NULL;
}

void vyrn_sock_more(sock_t s) {
    (void)s;
}
#else
/* A socket that is connected to itself, from the first operation that waits: a byte on
   it ends the event loop's wait. */
static sock_t g_wake = NO_SOCK;

static void open_news(void) {
    if (g_wake != NO_SOCK) return;
    struct sockaddr_in a = {0};
    socklen_t n = sizeof a;
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    g_wake = socket(AF_INET, SOCK_DGRAM, 0);
    if (g_wake == NO_SOCK || bind(g_wake, (struct sockaddr*)&a, n) || getsockname(g_wake, (struct sockaddr*)&a, &n) || connect(g_wake, (struct sockaddr*)&a, n)) {
        fputs("host: no socket of this machine's own\n", stderr);
        exit(1);
    }
    vyrn_sock_open(g_wake);
}

static void ring(void) {
    send(g_wake, "", 1, SEND_FLAGS);
}

/* Takes what the rings left. */
static void rested(void) {
    for (char b[64]; recv(g_wake, b, sizeof b, 0) > 0;) {
    }
}
#endif

#ifndef _WIN32
/* What `said` holds for the one that waits for `events`. */
static int heard(int said, short events) {
    int of = SAID_WRONG | SAID_OVER;
    if (events & POLLIN) of |= SAID_BYTES | SAID_END;
    if (events & POLLOUT) of |= SAID_ROOM;
    return said & of;
}

/* What `w` said is taken. The end of a connection stays said, so nothing waits for a
   stream before its connect began: Linux says of such a one that it is over, and `step`
   would ask again for ever. `vyrn_sock_open` forgets what a closed socket said. */
static void take(struct watch* w, int said) {
    w->said &= ~(said & (SAID_BYTES | SAID_ROOM | SAID_WRONG));
}

/* Whether what `q` waits for came before it waited. */
static int came(struct op* q) {
    if (q->at == NO_SOCK) return 0;
    struct watch* w = watch_of(q->at);
    int said = heard(w->said, q->events);
    take(w, said);
    return said != 0;
}

static void no_news(void) {
    perror("host: no wait for a socket");
    exit(1);
}

#ifdef __linux__
/* Has the system tell of `s`, which waits for `events` and may be `asked` already. */
static void ask(sock_t s, short events, int asked) {
    (void)events;
    if (asked) return;
    struct epoll_event e = {.events = EPOLLIN | EPOLLOUT | EPOLLRDHUP | EPOLLET, .data = {.fd = s}};
    if (g_news < 0) g_news = epoll_create1(EPOLL_CLOEXEC);
    if (g_news < 0 || (epoll_ctl(g_news, EPOLL_CTL_ADD, s, &e) && errno != EEXIST)) no_news();
}
#else
/* As on Linux. Room is asked for each time: the system would tell of it after each
   write, and most writes never wait. */
static void ask(sock_t s, short events, int asked) {
    struct kevent e[2];
    int n = 0;
    if (!asked) EV_SET(&e[n++], s, EVFILT_READ, EV_ADD | EV_CLEAR, 0, 0, NULL);
    if (events & POLLOUT) EV_SET(&e[n++], s, EVFILT_WRITE, EV_ADD | EV_ONESHOT, 0, 0, NULL);
    if (!n) return;
    if (g_news < 0) g_news = kqueue();
    if (g_news < 0 || kevent(g_news, e, n, NULL, 0, NULL)) no_news();
}
#endif

static void watch(struct op* q) {
    if (q->at == NO_SOCK) return;
    struct watch* w = watch_of(q->at);
    q->beside = w->first;
    w->first = q;
    ask(q->at, q->events, w->asked);
    w->asked = 1;
}

static void unwatch(struct op* q) {
    if (q->at == NO_SOCK) return;
    struct op** at = &watch_of(q->at)->first;
    while (*at != q) at = &(*at)->beside;
    *at = q->beside;
}

void vyrn_sock_more(sock_t s) {
    watch_of(s)->said |= SAID_BYTES;
}
#endif

/* `q` is due at `until`, where that is not 0. */
static void due(uint64_t until) {
    if (until && (!g_soonest || until < g_soonest)) g_soonest = until;
}

void vyrn_op_due(struct op* q) {
    q->until = 1;
    if (q->place) due(1);
}

/* Parks `q`, which waits. */
static void park(struct op* q) {
    open_news();
    if (g_nparked + 1 >= g_capparked) {
        g_capparked = g_capparked ? g_capparked * 2 : 16;
        if (!(g_parked = realloc(g_parked, g_capparked * sizeof *g_parked))) oom();
    }
    g_parked[q->place = ++g_nparked] = q;
    q->kin = *KIN(q->of);
    *KIN(q->of) = q;
    due(q->until);
    watch(q);
}

/* Takes `q` from its place, which the last one gets. */
static void unpark(struct op* q) {
    unwatch(q);
    struct op** at = KIN(q->of);
    while (*at != q) at = &(*at)->kin;
    *at = q->kin;
    g_parked[q->place] = g_parked[g_nparked--];
    g_parked[q->place]->place = q->place;
    q->place = 0;
}

/* Runs `q` as far as it can. */
static int step(struct op* q) {
    for (;;) {
        q->at = NO_SOCK;
        q->until = 0;
        int how = q->now ? q->now(q) : OP_BLOCKS;
        q->began = 1;
        if (how != OP_WAITS) return how;
        if (came(q)) continue;
        park(q);
        return how;
    }
}

/* Asks the parked `q` again, which asks no other one. Returns whether it finished. */
static int again(struct op* q) {
    unpark(q);
    if (step(q) != OP_DONE) return 0;
    LOCK();
    finished(q);
    UNLOCK();
    return 1;
}

void vyrn_ops_again(size_t of) {
    for (struct op *q = *KIN(of), *next; q; q = next) {
        next = q->kin;
        if (q->of == of) again(q);
    }
}

static struct buf g_kept;

void vyrn_keep(const void* p, size_t n) {
    if (g_kept.n + n > 1 << 16) vyrn_say();
    put(&g_kept, p, n);
}

void vyrn_say(void) {
    if (!g_kept.n) return;
    fwrite(g_kept.p, 1, g_kept.n, stderr);
    fflush(stderr);
    g_kept.n = 0;
}

/* How many operations one look at the sockets finishes. With a thousand connections
   ready at once, a new connection or a timer waits for this many answers, not for a
   thousand. A smaller number costs speed: a client that waits for each small batch
   sleeps in between, and waking it makes each send dearer. */
#define LOOKS 128

#ifdef _WIN32
/* Windows told of `s`. Where nobody waits for its bytes it would tell for ever, so it is
   stopped, and each later wait on `s` asks the driver. */
static void told(sock_t s) {
    struct watch* w = watch_of(s);
    if (!w->first && w->asked && !w->over) {
        w->over = 1;
        tell_of(s, TELL_STOP);
    }
    for (struct op *q = w->first, *next; q; q = next) {
        next = q->beside;
        again(q);
    }
}

/* Waits at most `ms` for the sockets, and asks the operations again whose socket is
   ready. What is ready past `LOOKS` waits in the system for the next look. */
static void look(int ms) {
    static OVERLAPPED_ENTRY got[LOOKS];
    ULONG n = 0;
    if (g_tell) {
        UINT32 m = 0, k = 0;
        for (UINT32 j = 0; j < g_nnotices; j++) {
            struct watch* w = watch_of(g_notices[j].s);
            w->listed = 0;
            if (w->asked && !w->plain) g_notices[k] = notice(g_notices[j].s, w->on), k++;
        }
        g_nnotices = 0;
        DWORD e = g_tell(g_port, k, g_notices, ms < 0 ? INFINITE : (DWORD)ms, LOOKS, got, &m);
        static int said;
        if (e && e != WAIT_TIMEOUT && !said++) fprintf(stderr, "TELL says %lu of %u\n", e, k);
        for (UINT32 j = 0; j < m; j++) {
            if (got[j].lpOverlapped) {
                struct news* a = (struct news*)got[j].lpOverlapped;
                struct op* q = a->q;
                a->next = g_spare_news;
                g_spare_news = a;
                if (q) q->asked = NULL, again(q);
                continue;
            }
            sock_t s = (sock_t)got[j].lpCompletionKey;
            if (!s) continue;
            DWORD told = got[j].dwNumberOfBytesTransferred;
            uint8_t taken = 0;
            for (struct op *q = watch_of(s)->first, *next; q; q = next) {
                next = q->beside;
                uint8_t want = wants(q->events);
                if (!(told & (want | 0x44))) continue;
                taken |= want;
                again(q);
            }
            struct watch* w = watch_of(s);
            uint8_t off = told & w->on & (uint8_t)~(taken & TELL_BYTES);
            for (struct op* q = w->first; q; q = q->beside) off &= (uint8_t)~wants(q->events);
            if (off) w->on &= (uint8_t)~off, list(s, w);
        }
        return;
    }
    if (!GetQueuedCompletionStatusEx(g_port, got, LOOKS, &n, ms < 0 ? INFINITE : (DWORD)ms, FALSE)) return;
    for (ULONG k = 0; k < n; k++) {
        struct news* a = (struct news*)got[k].lpOverlapped;
        if (!a) {
            if (got[k].lpCompletionKey) told((sock_t)got[k].lpCompletionKey);
            continue;
        }
        struct op* q = a->q;
        a->next = g_spare_news;
        g_spare_news = a;
        if (!q) continue;
        q->asked = NULL;
        again(q);
    }
}
#else
/* The system told `said` of `s`. */
static void told(sock_t s, int said) {
    if (s == g_wake) rested();
    said = watch_of(s)->said |= said;
    for (struct op *q = watch_of(s)->first, *next; q; q = next) {
        next = q->beside;
        int mine = heard(said, q->events);
        if (!mine) continue;
        take(watch_of(s), mine);
        again(q);
    }
}

/* As on Windows. */
static void look(int ms) {
    static int asked;
    if (!asked) asked = 1, ask(g_wake, POLLIN, 0);
#ifdef __linux__
    static struct epoll_event got[LOOKS];
    int n = epoll_wait(g_news, got, LOOKS, ms);
    for (int k = 0; k < n; k++) {
        uint32_t e = got[k].events;
        told(got[k].data.fd, (e & EPOLLIN ? SAID_BYTES : 0) | (e & EPOLLOUT ? SAID_ROOM : 0) | (e & EPOLLERR ? SAID_WRONG : 0) | (e & EPOLLRDHUP ? SAID_END : 0) | (e & EPOLLHUP ? SAID_OVER : 0));
    }
#else
    static struct kevent got[LOOKS];
    struct timespec most = {ms / 1000, ms % 1000 * 1000000L};
    int n = kevent(g_news, NULL, 0, got, LOOKS, ms < 0 ? NULL : &most);
    for (int k = 0; k < n; k++) {
        int over = got[k].flags & EV_EOF;
        if (got[k].filter == EVFILT_READ)
            told((sock_t)got[k].ident, SAID_BYTES | (over ? SAID_END : 0));
        else
            told((sock_t)got[k].ident, SAID_ROOM | (over ? SAID_WRONG : 0));
    }
#endif
}
#endif

/* Asks the operations again whose time is over, once the soonest may be. */
static void overdue(void) {
    uint64_t now = vyrn_ms();
    if (!g_soonest || g_soonest > now) return;
    for (size_t k = g_nparked; k; k--)
        if (g_parked[k]->until && g_parked[k]->until <= now) again(g_parked[k]);
    g_soonest = 0;
    for (size_t k = 1; k <= g_nparked; k++) due(g_parked[k]->until);
}

/* Waits at most `ms`, for ever where that is negative, for a parked operation's
   socket or for a thread to finish one, and asks what is ready again. */
static void poll_parked(int64_t ms) {
    vyrn_say();
    LOCK();
    g_polling = 1;
    if (g_done_first) ms = 0;
    UNLOCK();
    if (g_soonest) {
        uint64_t now = vyrn_ms();
        int64_t left = g_soonest > now ? (int64_t)(g_soonest - now) : 0;
        if (ms < 0 || left < ms) ms = left;
    }
    look(ms > INT32_MAX ? INT32_MAX : (int)ms);
    LOCK();
    g_polling = 0;
    UNLOCK();
    overdue();
    LOCK();
    g_turns = g_ndone + TURNS;
    UNLOCK();
}

#ifdef _WIN32
static DWORD WINAPI work(LPVOID arg) {
#else
static void* work(void* arg) {
#endif
    (void)arg;
    LOCK();
    for (;;) {
        g_idle++;
        while (!g_todo) WORK_WAIT();
        g_idle--;
        struct op* q = g_todo;
        g_todo = q->then;
        g_wanted--;
        if (!g_todo) g_todo_end = &g_todo;
        UNLOCK();
        q->run(q);
        LOCK();
        q->stop = NULL;
        if (q->end) q->end(q->on);
        q->end = NULL;
        if (q->cancelled) {
            drop_op(q);
        } else {
            finished(q);
            if (g_polling) ring();
            DONE_SIGNAL();
        }
    }
    return 0;
}

/* Runs the packed `bytes` as operation `id`: `now`, where there is one, as far
   as it can, and `run` on a thread where that says so. */
void vyrn_op_start(int64_t id, const uint8_t* bytes, size_t len, int (*now)(struct op*), void (*run)(struct op*)) {
#ifdef _WIN32
    static int started;
    if (!started) {
        WSADATA w;
        WSAStartup(MAKEWORD(2, 2), &w);
        started = 1;
    }
#endif
    static int says;
    if (!says) says = !atexit(vyrn_say);
    struct op* q = calloc(1, sizeof *q);
    if (!q || !(q->bytes = malloc(len ? len : 1))) oom();
    memcpy(q->bytes, bytes, len);
    q->len = len;
    q->id = id;
    q->now = now;
    q->run = run;
    int how = step(q), spawn = 0;
    LOCK();
    q->before = g_last;
    *(g_last ? &g_last->next : &g_first) = q;
    g_last = q;
    if (how == OP_DONE) finished(q);
    if (how == OP_BLOCKS) {
        *g_todo_end = q;
        g_todo_end = &q->then;
        spawn = ++g_wanted > g_idle;
        WORK_SIGNAL();
    }
    UNLOCK();
    if (!spawn) return;
#ifdef _WIN32
    HANDLE t = CreateThread(NULL, 0, work, NULL, 0, NULL);
    if (!t) oom();
    CloseHandle(t);
#else
    pthread_t t;
    if (pthread_create(&t, NULL, work, NULL)) oom();
    pthread_detach(t);
#endif
}

/* Aborts operation `id`: its reply is never handed over. What came for it already
   goes to the next operation that asks for it. Returns whether `id` named
   one. */
int vyrn_op_cancel(int64_t id) {
    size_t of = 0;
    LOCK();
    struct op* q = g_last;
    while (q && q->id > id) q = q->before;
    int found = q && q->id == id;
    if (found) {
        landed(q);
        if (q->place) {
            unpark(q);
            drop_op(q);
        } else if (q->finished) {
            struct op** at = &g_done_first;
            while (*at != q) at = &(*at)->then;
            *at = q->then;
            if (!*at) g_done_end = at;
            g_ndone--;
            if (q->undo) {
                q->undo(q);
                of = q->of;
            }
            drop_op(q);
        } else {
            q->cancelled = 1;
            if (q->stop) q->stop(q->on);
        }
    }
    UNLOCK();
    if (of) vyrn_ops_again(of);
    return found;
}

/* The reply that finished first, waited for at most `ms` milliseconds, or
   until one finishes when `ms` is negative. Returns 1 with `*id` and `*reply`,
   which the caller frees; 0 when the time ran out or no operation runs. */
int vyrn_op_wait(int64_t ms, int64_t* id, uint8_t** reply, size_t* len) {
    uint64_t until = ms > 0 ? vyrn_ms() + (uint64_t)ms : 0;
    if (g_nparked && g_turns && !--g_turns) poll_parked(0);
    LOCK();
    for (int last = 0; g_first; ) {
        struct op* q = g_done_first;
        if (q) {
            g_done_first = q->then;
            if (!q->then) g_done_end = &g_done_first;
            g_ndone--;
            landed(q);
            UNLOCK();
            *id = q->id;
            *reply = q->reply.p;
            *len = q->reply.n;
            q->reply.p = NULL;
            drop_op(q);
            return 1;
        }
        if (last) break;
        if (ms > 0) {
            uint64_t now = vyrn_ms();
            ms = now < until ? (int64_t)(until - now) : 0;
        }
        last = ms == 0;
        if (g_nparked) {
            UNLOCK();
            poll_parked(ms);
            LOCK();
        } else if (ms) {
            DONE_WAIT(ms);
        }
    }
    UNLOCK();
    return 0;
}

static void shut(intptr_t s) {
    shutdown((sock_t)s, SHUT_BOTH);
}

static void closed(intptr_t s) {
    sock_close((sock_t)s);
}

int vyrn_op_on(struct op* q, sock_t s, int close) {
    return vyrn_op_blocks(q, shut, close ? closed : NULL, (intptr_t)s);
}

/* The operation of `vyrn_wait.fetch`, a page's request: no browser is here to
   send it. */
int vyrn_fetch_now(struct op* q) {
    field(&q->reply, "unreachable", 11);
    return OP_DONE;
}

void vyrn_fetch_run(struct op* q) {
    (void)q;
}
