# std/numbers

Text to number, correctly rounded, and a float to the shortest text that
reads back as it.

A library, not a builtin: the direct wasm backend has no `strtod`, so one
Vyrn implementation serves every engine. The only primitives are the
IEEE-754 bit views `float64Bits` and `float64FromBits`.

The conversion is exact, on one of three paths. A literal of at most 19
significant digits is an integer `w` times `10^q`: Clinger's one IEEE-754
operation takes it when `w < 2^53` and `|q| <= 22`, and integer arithmetic
on `w` and powers of 5 when `q` is in `[-26, 27]`. Any other literal takes the
digit path: the decimal stays a digit array, scaled by powers of two into
`[1/2, 1)`; repeated doubling yields the mantissa bits, and the leftover
fraction rounds half to even. A subnormal asks for fewer bits and rounds
the same way; overflow is an exponent field past its maximum. At most 800
significant digits are kept; a dropped nonzero digit sets a sticky flag
that turns an exact tie into a round-up.

## exactInt

```vyrn
fn exactInt(neg: Bool, w: UInt64, q: Int64, mantBits: Int64) -> Float64
```

`w * 10^q` for `w > 0` and `q` in `[-26, 27]`, correctly rounded to
`mantBits` bits; every such value is a normal `Float64`. The value is
`w * 5^q * 2^q`. For `q >= 0`, `w * 5^q` is exact in 128 bits. For `q < 0`,
`w * 5^j`, shifted until its top bit is set, is divided by `5^13` once or
twice, so `j - 13` or `j - 26` is `q`; the quotient keeps at least 66 bits.
Either way `m` holds the 64 leading bits and `sticky` whether any bit below
them is set, so the round bit is exact and the rounding is the digit path's:
half to even. The divisor is a literal, so no division check stays.

## parseFloat64Range

```vyrn
fn parseFloat64Range(s: String, start: Int64 where value >= 0, end: Int64 where start <= value && value <= s.byteLength) -> Option<Float64>
```

`Float64.parse` of the bytes `s[start..end]`, read in place: a reader parses
a number of its source without copying it out. `0 <= start <= end <=
s.byteLength`, or an index traps.

## parseFloat32Range

```vyrn
fn parseFloat32Range(s: String, start: Int64 where value >= 0, end: Int64 where start <= value && value <= s.byteLength) -> Option<Float32>
```

`Float32.parse` of the bytes `s[start..end]`, as `parseFloat64Range` reads.
It rounds once: a `Float64` made a `Float32` rounds twice and is wrong near
a `Float32` tie.

## digits

```vyrn
fn digits(s: String, start: Int64 where value >= 0, end: Int64 where value <= s.byteLength, most: UInt64) -> Option<UInt64>
```

The number that the decimal digits `s[start..end]` write, at most `most`;
`None` for no digit, another character or a larger number.

## signed

```vyrn
fn signed(s: String, start: Int64 where value >= 0, end: Int64 where value <= s.byteLength, bits: Int64 where 1 <= value && value <= 64) -> Option<Int64>
```

The number that `s[start..end]` writes, an optional `-` and then digits, if
a signed integer of `bits` bits holds it.

## f64Str

```vyrn
fn f64Str(x: Float64) -> String
```

The shortest decimal that `Float64.parse` reads back as `x`, and of those the
nearest to it. `print` and `.toString()` on a `Float64` call it.

The text always has a point, so it reads as a float: `1.0`. From 10^16 up
and below 10^-4 it takes an exponent: `1.0e16`, `2.5e-7`. Every text of a
finite float is a Vyrn literal and a JSON number.

## appendFloat64

```vyrn
fn appendFloat64(out: modify Array<UInt8>, x: Float64) -> Unit
```

Appends the text `f64Str` gives `x` to `out`. A writer of many numbers
calls it to build no `String` for each.

## f32Str

```vyrn
fn f32Str(x: Float32) -> String
```

The shortest decimal that `Float32.parse` reads back as `x`, written as
`f64Str` writes: `Float32(0.1)` is `0.1`, not the digits of its `Float64`.

## toFixed

```vyrn
fn toFixed(x: Float64, places: Int64 where value >= 0) -> String
```

`x` with exactly `places` digits after the point, rounded half to even on
the float's exact value, and no point for 0 places: `toFixed(2.0 / 3.0, 2)`
is `0.67`. Never an exponent. A NaN or an infinity is written as `f64Str`
writes it.

The value is `M * 2^E` with `M < 2^53`: an integer when `E >= 0`, and
`M * 5^k / 10^k` with `k = -E` otherwise, whose last `k` digits are the
fraction. Limbs are base 10^6. Each pass multiplies by the largest chunk of
the power that fits an `Int64`, so the cost follows the size of the answer,
not the exponent.

## float64Bits

```vyrn
fn float64Bits(x: Float64) -> UInt64
```

The IEEE-754 bits of `x`: one instruction that keeps every bit, a NaN's
sign and payload and `-0.0` included. A bit view, not a conversion.

## float64FromBits

```vyrn
fn float64FromBits(b: UInt64) -> Float64
```

The `Float64` whose IEEE-754 bits are `b`, as `float64Bits` reads them.

## float32Bits

```vyrn
fn float32Bits(x: Float32) -> UInt32
```

The IEEE-754 bits of `x`, as `float64Bits` reads a `Float64`'s.

## float32FromBits

```vyrn
fn float32FromBits(b: UInt32) -> Float32
```

The `Float32` whose IEEE-754 bits are `b`.
