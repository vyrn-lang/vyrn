# std/sqlite

SQLite databases: a file, or memory, that the program reads and writes with
SQL.

```vyrn
import { print } from "std/io"
import { FromRow, SqlError, row, sql } from "std/sql"
import { Sqlite } from "std/sqlite"

@row
type User = { id: Int64, name: String }

fn greet() -> Result<Int64, SqlError> {
    let db = Sqlite.open("app.db")?
    db.query(sql"CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")?
    db.query(sql"INSERT INTO users (name) VALUES (\{"Ada"})")?
    for u in db.query(sql"SELECT id, name FROM users ORDER BY id")?.records<User>()? {
        print("\{u.id} \{u.name}")
    }
    return Ok(0)
}

fn main() -> Int64 {
    match greet() {
        Ok(_) => {},
        Err(e) => print("no answer: \{e}"),
    }
    return 0
}
```

A query holds the thread that runs every task until it ends, so a server
keeps its queries short. A native program or `vyrn run` opens a database; a
page and a wasm module do not.

## Sqlite

```vyrn
type Sqlite = { at: sqlite3 }
```

An open database. Its release closes it.

## Sqlite.open

```vyrn
fn Sqlite.open(path: String) -> Result<Sqlite, SqlError>
```

Opens the database file at `path`, and makes it where there is none.
`:memory:` is a database that goes with the value. Foreign keys are
checked, which SQLite leaves off by itself, and a query waits up to 5
seconds for a lock that another program holds.

## Sqlite.openToRead

```vyrn
fn Sqlite.openToRead(path: String) -> Result<Sqlite, SqlError>
```

Opens the file at `path` to read it alone.

## Sqlite.query

```vyrn
fn Sqlite.query(self: Sqlite, q: SqlQuery) -> Result<Rows, SqlError>
```

Runs one statement. Each value is a hole: a `?` that the text writes itself,
and a second statement, are refused. SQLite keeps no truth value, so a `Bool` is 1 or 0.

## Sqlite.transaction

```vyrn
fn Sqlite.transaction<T>(self: Sqlite, work: fn() -> Result<T, SqlError>) -> Result<T, SqlError>
```

Runs `work` as one change: every query of it holds, or none does where
it answers `Err`. It takes the lock for writing at its start, so it waits
its turn there and not in the middle. A `work` that waits for anything
else is refused, so no other task's query joins the change.

```vyrn
import { SqlError, sql } from "std/sql"
import { Sqlite } from "std/sqlite"

fn move(db: Sqlite, from: Int64, to: Int64, n: Int64) -> Result<Int64, SqlError> {
    return db.transaction(() -> {
        db.query(sql"UPDATE accounts SET held = held - \{n} WHERE id = \{from}")?
        return Ok(db.query(sql"UPDATE accounts SET held = held + \{n} WHERE id = \{to}")?.changed)
    })
}
```
