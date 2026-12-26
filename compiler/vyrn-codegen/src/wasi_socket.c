/* The server's sockets for the native host: the operations a module starts
   through `vyrn_wait.serve`. The driver links this object only into a program
   whose module imports that function; `wasi_host.c` calls it as an operation of `VYRN_OPS`.

   It does what `vyrn-cli/src/sockets.rs` does for the embedded engine: an
   operation is its name and its arguments, `listen` a host and a port, `accept`,
   and `read`, `poll`, `write` and `close` a connection's number first. HTTP is
   the module's (`std/serve`): this host moves bytes. A connection has one
   operation at a time. */
#ifndef _WIN32
#include <netinet/in.h>
#include <netinet/tcp.h>
#endif

static sock_t g_listen = NO_SOCK;

/* The connections the module holds; a number is a place here and 1. */
static sock_t* g_conns;
static size_t g_nconns;

int vyrn_serving(void) {
    vyrn_ops_lock();
    int on = g_listen != NO_SOCK;
    vyrn_ops_unlock();
    return on;
}

static void answer(struct op* q, const char* s) {
    field(&q->reply, s, strlen(s));
}

static void refuse(struct op* q, const char* why) {
    answer(q, "error");
    answer(q, why);
}

/* The socket's last error in words. */
static void refuse_sock(struct op* q) {
#ifdef _WIN32
    int e = WSAGetLastError();
    char why[64];
    snprintf(why, sizeof why, "%s", e == WSAEADDRINUSE ? "the address is in use" : e == WSAEACCES ? "permission denied" : "");
    if (!why[0]) snprintf(why, sizeof why, "socket error %d", e);
    refuse(q, why);
#else
    refuse(q, strerror(errno));
#endif
}

static int is(struct span s, const char* word) {
    return s.n == strlen(word) && !memcmp(s.p, word, s.n);
}

/* `s` as a string of the C library, in `out`. */
static int text(struct span s, char* out, size_t cap) {
    if (s.n >= cap) return 0;
    memcpy(out, s.p, s.n);
    out[s.n] = 0;
    return 1;
}

static void op_listen(struct op* q, struct span* f, size_t nf) {
    char host[256], port[8];
    if (vyrn_serving()) return refuse(q, "this program listens already");
    if (nf < 3 || !text(f[1], host, sizeof host) || !text(f[2], port, sizeof port))
        return refuse(q, "no such address");
    struct addrinfo hints = {0}, *ai = NULL;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_PASSIVE;
    if (getaddrinfo(host, port, &hints, &ai) || !ai) return refuse(q, "no such address");
    sock_t s = NO_SOCK;
    for (struct addrinfo* a = ai; a; a = a->ai_next) {
        s = socket(a->ai_family, a->ai_socktype, a->ai_protocol);
        if (s == NO_SOCK) continue;
#ifndef _WIN32
        /* A port whose last connections still close is free. On Windows the
           option would let a second program take a port that is in use. */
        int on = 1;
        setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on);
#endif
        if (!bind(s, a->ai_addr, (int)a->ai_addrlen) && !listen(s, SOMAXCONN)) break;
        refuse_sock(q);
        sock_close(s);
        s = NO_SOCK;
        if (a->ai_next) q->reply.n = 0;
    }
    freeaddrinfo(ai);
    if (s == NO_SOCK) return;
    struct sockaddr_storage at;
    socklen_t n = sizeof at;
    char num[8] = "0";
    if (!getsockname(s, (struct sockaddr*)&at, &n)) {
        int p = ntohs(at.ss_family == AF_INET6 ? ((struct sockaddr_in6*)&at)->sin6_port
                                               : ((struct sockaddr_in*)&at)->sin_port);
        snprintf(num, sizeof num, "%d", p);
    }
    vyrn_ops_lock();
    g_listen = s;
    vyrn_ops_unlock();
    q->reply.n = 0;
    answer(q, "ok");
    answer(q, num);
    answer(q, "");
    answer(q, "");
}

