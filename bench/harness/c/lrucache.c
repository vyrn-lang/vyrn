/* Etc::CacheSimulation, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
 *
 * A transcription of examples/lrucache.vyrn. N is the first argument.
 *
 * C has no hash map, so this file carries one: open addressing with linear
 * probing over FNV-1a.
 */

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void *grow(void *p, size_t bytes)
{
    void *q = realloc(p, bytes);
    if (q == NULL) {
        fprintf(stderr, "out of memory\n");
        exit(1);
    }
    return q;
}

static int64_t last = 42;

static int64_t below(int64_t max)
{
    last = (last * 3877 + 29573) % 139968;
    return last * max / 139968;
}

/* A map from strings to numbers. It owns its keys. */
typedef struct {
    char *key;
    int64_t value;
} Slot;

typedef struct {
    Slot *slots;
    size_t cap;
    size_t len;
} Map;

static size_t find(const Map *m, const char *key, size_t len)
{
    uint64_t h = 14695981039346656037u;
    for (size_t i = 0; i < len; i++) {
        h = (h ^ (uint8_t)key[i]) * 1099511628211u;
    }
    size_t at = (size_t)(h ^ h >> 32) & (m->cap - 1);
    while (m->slots[at].key != NULL
           && (strncmp(m->slots[at].key, key, len) != 0 || m->slots[at].key[len] != 0)) {
        at = (at + 1) & (m->cap - 1);
    }
    return at;
}

static Map map_new(void)
{
    Map m = {calloc(16, sizeof(Slot)), 16, 0};
    return m;
}

static void map_free(Map *m)
{
    for (size_t i = 0; i < m->cap; i++) {
        free(m->slots[i].key);
    }
    free(m->slots);
}

static int64_t *lookup(const Map *m, const char *key, size_t len)
{
    Slot *s = &m->slots[find(m, key, len)];
    return s->key == NULL ? NULL : &s->value;
}

/* The value at the key, which is added with 0 if it is missing. */
static int64_t *entry(Map *m, const char *key, size_t len)
{
    size_t at = find(m, key, len);
    if (m->slots[at].key != NULL) {
        return &m->slots[at].value;
    }
    if ((m->len + 1) * 4 > m->cap * 3) {
        Map wide = {calloc(m->cap * 2, sizeof(Slot)), m->cap * 2, m->len};
        for (size_t i = 0; i < m->cap; i++) {
            if (m->slots[i].key != NULL) {
                wide.slots[find(&wide, m->slots[i].key, strlen(m->slots[i].key))] = m->slots[i];
            }
        }
        free(m->slots);
        *m = wide;
        at = find(m, key, len);
    }
    char *own = grow(NULL, len + 1);
    memcpy(own, key, len);
    own[len] = 0;
    m->slots[at] = (Slot){own, 0};
    m->len++;
    return &m->slots[at].value;
}

static void take_out(Map *m, const char *key)
{
    size_t hole = find(m, key, strlen(key));
    free(m->slots[hole].key);
    m->slots[hole].key = NULL;
    m->len--;
    /* Every key after the hole may have been pushed past it, so put each back. */
    for (size_t at = (hole + 1) & (m->cap - 1); m->slots[at].key != NULL; at = (at + 1) & (m->cap - 1)) {
        Slot s = m->slots[at];
        m->slots[at].key = NULL;
        m->slots[find(m, s.key, strlen(s.key))] = s;
    }
}

typedef struct {
    char *key;
    char *value;
    int64_t prev;
    int64_t next;
} Node;

enum { CAPACITY = 2500, NONE = -1 };

typedef struct {
    Map slots;
    Node nodes[CAPACITY];
    int64_t len;
    int64_t head;
    int64_t tail;
} Cache;

static char *own(const char *s)
{
    size_t n = strlen(s) + 1;
    return memcpy(grow(NULL, n), s, n);
}

static void unlink_node(Cache *c, int64_t i)
{
    int64_t prev = c->nodes[i].prev, next = c->nodes[i].next;
    *(prev == NONE ? &c->head : &c->nodes[prev].next) = next;
    *(next == NONE ? &c->tail : &c->nodes[next].prev) = prev;
}

static void link_first(Cache *c, int64_t i)
{
    c->nodes[i].prev = NONE;
    c->nodes[i].next = c->head;
    *(c->head == NONE ? &c->tail : &c->nodes[c->head].prev) = i;
    c->head = i;
}

static int holds(Cache *c, const char *key)
{
    int64_t *i = lookup(&c->slots, key, strlen(key));
    if (i == NULL) {
        return 0;
    }
    unlink_node(c, *i);
    link_first(c, *i);
    return 1;
}

static void put(Cache *c, const char *key, const char *value)
{
    int64_t *hit = lookup(&c->slots, key, strlen(key));
    if (hit != NULL) {
        free(c->nodes[*hit].value);
        c->nodes[*hit].value = own(value);
        unlink_node(c, *hit);
        link_first(c, *hit);
        return;
    }
    int64_t i = c->len;
    if (i < CAPACITY) {
        c->len++;
    } else {
        i = c->tail;
        unlink_node(c, i);
        take_out(&c->slots, c->nodes[i].key);
        free(c->nodes[i].key);
        free(c->nodes[i].value);
    }
    c->nodes[i] = (Node){own(key), own(value), NONE, NONE};
    *entry(&c->slots, key, strlen(key)) = i;
    link_first(c, i);
}

int main(int argc, char **argv)
{
    int64_t order = argc > 1 ? atoll(argv[1]) : 20;
    Cache *c = grow(NULL, sizeof *c);
    c->slots = map_new();
    c->len = 0;
    c->head = NONE;
    c->tail = NONE;
    int64_t hits = 0, misses = 0;
    for (int64_t r = 0; r < order; r++) {
        for (int64_t i = 0; i < 1000; i++) {
            char key[32], value[32];
            snprintf(key, sizeof key, "item_%lld", (long long)below(5000));
            int hit = holds(c, key);
            snprintf(value, sizeof value, hit ? "updated_%lld" : "new_%lld", (long long)r);
            put(c, key, value);
            hits += hit;
            misses += !hit;
        }
    }
    printf("hits %lld misses %lld size %zu\n", (long long)hits, (long long)misses, c->slots.len);
    for (int64_t i = 0; i < c->len; i++) {
        free(c->nodes[i].key);
        free(c->nodes[i].value);
    }
    map_free(&c->slots);
    free(c);
    return 0;
}
