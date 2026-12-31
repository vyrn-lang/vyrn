# std/uint64

The home of `UInt64` and of the methods of every `UInt<N>`, which the machine
supplies.

## UInt64.parse

```vyrn
fn UInt64.parse(s: String) -> Option<UInt64>
```

`s` as a decimal number: digits and nothing else. `None` for any other
text and for a number that does not fit.

## UIntN.clz

```vyrn
fn UInt<N>.clz<N: UInt32>(self: UInt<N>) -> UInt<N>
```

The count of zero bits above the highest set bit; the width when `self`
is 0.

## UIntN.ctz

```vyrn
fn UInt<N>.ctz<N: UInt32>(self: UInt<N>) -> UInt<N>
```

The count of zero bits below the lowest set bit; the width when `self`
is 0.

## UIntN.popcount

```vyrn
fn UInt<N>.popcount<N: UInt32>(self: UInt<N>) -> UInt<N>
```

The count of set bits.
