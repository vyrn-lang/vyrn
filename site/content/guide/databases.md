---
title: "Databases"
description: "Run SQL on SQLite, PostgreSQL and MySQL, read rows as records, and group changes in a transaction."
group: "Other systems"
order: 1
---

## Ask a question {#query}

`std/database/sqlite` opens a database file. `:memory:` is a database that exists only while the program runs:

[sqlite](../../guide/sqlite.vyrn)

1. `@row` Writes the code that reads a row as a `Novel`. The columns have the names of the fields.
2. `\{least}` Sent to the database as a value, never as part of the SQL.
3. `records<Novel>()` One record for each row.

```console
$ vyrn run site/guide/sqlite.vyrn
Dune: 612 pages
done
```

Because each `\{ }` is a value, text from a user cannot change the query.

## What a query returns {#rows}

`query` returns `Rows`. These methods read them:

| Method | Result |
| --- | --- |
| `records<Novel>()` | all rows, as an array of records |
| `first<Novel>()` | the first row, or `None` |
| `values<String>()` | the values of the only column |
| `value<Int64>()` | the only value of the only row, such as a `count(*)` |

`changed` is the number of rows that the query wrote.

A column that can be `NULL` is read into an `Option`.

## When a query fails {#errors}

| Error | Cause |
| --- | --- |
| `SqlOffline` | the database cannot be reached |
| `SqlConstraint` | the change breaks a rule of a table, such as `UNIQUE` |
| `SqlRefused` | any other refusal, such as a mistake in the SQL |
| `SqlMismatch` | the answer does not fit the type it is read as |

## All changes or none {#transaction}

`transaction` keeps its changes only if the function returns `Ok`. Ada has 50 here and tries to pay 80:

[sqlmove](../../guide/sqlmove.vyrn)

1. `db.transaction(tx` Starts the transaction. `tx` is the database inside it.
2. `add(tx, to, amount)` Bob receives the money first.
3. `0 - amount` This breaks the rule `held >= 0`. The function returns the error, and Bob's change is undone.
4. `SqlConstraint(code, why)` The reason, in the words of the database.

```console
$ vyrn run site/guide/sqlmove.vyrn
not paid: CHECK constraint failed: held >= 0
Bob has 0
```

## PostgreSQL and MySQL {#servers}

A server is opened by its address. The queries are the same, with `await` before them:

[postgres](../../guide/postgres.vyrn)

1. `let db: Postgres` One value for the whole program. It holds up to ten connections and gives each query a free one.
2. `env("DATABASE_URL")` Keeps the password out of the code.
3. `await db.query` Other tasks run during the wait.

For MySQL and MariaDB, use `MySql.at("mysql://...")` from [std/database/mysql](/docs/std/database/mysql.html).

- `Postgres.at` opens no connection. A wrong address is the error of the first query.
- A connection to another machine is encrypted, and the certificate of the server is checked.
- Inside `transaction`, run the queries on `tx`. A query on `db` takes another connection and is not part of it.

## What you need {#needs}

| Database | On your machine |
| --- | --- |
| SQLite | the library `sqlite3` and `clang`. Windows already has the library |
| PostgreSQL, MySQL | nothing. The drivers are written in Vyrn |

A program in a browser cannot open any of them. It asks a [server](/web/api.html).
