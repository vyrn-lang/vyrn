/* Compress::HuffEncode and Compress::HuffDecode, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
 *
 * A transcription of examples/huffman.vyrn. N is the first argument.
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

enum { COUNT = 1000000 };

typedef struct {
    uint8_t *data;
    size_t len;
    size_t cap;
} Bytes;

static void push(Bytes *b, uint8_t v)
{
    if (b->len == b->cap) {
        b->cap = b->cap == 0 ? 16 : b->cap * 2;
        b->data = grow(b->data, b->cap);
    }
    b->data[b->len++] = v;
}

/* A tree is a place: a fork of `steps`, or the byte b as -1 - b. */
typedef struct {
    int64_t zero;
    int64_t one;
} Step;

typedef struct {
    int64_t count;
    int64_t first;
    int64_t tree;
} Weighted;

typedef struct {
    Step steps[256];
    int64_t len;
    int64_t root;
} Tree;

/* Takes the lightest of the n trees, the last one filling its place. */
static Weighted lightest(Weighted *open, int64_t *n)
{
    int64_t at = 0;
    for (int64_t i = 1; i < *n; i++) {
        if (open[i].count < open[at].count
            || (open[i].count == open[at].count && open[i].first < open[at].first)) {
            at = i;
        }
    }
    Weighted w = open[at];
    open[at] = open[--*n];
    return w;
}

static Tree plant(const uint8_t *data)
{
    int64_t counts[256] = {0};
    for (int64_t i = 0; i < COUNT; i++) {
        counts[data[i]]++;
    }
    Weighted open[256];
    int64_t n = 0;
    for (int64_t i = 0; i < 256; i++) {
        if (counts[i] > 0) {
            open[n++] = (Weighted){counts[i], i, -1 - i};
        }
    }
    Tree t = {.len = 0};
    while (n > 1) {
        Weighted a = lightest(open, &n);
        Weighted b = lightest(open, &n);
        t.steps[t.len] = (Step){a.tree, b.tree};
        open[n++] = (Weighted){a.count + b.count, a.first < b.first ? a.first : b.first, t.len++};
    }
    t.root = open[0].tree;
    return t;
}

typedef struct {
    int64_t bits[256];
    int64_t lengths[256];
} Codes;

static void fill(Codes *codes, const Tree *t, int64_t at, int64_t bits, int64_t length)
{
    if (at < 0) {
        codes->bits[-1 - at] = bits;
        codes->lengths[-1 - at] = length;
    } else {
        fill(codes, t, t->steps[at].zero, bits << 1, length + 1);
        fill(codes, t, t->steps[at].one, bits << 1 | 1, length + 1);
    }
}

static Bytes encode(const uint8_t *data, const Tree *tree)
{
    Codes codes = {{0}, {0}};
    fill(&codes, tree, tree->root, 0, 0);
    Bytes out = {NULL, 0, 0};
    int64_t current = 0, held = 0;
    for (int64_t k = 0; k < COUNT; k++) {
        int64_t bits = codes.bits[data[k]];
        for (int64_t i = codes.lengths[data[k]] - 1; i >= 0; i--) {
            current = current << 1 | (bits >> i & 1);
            if (++held == 8) {
                push(&out, (uint8_t)current);
                current = 0;
                held = 0;
            }
        }
    }
    if (held > 0) {
        push(&out, (uint8_t)(current << (8 - held)));
    }
    return out;
}

static Bytes decode(const Bytes *code, const Tree *tree)
{
    Bytes out = {NULL, 0, 0};
    int64_t at = tree->root;
    for (size_t k = 0; k < code->len; k++) {
        for (int i = 7; i >= 0; i--) {
            at = (code->data[k] >> i & 1) == 0 ? tree->steps[at].zero : tree->steps[at].one;
            if (at < 0) {
                push(&out, (uint8_t)(-1 - at));
                if (out.len == COUNT) {
                    return out;
                }
                at = tree->root;
            }
        }
    }
    return out;
}

int main(int argc, char **argv)
{
    int64_t order = argc > 1 ? atoll(argv[1]) : 1;
    uint8_t *data = grow(NULL, COUNT);
    for (int64_t i = 0; i < COUNT; i++) {
        data[i] = (uint8_t)"ABRACADABRA"[i % 11];
    }
    size_t packed = 0;
    int64_t restored = 0;
    for (int64_t r = 0; r < order; r++) {
        Tree tree = plant(data);
        Bytes code = encode(data, &tree);
        packed += code.len;
        Bytes back = decode(&code, &tree);
        restored += back.len == COUNT && memcmp(back.data, data, COUNT) == 0;
        free(code.data);
        free(back.data);
    }
    printf("packed %zu restored %lld\n", packed, (long long)restored);
    free(data);
    return 0;
}
