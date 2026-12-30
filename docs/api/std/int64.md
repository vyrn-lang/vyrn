# std/int64

The home of `Int64` and of the methods of every `Int<N>`. `Int64.parse(s)`
needs no import.

## Int64.parse

```vyrn
fn Int64.parse(s: String) -> Option<Int64>
```

`s` as a decimal `Int64`: an optional `-`, then digits, all consumed;
anything else is `None`. `acc * 10 + d` wraps, so `"9223372036854775808"`
is `Int64.min` (`examples/numbytes.vyrn`). It reads no `+`.

## IntN.clz

```vyrn
fn Int<N>.clz<N: UInt32>(self: Int<N>) -> Int<N>
```

The count of zero bits above the highest set bit; the width when `self`
is 0.

## IntN.ctz

```vyrn
fn Int<N>.ctz<N: UInt32>(self: Int<N>) -> Int<N>
```

The count of zero bits below the lowest set bit; the width when `self`
is 0.

## IntN.popcount

```vyrn
fn Int<N>.popcount<N: UInt32>(self: Int<N>) -> Int<N>
```

The count of set bits.
