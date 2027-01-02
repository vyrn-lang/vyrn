# std/math

Numbers: `min`, `max` and `clamp` of any ordered type, whole-number helpers
such as `gcd`, and the functions of a pocket calculator.

`sin(x)` and the others take a `Float64` or a `Float32` and return the same type.
Every function is written in Vyrn and gives the same bits on every engine. The
rounding functions are exact, and each other function states its error in ulps
against the exact result.

On `Float32` these run in a kernel of `std/gpu`: `trunc`, `floor`, `ceil`, `round`,
`exp`, `log`, `log2`, `log10`, `sin` and `cos`. A shader may also call `pow`, `tan`,
`atan`, `atan2`, `asin` and `acos`, which divide. `expm1`, `log1p`, `sinh`, `cosh`,
`tanh`, `cbrt` and `hypot` compute with `Float64` on the way, so they run on the CPU only.

## min

```vyrn
fn min<T: Ord>(a: T, b: T) -> T
```

The lesser of two values, `a` if they are equal.

## max

```vyrn
fn max<T: Ord>(a: T, b: T) -> T
```

The greater of two values, `a` if they are equal.

## clamp

```vyrn
fn clamp<T: Ord>(x: T, lo: T, hi: T) -> T
```

`x` if it lies between `lo` and `hi`, otherwise the nearer of them.

## Magnitude

```vyrn
protocol Magnitude { fn magnitude(self) -> Self }
```

A number with a sign: what `abs` takes.

## abs

