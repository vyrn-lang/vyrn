/* The module's sockets for the native host: the operations it starts through
   `vyrn_wait.socket`, which `std/sockets` packs. The driver links this object only
   into a program whose module imports that function; `wasi_host.c` calls it as an
   operation of `VYRN_OPS`.

   It does what `vyrn-cli/src/sockets.rs` does for the embedded engine, which says
   what each operation takes and answers. No socket blocks: an operation that has
   to wait says for what (`wait_for`), and the event loop asks it again when that
   came. Only the event loop's thread reaches the table of sockets. */
#ifndef _WIN32
#include <netinet/tcp.h>
#include <sys/un.h>
#else
/* `afunix.h`, which not every SDK has. */
struct sockaddr_un {
    ADDRESS_FAMILY sun_family;
    char sun_path[108];
};
#endif

/* How long a closed connection is read on, and how long without a byte; how
   long an operation waits where the system can say no time. Milliseconds. */
#define LINGER 2000
#define SILENCE 500
#define PAUSE 10
/* How many pieces of 4 KiB a closed connection reads before the others get their
   turn: a client that sends faster than that ends no such loop. */
#define GULPS 16
/* The most bytes one send takes. Windows takes all it is given while there is any
   room, and a write then shows nothing of how the other side reads. */
#ifdef _WIN32
#define PIECE (1u << 16)
#else
#define PIECE (1u << 30)
#endif
/* The most bytes one read answers, and the largest datagram. */
#define MOST (1 << 20)
#define DATAGRAM (1 << 16)

enum kind { FREE, STREAM, LISTENER, DATAGRAMS };

/* A socket the module holds. Its number is its row in the low bits and how many
   came before it in the rest, so no number comes twice. */
struct held {
    size_t id;
    enum kind kind;
    sock_t s;
    char* file; /* what a Unix listener leaves behind */
    /* A connection's writes that wait, in start order, by `then`: the first goes
       on, so the bytes of two never mix. */
    struct op* writes;
    /* What came for a cancelled operation: a connection's bytes, or a listener's
       connections, each a field that holds the reply of its accept. */
    struct buf back;
    size_t patience; /* how long a write may move no byte in milliseconds, 0 for ever */
    int last; /* whether the module takes no more input of it */
};
#define ROWS 24
static struct held* g_held;
static size_t g_nheld, g_serial;
/* A row that is free, and those after it, by `id`. */
static size_t g_spare;
static int g_listened;
/* What the last read answered lies here before it is copied. */
static char* g_buffer;

int vyrn_serving(void) {
    return g_listened;
}

static void answer(struct op* q, const char* s) {
    field(&q->reply, s, strlen(s));
}

static void answer_number(struct op* q, size_t n) {
    char num[24];
    snprintf(num, sizeof num, "%zu", n);
    answer(q, num);
}

static int ok(struct op* q) {
    answer(q, "ok");
    return OP_DONE;
}

static int refuse(struct op* q, const char* word, const char* why) {
    q->reply.n = 0;
    answer(q, "error");
    answer(q, word);
    answer(q, why);
    return OP_DONE;
}

static int gone(struct op* q) {
    return refuse(q, "closed", "the socket is closed");
}

/* The error `e` of the system as a reply. */
static int failed_as(struct op* q, int e) {
    const char* word = "other";
#ifdef _WIN32
#define SAYS(name) WSA##name
    char why[160];
    if (!FormatMessageA(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, (DWORD)e, 0, why, sizeof why, NULL))
        snprintf(why, sizeof why, "socket error %d", e);
    why[strcspn(why, "\r\n")] = 0;
#else
#define SAYS(name) name
    const char* why = strerror(e);
    /* A path with no socket behind it has no server either. */
    if (e == ENOENT) word = "refused";
    if (e == EPIPE) word = "closed";
    if (e == EPERM) word = "denied";
#endif
    if (e == SAYS(ECONNREFUSED)) word = "refused";
    if (e == SAYS(ECONNRESET) || e == SAYS(ECONNABORTED) || e == SAYS(ENOTCONN)) word = "closed";
    if (e == SAYS(EADDRINUSE)) word = "inUse";
    if (e == SAYS(EACCES)) word = "denied";
    if (e == SAYS(EHOSTUNREACH) || e == SAYS(ENETUNREACH) || e == SAYS(ETIMEDOUT)) word = "unreachable";
    return refuse(q, word, why);
}

