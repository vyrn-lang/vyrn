# std/types/uint64

The home of `UInt64` and of the methods of every `UInt<N>`, which the machine
supplies.

## UInt

```vyrn
type UInt<N: UInt32> where N == 8 || N == 16 || N == 32 || N == 64
```

An unsigned integer of `N` bits: `UInt<64>` is `UInt64`.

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

How many zero bits come before the highest bit that is 1. For 0 it is all
the bits: 64 for a 64-bit integer.

## UIntN.ctz

```vyrn
fn UInt<N>.ctz<N: UInt32>(self: UInt<N>) -> UInt<N>
```

How many zero bits come after the lowest bit that is 1. For 0 it is all
the bits: 64 for a 64-bit integer.

## UIntN.popcount

```vyrn
fn UInt<N>.popcount<N: UInt32>(self: UInt<N>) -> UInt<N>
```

How many of the bits are 1.
