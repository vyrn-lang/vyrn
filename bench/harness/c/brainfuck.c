/* Brainfuck::Array, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
 *
 * A transcription of examples/brainfuck.vyrn. N is the first argument.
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

typedef struct {
    uint8_t *ops;
    int64_t *jumps;
    int64_t len;
} Program;

static char *source(int64_t depth)
{
    char *s = grow(NULL, 200 + 16 * (size_t)depth);
    strcpy(s, ">++[<+++++++++++++>-]<[[>+>+<<-]>[<+>-]++++++++[>++++++++<-]>.[-]<<>++++++++++");
    for (int64_t i = 0; i < depth; i++) {
        strcat(s, "[>++++++++++");
    }
    strcat(s, "[-]<-]");
    for (int64_t i = 1; i < depth; i++) {
        strcat(s, "<-]");
    }
    return strcat(s, "<-]++++++++++.");
}

static Program compile(const char *text)
{
    int64_t n = (int64_t)strlen(text);
    Program p = {grow(NULL, (size_t)n), grow(NULL, (size_t)n * sizeof(int64_t)), n};
    int64_t *open = grow(NULL, (size_t)n * sizeof(int64_t));
    int64_t depth = 0;
    for (int64_t at = 0; at < n; at++) {
        p.ops[at] = (uint8_t)text[at];
        p.jumps[at] = 0;
        if (text[at] == '[') {
            open[depth++] = at;
        } else if (text[at] == ']' && depth > 0) {
            int64_t start = open[--depth];
            p.jumps[start] = at;
            p.jumps[at] = start;
        }
    }
    free(open);
    return p;
}

static uint32_t run(const Program *p)
{
    int64_t len = 30000, at = 0;
    uint8_t *cells = calloc((size_t)len, 1);
    uint32_t result = 0;
    for (int64_t pc = 0; pc < p->len; pc++) {
        switch (p->ops[pc]) {
        case '+':
            cells[at]++;
            break;
        case '-':
            cells[at]--;
            break;
        case '>':
            at++;
            if (at == len) {
                cells = grow(cells, (size_t)len * 2);
                memset(cells + len, 0, (size_t)len);
                len *= 2;
            }
            break;
        case '<':
            if (at > 0) {
                at--;
            }
            break;
        case '[':
            if (cells[at] == 0) {
                pc = p->jumps[pc];
            }
            break;
        case ']':
            if (cells[at] != 0) {
                pc = p->jumps[pc];
            }
            break;
        case '.':
            result = (result << 2) + cells[at];
            break;
        }
    }
    free(cells);
    return result;
}

int main(int argc, char **argv)
{
    int64_t order = argc > 1 ? atoll(argv[1]) : 3;
    char *text = source(order);
    Program p = compile(text);
    printf("checksum %u\n", run(&p));
    free(text);
    free(p.ops);
    free(p.jumps);
    return 0;
}
