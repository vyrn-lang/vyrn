/* A transcription of bench/harness/vyrn/sqlorders.vyrn. N is the first argument. */
#ifdef _WIN32
#include <winsqlite/winsqlite3.h>
#else
#include <sqlite3.h>
#endif
#include <stdio.h>
#include <stdlib.h>

static sqlite3 *db;

static void must(int good) {
    if (good) return;
    fprintf(stderr, "no answer: %s\n", sqlite3_errmsg(db));
    exit(1);
}

static sqlite3_stmt *prepare(const char *text) {
    sqlite3_stmt *s;
    must(sqlite3_prepare_v2(db, text, -1, &s, NULL) == SQLITE_OK);
    return s;
}

int main(int argc, char **argv) {
    long long size = (argc > 1 ? atoi(argv[1]) : 1) * 1000LL, sum = 0;
    must(sqlite3_open(":memory:", &db) == SQLITE_OK);
    must(sqlite3_exec(db, "CREATE TABLE orders (id INTEGER PRIMARY KEY, buyer TEXT NOT NULL, cents INTEGER NOT NULL)", 0, 0, 0) == SQLITE_OK);
    must(sqlite3_exec(db, "BEGIN", 0, 0, 0) == SQLITE_OK);
    sqlite3_stmt *add = prepare("INSERT INTO orders (id, buyer, cents) VALUES (?, ?, ?)");
    for (long long id = 0; id < size; id++) {
        char buyer[32];
        int n = snprintf(buyer, sizeof buyer, "buyer %lld", id * 7919 % 997);
        sqlite3_bind_int64(add, 1, id);
        sqlite3_bind_text(add, 2, buyer, n, SQLITE_STATIC);
        sqlite3_bind_int64(add, 3, id * 31 % 10007);
        must(sqlite3_step(add) == SQLITE_DONE);
        sqlite3_reset(add);
    }
    sqlite3_finalize(add);
    must(sqlite3_exec(db, "COMMIT", 0, 0, 0) == SQLITE_OK);
    sqlite3_stmt *one = prepare("SELECT buyer, cents FROM orders WHERE id = ?");
    for (long long i = 0; i < size / 10; i++) {
        sqlite3_bind_int64(one, 1, i * 7907 % size);
        must(sqlite3_step(one) == SQLITE_ROW);
        sum += sqlite3_column_bytes(one, 0) + sqlite3_column_int64(one, 1);
        sqlite3_reset(one);
    }
    sqlite3_finalize(one);
    printf("looked up %lld\n", sum);
    sqlite3_stmt *best = prepare("SELECT buyer, COUNT(*) AS orders, SUM(cents) AS cents FROM orders GROUP BY buyer ORDER BY cents DESC, buyer LIMIT 5");
    while (sqlite3_step(best) == SQLITE_ROW)
        printf("%s %lld %lld\n", (const char *)sqlite3_column_text(best, 0), (long long)sqlite3_column_int64(best, 1), (long long)sqlite3_column_int64(best, 2));
    sqlite3_finalize(best);
    sqlite3_close(db);
    return 0;
}
