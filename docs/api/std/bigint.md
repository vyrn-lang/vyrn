# std/bigint

`BigInt`, an integer of any size: its arithmetic never wraps, traps on
overflow or rounds.

`a + b`, `a * b`, `a < b` and `a == b` work as on `Int64`, so a generic
function over `Num` takes a `BigInt` too. `/` rounds toward zero and `%`
takes the sign of the left operand, as they do there, and both trap at zero.

## BigInt

```vyrn
type BigInt = { negative: Bool, digits: Array<UInt32> }
```

An integer of any size.

## Division

```vyrn
type Division = { quotient: BigInt, remainder: BigInt }
```

A quotient and what is left: `a == quotient * b + remainder`.

## BigInt.of

```vyrn
fn BigInt.of(n: Int64) -> BigInt
```

The number `n`.

## BigInt.parse

```vyrn
fn BigInt.parse(s: String) -> Option<BigInt>
```

The number `s` writes in decimal, with an optional `-` or `+`; `None`
for any other text.

## BigInt.toInt64

```vyrn
fn BigInt.toInt64(self: BigInt) -> Option<Int64>
```

The number as an `Int64`, or `None` where it does not fit one.

## BigInt.divide

```vyrn
fn BigInt.divide(self: BigInt, other: BigInt) -> Division
```

`/` and `%` in one division. Traps where `other` is zero.

## BigInt.pow

```vyrn
fn BigInt.pow(self: BigInt, n: Int64 where value >= 0) -> BigInt
```

The number raised to `n`; to 0 it is 1.

## BigInt.abs

```vyrn
fn BigInt.abs(self: BigInt) -> BigInt
```

The number without its sign.

## BigInt.isNegative

```vyrn
fn BigInt.isNegative(self: BigInt) -> Bool
```

Whether the number is below zero.
