# std/database/sql

SQL queries whose values never become SQL text, and typed rows from what
a database answers. `std/database/sqlite`, `std/database/postgres` and `std/database/mysql` run them.

## SqlNull

```vyrn
type SqlNull = {  }
```

SQL's `NULL`.

## SqlBool

```vyrn
type SqlBool = { value: Bool }
```

A truth value.

## SqlInt

```vyrn
type SqlInt = { value: Int64 }
```

An integer.

## SqlFloat

```vyrn
type SqlFloat = { value: Float64 }
```

A floating-point number.

## SqlText

```vyrn
type SqlText = { value: String }
```

Text, and every value with no form of its own here, such as a date or a
`numeric`, as the database writes it.

## SqlBytes

```vyrn
type SqlBytes = { value: Array<UInt8> }
```

Bytes.

## SqlValue

```vyrn
type SqlValue = SqlNull | SqlBool | SqlInt | SqlFloat | SqlText | SqlBytes
```

One value a query sends or a database answers.

## SqlOffline

```vyrn
type SqlOffline = { why: String }
```

The database cannot be reached, or the connection to it ended.

## SqlConstraint

```vyrn
type SqlConstraint = { code: String, why: String }
```

The query breaks a rule of a table: a unique, foreign key, not null or check
constraint. `code` is the database's own.

## SqlRefused

```vyrn
type SqlRefused = { code: String, why: String }
```

The database refuses the query. `code` is its own.

## SqlMismatch

```vyrn
type SqlMismatch = { why: String }
```

The answer does not fit the type it is read as.

## SqlError

```vyrn
type SqlError = SqlOffline | SqlConstraint | SqlRefused | SqlMismatch
```

Why a query gave no answer.

## SqlQuery

```vyrn
type SqlQuery = { text: String, places: Array<Int64>, values: Array<SqlValue> }
```

A query or a part of one: its SQL with a `?` for each value, the byte where each of
these stands, and the values. `sql` makes one.

## ToSql

```vyrn
protocol ToSql { fn toSql(self) -> SqlQuery }
```

A type that a hole of a `sql` literal takes. A type of your own writes the
SQL that stands for it: `return sql"\{self.id}"`.

## FromSql

```vyrn
protocol FromSql { fn fromSql(v: consume SqlValue) -> Result<Self, String> }
```

A type that a column is read as, or why the value is none.

## FromRow

```vyrn
protocol FromRow { fn columns() -> Array<String>; fn fromRow(r: modify RowReader) -> Result<Self, SqlError> }
```

A type that a row is read as. `@row` before a record writes its impl.

### `fn columns() -> Array<String>`

The columns it reads, in the order it takes them.

### `fn fromRow(r: modify RowReader) -> Result<Self, SqlError>`

The value of the row that `r` stands at.

## Database

```vyrn
protocol Database { fn query(self, q: SqlQuery) -> Result<Rows, SqlError>; fn transaction<T>(self, work: fn(Self) -> Result<T, SqlError>) -> Result<T, SqlError> }
```

A database that answers SQL: `Sqlite`, `Postgres`, `MySql`, or a type of your
own. A function that takes any of them writes `await`, since a server has to
be waited for; with `Sqlite` it finishes at once.

```vyrn
import { Database, SqlError, sql } from "std/database/sql"

fn move<D: Database>(db: D, from: Int64, to: Int64, n: Int64) -> Result<Int64, SqlError> {
    return await db.transaction(tx -> {
        await tx.query(sql"UPDATE accounts SET held = held - \{n} WHERE id = \{from}")?
        return Ok((await tx.query(sql"UPDATE accounts SET held = held + \{n} WHERE id = \{to}"))?.changed)
    })
}
```

### `fn query(self, q: SqlQuery) -> Result<Rows, SqlError>`

Runs one statement. Each value is a hole: a place that the text writes
itself, and a second statement, are refused.

### `fn transaction<T>(self, work: fn(Self) -> Result<T, SqlError>) -> Result<T, SqlError>`

Runs `work` as one change: every query it runs on the database it is given
holds, or none does if it answers `Err`. A transaction in a transaction is a
part of it that can fail alone.

## sql

```vyrn
fn sql(parts: Array<String>, holes: consume Array<SqlQuery>) -> SqlQuery
```

