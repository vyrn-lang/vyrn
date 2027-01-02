#include "sqlite.h"

#include <stdlib.h>
#include <string.h>

/* The statements a connection keeps at rest. */
enum { KEPT = 64 };

/* The one used last stands last. SQLite's own list of a connection holds the statements of
 * its full-text and other virtual tables too, which are not ours to free. */
struct vyrn_statements {
    int count;
    sqlite3_stmt *at[KEPT];
};

int vyrn_sqlite_open(const char *path, int flags, sqlite3 **db, vyrn_statements **kept) {
    *kept = calloc(1, sizeof **kept);
    if (!*kept) return SQLITE_NOMEM;
    int code = sqlite3_open_v2(path, db, flags, NULL);
    if (*db) {
        sqlite3_extended_result_codes(*db, 1);
    } else {
        free(*kept);
        *kept = NULL;
    }
    return code;
}

void vyrn_sqlite_close(sqlite3 *db, vyrn_statements *kept) {
    for (int i = 0; i < kept->count; i++) sqlite3_finalize(kept->at[i]);
    free(kept);
    sqlite3_close(db);
}

/* Takes statement `i` out of `kept`. */
static sqlite3_stmt *taken(vyrn_statements *kept, int i) {
    sqlite3_stmt *st = kept->at[i];
    kept->count--;
    memmove(kept->at + i, kept->at + i + 1, (size_t)(kept->count - i) * sizeof *kept->at);
    return st;
}

int vyrn_sqlite_prepare(sqlite3 *db, vyrn_statements *kept, const uint8_t *sql, int64_t length,
                        int32_t *several, sqlite3_stmt **st) {
    for (int i = kept->count - 1; i >= 0; i--) {
        const char *text = sqlite3_sql(kept->at[i]);
        if (strlen(text) == (size_t)length && !memcmp(text, sql, (size_t)length)) {
            *st = taken(kept, i);
            return SQLITE_OK;
        }
    }
    if (length > INT32_MAX) return SQLITE_TOOBIG;
    const char *at = (const char *)sql, *end = at + length;
    while (at < end) {
        sqlite3_stmt *next = NULL;
        const char *rest = at;
        int code = sqlite3_prepare_v3(db, at, (int)(end - at), SQLITE_PREPARE_PERSISTENT,
                                      &next, &rest);
        if (code && !*st) return code;
        /* SQLite reads up to a NUL and leaves what follows it. */
        if (code || (next && *st) || rest == at) {
            sqlite3_finalize(next);
            *several = 1;
            return SQLITE_OK;
        }
        if (next) *st = next;
        at = rest;
    }
    return SQLITE_OK;
}

void vyrn_sqlite_done(vyrn_statements *kept, sqlite3_stmt *st) {
    sqlite3_reset(st);
    sqlite3_clear_bindings(st);
    if (kept->count == KEPT) sqlite3_finalize(taken(kept, 0));
    kept->at[kept->count++] = st;
}

int vyrn_sqlite_text(sqlite3_stmt *st, int at, const uint8_t *text, int64_t length) {
    return sqlite3_bind_text64(st, at, (const char *)text, (sqlite3_uint64)length,
                               SQLITE_TRANSIENT, SQLITE_UTF8);
}

int vyrn_sqlite_blob(sqlite3_stmt *st, int at, const uint8_t *bytes, int64_t length) {
    return sqlite3_bind_blob64(st, at, bytes, (sqlite3_uint64)length, SQLITE_TRANSIENT);
}

void vyrn_sqlite_column(sqlite3_stmt *st, int at, uint8_t *to, int64_t length) {
    const void *from = sqlite3_column_blob(st, at);
    if (from) memcpy(to, from, (size_t)length);
}
