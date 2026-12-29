/* TLS for the native host: the sessions a module opens through `vyrn_wait.tls`,
   which `std/tls` packs. The driver links this object only into a program that
   imports that function.

   It does what `vyrn-cli/src/tls.rs` does for the embedded engine, which says what
   each operation takes and answers. It is rustls through rustls-ffi with the
   `ring` provider, the same rustls the embedded engine runs, and trusts the PEM
   bundle the driver links as `vyrn_roots_pem` where the module names no roots. A
   session touches no socket. Only the event loop's thread reaches the sessions. */

#include "rustls.h"

/* The roots, PEM: an object the driver compiles from its bundle. */
extern const unsigned char vyrn_roots_pem[];
extern const size_t vyrn_roots_pem_len;

struct client {
    uint8_t* pem;
    size_t n;
    const struct rustls_client_config* config;
    struct client* next;
};

/* Whether `rr` says that the server's certificate does not verify. */
static int untrusted(rustls_result rr) {
    return rustls_result_is_cert_error(rr) || rr == RUSTLS_RESULT_NO_CERTIFICATES_PRESENTED;
}

static const struct rustls_client_config* build_client(const uint8_t* pem, size_t n, bool strict) {
    const struct rustls_client_config* out = NULL;
    struct rustls_root_cert_store_builder* rb = rustls_root_cert_store_builder_new();
    const struct rustls_root_cert_store* roots = NULL;
    struct rustls_web_pki_server_cert_verifier_builder* vb = NULL;
    struct rustls_server_cert_verifier* v = NULL;
    if (rustls_root_cert_store_builder_add_pem(rb, pem, n, strict) == RUSTLS_RESULT_OK &&
        rustls_root_cert_store_builder_build(rb, &roots) == RUSTLS_RESULT_OK) {
        vb = rustls_web_pki_server_cert_verifier_builder_new(roots);
        if (rustls_web_pki_server_cert_verifier_builder_build(vb, &v) == RUSTLS_RESULT_OK) {
            struct rustls_client_config_builder* cb = rustls_client_config_builder_new();
            rustls_client_config_builder_set_server_verifier(cb, v);
            if (rustls_client_config_builder_build(cb, &out) != RUSTLS_RESULT_OK) out = NULL;
        }
    }
    rustls_server_cert_verifier_free(v);
    rustls_web_pki_server_cert_verifier_builder_free(vb);
    rustls_root_cert_store_free(roots);
    rustls_root_cert_store_builder_free(rb);
    return out;
}

/* The client that trusts the PEM certificates `pem` and no others, or the web's
   roots where `n` is 0; NULL when they do not load. Built once for each. */
static const struct rustls_client_config* client_of(const uint8_t* pem, size_t n) {
    static struct client* clients;
    struct client* c = clients;
    while (c && (c->n != n || (n && memcmp(c->pem, pem, n)))) c = c->next;
    if (!c) {
        c = calloc(1, sizeof *c);
        if (!c || !(c->pem = malloc(n ? n : 1))) oom();
        if (n) memcpy(c->pem, pem, n);
        c->n = n;
        c->config = n ? build_client(pem, n, true) : build_client(vyrn_roots_pem, vyrn_roots_pem_len, false);
        c->next = clients;
        clients = c;
    }
    return c->config;
}

/* A session, by its number. */
struct session {
    size_t id;
    struct rustls_connection* conn;
    struct buf plain; /* what was said and the module did not take yet */
    struct buf back;  /* what a cancelled step did not hand over */
    int ended;
    struct session* next;
};
static struct session* g_sessions;
static size_t g_count;

static struct session** find(size_t id) {
    struct session** at = &g_sessions;
    while (*at && (*at)->id != id) at = &(*at)->next;
    return at;
}

/* rustls-ffi's callbacks over the bytes at `ud`. */
static rustls_io_result take_in(void* ud, uint8_t* out, size_t n, size_t* got) {
    struct span* s = ud;
    *got = s->n < n ? s->n : n;
    memcpy(out, s->p, *got);
    s->p += *got;
    s->n -= *got;
    return 0;
}

static rustls_io_result put_out(void* ud, const uint8_t* b, size_t n, size_t* got) {
    put(ud, b, n);
    *got = n;
    return 0;
}

/* Takes in the bytes `came` and puts `said` on the way. */
static rustls_result feed(struct session* s, struct span came, struct span said) {
    while (came.n && !s->ended) {
        size_t n = 0;
        if (rustls_connection_read_tls(s->conn, take_in, &came, &n)) break;
        rustls_result rr = rustls_connection_process_new_packets(s->conn);
        if (rr != RUSTLS_RESULT_OK) return rr;
        uint8_t b[16384];
        while ((rr = rustls_connection_read(s->conn, b, sizeof b, &n)) == RUSTLS_RESULT_OK && n) put(&s->plain, b, n);
        s->ended = rr == RUSTLS_RESULT_OK;
    }
    while (said.n) {
        size_t n = 0;
        if (rustls_connection_write(s->conn, said.p, said.n, &n) != RUSTLS_RESULT_OK || !n) break;
        said.p += n;
        said.n -= n;
    }
    return RUSTLS_RESULT_OK;
}