static int sock_error(void) {
#ifdef _WIN32
    return WSAGetLastError();
#else
    return errno;
#endif
}

static int failed(struct op* q) {
    return failed_as(q, sock_error());
}

/* `q` waits for `events` on `s`. */
static int wait_for(struct op* q, sock_t s, short events) {
    q->at = s;
    q->events = events;
    return OP_WAITS;
}

static int is(struct span s, const char* word) {
    return s.n == strlen(word) && !memcmp(s.p, word, s.n);
}

/* `s` as a string of the C library, in `out`. */
static int text(struct span s, char* out, size_t cap) {
    if (s.n >= cap || memchr(s.p, 0, s.n)) return 0;
    memcpy(out, s.p, s.n);
    out[s.n] = 0;
    return 1;
}

static size_t number(struct span s) {
    size_t n = 0;
    for (size_t k = 0; k < s.n; k++) {
        if (s.p[k] < '0' || s.p[k] > '9' || n > (SIZE_MAX - 9) / 10) return 0;
        n = n * 10 + (size_t)(s.p[k] - '0');
    }
    return n;
}

static size_t hold(enum kind kind, sock_t s) {
    if (!g_spare) {
        size_t n = g_nheld ? g_nheld * 2 : 16;
        g_held = realloc(g_held, n * sizeof *g_held);
        if (!g_held) oom();
        for (size_t k = g_nheld; k < n; k++) g_held[k] = (struct held){k + 1 < n ? k + 2 : 0, FREE, NO_SOCK, NULL, NULL, {0}, 0, 0};
        g_spare = g_nheld + 1;
        g_nheld = n;
    }
    size_t row = g_spare - 1;
    struct held* h = &g_held[row];
    g_spare = h->id;
    h->id = ++g_serial << ROWS | row;
    h->kind = kind;
    h->s = s;
    h->writes = NULL;
    h->patience = 0;
    h->last = 0;
    return h->id;
}

static struct held* find(size_t id, enum kind kind) {
    size_t row = id & (((size_t)1 << ROWS) - 1);
    struct held* h = row < g_nheld ? &g_held[row] : NULL;
    return h && h->kind != FREE && h->id == id && (kind == FREE || h->kind == kind) ? h : NULL;
}

static void let_go(struct held* h) {
    size_t row = (size_t)(h - g_held);
    free(h->back.p);
    h->back = (struct buf){0};
    h->kind = FREE;
    h->id = g_spare;
    g_spare = row + 1;
}

/* An address of any family. */
union address {
    struct sockaddr any;
    struct sockaddr_in v4;
    struct sockaddr_in6 v6;
    struct sockaddr_un un;
    struct sockaddr_storage all;
};

/* The address of the fields `f`, a host as digits and a port or a path and no
   port. Returns its length, 0 with the refusal in `q` where it is none. The C library
   takes more: it reads the ports 65616 and -65456 as 80 and the host `2130706433` as
   127.0.0.1. */
static socklen_t address(struct op* q, struct span host, struct span port, union address* a) {
    memset(a, 0, sizeof *a);
    if (!port.n) {
        /* Linux listens at an empty path too, where no file says who may connect. */
        if (!host.n || !text(host, a->un.sun_path, sizeof a->un.sun_path))
            return refuse(q, "other", "a socket's path is not empty, short and without NUL"), 0;
        if (!vyrn_reaches(a->un.sun_path))
            return refuse(q, "other", "the socket's path leaves the folder this program is locked into"), 0;
        a->un.sun_family = AF_UNIX;
        return sizeof a->un;
    }
    char h[80], p[8];
    struct in_addr four;
    struct addrinfo hints = {0}, *ai = NULL;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_NUMERICHOST | AI_NUMERICSERV;
    if (!text(host, h, sizeof h) || !text(port, p, sizeof p) ||
        p[strspn(p, "0123456789")] || number(port) > 65535 ||
        (!strchr(h, ':') && inet_pton(AF_INET, h, &four) != 1) || getaddrinfo(h, p, &hints, &ai) || !ai)
        return refuse(q, "other", "that is no address"), 0;
    socklen_t n = (socklen_t)ai->ai_addrlen;
    memcpy(a, ai->ai_addr, n);
    freeaddrinfo(ai);
    return n;
}

