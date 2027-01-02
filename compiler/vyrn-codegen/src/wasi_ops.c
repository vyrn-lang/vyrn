/* The operations of the native host and the event loop's wait for them,
   `vyrn_op_wait`, which hands their replies over in the order they finished. One
   that waits for a socket is parked: the event loop polls every parked one at
   once, so it costs no thread. One that blocks runs on a thread. The threads are
   kept: an operation takes one that is idle, and a new one only when none is.
   After a cancellation the operation's thread frees it. `vyrn-cli/src/ops.rs`
   and `poll.rs` do the same for the embedded engine. */
#ifdef _WIN32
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
/* The parked operations, which only the event loop's thread reaches. Row `k` of
   `g_polled` is what the operation `g_parked[k]` waits for; row 0 is the socket
   that ends a poll (`wake`). */
static struct op** g_parked;
static poll_t* g_polled;
static size_t g_nparked, g_capparked;
/* A socket that is connected to itself, from the first operation that waits,
   and whether the event loop polls. */
static sock_t g_wake = NO_SOCK;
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

void vyrn_sock_open(sock_t s) {
#ifdef _WIN32
    u_long on = 1;
    ioctlsocket(s, FIONBIO, &on);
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

static void open_wake(void) {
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

/* Parks `q`, which waits. */
static void park(struct op* q) {
    if (g_wake == NO_SOCK) open_wake();
    if (g_nparked + 1 >= g_capparked) {
        g_capparked = g_capparked ? g_capparked * 2 : 16;
        g_parked = realloc(g_parked, g_capparked * sizeof *g_parked);
        g_polled = realloc(g_polled, g_capparked * sizeof *g_polled);
        if (!g_parked || !g_polled) oom();
    }
    size_t k = q->place = ++g_nparked;
    g_parked[k] = q;
    g_polled[k].fd = q->at == NO_SOCK ? g_wake : q->at;
    g_polled[k].events = q->at == NO_SOCK ? 0 : q->events;
    g_polled[k].revents = 0;
}

/* Takes `q` from its place, which the last one gets. */
static void unpark(struct op* q) {
    size_t k = q->place;
    g_parked[k] = g_parked[g_nparked];
    g_parked[k]->place = k;
    g_polled[k] = g_polled[g_nparked--];
    q->place = 0;
}

/* Runs `q` as far as it can. */
static int step(struct op* q) {
    q->at = NO_SOCK;
    q->until = 0;
    int how = q->now ? q->now(q) : OP_BLOCKS;
    q->began = 1;
    if (how == OP_WAITS) park(q);
    return how;
}

/* Asks the parked `q` again. Returns whether it finished. */
static int again(struct op* q) {
    unpark(q);
    if (step(q) != OP_DONE) return 0;
    LOCK();
    finished(q);
    UNLOCK();
    return 1;
}

void vyrn_ops_again(size_t of) {
    for (size_t k = g_nparked; k; k--)
        if (g_parked[k]->of == of) again(g_parked[k]);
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

/* How many operations one look at the last poll's rows finishes. With a thousand
   connections ready at once, a new connection or a timer waits for this many answers,
   not for a thousand. A smaller number costs speed: a client that waits for each
   small batch sleeps in between, and waking it makes each send dearer. */
#define LOOKS 128
/* The rows up to this one were not looked at since the last poll. A row that moves
   down into them was looked at, or came later: it waits for nothing that came. */
static size_t g_look;

/* Asks the operations again that the last poll found ready or whose time is over,
   until `LOOKS` finished. Returns how many did. */
static size_t look(void) {
    size_t done = 0;
    uint64_t now = vyrn_ms();
    if (g_look > g_nparked) g_look = g_nparked;
    while (g_look && done < LOOKS) {
        size_t k = g_look--;
        struct op* q = g_parked[k];
        int came = g_polled[k].revents != 0;
        g_polled[k].revents = 0;
        if (came || (q->until && q->until <= now)) done += again(q);
    }
    if (done) {
        LOCK();
        g_turns = g_ndone + TURNS;
        UNLOCK();
    }
    return done;
}

/* Waits at most `ms`, for ever where that is negative, for a parked operation's
   socket or for a thread to finish one, and asks what is ready again. */
static void poll_parked(int64_t ms) {
    if (look()) return;
    vyrn_say();
    LOCK();
    g_polling = 1;
    if (g_done_first) ms = 0;
    UNLOCK();
    uint64_t now = vyrn_ms();
    for (size_t k = 1; k <= g_nparked; k++) {
        uint64_t until = g_parked[k]->until;
        if (!until) continue;
        int64_t left = until > now ? (int64_t)(until - now) : 0;
        if (ms < 0 || left < ms) ms = left;
    }
    g_polled[0].fd = g_wake;
    g_polled[0].events = POLLIN;
    int n = sock_poll(g_polled, (unsigned)(g_nparked + 1), ms > INT32_MAX ? INT32_MAX : (int)ms);
    LOCK();
    g_polling = 0;
    UNLOCK();
    if (n > 0 && g_polled[0].revents) {
        char b[64];
        while (recv(g_wake, b, sizeof b, 0) > 0) {
        }
    }
    if (n <= 0)
        for (size_t k = 1; k <= g_nparked; k++) g_polled[k].revents = 0;
    g_look = g_nparked;
    if (look()) return;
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
            if (g_polling) send(g_wake, "", 1, SEND_FLAGS);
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
    /* How many threads there are; none ends. Where the system gives no more, the
       next one that is free takes the operation. */
    static size_t threads;
#ifdef _WIN32
    HANDLE t = CreateThread(NULL, 0, work, NULL, 0, NULL);
    int refused = !t;
    if (t) CloseHandle(t);
#else
    pthread_t t;
    int refused = pthread_create(&t, NULL, work, NULL);
    if (!refused) pthread_detach(t);
#endif
    if (!refused)
        threads++;
    else if (!threads)
        oom();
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
