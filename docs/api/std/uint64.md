# std/uint64

The home of `UInt64`: its builtin methods, which the machine supplies.

## UInt64.clz

```vyrn
fn UInt64.clz(self: UInt64) -> UInt64
```

The count of zero bits above the highest set bit; the width when `self`
is 0.

## UInt64.ctz

```vyrn
fn UInt64.ctz(self: UInt64) -> UInt64
```

The count of zero bits below the lowest set bit; the width when `self`
is 0.

## UInt64.popcount

```vyrn
fn UInt64.popcount(self: UInt64) -> UInt64
```

The count of set bits.
