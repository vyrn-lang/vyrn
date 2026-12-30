# std/uint64

The home of `UInt64` and of the methods of every `UInt<N>`, which the machine
supplies.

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