/* `a` as its host and its port in the reply, or its host alone where `q` looks up
   a name. The two are empty for a Unix socket's. An IPv4 address that is written as
   an IPv6 one is IPv4. */
static void named(struct op* q, union address* a, socklen_t n, int alone) {
    char h[80] = "", p[8] = "";
    if (a->any.sa_family == AF_INET6 && IN6_IS_ADDR_V4MAPPED(&a->v6.sin6_addr)) {
        struct sockaddr_in v4 = {0};
        v4.sin_family = AF_INET;
        v4.sin_port = a->v6.sin6_port;
        memcpy(&v4.sin_addr, (const char*)&a->v6.sin6_addr + 12, 4);
        a->v4 = v4;
        n = sizeof v4;
    }
    if (a->any.sa_family == AF_INET || a->any.sa_family == AF_INET6)
        getnameinfo(&a->any, n, h, sizeof h, p, sizeof p, NI_NUMERICHOST | NI_NUMERICSERV);
    answer(q, h);
    if (!alone) answer(q, p);
}

/* The number in field 1 of a reply. */
static size_t opened(const uint8_t* reply, size_t n) {
    struct span* f;
    size_t id = fields(reply, n, &f) > 1 ? number(f[1]) : 0;
    free(f);
    return id;
}

/* Deletes the file a Unix listener made. */
static void unlisten(const char* file) {
#ifdef _WIN32
    /* The path is UTF-8, and `remove` reads the machine's code page. */
    WCHAR wide[sizeof ((struct sockaddr_un*)0)->sun_path];
    if (MultiByteToWideChar(CP_UTF8, 0, file, -1, wide, sizeof wide / sizeof *wide)) DeleteFileW(wide);
#else
    remove(file);
#endif
}

/* Nobody knows the number of a socket that a cancelled operation opened. */
static void close_number(size_t id) {
    struct held* h = find(id, FREE);
    if (!h) return;
    sock_close(h->s);
    if (h->file) {
        unlisten(h->file);
        free(h->file);
        h->file = NULL;
    }
    let_go(h);
}

static void undo_open(struct op* q) {
    close_number(opened(q->reply.p, q->reply.n));
}

/* The next accept takes the connection. */
static void undo_accept(struct op* q) {
    struct held* l = find(q->of, LISTENER);
    if (l) field(&l->back, q->reply.p, q->reply.n);
    else undo_open(q);
}

/* The bytes go back to their connection. */
static void undo_read(struct op* q) {
    struct held* h = find(q->of, STREAM);
    struct span* f;
    if (fields(q->reply.p, q->reply.n, &f) > 1 && h) {
        struct buf all = {0};
        put(&all, f[1].p, f[1].n);
        put(&all, h->back.p, h->back.n);
        free(h->back.p);
        h->back = all;
    }
    free(f);
}

static void close_held(intptr_t s) {
    sock_close((sock_t)s);
}

/* No packet waits for the next one's bytes. A Unix socket has no such switch. */
static void no_delay(sock_t s) {
    int on = 1;
    setsockopt(s, IPPROTO_TCP, TCP_NODELAY, (const char*)&on, sizeof on);
}

/* Whether `s` is connected to itself: the system gave it the port it asked for,
   where nothing listens, as its own. */
static int to_itself(sock_t s) {
    union address own = {0}, peer = {0};
    socklen_t n = sizeof own, m = sizeof peer;
    return !getsockname(s, &own.any, &n) && !getpeername(s, &peer.any, &m) && own.any.sa_family != AF_UNIX &&
           n == m && !memcmp(&own, &peer, n);
}

