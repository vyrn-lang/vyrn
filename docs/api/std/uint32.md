# std/uint32

The home of `UInt32`: its builtin methods, which the machine supplies.

## UInt32.clz

```vyrn
fn UInt32.clz(self: UInt32) -> UInt32
```

The count of zero bits above the highest set bit; the width when `self`
is 0.

## UInt32.ctz

```vyrn
fn UInt32.ctz(self: UInt32) -> UInt32
```

The count of zero bits below the lowest set bit; the width when `self`
is 0.

## UInt32.popcount

```vyrn
fn UInt32.popcount(self: UInt32) -> UInt32
```

The count of set bits.
