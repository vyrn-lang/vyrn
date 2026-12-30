/* Graph::BFS and Graph::AStar, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
 *
 * A transcription of examples/graphsearch.vyrn. N is the first argument.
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

enum { PLACES = 50000 };

typedef struct {
    int64_t *to;
    int64_t len;
    int64_t cap;
} Near;

static void add(Near *n, int64_t b)
{
    if (n->len == n->cap) {
        n->cap = n->cap == 0 ? 4 : n->cap * 2;
        n->to = grow(n->to, (size_t)n->cap * sizeof(int64_t));
    }
    n->to[n->len++] = b;
}

static void join(Near *g, int64_t a, int64_t b)
{
    add(&g[a], b);
    add(&g[b], a);
}

static Near *sample_graph(int64_t jumps, int64_t reach)
{
    Near *g = calloc(PLACES, sizeof(Near));
    for (int64_t i = 1; i < PLACES; i++) {
        join(g, i, i - 1);
    }
    for (int64_t a = 0; a < PLACES; a++) {
        int64_t n = below(jumps);
        for (int64_t j = 0; j < n; j++) {
            int64_t b = a + below(reach) - reach / 2;
            if (b >= 0 && b < PLACES && b != a) {
                join(g, a, b);
            }
        }
    }
    return g;
}

typedef struct {
    int64_t place;
    int64_t distance;
} Visit;

static int64_t breadth_first(const Near *g, int64_t start, int64_t target)
{
    uint8_t *seen = calloc(PLACES, 1);
    Visit *queue = grow(NULL, PLACES * sizeof *queue);
    int64_t head = 0, tail = 0, found = 0;
    queue[tail++] = (Visit){start, 0};
    seen[start] = 1;
    while (head < tail && found == 0) {
        Visit v = queue[head++];
        for (int64_t i = 0; i < g[v.place].len; i++) {
            int64_t b = g[v.place].to[i];
            if (b == target) {
                found = v.distance + 1;
                break;
            }
            if (!seen[b]) {
                seen[b] = 1;
                queue[tail++] = (Visit){b, v.distance + 1};
            }
        }
    }
    free(seen);
    free(queue);
    return found;
}

typedef struct {
    int64_t total;
    int64_t place;
} Candidate;

typedef struct {
    Candidate *items;
    int64_t len;
    int64_t cap;
} Heap;

static int less(Candidate a, Candidate b)
{
    return a.total < b.total || (a.total == b.total && a.place < b.place);
}

static void heap_push(Heap *h, Candidate v)
{
    if (h->len == h->cap) {
        h->cap = h->cap == 0 ? 16 : h->cap * 2;
        h->items = grow(h->items, (size_t)h->cap * sizeof *h->items);
    }
    int64_t i = h->len++;
    while (i > 0 && less(v, h->items[(i - 1) / 2])) {
        h->items[i] = h->items[(i - 1) / 2];
        i = (i - 1) / 2;
    }
    h->items[i] = v;
}

static Candidate heap_pop(Heap *h)
{
    Candidate top = h->items[0], v = h->items[--h->len];
    int64_t i = 0;
    for (;;) {
        int64_t child = 2 * i + 1;
        if (child >= h->len) {
            break;
        }
        if (child + 1 < h->len && less(h->items[child + 1], h->items[child])) {
            child++;
        }
        if (!less(h->items[child], v)) {
            break;
        }
        h->items[i] = h->items[child];
        i = child;
    }
    h->items[i] = v;
    return top;
}

static int64_t a_star(const Near *g, int64_t start, int64_t target)
{
    int64_t *walked = grow(NULL, PLACES * sizeof *walked);
    for (int64_t i = 0; i < PLACES; i++) {
        walked[i] = INT64_MAX;
    }
    walked[start] = 0;
    Heap open = {NULL, 0, 0};
    heap_push(&open, (Candidate){target - start, start});
    int64_t found = 0;
    while (open.len > 0) {
        Candidate c = heap_pop(&open);
        if (c.place == target) {
            found = walked[target];
            break;
        }
        int64_t distance = walked[c.place] + 1;
        for (int64_t i = 0; i < g[c.place].len; i++) {
            int64_t b = g[c.place].to[i];
            if (distance < walked[b]) {
                walked[b] = distance;
                heap_push(&open, (Candidate){distance + target - b, b});
            }
        }
    }
    free(open.items);
    free(walked);
    return found;
}

int main(int argc, char **argv)
{
    int64_t order = argc > 1 ? atoll(argv[1]) : 1;
    Near *g = sample_graph(20, 1000);
    int64_t wide = 0, direct = 0;
    for (int64_t r = 0; r < order; r++) {
        wide += breadth_first(g, 0, PLACES - 1);
        direct += a_star(g, 0, PLACES - 1);
    }
    printf("breadth first %lld A* %lld\n", (long long)wide, (long long)direct);
    for (int64_t i = 0; i < PLACES; i++) {
        free(g[i].to);
    }
    free(g);
    return 0;
}