static int op_connect(struct op* q, struct span* f) {
    union address a;
    socklen_t n = address(q, f[1], f[2], &a);
    if (!n) return OP_DONE;
    if (!q->began) {
        sock_t s = socket(a.any.sa_family, SOCK_STREAM, 0);
        if (s == NO_SOCK) return failed(q);
        vyrn_sock_open(s);
        q->on = (intptr_t)s;
        q->end = close_held;
    }
    sock_t s = (sock_t)q->on;
    /* A connect that failed says so here; asking again says whether one that
       began is done. */
    int e = 0;
    socklen_t size = sizeof e;
    getsockopt(s, SOL_SOCKET, SO_ERROR, (char*)&e, &size);
    if (e) return failed_as(q, e);
    if (connect(s, &a.any, n)) {
        e = sock_error();
#ifdef _WIN32
        /* An older Windows says WSAEINVAL for a connect that goes on. */
        int goes_on = e == WSAEWOULDBLOCK || e == WSAEALREADY || e == WSAEINPROGRESS || e == WSAEINVAL;
        int done = e == WSAEISCONN;
#else
        if (e == EAGAIN && a.any.sa_family == AF_UNIX) {
            /* The server has too many connections waiting. */
            q->until = vyrn_ms() + PAUSE;
            return OP_WAITS;
        }
        int goes_on = e == EINPROGRESS || e == EALREADY || e == EINTR || e == EAGAIN;
        int done = e == EISCONN;
#endif
        if (goes_on) return wait_for(q, s, POLLOUT);
        if (!done) return failed_as(q, e);
    }
    if (to_itself(s)) return refuse(q, "refused", "nothing listens there");
    q->end = NULL;
    q->undo = undo_open;
    if (a.any.sa_family != AF_UNIX) no_delay(s);
    ok(q);
    answer_number(q, hold(STREAM, s));
    return OP_DONE;
}

/* Listens at the address of `f`, or takes its port for datagrams. The reply names
   the port, which the system chose where the module asked for 0. */
static int op_open(struct op* q, struct span* f, enum kind kind) {
    union address a;
    socklen_t n = address(q, f[1], f[2], &a);
    if (!n) return OP_DONE;
    sock_t s = socket(a.any.sa_family, kind == LISTENER ? SOCK_STREAM : SOCK_DGRAM, 0);
    if (s == NO_SOCK) return failed(q);
    vyrn_sock_open(s);
#ifndef _WIN32
    /* A port whose last connections still close is free. On Windows the option
       would let a second program take a port that is in use. */
    int on = 1;
    if (kind == LISTENER) setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on);
#endif
    if (bind(s, &a.any, n) || (kind == LISTENER && listen(s, SOMAXCONN))) {
        failed(q);
        sock_close(s);
        return OP_DONE;
    }
    q->undo = undo_open;
    size_t port = 0, id = hold(kind, s);
    if (a.any.sa_family == AF_UNIX) {
        char* file = malloc(f[1].n + 1);
        if (!file) oom();
        text(f[1], file, f[1].n + 1);
        find(id, kind)->file = file;
    } else if (!getsockname(s, &a.any, &n)) {
        port = ntohs(a.any.sa_family == AF_INET6 ? a.v6.sin6_port : a.v4.sin_port);
    }
    if (kind == LISTENER) g_listened = 1;
    ok(q);
    answer_number(q, id);
    answer_number(q, port);
    return OP_DONE;
}

static int op_accept(struct op* q, size_t patience) {
    if (q->sent) return failed_as(q, (int)q->sent);
    struct held* h = find(q->of, LISTENER);
    if (!h) return gone(q);
    struct span* back;
    if (fields(h->back.p, h->back.n, &back)) {
        const uint8_t* rest = back[0].p + back[0].n;
        put(&q->reply, back[0].p, back[0].n);
        h->back.n -= (size_t)(rest - h->back.p);
        memmove(h->back.p, rest, h->back.n);
        free(back);
        q->undo = undo_accept;
        return OP_DONE;
    }
    union address a;
    memset(&a, 0, sizeof a);
    socklen_t n = sizeof a;
    sock_t s = accept(h->s, &a.any, &n);
    if (s == NO_SOCK) {
        int e = sock_error();
#ifdef _WIN32
        int left = e == WSAECONNRESET;
#else
        int left = e == ECONNABORTED;
#endif
        /* A client that left already is none. */
        if (left || vyrn_sock_waits()) return wait_for(q, h->s, POLLIN);
        /* Out of descriptors: the module asks again, but not at once. */
        q->sent = (size_t)e;
        q->until = vyrn_ms() + PAUSE;
        return OP_WAITS;
    }
    vyrn_sock_open(s);
    if (a.any.sa_family == AF_INET || a.any.sa_family == AF_INET6) no_delay(s);
    size_t id = hold(STREAM, s);
    find(id, STREAM)->patience = patience;
    q->undo = undo_accept;
    ok(q);
    answer_number(q, id);
    named(q, &a, n, 0);
    return OP_DONE;
}

