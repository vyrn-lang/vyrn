/* Calculator::Ast and Calculator::Interpreter, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
 *
 * A transcription of examples/calculator.vyrn. N is the first argument.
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

static int64_t *lookup(const Map *m, const char *key, size_t len)
{
    Slot *s = &m->slots[find(m, key, len)];
    return s->key == NULL ? NULL : &s->value;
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

static char *sample_program(int64_t lines)
{
    char *out = grow(NULL, 200 + (size_t)lines * 120);
    char *p = out;
    p += sprintf(p, "v0 = 1\n");
    for (int i = 0; i < 10; i++) {
        p += sprintf(p, "v%d = v%d + %d\n", i + 1, i, i + 1);
    }
    for (int i = 0; i < (int)lines; i++) {
        int v = i + 10;
        p += sprintf(p, "v%d = v%d + ", v, v - 1);
        switch (below(10)) {
        case 0:
            p += sprintf(p, "(v%d / 3) * 4 - %d / (3 + (18 - v%d)) %% v%d + 2 * ((9 - v%d) * (v%d + 7))",
                         v - 1, i, v - 2, v - 3, v - 6, v - 5);
            break;
        case 1:
            p += sprintf(p, "v%d + (v%d + v%d) * v%d - (v%d / v%d)", v - 1, v - 2, v - 3, v - 4, v - 5, v - 6);
            break;
        case 2:
            p += sprintf(p, "(3789 - (((v%d)))) + 1", v - 7);
            break;
        case 3:
            p += sprintf(p, "4/2 * (1-3) + v%d/v%d", v - 9, v - 5);
            break;
        case 4:
            p += sprintf(p, "1+2+3+4+5+6+v%d", v - 1);
            break;
        case 5:
            p += sprintf(p, "(99999 / v%d)", v - 3);
            break;
        case 6:
            p += sprintf(p, "0 + 0 - v%d", v - 8);
            break;
        case 7:
            p += sprintf(p, "((((((((((v%d)))))))))) * 2", v - 6);
            break;
        case 8:
            p += sprintf(p, "%d * (v%d%%6)%%7", i, v - 1);
            break;
        default:
            p += sprintf(p, "(1)/(0-v%d) + (v%d)", v - 5, v - 7);
            break;
        }
        p += sprintf(p, "\n");
    }
    return out;
}

typedef enum { NUMBER, VARIABLE, BINARY, ASSIGN } Kind;

typedef struct Expr {
    Kind kind;
    char op;
    int64_t value;
    char *name;
    struct Expr *left; /* also the value an ASSIGN stores */
    struct Expr *right;
} Expr;

static Expr *node(Expr e)
{
    Expr *p = grow(NULL, sizeof e);
    *p = e;
    return p;
}

static void discard(Expr *e)
{
    if (e != NULL) {
        free(e->name);
        discard(e->left);
        discard(e->right);
        free(e);
    }
}

typedef struct {
    const char *at;
} Parser;

static int is_digit(char b)
{
    return b >= '0' && b <= '9';
}

static int is_letter(char b)
{
    return (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z');
}

static char next(Parser *p)
{
    while (*p->at == ' ' || *p->at == '\n') {
        p->at++;
    }
    return *p->at;
}

static Expr *expression(Parser *p);

static Expr *factor(Parser *p)
{
    char b = next(p);
    if (is_digit(b)) {
        int64_t value = 0;
        while (is_digit(*p->at)) {
            value = value * 10 + (*p->at++ - '0');
        }
        return node((Expr){.kind = NUMBER, .value = value});
    }
    if (is_letter(b)) {
        const char *start = p->at;
        while (is_letter(*p->at) || is_digit(*p->at)) {
            p->at++;
        }
        size_t len = (size_t)(p->at - start);
        char *name = grow(NULL, len + 1);
        memcpy(name, start, len);
        name[len] = 0;
        if (next(p) == '=') {
            p->at++;
            return node((Expr){.kind = ASSIGN, .name = name, .left = expression(p)});
        }
        return node((Expr){.kind = VARIABLE, .name = name});
    }
    p->at++;
    if (b != '(') {
        return node((Expr){.kind = NUMBER});
    }
    Expr *e = expression(p);
    if (next(p) == ')') {
        p->at++;
    }
    return e;
}

static Expr *term(Parser *p)
{
    Expr *e = factor(p);
    while (next(p) == '*' || next(p) == '/' || next(p) == '%') {
        char op = *p->at++;
        Expr *right = factor(p);
        e = node((Expr){.kind = BINARY, .op = op, .left = e, .right = right});
    }
    return e;
}

static Expr *expression(Parser *p)
{
    Expr *e = term(p);
    while (next(p) == '+' || next(p) == '-') {
        char op = *p->at++;
        Expr *right = term(p);
        e = node((Expr){.kind = BINARY, .op = op, .left = e, .right = right});
    }
    return e;
}

/* Through uint64_t, because a signed overflow is undefined and wraps in Vyrn. */
static int64_t apply(char op, int64_t a, int64_t b)
{
    switch (op) {
    case '+':
        return (int64_t)((uint64_t)a + (uint64_t)b);
    case '-':
        return (int64_t)((uint64_t)a - (uint64_t)b);
    case '*':
        return (int64_t)((uint64_t)a * (uint64_t)b);
    }
    if (b == 0) {
        return 0;
    }
    return op == '/' ? a / b : a % b;
}

static int64_t evaluate(const Expr *e, Map *vars)
{
    switch (e->kind) {
    case NUMBER:
        return e->value;
    case VARIABLE: {
        int64_t *v = lookup(vars, e->name, strlen(e->name));
        return v == NULL ? 0 : *v;
    }
    case BINARY: {
        int64_t a = evaluate(e->left, vars);
        return apply(e->op, a, evaluate(e->right, vars));
    }
    case ASSIGN: {
        int64_t v = evaluate(e->left, vars);
        *entry(vars, e->name, strlen(e->name)) = v;
        return v;
    }
    }
    return 0;
}

int main(int argc, char **argv)
{
    int64_t order = argc > 1 ? atoll(argv[1]) : 1;
    char *text = sample_program(11000);
    int64_t parsed = 0;
    uint32_t sum = 0;
    for (int64_t r = 0; r < order; r++) {
        Parser p = {text};
        Expr **lines = NULL;
        size_t len = 0, cap = 0;
        while (next(&p) != 0) {
            if (len == cap) {
                cap = cap == 0 ? 16 : cap * 2;
                lines = grow(lines, cap * sizeof *lines);
            }
            lines[len++] = expression(&p);
        }
        parsed += (int64_t)len;
        Map vars = map_new();
        int64_t result = 0;
        for (size_t i = 0; i < len; i++) {
            result = evaluate(lines[i], &vars);
        }
        sum += (uint32_t)result;
        map_free(&vars);
        for (size_t i = 0; i < len; i++) {
            discard(lines[i]);
        }
        free(lines);
    }
    printf("lines %lld checksum %u\n", (long long)parsed, sum);
    free(text);
    return 0;
}
