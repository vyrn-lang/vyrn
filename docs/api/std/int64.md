# std/int64

The home of `Int64` and of the methods of every `Int<N>`. `Int64.parse(s)`
needs no import.

## Int64.parse

```vyrn
fn Int64.parse(s: String) -> Option<Int64>
```

`s` as a decimal number: an optional `-`, then digits, and nothing else.
`None` for any other text and for a number that does not fit. It reads
no `+`.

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