/* `g_buffer`, for a read of at most `most` bytes. */
static char* room(size_t most) {
    static size_t cap;
    if (cap < most) {
        free(g_buffer);
        if (!(g_buffer = malloc(cap = most))) oom();
    }
    return g_buffer;
}

static int op_read(struct op* q, size_t most) {
    struct held* h = find(q->of, STREAM);
    if (!h) return gone(q);
    if (!most || most > MOST) most = MOST;
    q->undo = undo_read;
    if (h->back.n) {
        size_t k = h->back.n < most ? h->back.n : most;
        ok(q);
        field(&q->reply, h->back.p, k);
        h->back.n -= k;
        memmove(h->back.p, h->back.p + k, h->back.n);
        return OP_DONE;
    }
    char* b = room(most);
    int n = (int)recv(h->s, b, (int)most, 0);
    if (n < 0) {
        if (vyrn_sock_waits()) return wait_for(q, h->s, POLLIN);
        q->undo = NULL;
        return failed(q);
    }
    if ((size_t)n == most) vyrn_sock_more(h->s);
    ok(q);
    field(&q->reply, b, (size_t)n);
    return OP_DONE;
}

/* The write `op` waits no more: it is done or cancelled. The next one is due. */
static void leave_writes(intptr_t op) {
    struct op* q = (struct op*)op;
    struct held* h = find(q->of, STREAM);
    for (struct op** at = h ? &h->writes : NULL; at && *at; at = &(*at)->then)
        if (*at == q) {
            *at = q->then;
            break;
        }
    if (h && h->writes) vyrn_op_due(h->writes);
    q->end = NULL;
}

static int op_write(struct op* q, struct span b) {
    struct held* h = find(q->of, STREAM);
    if (!h) return gone(q);
    int turn = !h->writes || h->writes == q, first = turn, bad = 0;
    size_t before = q->sent;
    while (turn && !bad && q->sent < b.n) {
        size_t left = b.n - q->sent;
        int n = (int)send(h->s, (const char*)b.p + q->sent, (int)(left > PIECE ? PIECE : left), SEND_FLAGS);
        if (n >= 0)
            q->sent += (size_t)n;
        else if (vyrn_sock_waits())
            turn = 0;
        else
            bad = sock_error();
    }
    if (turn) {
        if (q->end) leave_writes((intptr_t)q);
        return bad ? failed_as(q, bad) : ok(q);
    }
    if (!q->end) {
        struct op** at = &h->writes;
        while (*at) at = &(*at)->then;
        q->then = NULL;
        *at = q;
        q->on = (intptr_t)q;
        q->end = leave_writes;
    }
    /* Only the first watches the socket: another would be woken for room it may
       not use. */
    if (!first) return OP_WAITS;
    if (h->patience) {
        uint64_t now = vyrn_ms();
        if (!q->deadline || q->sent > before) q->deadline = now + h->patience;
        if (now >= q->deadline) {
            leave_writes((intptr_t)q);
            return refuse(q, "closed", "the other side takes no more bytes");
        }
        q->until = q->deadline;
    }
    return wait_for(q, h->s, POLLOUT);
}

/* Says that no more bytes follow, once the writes that wait are out. */
static int op_finish(struct op* q) {
    int how = op_write(q, (struct span){(const uint8_t*)"", 0});
    struct held* h = find(q->of, STREAM);
    return how == OP_WAITS || !h || !shutdown(h->s, SHUT_SEND) ? how : (q->reply.n = 0, failed(q));
}

