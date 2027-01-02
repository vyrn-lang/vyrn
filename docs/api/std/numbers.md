# std/numbers

Text to number, correctly rounded, and a float to the shortest text that
reads back as it.

A library, not a builtin: the direct wasm backend has no `strtod`, so one
Vyrn implementation serves every engine. The only primitives are the
IEEE-754 bit views `float64Bits` and `float64FromBits`.

The conversion is exact, on one of two paths. The first 19 significant digits are
an integer `w`, and the rest and the exponent a `10^q`. If `w < 2^53` and
`|q| <= 22`, one IEEE-754 operation answers (Clinger). Otherwise `ends` multiplies
`w` by 128 bits of `10^q`, which gives a small interval the value lies in, and
rounds both its ends (Eisel and Lemire). If they round to one float, that is the
answer; if not, `aboveMiddle` compares all digits with the one number halfway
between the two. Each path takes a time that the length of the text bounds.

## parseFloat64Range

```vyrn
fn parseFloat64Range(s: String, start: Int64 where value >= 0, end: Int64 where start <= value && value <= s.byteLength) -> Option<Float64>
```

`Float64.parse` of the bytes `s[start..end]`, read in place: a reader parses
a number of its source without copying it out. A range outside `s`, or one that
ends before it starts, stops the program.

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
the power that fits an `Int64`. The cost follows the digits of the exact
value, not those of the answer: `1e-300` is slow for 2 places too.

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
