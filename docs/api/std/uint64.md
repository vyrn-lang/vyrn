# std/uint64

The home of `UInt64` and of the methods of every `UInt<N>`, which the machine
supplies.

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
