# std/math

Numbers: `min`, `max` and `clamp` of any ordered type, whole-number helpers
such as `gcd`, and the `Float64` functions of a pocket calculator.

Every function is written in Vyrn and gives the same bits on every engine.
The rounding functions are exact, and each other `Float64` function states
its error in ulps against the exact result.

## min

```vyrn
fn min<T>(a: T, b: T) -> T
```

The lesser of two values, `a` where they are equal.

## max

```vyrn
fn max<T>(a: T, b: T) -> T
```

The greater of two values, `a` where they are equal.

## clamp

```vyrn
fn clamp<T>(x: T, lo: T, hi: T) -> T
```

`x` where it lies between `lo` and `hi`, and the nearer of them otherwise.

## Magnitude

```vyrn
protocol Magnitude { fn magnitude(self) -> Self }
```

A number with a sign: what `abs` takes.

## abs

```vyrn
fn abs<T>(x: T) -> T
```

`x` without its sign. `abs(Int64.min)` saturates to `Int64.max`: the
language wraps, so `0 - x` would return the minimum itself.

## floorDiv

```vyrn
fn floorDiv(a: Int64, b: Int64 where value > 0) -> Int64
```

`a / b` rounded down, where `/` rounds toward zero: `floorDiv(-1, 7)` is -1.

## floorMod

```vyrn
fn floorMod(a: Int64, b: Int64 where value > 0) -> Int64
```

What `floorDiv` leaves, from 0 up to `b`: `floorMod(-1, 7)` is 6.

## gcd

```vyrn
fn gcd(a: Int64, b: Int64) -> Int64
```

The greatest number that divides both `a` and `b`, never negative; 0 where
both are 0.

## lcm

```vyrn
fn lcm(a: Int64, b: Int64) -> Int64
```

The least number that both `a` and `b` divide, never negative; 0 where
either is 0. Wraps past `Int64`, as `*` does.

## isNaN

```vyrn
fn isNaN(x: Float64) -> Bool
```

Whether `x` is NaN, which is the one `Float64` that no `==` finds.

## isFinite

```vyrn
fn isFinite(x: Float64) -> Bool
```

Whether `x` is neither an infinity nor NaN.

## pi

```vyrn
fn pi() -> Float64
```

Pi, to the last bit a `Float64` holds.

## trunc

```vyrn
fn trunc(x: Float64) -> Float64
```

`x` rounded toward zero to a whole number. Exact. A zero keeps its sign,
and an infinity or a NaN is returned as it is.

## floor

```vyrn
fn floor(x: Float64) -> Float64
```

The greatest whole number at or below `x`. Exact, with `trunc`'s zeros,
infinities and NaN.

## ceil

```vyrn
fn ceil(x: Float64) -> Float64
```

The least whole number at or above `x`. Exact; `ceil(-0.5)` is `-0.0`.

## round

```vyrn
fn round(x: Float64) -> Float64
```

`x` rounded to the nearest whole number, a half away from zero:
`round(2.5)` is `3.0` and `round(-0.5)` is `-1.0`. Exact.

## exp

```vyrn
fn exp(x: Float64) -> Float64
```

e raised to `x`. Within 1 ulp. NaN gives NaN, and `x` above 709.78
gives infinity; below -745.13, zero.

## log

```vyrn
fn log(x: Float64) -> Float64
```

The natural logarithm of `x`. Within 1 ulp. Zero gives -infinity, a
negative `x` or NaN gives NaN, and infinity gives infinity.

## pow

```vyrn
fn pow(x: Float64, y: Float64) -> Float64
```

`x` raised to `y`. Within 1 ulp, and exact where the result is a whole
number a `Float64` holds. `pow(x, 0.0)` and `pow(1.0, y)` are 1 even for
NaN; a negative `x` to a fractional `y` is NaN; otherwise the C99 rules
for zeros and infinities hold.

## sin

```vyrn
fn sin(x: Float64) -> Float64
```

Sine of `x` radians. Within 1 ulp at every finite `x`; an infinity or NaN
gives NaN.

## cos

```vyrn
fn cos(x: Float64) -> Float64
```

Cosine of `x` radians. Within 1 ulp at every finite `x`; an infinity or NaN
gives NaN.

## tan

```vyrn
fn tan(x: Float64) -> Float64
```

Tangent of `x` radians. Within 1 ulp at every finite `x`; an infinity or
NaN gives NaN.

## atan2

```vyrn
fn atan2(y: Float64, x: Float64) -> Float64
```

The angle of the point (`x`, `y`) from the positive x axis, in radians
within [-pi, pi]. Within 2 ulps. The signs of zeros and infinities pick
the quadrant as C99 states: `atan2(0.0, -1.0)` is pi and
`atan2(-0.0, -1.0)` is -pi. NaN in either gives NaN.

## atan

```vyrn
fn atan(x0: Float64) -> Float64
```

The angle whose tangent is `x`, within [-pi/2, pi/2]. Within 1 ulp.

## asin

```vyrn
fn asin(x: Float64) -> Float64
```

The angle whose sine is `x`, within [-pi/2, pi/2]. Within 2 ulps. NaN outside
[-1, 1].

## acos

```vyrn
fn acos(x: Float64) -> Float64
```

The angle whose cosine is `x`, within [0, pi]. Within 2 ulps. NaN outside
[-1, 1].

## expm1

```vyrn
fn expm1(x: Float64) -> Float64
```

`exp(x) - 1`, which keeps its digits where `x` is near zero. Within 2 ulps.

## log1p

```vyrn
fn log1p(x: Float64) -> Float64
```

`log(1 + x)`, which keeps its digits where `x` is near zero. Within 2 ulps.

## sinh

```vyrn
fn sinh(x: Float64) -> Float64
```

The hyperbolic sine. Within 3 ulps.

## cosh

```vyrn
fn cosh(x: Float64) -> Float64
```

The hyperbolic cosine. Within 2 ulps.

## tanh

```vyrn
fn tanh(x: Float64) -> Float64
```

The hyperbolic tangent. Within 3 ulps.

## log2

```vyrn
fn log2(x: Float64) -> Float64
```

The logarithm of `x` to base 2, exact at the powers of 2. Within 2 ulps. `log2` and
`log10` give what `log` does at zero, below it, at infinity and at NaN.

## log10

```vyrn
fn log10(x: Float64) -> Float64
```

The logarithm of `x` to base 10, exact at the powers of 10. Within 2 ulps.

## cbrt

```vyrn
fn cbrt(x: Float64) -> Float64
```

The cube root of `x`, which may be negative. Within 1 ulp.

## hypot

```vyrn
fn hypot(x: Float64, y: Float64) -> Float64
```

The length of the vector (`x`, `y`), `sqrt(x * x + y * y)` with no overflow
on the way. Within 1 ulp. An infinity in either gives infinity, even beside a NaN.
