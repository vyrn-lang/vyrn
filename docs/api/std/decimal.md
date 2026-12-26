# std/decimal

`Decimal`, a decimal number held exactly: `0.1 + 0.2 == 0.3`, for prices
and other amounts a `Float64` only comes near.

It has as many digits as it needs, so `+`, `-` and `*` never round and
never overflow. A quotient may have no end, so `divide` says how many
places to keep and how to round, and there is no `/`.

## Decimal

```vyrn
type Decimal = { units: BigInt, scale: Int64 }
```

A decimal number. `1.5` and `1.50` are one number, so `toString` writes the
first and `toFixed(2)` the second.

## HalfUp

```vyrn
type HalfUp = {  }
```

Rounds to the nearest, a half away from zero: 0.125 to 0.13.

## HalfEven

```vyrn
type HalfEven = {  }
```

Rounds to the nearest, a half to the even digit, as banks do: 0.125 to 0.12.

## Truncate

```vyrn
type Truncate = {  }
```

Drops the digits past the last place: 0.129 to 0.12.

## Rounding

```vyrn
type Rounding = HalfUp | HalfEven | Truncate
```

What happens to the digits past the last place kept.

## Decimal.of

```vyrn
fn Decimal.of(n: Int64) -> Decimal
```

The whole number `n`.

## Decimal.scaled

```vyrn
fn Decimal.scaled(units: BigInt, scale: Int64 where value >= 0) -> Decimal
```

`units / 10^scale`: `Decimal.scaled(BigInt.of(1999), 2)` is 19.99, from
an amount kept in cents.

## Decimal.parse

```vyrn
fn Decimal.parse(s: String) -> Option<Decimal>
```

The number `s` writes: digits with an optional sign, fraction and
exponent, `-12.50` or `1.2e-3`; `None` for any other text. An exponent
past 9999 either way is `None` too, because its digits would fill memory.

## Decimal.round

```vyrn
fn Decimal.round(self: Decimal, places: Int64 where value >= 0, how: Rounding) -> Decimal
```

The number with at most `places` digits after the point.

## Decimal.divide

```vyrn
fn Decimal.divide(self: Decimal, other: Decimal, places: Int64 where value >= 0, how: Rounding) -> Decimal
```

`self / other` to `places` digits after the point. Traps where `other`
is zero.

## Decimal.toFixed

```vyrn
fn Decimal.toFixed(self: Decimal, places: Int64 where value >= 0) -> String
```

The number with exactly `places` digits after the point, a half rounded
away from zero: `19.9` to 2 places is `19.90`.

## Decimal.toFloat64

```vyrn
fn Decimal.toFloat64(self: Decimal) -> Float64
```

The nearest `Float64`.

## Decimal.abs

```vyrn
fn Decimal.abs(self: Decimal) -> Decimal
```

The number without its sign.

## Decimal.unitsAt

```vyrn
fn Decimal.unitsAt(self: Decimal, scale: Int64) -> BigInt
```

The units at a scale no less than the number's own.
