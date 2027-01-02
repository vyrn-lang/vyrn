#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* A counter behind a pointer. */
typedef struct counter counter;
int counter_open(int64_t start, counter** out);
counter* counter_new(int64_t start);
void counter_add(counter* c, int64_t n);
int64_t counter_value(const counter* c);
const char* counter_name(const counter* c);
void counter_free(counter* c);

/* Each scalar, each way. */
int8_t narrow(int8_t a, uint8_t b, int16_t c, uint16_t d, int32_t e, uint32_t f, uint64_t g);
bool flip(bool on);
float half(float x);
void both(int32_t* n, bool* on, double* x);

/* Arrays, and text that may be missing or is not UTF-8. */
double total(const double* xs, size_t n);
void scale(int32_t* xs, size_t n);
int64_t sum(const int64_t* xs, int n);
int length(const char* text);
const char* latin(void);
const char* missing(void);

/* Records: by value, behind an address, in arrays, and one in another. */
typedef struct { uint8_t r, g, b, a; } color;
typedef struct { float s; double m; int8_t tag; } mixed;
typedef struct { mixed first; float axes[3]; bool on; const void* owner; } body;
color inverted(color c);
void fade(color* c, uint8_t by);
body body_new(mixed first, float x);
double body_weight(body b);
void body_all(body* bs, int n);
int reds(const color* cs, int n);

/* Functions that call back. */
int64_t fold(int64_t n, int64_t (*by)(int64_t, int32_t));
double mixed_by(mixed m, double (*by)(float, double, int8_t));
bool any(const color* cs, int n, bool (*is)(color));
void each_word(const char* text, void (*see)(const char*));
void counter_visit(counter* c, void* data, void (*see)(counter*, void*));
void keep(int64_t (*by)(int64_t));
int64_t kept(int64_t n);
int64_t apart(int64_t (*by)(int64_t));

/* `gate_total` waits for `open_gate`, which another thread calls. */
void open_gate(void);
double gate_total(const double* xs, size_t n);

/* What belongs to the thread of the call: `errno`, and the text of `spelled`. */
int refuses(void);
int reason(void);
const char* spelled(int n);
