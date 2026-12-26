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
type FieldKind = String where value =~ "text|email|password|search|tel|url"
```

The kinds of `<input>` that take typed text.

## TimeText

```vyrn
type TimeText = String where value =~ "|([01][0-9]|2[0-3]):[0-5][0-9]"
```

A time of day as `HH:MM`, or "" for none.

## ColorText

```vyrn
type ColorText = String where value =~ "#[0-9a-fA-F]{6}"
```

A colour as `#` and six hexadecimal digits, the form `<input type="color">` takes.

## GroupLook

```vyrn
type GroupLook = String where value =~ "list|row|segments"
```

How the answers of a `<Group>` stand.

## Corner

```vyrn
type Corner = String where value =~ "(top|bottom)-(start|end)"
```

The corner of the window where `<Toasts>` stands.

## Side

```vyrn
type Side = String where value =~ "start|end|top|bottom"
```

The edge of the window a `<Drawer>` stands at.

## ButtonCommand

```vyrn
type ButtonCommand = String where value =~ "|show-modal|close|request-close|show-popover|hide-popover|toggle-popover|--[a-z0-9-]+"
```

What a `<Button>` tells the element its `target` names, "" for nothing: a command the
browser runs, or `--name` for a script's own.

## PinLength

```vyrn
type PinLength = Int64 where value >= 4 && value <= 8
```

How many characters a `<PinInput>` takes.

## pinPattern

```vyrn
fn pinPattern(length: PinLength, letters: Bool) -> String
```

The `pattern` of a code of `length` digits, or of digits and Latin letters.

## pinKeys

```vyrn
fn pinKeys(letters: Bool) -> String
```

The keyboard a phone shows for a code.

## ratingChoices

```vyrn
fn ratingChoices(labels: Array<String>) -> Array<Choice>
```

`labels` as the answers of a `<Rating>`, whose values count from 1.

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

## listId

```vyrn
fn listId(name: String) -> String
```

The id of the texts a `<Combobox>` named `name` offers.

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

## PagePlace

```vyrn
type PagePlace = { at: Int64, gap: Bool }
```

One place in a `<Pagination>`: the page `at`, or a `gap` that stands for the pages
from `at` to the next place.

## pagesAround

```vyrn
fn pagesAround(page: Int64, count: Int64) -> Array<PagePlace>
```

The places a reader on `page` of `count` is shown: the first page, the last, `page`
with one on each side, and a gap over two pages or more. A page left out alone is
shown in place of its gap.

## StepState

```vyrn
type StepState = String where value =~ "done|current|ahead"
```

Where a step stands against the one being done.

## StepRow

```vyrn
type StepRow = { at: Int64, label: String, state: StepState }
```

One step of a `<Steps>`, `at` its place in the list.

## stepsOf

```vyrn
fn stepsOf(labels: Array<String>, current: Int64) -> Array<StepRow>
```

`labels` as steps, of which `current` is being done, counted from 0.

## currentStep

```vyrn
fn currentStep(step: StepRow) -> Option<String>
```

The value of `aria-current` on `step`.

## Moment

```vyrn
type Moment = { id: String, date: String, shown: String, title: String, body: String }
```

One entry of a `<Timeline>`: `date` as `datetime` reads it, and as it is `shown`.

## initials

```vyrn
fn initials(name: String) -> String
```

The first letters of the first and the last word of `name`, in capitals.