The query of a `sql` literal. A hole is data: the database gets it beside
the SQL, so no input changes what the query does. A hole that holds a
`SqlQuery` puts that query there with its values.

```vyrn
import { SqlQuery, sql } from "std/database/sql"

fn adults(city: Option<String>) -> SqlQuery {
    let place = match city { Some(c) => sql"city = \{c}", None => sql"true" }
    return sql"SELECT name FROM users WHERE age >= \{18} AND \{place}"
}
```

## SqlQuery.hole

```vyrn
fn SqlQuery.hole<T: ToSql>(x: T) -> SqlQuery
```

What the hole of a `sql` literal makes of `x`.

## SqlQuery.add

```vyrn
fn SqlQuery.add(modify self: SqlQuery, more: consume SqlQuery) -> Unit
```

Adds `more` at the end.

## SqlQuery.marked

```vyrn
fn SqlQuery.marked(self: SqlQuery, mark: String, numbered: Bool) -> String
```

The SQL as a database reads it: `mark` stands for each value, with its
number from 1 if `numbered`.

## listed

```vyrn
fn listed<T: ToSql>(items: Array<T>) -> SqlQuery
```

`items` with a comma between each two, for `IN (\{listed(ids)})` or a list
of columns. An empty list is `NULL`, which `IN` finds nothing in.

## sqlName

```vyrn
fn sqlName(name: String) -> SqlQuery
```

`name` as the name of a table or a column, quoted, for a name the program
chooses as it runs.

## Rows

```vyrn
type Rows = { columns: Array<String>, cells: Array<SqlValue>, changed: Int64 }
```

What a query answered. `changed` is how many rows it wrote.

## Rows.records

```vyrn
fn Rows.records<T: FromRow>(consume self: Rows) -> Result<Array<T>, SqlError>
```

Each row as a `T`. The query names the columns that `T` reads, in any
order, and may answer more.

## Rows.first

```vyrn
fn Rows.first<T: FromRow>(consume self: Rows) -> Result<Option<T>, SqlError>
```

The first row as a `T`, or `None` if the query found none.

## Rows.values

```vyrn
fn Rows.values<T: FromSql>(consume self: Rows) -> Result<Array<T>, SqlError>
```

The values of the only column.

## Rows.value

```vyrn
fn Rows.value<T: FromSql>(consume self: Rows) -> Result<T, SqlError>
```

The only value of the only row, as `SELECT count(*)` answers.

## RowReader

```vyrn
type RowReader = { rows: Rows, order: Array<Int64>, at: Int64, next: Int64 }
```

A row being read, for a `FromRow` impl: it hands out the columns in the
order `FromRow.columns` lists them.

## RowReader.take

```vyrn
fn RowReader.take<T: FromSql>(modify self: RowReader) -> Result<T, SqlError>
```

The next column's value.

## RowReader.kept

```vyrn
fn RowReader.kept<T>(self: RowReader, x: consume Option<T>) -> Result<T, SqlError>
```

The value `x` of the column taken last, or that it breaks the rule of
its type.

## RowReader.broken

```vyrn
fn RowReader.broken<T>(self: RowReader) -> Result<T, SqlError>
```

That the value of the column taken last breaks the rule of its type.

## RowReader.brokenRow

```vyrn
fn RowReader.brokenRow<T>(self: RowReader, why: String) -> Result<T, SqlError>
```

That the values of the row break a rule of the record, which `why` names.

## RowReader.refused

```vyrn
fn RowReader.refused(self: RowReader, why: String) -> SqlError
```

## Column

```vyrn
type Column = { name: String }
```

The name of the column that a field is read from, if it is not the
field's own.

## row

```vyrn
fn row(t: TypeCode, iface: ModuleInterface) -> Code
```

Reads a row into the record it stands before: each field from the column of
its name, or of the name that a `@Column` before the field gives. A field of
a refinement type takes the values its rule accepts, and `Option` takes
`NULL`. A row that breaks a `where` of the record is an `SqlMismatch`.

```vyrn
import { Column, row } from "std/database/sql"

@row
type User = {
    id: Int64,
    email: Option<String>,
    @Column { name: "created_at" }
    created: String,
}
```
