#include "shapes.h"

#include <errno.h>
#include <stdatomic.h>
#include <stdio.h>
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

color inverted(color c) {
    return (color){(uint8_t)(255 - c.r), (uint8_t)(255 - c.g), (uint8_t)(255 - c.b), c.a};
}
void fade(color* c, uint8_t by) { c->a = (uint8_t)(c->a - by); }
body body_new(mixed first, float x) {
    return (body){first, {x, x + 1, x + 2}, true, &body_new};
}
double body_weight(body b) { return b.first.s * b.first.m + b.axes[2]; }
void body_all(body* bs, int n) {
    for (int i = 0; i < n; i++) bs[i].on = bs[i].owner == (const void*)&body_new && i % 2 == 0;
}
int reds(const color* cs, int n) {
    int t = 0;
    for (int i = 0; i < n; i++) t += cs[i].r;
    return t;
}

int64_t fold(int64_t n, int64_t (*by)(int64_t, int32_t)) {
    int64_t t = 0;
    for (int32_t i = 0; i < n; i++) t = by(t, i);
    return t;
}
double mixed_by(mixed m, double (*by)(float, double, int8_t)) { return by(m.s, m.m, m.tag); }
bool any(const color* cs, int n, bool (*is)(color)) {
    for (int i = 0; i < n; i++)
        if (is(cs[i])) return true;
    return false;
}
void each_word(const char* text, void (*see)(const char*)) {
    char word[16];
    while (*text) {
        size_t n = strcspn(text, " ");
        memcpy(word, text, n);
        word[n] = 0;
        see(word);
        text += n + (text[n] == ' ');
    }
}
void counter_visit(counter* c, void* data, void (*see)(counter*, void*)) {
    see(c, data);
    see(NULL, c);
}
static atomic_bool gate;
void open_gate(void) { atomic_store(&gate, true); }
double gate_total(const double* xs, size_t n) {
    while (!atomic_load(&gate)) {
    }
    atomic_store(&gate, false);
    return total(xs, n);
}
int refuses(void) {
    errno = 7;
    return -1;
}
int reason(void) { return errno; }
const char* spelled(int n) {
    static _Thread_local char text[16];
    snprintf(text, sizeof text, "%d", n);
    return text;
}
static int64_t (*held)(int64_t);
void keep(int64_t (*by)(int64_t)) { held = by; }
int64_t kept(int64_t n) { return held(n); }
#ifdef _WIN32
#include <windows.h>
static DWORD WINAPI on_thread(void* by) { return (DWORD)(*(int64_t (**)(int64_t))by)(1); }
int64_t apart(int64_t (*by)(int64_t)) {
    HANDLE t = CreateThread(NULL, 0, on_thread, &by, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    return 0;
}
#else
#include <pthread.h>
static void* on_thread(void* by) {
    (*(int64_t (**)(int64_t))by)(1);
    return NULL;
}
int64_t apart(int64_t (*by)(int64_t)) {
    pthread_t t;
    pthread_create(&t, NULL, on_thread, &by);
    pthread_join(t, NULL);
    return 0;
}
#endif