/* The bytes to put on the wire, as a field of the reply. */
static void put_wire(struct op* q, struct session* s) {
    struct buf out = s->back;
    s->back = (struct buf){0};
    while (rustls_connection_wants_write(s->conn)) {
        size_t n = 0;
        if (rustls_connection_write_tls(s->conn, put_out, &out, &n)) break;
    }
    field(&q->reply, out.p, out.n);
    free(out.p);
}

static void answer(struct op* q, const char* s) {
    field(&q->reply, s, strlen(s));
}

static int refuse(struct op* q, const char* word, const char* why) {
    answer(q, "error");
    answer(q, word);
    answer(q, why);
    return OP_DONE;
}

static int is(struct span s, const char* word) {
    return s.n == strlen(word) && !memcmp(s.p, word, s.n);
}

static size_t number(struct span s) {
    size_t v = 0;
    for (size_t k = 0; k < s.n && s.p[k] >= '0' && s.p[k] <= '9'; k++) v = v * 10 + (size_t)(s.p[k] - '0');
    return v;
}

static int client(struct op* q, struct span name, struct span pem) {
    const struct rustls_client_config* config = client_of(pem.p, pem.n);
    if (!config) return refuse(q, "untrusted", "the roots are no PEM certificates");
    char host[256], why[300];
    if (name.n >= sizeof host || memchr(name.p, 0, name.n)) return refuse(q, "noHost", "that is no host");
    memcpy(host, name.p, name.n);
    host[name.n] = 0;
    struct session* s = calloc(1, sizeof *s);
    if (!s) oom();
    if (rustls_client_connection_new(config, host, &s->conn) != RUSTLS_RESULT_OK) {
        free(s);
        snprintf(why, sizeof why, "`%s` is no host", host);
        return refuse(q, "noHost", why);
    }
    /* A step takes all the module says. */
    rustls_connection_set_buffer_limit(s->conn, SIZE_MAX);
    s->id = ++g_count;
    s->next = g_sessions;
    g_sessions = s;
    char id[24];
    snprintf(id, sizeof id, "%zu", s->id);
    answer(q, "ok");
    answer(q, id);
    return OP_DONE;
}

/* The step that `q` answered was cancelled before its reply came: the next step
   answers what it held. */
static void undo(struct op* q) {
    struct span* f;
    size_t nf = fields(q->reply.p, q->reply.n, &f);
    struct session* s = *find(q->sent);
    if (s && nf == 4) {
        struct buf* to[2] = {&s->plain, &s->back};
        for (int k = 0; k < 2; k++) {
            struct buf all = {0};
            put(&all, f[2 + k].p, f[2 + k].n);
            put(&all, to[k]->p, to[k]->n);
            free(to[k]->p);
            *to[k] = all;
        }
    }
    free(f);
}

static int call(struct op* q, struct span* f, size_t nf) {
    if (nf == 3 && is(f[0], "client")) return client(q, f[1], f[2]);
    struct session** at = find(nf > 1 ? number(f[1]) : 0);
    struct session* s = *at;
    if (!s) return refuse(q, "closed", "the session is closed");
    if (is(f[0], "close")) {
        *at = s->next;
        rustls_connection_free(s->conn);
        free(s->plain.p);
        free(s->back.p);
        free(s);
        answer(q, "ok");
        return OP_DONE;
    }
    struct span none = {0};
    int steps = nf == 5 && is(f[0], "step");
    if (!steps) rustls_connection_send_close_notify(s->conn);
    rustls_result rr = feed(s, steps ? f[3] : none, steps ? f[4] : none);
    if (rr != RUSTLS_RESULT_OK) {
        char why[256];
        size_t n = 0;
        rustls_error(rr, why, sizeof why - 1, &n);
        why[n] = 0;
        refuse(q, untrusted(rr) ? "untrusted" : "other", why);
        put_wire(q, s);
        return OP_DONE;
    }
    size_t most = steps ? number(f[2]) : 0;
    size_t k = s->plain.n < most ? s->plain.n : most;
    answer(q, "ok");
    answer(q, s->ended && k == s->plain.n ? "ended" : rustls_connection_is_handshaking(s->conn) ? "shakes" : "open");
    field(&q->reply, s->plain.p, k);
    put_wire(q, s);
    s->plain.n -= k;
    if (k) memmove(s->plain.p, s->plain.p + k, s->plain.n);
    q->undo = undo;
    q->sent = s->id;
    return OP_DONE;
}

/* The operation of `vyrn_wait.tls`, which never waits. */
int vyrn_tls_now(struct op* q) {
    struct span* f;
    size_t nf = fields(q->bytes, q->len, &f);
    int how = call(q, f, nf);
    free(f);
    return how;
}

void vyrn_tls_run(struct op* q) {
    (void)q;
}
