# std/int64

The home of `Int64` and of the methods of every `Int<N>`. `Int64.parse(s)`
needs no import.

## Int64.parse

```vyrn
fn Int64.parse(s: String) -> Option<Int64>
```

The whole number that `s` writes: digits, with an optional `-` before them.
The result is `None` for any other text. A number too large for an `Int64`
wraps around: `"9223372036854775808"` gives `Int64.min`.

## Int

```vyrn
type Int<N: UInt32> where N == 8 || N == 16 || N == 32 || N == 64
```

A signed integer of `N` bits: `Int<64>` is `Int64`.

## IntN.clz

```vyrn
fn Int<N>.clz<N: UInt32>(self: Int<N>) -> Int<N>
```

How many zero bits come before the highest bit that is 1. For 0 it is all
the bits: 64 for a 64-bit integer.

## IntN.ctz

```vyrn
fn Int<N>.ctz<N: UInt32>(self: Int<N>) -> Int<N>
```

How many zero bits come after the lowest bit that is 1. For 0 it is all
the bits: 64 for a 64-bit integer.

## IntN.popcount

```vyrn
fn Int<N>.popcount<N: UInt32>(self: Int<N>) -> Int<N>
```

How many of the bits are 1.
