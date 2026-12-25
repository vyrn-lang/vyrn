# std/uikit

What the components in `std/uikit` share, and the folder itself.

A component of the folder reads the theme `std/uikit/ui.json` through `std/theme`. A
field takes its label as a prop with no default, so a field without a name does not
compile, and its `name` is its id, which the ids of its hint and its error follow.

```text
import { componentsWith } from "std/vyx"
import { signup } from componentsWith("./components", "std/uikit")
```

## FieldKind

```vyrn
type FieldKind = String where value =~ "text|email|password|search|tel|url|number|date|time"
```

The kinds of `<input>` that take typed text.

## hintId

```vyrn
fn hintId(name: String) -> String
```

The id of the hint of the field `name`.

## errorId

```vyrn
fn errorId(name: String) -> String
```

The id of the error of the field `name`.

## noted

```vyrn
fn noted(name: String, hint: String, error: String) -> Option<String>
```

The value of `aria-describedby` on the field `name`: its error, then its hint, each
where it has text.

## invalid

```vyrn
fn invalid(error: String) -> Option<String>
```

The value of `aria-invalid` on a field whose error is `error`.

## switchRole

```vyrn
fn switchRole(on: Bool) -> Option<String>
```

The role of a checkbox shown as a switch when `on`.

## TableRow

```vyrn
type TableRow = { id: String, cells: Array<String> }
```

One row of a `<Table>`: its `id` in the table, and a text per column, the first of
which names the row.

## Cell

```vyrn
type Cell = { at: Int64, text: String }
```

A cell after a row's first, `at` its column.

## headOf

```vyrn
fn headOf(row: TableRow) -> String
```

The text that names `row`.

## cellsOf

```vyrn
fn cellsOf(row: TableRow) -> Array<Cell>
```

The cells of `row` after its first.

## countTo

```vyrn
fn countTo(n: Int64) -> Array<Int64>
```

`0` to `n - 1`, one per line of a `<Skeleton>`.

## reached

```vyrn
fn reached(value: Option<Int64>, max: Int64) -> Option<Int64>
```

The `value` of a `<progress>` held to `0` through `max`, or none while how much is
left is unknown.

## initials

```vyrn
fn initials(name: String) -> String
```

The first letters of the first and the last word of `name`, in capitals.
