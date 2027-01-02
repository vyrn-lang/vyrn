# std/test/values

Values that a `test` block asks for instead of writing them.

```vyrn
import { assertEq, panic } from "std/assert"
import { anyValue } from "std/test/values"

type Order = { id: Int64 where value > 0, tags: Array<String> }

test "JSON gives back the order it was made from" {
    let order = anyValue<Order>()
    let Valid(read) = fromJson<Order>(toJson(order)) else {
        panic("it does not read back")
    }
    assertEq(read, order)
}
```

`vyrn test` runs such a test 100 times, each time with other values. If a run fails, it
looks for the smallest values that still fail and prints them as code. The values are the
same in every `vyrn test`; `--seed` chooses others.

Many values are ones that code often forgets: the ends of a type or of its `where` range,
powers of two, two numbers whose sum is too large, `NaN`, empty and long texts, and the
numbers and texts of the code under test.

A generator of your own is a function that calls these and builds its result:

```vyrn
import { anyOf, anyValue } from "std/test/values"

type Range = { from: Int64, to: Int64 }

fn anyRange() -> Range {
    let from = anyValue<Int32>()
    let length = anyOf([0, 1, 10, 1000])
    return Range { from: Int64(from), to: Int64(from) + length }
}
```

## anyValue

```vyrn
fn anyValue<T>() -> T
```

A value of the type `T`, which follows every `where` of `T`.

`T` is a number, a `Bool`, a `String`, or a record, tuple, union, `Option`, `Result`,
array or map of them. A `where` with a range, a length or a pattern gives the values
their form. For any other rule the value is made again until it holds, up to 200 times. A
run whose value never holds does not count.

## anyBetween

```vyrn
fn anyBetween(lo: Int64, hi: Int64, callerLine: Int64) -> Int64
```

A number from `lo` to `hi`, both included, or `lo` if `hi` is below it.

## anyOf

```vyrn
fn anyOf<T>(xs: Array<T>, callerLine: Int64) -> T
```

One of `xs`, the first ones simpler than the last. It traps if there is none.

## assume

```vyrn
fn assume(c: Bool) -> Unit
```

Leaves the run out unless `c` holds: `assume(to > from)` for a test of ranges that are
not empty. Prefer a type's `where`, which finds such values faster.
