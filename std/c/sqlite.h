/* What std/database/sqlite calls: SQLite's own functions, and the few whose C signature
 * a Vyrn declaration cannot say. */
#ifndef VYRN_SQLITE_H
#define VYRN_SQLITE_H

#ifdef _WIN32
/* The SQLite that Windows itself holds. */
#include <winsqlite/winsqlite3.h>
#else
#include <sqlite3.h>
#endif
#include <stdint.h>

/* The statements that a connection keeps for the next queries of their texts. */
typedef struct vyrn_statements vyrn_statements;

/* Opens the database at `path` with SQLite's OPEN `flags`. */
int vyrn_sqlite_open(const char *path, int flags, sqlite3 **db, vyrn_statements **kept);

/* Closes `db` and every statement it kept. */
void vyrn_sqlite_close(sqlite3 *db, vyrn_statements *kept);

/* Prepares the one statement of `sql`, or takes one of the same text from `kept`. `*st` is
 * NULL if the text holds blanks and comments alone. `*several` is set if anything but those
 * stands beside the statement. */
int vyrn_sqlite_prepare(sqlite3 *db, vyrn_statements *kept, const uint8_t *sql, int64_t length,
                        int32_t *several, sqlite3_stmt **st);

/* Keeps `st` for the next query of its text, in place of the one used longest ago where
 * enough are kept. */
void vyrn_sqlite_done(vyrn_statements *kept, sqlite3_stmt *st);

/* The value of parameter `at`, copied. */
int vyrn_sqlite_text(sqlite3_stmt *st, int at, const uint8_t *text, int64_t length);
int vyrn_sqlite_blob(sqlite3_stmt *st, int at, const uint8_t *bytes, int64_t length);

/* The bytes of column `at`, as many as sqlite3_column_bytes says. */
void vyrn_sqlite_column(sqlite3_stmt *st, int at, uint8_t *to, int64_t length);

#endif
