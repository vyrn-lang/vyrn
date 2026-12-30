#include "sqlite.h"

#include <string.h>

/* The statements a connection keeps at rest. */
enum { KEPT = 64 };

int vyrn_sqlite_open(const char *path, int flags, sqlite3 **db) {
    int code = sqlite3_open_v2(path, db, flags, NULL);
    if (*db) sqlite3_extended_result_codes(*db, 1);
    return code;
}

void vyrn_sqlite_close(sqlite3 *db) {
    sqlite3_stmt *st;
    while ((st = sqlite3_next_stmt(db, NULL))) sqlite3_finalize(st);
    sqlite3_close(db);
}

int vyrn_sqlite_prepare(sqlite3 *db, const uint8_t *sql, int64_t length,
                        int64_t *used, sqlite3_stmt **st) {
    for (*st = sqlite3_next_stmt(db, NULL); *st; *st = sqlite3_next_stmt(db, *st)) {
        const char *text = sqlite3_sql(*st);
        size_t n = strlen(text);
        if (n == (size_t)length && !memcmp(text, sql, n) && !sqlite3_stmt_busy(*st)) {
            *used = length;
            return SQLITE_OK;
        }
    }
    if (length > INT32_MAX) return SQLITE_TOOBIG;
    const char *rest = NULL;
    int code = sqlite3_prepare_v3(db, (const char *)sql, (int)length,
                                  SQLITE_PREPARE_PERSISTENT, st, &rest);
    *used = rest ? (const uint8_t *)rest - sql : length;
    return code;
}

void vyrn_sqlite_done(sqlite3 *db, sqlite3_stmt *st) {
    int kept = 0;
    for (sqlite3_stmt *s = sqlite3_next_stmt(db, NULL); s; s = sqlite3_next_stmt(db, s)) kept++;
    if (kept > KEPT) {
        sqlite3_finalize(st);
        return;
    }
    sqlite3_reset(st);
    sqlite3_clear_bindings(st);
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
