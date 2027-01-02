# std/database/sqlite

SQLite databases: a file, or memory, that the program reads and writes with
SQL.

```vyrn
import { print } from "std/io"
import { Database, FromRow, SqlError, row, sql } from "std/database/sql"
import { Sqlite } from "std/database/sqlite"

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
type Sqlite = { db: Handle, number: Int64 }
```

An open database and its number among those the program opened. Its release closes it.

## Sqlite.open

```vyrn
fn Sqlite.open(path: String) -> Result<Sqlite, SqlError>
```

Opens the database file at `path`, and makes it if there is none.
`:memory:` is a database that goes with the value. Foreign keys are
checked, which SQLite leaves off by itself, and a query waits up to 5
seconds for a lock that another program holds.

## Sqlite.openToRead

```vyrn
fn Sqlite.openToRead(path: String) -> Result<Sqlite, SqlError>
```

Opens the file at `path` to read it alone.
