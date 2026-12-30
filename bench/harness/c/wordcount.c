/* Etc::Words, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
 *
 * A transcription of examples/wordcount.vyrn. N is the first argument.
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

static char *sample_text(int64_t words)
{
    char *text = grow(NULL, (size_t)words * 10);
    size_t n = 0;
    for (int64_t i = 0; i < words; i++) {
        if (i > 0) {
            text[n++] = ' ';
        }
        int64_t length = below(4);
        length += below(3) + 3;
        for (int64_t j = 0; j < length; j++) {
            text[n++] = (char)('a' + below(26));
        }
    }
    text[n] = 0;
    return text;
}

int main(int argc, char **argv)
{
    int64_t order = argc > 1 ? atoll(argv[1]) : 1;
    char *text = sample_text(50000);
    int64_t total = 0;
    for (int64_t r = 0; r < order; r++) {
        Map counts = map_new();
        for (const char *p = text; *p != 0;) {
            size_t len = strcspn(p, " ");
            *entry(&counts, p, len) += 1;
            p += len;
            p += strspn(p, " ");
        }
        const char *word = "";
        int64_t count = 0;
        for (size_t i = 0; i < counts.cap; i++) {
            if (counts.slots[i].key != NULL && counts.slots[i].value > count) {
                word = counts.slots[i].key;
                count = counts.slots[i].value;
            }
        }
        total += count + (int64_t)counts.len;
        if (r == 0) {
            printf("%s %lld of %zu\n", word, (long long)count, counts.len);
        }
        map_free(&counts);
    }
    printf("total %lld\n", (long long)total);
    free(text);
    return 0;
}