/* Sends the bytes of `b`, then reads what the other side says to them, or `late`
   after `ms` without a byte. The read counts from the last byte sent. */
static int op_exchange(struct op* q, size_t ms, struct span b) {
    if (!q->wrote) {
        if (b.n) {
            int how = op_write(q, b);
            /* A reply longer than `ok`'s four bytes says why the write failed. */
            if (how == OP_WAITS || q->reply.n > 4) return how;
            q->reply.n = 0;
        }
        q->wrote = 1;
        q->deadline = vyrn_ms() + ms;
        /* What was sent would lie in the caches' way until the next request comes. */
        free(q->bytes);
        free(q->f);
        q->bytes = NULL;
        q->f = NULL;
        struct held* h = find(q->of, STREAM);
        if (b.n && h && !h->last && !h->back.n) {
            /* The other side answers these bytes, so nothing came yet. */
            q->until = q->deadline;
            return wait_for(q, h->s, POLLIN);
        }
    }
    struct held* h = find(q->of, STREAM);
    if (h && h->last) {
        ok(q);
        field(&q->reply, "", 0);
        return OP_DONE;
    }
    int how = op_read(q, 0);
    if (how != OP_WAITS) return how;
    if (vyrn_ms() >= q->deadline) {
        answer(q, "late");
        return OP_DONE;
    }
    q->until = q->deadline;
    return how;
}

static int op_receive(struct op* q) {
    struct held* h = find(q->of, DATAGRAMS);
    if (!h) return gone(q);
    char* b = room(DATAGRAM);
    union address a;
    memset(&a, 0, sizeof a);
    socklen_t size = sizeof a;
    int n = (int)recvfrom(h->s, b, DATAGRAM, 0, &a.any, &size);
#ifdef _WIN32
    /* Windows says here that an earlier datagram reached nobody. */
    if (n < 0 && WSAGetLastError() == WSAECONNRESET) return wait_for(q, h->s, POLLIN);
#endif
    if (n < 0) return vyrn_sock_waits() ? wait_for(q, h->s, POLLIN) : failed(q);
    ok(q);
    named(q, &a, size, 0);
    field(&q->reply, b, (size_t)n);
    return OP_DONE;
}

static int op_send(struct op* q, struct span* f) {
    struct held* h = find(q->of, DATAGRAMS);
    if (!h) return gone(q);
    union address a;
    socklen_t n = address(q, f[2], f[3], &a);
    if (!n) return OP_DONE;
    /* A full queue drops a datagram, as the network may. */
    if (sendto(h->s, (const char*)f[4].p, (int)f[4].n, SEND_FLAGS, &a.any, n) < 0 && !vyrn_sock_waits()) return failed(q);
    return ok(q);
}

/* Reads a closed connection to its end: a client that still sends, such as a body
   that was refused, reads the answer before it sees the end. The system resets a
   connection closed with bytes unread. */
static int linger(struct op* q) {
    sock_t s = (sock_t)q->on;
    char b[4096];
    uint64_t now = vyrn_ms();
    int came = !q->began, n = 1;
    if (came) q->deadline = now + LINGER;
    if (now >= q->deadline) return ok(q);
    for (int k = 0; k < GULPS && (n = (int)recv(s, b, sizeof b, 0)) > 0; k++) came = 1;
    if (!n || !came || (n < 0 && !vyrn_sock_waits())) return ok(q);
    q->until = now + SILENCE < q->deadline ? now + SILENCE : q->deadline;
    return wait_for(q, s, POLLIN);
}

/* Ends the socket. What waits on its number ends as closed. */
static int op_close(struct op* q) {
    if (q->began) return linger(q);
    struct held* h = find(q->of, FREE);
    if (!h) return gone(q);
    struct held was = *h;
    h->back = (struct buf){0};
    let_go(h);
    if (was.kind == LISTENER) {
        struct span* back;
        size_t n = fields(was.back.p, was.back.n, &back);
        for (size_t k = 0; k < n; k++) close_number(opened(back[k].p, back[k].n));
        free(back);
    }
    free(was.back.p);
    vyrn_ops_again(q->of);
    if (was.kind == STREAM) {
        shutdown(was.s, SHUT_SEND);
        q->on = (intptr_t)was.s;
        q->end = close_held;
        q->of = 0;
        return linger(q);
    }
    sock_close(was.s);
    if (was.file) {
        unlisten(was.file);
        free(was.file);
        h->file = NULL;
    }
    return ok(q);
}

