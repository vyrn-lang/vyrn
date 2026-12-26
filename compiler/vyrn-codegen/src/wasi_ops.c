/* The operations of the native host that block: each runs on a
   thread, and `vyrn_op_wait` hands the replies to the event loop in the order
   they finished. The threads are kept: an operation takes one that is idle, and
   a new one only when none is, so a server starts no thread per request. After a
   cancellation the operation's thread frees it. */
#ifdef _WIN32
static SRWLOCK g_lock = SRWLOCK_INIT;
static CONDITION_VARIABLE g_done = CONDITION_VARIABLE_INIT;
#define LOCK() AcquireSRWLockExclusive(&g_lock)
#define UNLOCK() ReleaseSRWLockExclusive(&g_lock)
static CONDITION_VARIABLE g_work = CONDITION_VARIABLE_INIT;
#define WORK_WAIT() SleepConditionVariableSRW(&g_work, &g_lock, INFINITE, 0)
#define WORK_SIGNAL() WakeConditionVariable(&g_work)
#define DONE_SIGNAL() WakeAllConditionVariable(&g_done)
#else
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_done = PTHREAD_COND_INITIALIZER;
#define LOCK() pthread_mutex_lock(&g_lock)
#define UNLOCK() pthread_mutex_unlock(&g_lock)
static pthread_cond_t g_work = PTHREAD_COND_INITIALIZER;
#define WORK_WAIT() pthread_cond_wait(&g_work, &g_lock)
#define WORK_SIGNAL() pthread_cond_signal(&g_work)
#define DONE_SIGNAL() pthread_cond_broadcast(&g_done)
#endif
/* The operations not yet handed to the event loop, in start order. */
static struct op* g_flying;
static uint64_t g_finished;
/* The operations no thread took yet, in start order, and the threads that
   wait for one. */
static struct op *g_todo, **g_todo_end = &g_todo;
static uint32_t g_idle, g_wanted;

void vyrn_ops_lock(void) {
    LOCK();
}

void vyrn_ops_unlock(void) {
    UNLOCK();
}

int vyrn_op_blocks(struct op* q, void (*stop)(intptr_t), void (*end)(intptr_t), intptr_t on) {
    LOCK();
    q->stop = stop;
    q->end = end;
    q->on = on;
    int cancelled = q->cancelled;
    UNLOCK();
    return !cancelled;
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

static void drop_op(struct op* q) {
    free(q->bytes);
    free(q->reply.p);
    free(q);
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
        g_todo = q->todo;
        g_wanted--;
        if (!g_todo) g_todo_end = &g_todo;
        UNLOCK();
        q->run(q);
        LOCK();
        q->stop = NULL;
        if (q->end) q->end(q->on);
        if (q->cancelled) {
            drop_op(q);
        } else {
            q->finished = ++g_finished;
            DONE_SIGNAL();
        }
    }
    return 0;
}

/* Runs the packed `bytes` as operation `id` with `run`. `now`, where there is
   one, answers first and says whether it could without waiting: such an
   operation costs no thread. */
void vyrn_op_start(int64_t id, const uint8_t* bytes, size_t len, int (*now)(struct op*), void (*run)(struct op*)) {
#ifdef _WIN32
    static int started;
    if (!started) {
        WSADATA w;
        WSAStartup(MAKEWORD(2, 2), &w);
        started = 1;
    }
#endif
    struct op* q = calloc(1, sizeof *q);
    if (!q || !(q->bytes = malloc(len ? len : 1))) oom();
    memcpy(q->bytes, bytes, len);
    q->len = len;
    q->id = id;
    q->run = run;
    int done = now && now(q);
    LOCK();
    struct op** at = &g_flying;
    while (*at) at = &(*at)->next;
    *at = q;
    if (done) {
        q->finished = ++g_finished;
        UNLOCK();
        return;
    }
    *g_todo_end = q;
    g_todo_end = &q->todo;
    int spawn = ++g_wanted > g_idle;
    WORK_SIGNAL();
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

/* Aborts operation `id`: its reply is never handed over. Returns whether `id`
   named one. */
int vyrn_op_cancel(int64_t id) {
    int found = 0;
    LOCK();
    for (struct op** at = &g_flying; *at; at = &(*at)->next) {
        struct op* q = *at;
        if (q->id != id) continue;
        *at = q->next;
        found = 1;
        if (q->finished) {
            drop_op(q);
        } else {
            q->cancelled = 1;
            if (q->stop) q->stop(q->on);
        }
        break;
    }
    UNLOCK();
    return found;
}

/* The reply that finished first, waited for at most `ms` milliseconds, or
   until one finishes when `ms` is negative. Returns 1 with `*id` and `*reply`,
   which the caller frees; 0 when the time ran out or no operation runs. */
int vyrn_op_wait(int64_t ms, int64_t* id, uint8_t** reply, size_t* len) {
#ifndef _WIN32
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    if (ms > 0) {
        until.tv_sec += (time_t)(ms / 1000);
        until.tv_nsec += (long)(ms % 1000) * 1000000L;
        if (until.tv_nsec >= 1000000000L) until.tv_sec++, until.tv_nsec -= 1000000000L;
    }
#else
    ULONGLONG until = GetTickCount64() + (ULONGLONG)(ms > 0 ? ms : 0);
#endif
    LOCK();
    for (;;) {
        if (!g_flying) break;
        struct op** best = NULL;
        for (struct op** at = &g_flying; *at; at = &(*at)->next)
            if ((*at)->finished && (!best || (*at)->finished < (*best)->finished)) best = at;
        if (best) {
            struct op* q = *best;
            *best = q->next;
            UNLOCK();
            *id = q->id;
            *reply = q->reply.p;
            *len = q->reply.n;
            free(q->bytes);
            free(q);
            return 1;
        }
        if (ms == 0) break;
#ifdef _WIN32
        ULONGLONG now = GetTickCount64();
        if (ms > 0 && now >= until) break;
        SleepConditionVariableSRW(&g_done, &g_lock, ms < 0 ? INFINITE : (DWORD)(until - now), 0);
#else
        if (ms < 0)
            pthread_cond_wait(&g_done, &g_lock);
        else if (pthread_cond_timedwait(&g_done, &g_lock, &until))
            break;
#endif
    }
    UNLOCK();
    return 0;
}
