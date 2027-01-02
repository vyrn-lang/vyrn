/* A transcription of examples/measurements.vyrn. C has no map in its library, so
   this has a table of its own. Lines come on standard input. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    char *name;
    int low, high;
    long long sum, count;
} Station;

static Station *table;
static size_t size = 1024, used;

static Station *slot(const char *name, size_t n) {
    uint64_t h = 1469598103934665603u;
    for (size_t i = 0; i < n; i++) h = (h ^ (unsigned char)name[i]) * 1099511628211u;
    size_t at = h & (size - 1);
    while (table[at].name && (strncmp(table[at].name, name, n) || table[at].name[n])) at = (at + 1) & (size - 1);
    return &table[at];
}

static void grow(void) {
    Station *old = table;
    size_t n = size;
    size *= 2;
    if (!(table = calloc(size, sizeof *table))) exit(1);
    for (size_t i = 0; i < n; i++)
        if (old[i].name) *slot(old[i].name, strlen(old[i].name)) = old[i];
    free(old);
}

static int tenths(const char *p) {
    int minus = *p == '-', n = 0;
    for (; *p && *p != '\n'; p++)
        if (*p >= '0' && *p <= '9') n = n * 10 + (*p - '0');
    return minus ? -n : n;
}

static void degrees(long long t) { printf(" %s%lld.%lld", t < 0 ? "-" : "", llabs(t) / 10, llabs(t) % 10); }

static long long mean(const Station *s) {
    long long a = s->sum * 2 + s->count, b = s->count * 2;
    return a / b - (a % b < 0);
}

static int by_name(const void *a, const void *b) {
    return strcmp(((const Station *)a)->name, ((const Station *)b)->name);
}

int main(void) {
    char line[256];
    if (!(table = calloc(size, sizeof *table))) return 1;
    while (fgets(line, sizeof line, stdin)) {
        char *end = strchr(line, ';');
        if (!end) continue;
        size_t n = (size_t)(end - line);
        int t = tenths(end + 1);
        Station *s = slot(line, n);
        if (!s->name) {
            if (++used * 2 > size) grow(), s = slot(line, n);
            if (!(s->name = malloc(n + 1))) return 1;
            memcpy(s->name, line, n);
            s->name[n] = 0;
            s->low = s->high = t;
        }
        if (t < s->low) s->low = t;
        if (t > s->high) s->high = t;
        s->sum += t;
        s->count++;
    }
    size_t n = 0;
    for (size_t i = 0; i < size; i++)
        if (table[i].name) table[n++] = table[i];
    qsort(table, n, sizeof *table, by_name);
    for (size_t i = 0; i < n; i++) {
        printf("%s", table[i].name);
        degrees(table[i].low), degrees(mean(&table[i])), degrees(table[i].high);
        printf("\n");
        free(table[i].name);
    }
    free(table);
    return 0;
}