/* Adds the addresses of the host in `f` to the reply, in the system's order. */
static void lookup(struct op* q, struct span* f) {
    char host[256] = "";
    struct addrinfo hints = {0}, *ai = NULL;
    hints.ai_socktype = SOCK_STREAM;
    int e = text(f[1], host, sizeof host) ? getaddrinfo(host, NULL, &hints, &ai) : EAI_NONAME;
    if (e || !ai) {
        char why[400];
        snprintf(why, sizeof why, "%.255s: %s", host, gai_strerror(e));
        refuse(q, "noHost", why);
        return;
    }
    ok(q);
    for (struct addrinfo* a = ai; a; a = a->ai_next) {
        int twice = 0;
        for (struct addrinfo* b = ai; b != a; b = b->ai_next)
            twice |= b->ai_addrlen == a->ai_addrlen && !memcmp(b->ai_addr, a->ai_addr, a->ai_addrlen);
        if (twice) continue;
        union address one = {0};
        memcpy(&one, a->ai_addr, a->ai_addrlen);
        named(q, &one, (socklen_t)a->ai_addrlen, 1);
    }
    freeaddrinfo(ai);
}

static int step_on(struct op* q, struct span* f, size_t nf) {
    if (nf == 2 && is(f[0], "lookup")) {
        /* An address is its own: only a name may block. */
        union address a;
        socklen_t n = address(q, f[1], (struct span){(const uint8_t*)"0", 1}, &a);
        if (!n) {
            q->reply.n = 0;
            return OP_BLOCKS;
        }
        ok(q);
        named(q, &a, n, 1);
        return OP_DONE;
    }
    if (nf == 3 && is(f[0], "connect")) return op_connect(q, f);
    if (nf == 3 && is(f[0], "listen")) return op_open(q, f, LISTENER);
    if (nf == 3 && is(f[0], "bind")) return op_open(q, f, DATAGRAMS);
    /* Only a command that hosts a module has one. */
    if (nf && is(f[0], "door")) return answer(q, "none"), OP_DONE;
    if (nf < 2) return refuse(q, "other", "no operation");
    if (!q->began) q->of = number(f[1]);
    if (is(f[0], "accept")) return op_accept(q, nf > 2 ? number(f[2]) : 0);
    if (is(f[0], "read")) return op_read(q, nf > 2 ? number(f[2]) : 0);
    if (nf > 2 && is(f[0], "write")) return op_write(q, f[2]);
    if (nf > 4 && is(f[0], "answer")) {
        if (!q->began && f[3].n) {
            vyrn_keep(f[3].p, f[3].n);
            vyrn_keep("\n", 1);
        }
        return op_exchange(q, number(f[2]), f[4]);
    }
    if (is(f[0], "enough")) {
        struct held* h = find(q->of, STREAM);
        if (!h) return gone(q);
        h->last = 1;
        vyrn_ops_again(q->of);
        return ok(q);
    }
    if (is(f[0], "receive")) return op_receive(q);
    if (nf > 4 && is(f[0], "send")) return op_send(q, f);
    if (is(f[0], "close")) return op_close(q);
    if (is(f[0], "finish")) return op_finish(q);
    return refuse(q, "other", "no such operation");
}

/* The operation of `vyrn_wait.socket`, as far as it can go without waiting. */
int vyrn_socket_now(struct op* q) {
    q->fail = failed_as;
    if (q->wrote) return op_exchange(q, 0, (struct span){0});
    if (!q->f) q->nf = fields(q->bytes, q->len, &q->f);
    return step_on(q, q->f, q->nf);
}

/* A lookup, the one that blocks. */
void vyrn_socket_run(struct op* q) {
    struct span* f;
    if (fields(q->bytes, q->len, &f)) lookup(q, f);
    free(f);
}
