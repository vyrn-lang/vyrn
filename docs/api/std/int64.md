# std/int64

The `impl Int64` block: `Int64.parse(s)` calls its functions with no
import.

## Int64.parse

```vyrn
fn Int64.parse(s: String) -> Option<Int64>
```

`s` as a decimal `Int64`: an optional `-`, then digits, all consumed;
anything else is `None`. `acc * 10 + d` wraps, so `"9223372036854775808"`
is `Int64.min` (`examples/numbytes.vyrn`). It reads no `+`.

## Int64.clz

```vyrn
fn Int64.clz(self: Int64) -> Int64
```

The count of zero bits above the highest set bit; the width when `self`
is 0.

## Int64.ctz

```vyrn
fn Int64.ctz(self: Int64) -> Int64
```

The count of zero bits below the lowest set bit; the width when `self`
is 0.

## Int64.popcount

```vyrn
fn Int64.popcount(self: Int64) -> Int64
```

The count of set bits.
