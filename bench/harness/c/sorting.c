/* Sort::Self, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
 *
 * A transcription of examples/sorting.vyrn. N is the first argument.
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

enum { COUNT = 400000 };

static int ascending(const void *a, const void *b)
{
    int64_t x = *(const int64_t *)a, y = *(const int64_t *)b;
    return (x > y) - (x < y);
}

int main(int argc, char **argv)
{
    int64_t order = argc > 1 ? atoll(argv[1]) : 1;
    int64_t *xs = grow(NULL, COUNT * sizeof *xs);
    for (int64_t i = 0; i < COUNT; i++) {
        xs[i] = below(1000000);
    }
    last = 42;
    uint32_t sum = 0;
    for (int64_t r = 0; r < order; r++) {
        sum += (uint32_t)xs[below(COUNT)];
        int64_t *ys = grow(NULL, COUNT * sizeof *ys);
        memcpy(ys, xs, COUNT * sizeof *ys);
        qsort(ys, COUNT, sizeof *ys, ascending);
        sum += (uint32_t)ys[below(COUNT)];
        free(ys);
    }
    printf("checksum %u\n", sum);
    free(xs);
    return 0;
}
