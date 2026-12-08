# std/int32

The home of `Int32`: its builtin methods, which the machine supplies.

## Int32.clz

```vyrn
fn Int32.clz(self: Int32) -> Int32
```

The count of zero bits above the highest set bit; the width when `self`
is 0.

## Int32.ctz

```vyrn
fn Int32.ctz(self: Int32) -> Int32
```

The count of zero bits below the lowest set bit; the width when `self`
is 0.

## Int32.popcount

```vyrn
fn Int32.popcount(self: Int32) -> Int32
```

The count of set bits.
