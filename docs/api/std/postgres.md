# std/postgres

PostgreSQL databases, over TCP, TLS or a Unix socket.

```vyrn
import { env } from "std/env"
import { Postgres } from "std/postgres"
import { SqlError, SqlQuery, row, sql } from "std/sql"

let db: Postgres = Postgres.at(env("DATABASE_URL") ?? "postgres://app@localhost/app")

@row
type User = { id: Int64, name: String }

fn adults() -> Result<Array<User>, SqlError> {
    return (await db.query(sql"SELECT id, name FROM users WHERE age >= \{18}"))?.records<User>()
}
```

A `Postgres` keeps its connections open and hands each query a free one, so
a program makes one and shares it. A query that waits lets other tasks run.

A column of type `boolean`, an integer, `real`, `double precision` or
`bytea` answers the value of that kind. Any other type, such as `numeric`,
`timestamptz`, `uuid` or `jsonb`, answers its text. The database reads a
value as the type its place in the SQL needs; where the SQL names none, as
in `SELECT \{5}`, write it: `SELECT \{5}::int8`.

## Postgres

```vyrn
type Postgres = { seat: Seat }
```

A database. It is a plain value, so module state, a record and a forked task
may hold it, and each copy means the same connections. `transaction` hands
its function one whose queries belong to the transaction.

## Postgres.at

```vyrn
fn Postgres.at(address: String, most: Int64 where value >= 1 = 10, roots: String = "") -> Postgres
```

The database at `address`, such as
`postgres://user:password@host:5432/name`, with at most `most`
connections. It connects when a query needs it, so a wrong address is
the first query's error.

A connection to another machine is encrypted, and the server's
certificate has to name the host and lead to a public authority or to
one of the PEM certificates `roots`. `?sslmode=disable` sends everything
in the open, and `?sslmode=prefer` does so where the server cannot
encrypt. For a Unix socket, write `?host=` and its directory.

## Postgres.query

```vyrn
fn Postgres.query(self: Postgres, q: SqlQuery) -> Result<Rows, SqlError>
```

Runs one statement. Its holes are `$1`, `$2` and so on, in order, so a `$1`
that the text writes itself is the first hole again, and a number above the
holes is refused.

## Postgres.transaction

```vyrn
fn Postgres.transaction<T>(self: Postgres, work: fn(Postgres) -> Result<T, SqlError>) -> Result<T, SqlError>
```

Runs `work` as one change: every query it runs on the database it is
given holds, or none does where it answers `Err`. A transaction in a
transaction is a part of it that can fail alone.

```vyrn
import { Postgres } from "std/postgres"
import { SqlError, sql } from "std/sql"

fn move(db: Postgres, from: Int64, to: Int64, n: Int64) -> Result<Int64, SqlError> {
    return await db.transaction(tx -> {
        await tx.query(sql"UPDATE accounts SET held = held - \{n} WHERE id = \{from}")?
        return Ok((await tx.query(sql"UPDATE accounts SET held = held + \{n} WHERE id = \{to}"))?.changed)
    })
}
```

## Postgres.close

```vyrn
fn Postgres.close(self: Postgres) -> Unit
```

Closes the connections that no query uses, and each other one when its
query ends. A query after it is refused.