static void op_accept(struct op* q) {
    vyrn_ops_lock();
    sock_t l = g_listen;
    vyrn_ops_unlock();
    if (l == NO_SOCK) return refuse(q, "not listening");
    sock_t s = accept(l, NULL, NULL);
    if (s == NO_SOCK) {
        /* Out of descriptors, or a client gone already: the module asks again. */
#ifdef _WIN32
        Sleep(10);
#else
        struct timespec ts = {0, 10 * 1000000L};
        nanosleep(&ts, NULL);
#endif
        return refuse_sock(q);
    }
    int on = 1;
    setsockopt(s, IPPROTO_TCP, TCP_NODELAY, (const char*)&on, sizeof on);
#ifdef SO_NOSIGPIPE
    setsockopt(s, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
#endif
    vyrn_ops_lock();
    size_t k = 0;
    while (k < g_nconns && g_conns[k] != NO_SOCK) k++;
    if (k == g_nconns) {
        g_nconns = g_nconns ? g_nconns * 2 : 16;
        g_conns = realloc(g_conns, g_nconns * sizeof *g_conns);
        if (!g_conns) oom();
        for (size_t i = k; i < g_nconns; i++) g_conns[i] = NO_SOCK;
    }
    g_conns[k] = s;
    vyrn_ops_unlock();
    char num[24];
    snprintf(num, sizeof num, "%zu", k + 1);
    answer(q, "ok");
    answer(q, num);
}

/* Whether the last call on a socket that may not wait would have had to. */
static int would_wait(void) {
#ifdef _WIN32
    return WSAGetLastError() == WSAEWOULDBLOCK;
#else
    return errno == EAGAIN || errno == EWOULDBLOCK;
#endif
}

/* A call on `s` waits or not. Unix says so per call, Windows per socket. */
static int waiting(sock_t s, int wait) {
#ifdef _WIN32
    u_long on = !wait;
    ioctlsocket(s, FIONBIO, &on);
    return 0;
#else
    (void)s;
    return wait ? 0 : MSG_DONTWAIT;
#endif
}

/* Bytes that came on `s`: waited for, or only those there now. Returns 0 where
   there are none yet. */
static int op_read(struct op* q, sock_t s, int wait) {
    char b[16384];
    int flags = waiting(s, wait);
    int n = (int)recv(s, b, sizeof b, flags);
#ifndef _WIN32
    while (n < 0 && errno == EINTR) n = (int)recv(s, b, sizeof b, flags);
#endif
    int none = n < 0 && would_wait();
    waiting(s, 1);
    if (none && !wait) return 0;
    answer(q, "ok");
    field(&q->reply, b, n > 0 ? (size_t)n : 0);
    return 1;
}

/* Sends the rest of `b`. Returns 0 where it would have to wait and may not. */
static int op_write(struct op* q, sock_t s, struct span b, int wait) {
    int flags = SEND_FLAGS | waiting(s, wait), n = 1, stuck = 0;
    while (q->sent < b.n) {
        size_t left = b.n - q->sent;
        n = (int)send(s, (const char*)b.p + q->sent, (int)(left > 1u << 30 ? 1u << 30 : left), flags);
#ifndef _WIN32
        if (n < 0 && errno == EINTR) continue;
#endif
        stuck = n < 0 && would_wait();
        if (n <= 0) break;
        q->sent += (size_t)n;
    }
    waiting(s, 1);
    if (stuck && !wait) return 0;
    answer(q, n <= 0 ? "gone" : "ok");
    return 1;
}

/* Ends `s` after its last bytes: a client that still sends, such as a body that
   was refused, reads the answer before it sees the end. The system resets a
   connection closed with bytes unread. */
static void finish(sock_t s) {
    shutdown(s, SHUT_SEND);
#ifdef _WIN32
    DWORD limit = 500;
#else
    struct timeval limit = {0, 500 * 1000};
#endif
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (const char*)&limit, sizeof limit);
    char b[16384];
    time_t until = time(NULL) + 2;
    while (recv(s, b, (int)sizeof b, 0) > 0 && time(NULL) < until) {
    }
}

/* Runs operation `q`. Without `wait`, returns 0 where it would have to. */
static int serve_on(struct op* q, struct span* f, size_t nf, int wait) {
    if (!nf) return refuse(q, "no operation"), 1;
    if (is(f[0], "listen")) return op_listen(q, f, nf), 1;
    int accepts = is(f[0], "accept"), closes = is(f[0], "close");
    if ((accepts || closes) && !wait) return 0;
    if (accepts) return op_accept(q), 1;
    char num[24];
    size_t k = nf > 1 && text(f[1], num, sizeof num) ? (size_t)strtoull(num, NULL, 10) : 0;
    vyrn_ops_lock();
    sock_t s = k && k <= g_nconns ? g_conns[k - 1] : NO_SOCK;
    if (closes && s != NO_SOCK) g_conns[k - 1] = NO_SOCK;
    vyrn_ops_unlock();
    if (s == NO_SOCK) return refuse(q, "closed"), 1;
    if (wait && !vyrn_op_on(q, s, closes)) return 1;
    if (closes) {
        finish(s);
        return answer(q, "ok"), 1;
    }
    if (is(f[0], "write")) return op_write(q, s, nf > 2 ? f[2] : (struct span){0}, wait);
    if (is(f[0], "read")) return op_read(q, s, wait);
    if (!is(f[0], "poll")) return refuse(q, "no such operation"), 1;
    if (!op_read(q, s, 0)) answer(q, "ok"), answer(q, "");
    return 1;
}

static int serve(struct op* q, int wait) {
    struct span* f;
    size_t nf = fields(q->bytes, q->len, &f);
    int done = serve_on(q, f, nf, wait);
    free(f);
    return done;
}

/* The operation of `vyrn_wait.serve`: what it can do at once, and the rest. */
int vyrn_serve_now(struct op* q) {
    return serve(q, 0);
}

void vyrn_serve_run(struct op* q) {
    serve(q, 1);
}
