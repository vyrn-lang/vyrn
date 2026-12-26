#include "shapes.h"

#include <stdlib.h>
#include <string.h>

struct counter {
    int64_t value;
};

int counter_open(int64_t start, counter** out) {
    *out = start < 0 ? NULL : counter_new(start);
    return start < 0;
}
counter* counter_new(int64_t start) {
    counter* c = malloc(sizeof *c);
    if (c) c->value = start;
    return c;
}
void counter_add(counter* c, int64_t n) { c->value += n; }
int64_t counter_value(const counter* c) { return c->value; }
const char* counter_name(const counter* c) { return c->value > 9 ? "caf\xc3\xa9" : NULL; }
void counter_free(counter* c) { free(c); }

int8_t narrow(int8_t a, uint8_t b, int16_t c, uint16_t d, int32_t e, uint32_t f, uint64_t g) {
    return (int8_t)(a == -1 && b == 255 && c == -2 && d == 65535 && e == -3 && f == 4294967295u &&
                            g == 18446744073709551615u
                        ? -7
                        : 0);
}
bool flip(bool on) { return !on; }
float half(float x) { return x / 2; }
void both(int32_t* n, bool* on, double* x) {
    *n += 1;
    *on = !*on;
    *x *= 2;
}

double total(const double* xs, size_t n) {
    double t = 0;
    for (size_t i = 0; i < n; i++) t += xs[i];
    return t;
}
void scale(int32_t* xs, size_t n) {
    for (size_t i = 0; i < n; i++) xs[i] *= SHAPES_SCALE;
}
int64_t sum(const int64_t* xs, int n) {
    int64_t t = 0;
    for (int i = 0; i < n; i++) t += xs[i];
    return t;
}
int length(const char* text) { return text ? (int)strlen(text) : -1; }
const char* latin(void) { return "\xe9t\xe9"; }
const char* missing(void) { return NULL; }
