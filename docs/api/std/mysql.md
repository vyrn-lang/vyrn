# std/mysql

MySQL and MariaDB databases, over TCP, TLS or a Unix socket.

```vyrn
import { env } from "std/env"
import { MySql } from "std/mysql"
import { SqlError, row, sql } from "std/sql"

let db: MySql = MySql.at(env("DATABASE_URL") ?? "mysql://app@localhost/app")

@row
type User = { id: Int64, name: String }

fn adults() -> Result<Array<User>, SqlError> {
    return (await db.query(sql"SELECT id, name FROM users WHERE age >= \{18}"))?.records<User>()
}
```

A `MySql` keeps its connections open and hands each query a free one, so a
program makes one and shares it. A query that waits lets other tasks run.

An integer or a `BOOLEAN` column, which MySQL keeps as 0 and 1, answers an
integer; `FLOAT` and `DOUBLE` a floating-point number; `BLOB`, `BINARY` and
`BIT` bytes. Any other type, such as `DECIMAL`, `DATETIME` or `JSON`, answers
its text. An `INSERT` that makes a number for an `AUTO_INCREMENT` column
answers it as one row with the column `last_insert_id`.

Each connection sets `ANSI_QUOTES`, so `"name"` names a column as it does in
every other database, and `'text'` is text.

## MySql

```vyrn
type MySql = { seat: Seat }
```

A database. It is a plain value, so module state, a record and a forked task
may hold it, and each copy means the same connections. `transaction` hands
its function one whose queries belong to the transaction.

## MySql.at

```vyrn
fn MySql.at(address: String, most: Int64 where value >= 1 = 10, roots: String = "") -> MySql
```

The database at `address`, such as
`mysql://user:password@host:3306/name`, with at most `most`
connections. It connects when a query needs it, so a wrong address is
the first query's error.

A connection to another machine is encrypted, and the server's
certificate has to name the host and lead to a public authority or to
one of the PEM certificates `roots`. `?ssl-mode=disabled` sends
everything in the open, and `?ssl-mode=preferred` does so where the
server cannot encrypt. For a Unix socket, write `?socket=` and its path.

## MySql.query

```vyrn
fn MySql.query(self: MySql, q: SqlQuery) -> Result<Rows, SqlError>
```

Runs one statement. Each value is a hole: a `?` that the text writes itself is
refused.

## MySql.transaction

```vyrn
fn MySql.transaction<T>(self: MySql, work: fn(MySql) -> Result<T, SqlError>) -> Result<T, SqlError>
```

Runs `work` as one change: every query it runs on the database it is
given holds, or none does where it answers `Err`. A transaction in a
transaction is a part of it that can fail alone. MySQL ends a
transaction at a statement such as `CREATE TABLE`, and what ran before
it holds then.

```vyrn
import { MySql } from "std/mysql"
import { SqlError, sql } from "std/sql"

fn move(db: MySql, from: Int64, to: Int64, n: Int64) -> Result<Int64, SqlError> {
    return await db.transaction(tx -> {
        await tx.query(sql"UPDATE accounts SET held = held - \{n} WHERE id = \{from}")?
        return Ok((await tx.query(sql"UPDATE accounts SET held = held + \{n} WHERE id = \{to}"))?.changed)
    })
}
```

## MySql.close

```vyrn
fn MySql.close(self: MySql) -> Unit
```

Closes the connections that no query uses, and each other one when its
query ends. A query after it is refused.
