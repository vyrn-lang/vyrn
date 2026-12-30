# std/uint64

The home of `UInt64` and of the methods of every `UInt<N>`, which the machine
supplies.

## UInt

```vyrn
intrinsic type UInt<N: UInt32> where N == 8 || N == 16 || N == 32 || N == 64
```

An unsigned integer of `N` bits: `UInt<64>` is `UInt64`.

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
