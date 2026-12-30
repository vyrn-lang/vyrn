/* Matmul::Single, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
 *
 * A transcription of examples/matmul.vyrn. N is the first argument.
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

static double **zeros(int64_t n)
{
    double **m = grow(NULL, (size_t)n * sizeof(double *));
    for (int64_t i = 0; i < n; i++) {
        m[i] = grow(NULL, (size_t)n * sizeof(double));
        memset(m[i], 0, (size_t)n * sizeof(double));
    }
    return m;
}

static void discard(double **m, int64_t n)
{
    for (int64_t i = 0; i < n; i++) {
        free(m[i]);
    }
    free(m);
}

static double **generate(int64_t n)
{
    double scale = 1.0 / (double)(n * n);
    double **m = zeros(n);
    for (int64_t i = 0; i < n; i++) {
        for (int64_t j = 0; j < n; j++) {
            m[i][j] = scale * (double)(i - j) * (double)(i + j);
        }
    }
    return m;
}

static double dot(const double *a, const double *b, int64_t n)
{
    double sum = 0.0;
    for (int64_t i = 0; i < n; i++) {
        sum += a[i] * b[i];
    }
    return sum;
}

static double **multiply(double **a, double **b, int64_t n)
{
    double **columns = zeros(n);
    for (int64_t i = 0; i < n; i++) {
        for (int64_t j = 0; j < n; j++) {
            columns[j][i] = b[i][j];
        }
    }
    double **c = zeros(n);
    for (int64_t i = 0; i < n; i++) {
        for (int64_t j = 0; j < n; j++) {
            c[i][j] = dot(a[i], columns[j], n);
        }
    }
    discard(columns, n);
    return c;
}

int main(int argc, char **argv)
{
    int64_t n = argc > 1 ? atoll(argv[1]) : 100;
    double **a = generate(n), **b = generate(n);
    double **c = multiply(a, b, n);
    printf("center %.7f\n", c[n / 2][n / 2]);
    discard(a, n);
    discard(b, n);
    discard(c, n);
    return 0;
}