```vyrn
fn abs<T: Magnitude>(x: T) -> T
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

The greatest number that divides both `a` and `b`, never negative; 0 if
both are 0.

## lcm

```vyrn
fn lcm(a: Int64, b: Int64) -> Int64
```

The least number that both `a` and `b` divide, never negative; 0 if
either is 0. Wraps past `Int64`, as `*` does.

## isNaN

```vyrn
fn isNaN<T: Real>(x: T) -> Bool
```

Whether `x` is NaN, the one number that is not equal to itself.

## isFinite

```vyrn
fn isFinite<T: Real>(x: T) -> Bool
```

Whether `x` is neither an infinity nor NaN.

## pi

```vyrn
fn pi() -> Float64
```

Pi, to the last bit a `Float64` holds.

## Real

```vyrn
protocol Real { fn of(n: Int32) -> Self; fn root(self) -> Self; fn trunc(self) -> Self; fn floor(self) -> Self; fn ceil(self) -> Self; fn round(self) -> Self; fn exp(self) -> Self; fn log(self) -> Self; fn log2(self) -> Self; fn log10(self) -> Self; fn pow(self, y: Self) -> Self; fn sin(self) -> Self; fn cos(self) -> Self; fn tan(self) -> Self; fn atan(self) -> Self; fn atan2(self, x: Self) -> Self; fn asin(self) -> Self; fn acos(self) -> Self; fn expm1(self) -> Self; fn log1p(self) -> Self; fn sinh(self) -> Self; fn cosh(self) -> Self; fn tanh(self) -> Self; fn cbrt(self) -> Self; fn hypot(self, y: Self) -> Self }
```

The numbers `sin(x)` and the other functions below take: `Float64` and `Float32`. Each member is
what the function of its name returns.

### `fn of(n: Int32) -> Self`

`n` as a number of this type.

### `fn root(self) -> Self`

The square root, as `x.sqrt()` of a `Float64` gives it.

## trunc

```vyrn
fn trunc<T: Real>(x: T) -> T
```

`x` rounded toward zero to a whole number. Exact. A zero keeps its sign,
and an infinity or a NaN is returned as it is.

## floor

```vyrn
fn floor<T: Real>(x: T) -> T
```

The greatest whole number at or below `x`. Exact, with `trunc`'s zeros,
infinities and NaN.

## ceil

```vyrn
fn ceil<T: Real>(x: T) -> T
```

The least whole number at or above `x`. Exact; `ceil(-0.5)` is `-0.0`.

## round

```vyrn
fn round<T: Real>(x: T) -> T
```

`x` rounded to the nearest whole number, a half away from zero:
`round(2.5)` is `3.0` and `round(-0.5)` is `-1.0`. Exact.

## exp

```vyrn
fn exp<T: Real>(x: T) -> T
```

e raised to `x`. Within 1 ulp. NaN gives NaN. Above 709.78, or 88.72 as a
`Float32`, it gives infinity, and below -745.13, or -103.97, zero.

## log

```vyrn
fn log<T: Real>(x: T) -> T
```

The natural logarithm of `x`. Within 1 ulp. Zero gives -infinity, a
negative `x` or NaN gives NaN, and infinity gives infinity.

## log2

```vyrn
fn log2<T: Real>(x: T) -> T
```

The logarithm of `x` to base 2, exact at the powers of 2. Within 2 ulps. `log2` and
`log10` give what `log` does at zero, below it, at infinity and at NaN.

## log10

```vyrn
fn log10<T: Real>(x: T) -> T
```

The logarithm of `x` to base 10. Within 2 ulps, and exact at the powers of 10
as a `Float64`.

## pow

```vyrn
fn pow<T: Real>(x: T, y: T) -> T
```

`x` raised to `y`. Within 1 ulp, or 2 as a `Float32`. A `Float64` result is exact
if it is a whole number. `pow(x, 0.0)` and `pow(1.0, y)` are 1 even for
NaN; a negative `x` to a fractional `y` is NaN; otherwise the C99 rules
for zeros and infinities hold.

## sin

```vyrn
fn sin<T: Real>(x: T) -> T
```

Sine of `x` radians. Within 1 ulp at every finite `x`; an infinity or NaN
gives NaN.

## cos

```vyrn
fn cos<T: Real>(x: T) -> T
```

Cosine of `x` radians. Within 1 ulp at every finite `x`; an infinity or NaN
gives NaN.

## tan

```vyrn
fn tan<T: Real>(x: T) -> T
```

Tangent of `x` radians. Within 1 ulp at every finite `x`, or 3 as a `Float32`;
an infinity or NaN gives NaN.

## atan

```vyrn
fn atan<T: Real>(x: T) -> T
```

The angle whose tangent is `x`, within [-pi/2, pi/2]. Within 1 ulp, or 2 as a
`Float32`.

## atan2

```vyrn
fn atan2<T: Real>(y: T, x: T) -> T
```

The angle of the point (`x`, `y`) from the positive x axis, in radians
within [-pi, pi]. Within 2 ulps. The signs of zeros and infinities pick
the quadrant as C99 states: `atan2(0.0, -1.0)` is pi and
`atan2(-0.0, -1.0)` is -pi. NaN in either gives NaN.

## asin

```vyrn
fn asin<T: Real>(x: T) -> T
```

The angle whose sine is `x`, within [-pi/2, pi/2]. Within 2 ulps, or 3 as a
`Float32`. NaN outside [-1, 1].

## acos

```vyrn
fn acos<T: Real>(x: T) -> T
```

The angle whose cosine is `x`, within [0, pi]. Within 2 ulps, or 3 as a
`Float32`. NaN outside [-1, 1].

## expm1

```vyrn
fn expm1<T: Real>(x: T) -> T
```

`exp(x) - 1`, which keeps its digits if `x` is near zero. Within 2 ulps.

## log1p

```vyrn
fn log1p<T: Real>(x: T) -> T
```

`log(1 + x)`, which keeps its digits if `x` is near zero. Within 2 ulps.

## sinh

```vyrn
fn sinh<T: Real>(x: T) -> T
```

The hyperbolic sine. Within 3 ulps.

## cosh

```vyrn
fn cosh<T: Real>(x: T) -> T
```

The hyperbolic cosine. Within 2 ulps.

## tanh

```vyrn
fn tanh<T: Real>(x: T) -> T
```

The hyperbolic tangent. Within 3 ulps.

## cbrt

```vyrn
fn cbrt<T: Real>(x: T) -> T
```

The cube root of `x`, which may be negative. Within 1 ulp.

## hypot

```vyrn
fn hypot<T: Real>(x: T, y: T) -> T
```

The length of the vector (`x`, `y`), `sqrt(x * x + y * y)` with no overflow
on the way. Within 1 ulp. An infinity in either gives infinity, even beside a NaN.
