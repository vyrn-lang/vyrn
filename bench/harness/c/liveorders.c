/* A transcription of bench/harness/vyrn/liveorders.vyrn. N is the first argument. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

typedef struct {
    long long id;
    char *buyer;
    long long *items;
} Order;

static Order order_of(long long id) {
    char text[32];
    int n = snprintf(text, sizeof text, "buyer %lld", id % 9973);
    Order o = {id, malloc((size_t)n + 1), malloc(4 * sizeof(long long))};
    if (!o.buyer || !o.items) exit(1);
    memcpy(o.buyer, text, (size_t)n + 1);
    o.items[0] = id % 7, o.items[1] = id % 11, o.items[2] = id % 13, o.items[3] = id % 17;
    return o;
}

static long long now(void) {
    struct timespec t;
    timespec_get(&t, TIME_UTC);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}

static int up(const void *a, const void *b) {
    long long x = *(const long long *)a, y = *(const long long *)b;
    return (x > y) - (x < y);
}

int main(int argc, char **argv) {
    int n = argc > 1 ? atoi(argv[1]) : 10, steps = n * 3;
    long long size = n * 1000LL, sum = 0, next = size;
    Order *live = malloc((size_t)size * sizeof *live);
    long long *times = malloc((size_t)steps * sizeof *times);
    if (!live || !times) return 1;
    for (long long id = 0; id < size; id++) live[id] = order_of(id);
    for (int step = 0; step < steps; step++) {
        long long start = now();
        for (int i = 0; i < 1000; i++, next++) {
            Order *o = &live[next % size];
            sum += o->items[2] + (long long)strlen(o->buyer);
            free(o->buyer), free(o->items);
            *o = order_of(next);
        }
        times[step] = now() - start;
    }
    printf("sum %lld\n", sum);
    qsort(times, (size_t)steps, sizeof *times, up);
    fprintf(stderr, "step p50 %lld p999 %lld max %lld ns\n", times[steps / 2], times[steps * 999LL / 1000], times[steps - 1]);
    return 0;
}
