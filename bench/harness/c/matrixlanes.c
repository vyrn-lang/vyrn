/* A transcription of examples/matrixlanes.vyrn with clang's vector types. N is
   the first argument, a multiple of 8. */
#include <stdio.h>
#include <stdlib.h>

typedef double Four __attribute__((vector_size(32)));
/* Four numbers anywhere in an array. */
typedef double Loose __attribute__((vector_size(32), aligned(8), may_alias));

static double *generate(int n) {
    double *m = malloc(sizeof(double) * n * n), scale = 1.0 / ((double)n * n);
    if (!m) exit(1);
    for (int i = 0; i < n; i++)
        for (int j = 0; j < n; j++) m[i * n + j] = scale * (i - j) * (i + j);
    return m;
}

static double *transpose(const double *m, int n) {
    double *t = malloc(sizeof(double) * n * n);
    if (!t) exit(1);
    for (int i = 0; i < n; i++)
        for (int j = 0; j < n; j++) t[j * n + i] = m[i * n + j];
    return t;
}

static double dot(const double *a, const double *b, int n) {
    Four even = {0}, odd = {0};
    for (int i = 0; i + 8 <= n; i += 8) {
        even += *(const Loose *)(a + i) * *(const Loose *)(b + i);
        odd += *(const Loose *)(a + i + 4) * *(const Loose *)(b + i + 4);
    }
    Four sum = even + odd;
    return sum[0] + sum[1] + (sum[2] + sum[3]);
}

int main(int argc, char **argv) {
    int n = argc > 1 ? atoi(argv[1]) : 104;
    double *a = generate(n), *b = generate(n), *columns = transpose(b, n);
    double *c = malloc(sizeof(double) * n * n);
    if (!c) return 1;
    for (int i = 0; i < n; i++)
        for (int j = 0; j < n; j++) c[i * n + j] = dot(a + i * n, columns + j * n, n);
    printf("center %.7f\n", c[n / 2 * n + n / 2]);
    free(a), free(b), free(columns), free(c);
    return 0;
}
