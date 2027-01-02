# std/graphics/transform

How a thing is moved, turned and stretched: one value that takes each of its points to where it is drawn.

A program that only moves and turns things needs a `Pose`. A `Transform` can also stretch and lean, a
shader reads it, and that of a thing in space takes 48 bytes as `Transform<Float32, 3>`.

## Transform

```vyrn
type Transform<T, N: UInt32> = { rows: Array<Vec<T, N + 1>, N> }
```

The `N` rows of a matrix. Row 0 gives the `x` of a point's new place, row 1 its `y`, and so on. The
last number of a row is added.

## Transform.none

```vyrn
fn Transform.none<T: Real, N: UInt32>() -> Transform<T, N>
```

The transform that changes nothing.

## Transform.move

```vyrn
fn Transform.move<T: Real, N: UInt32>(by: Vec<T, N>) -> Transform<T, N>
```

Moves by `by`.

## Transform.stretch

```vyrn
fn Transform.stretch<T: Real, N: UInt32>(by: Vec<T, N>) -> Transform<T, N>
```

Makes things `by.x` times as large along `x`, and so on.

## Transform.axes

```vyrn
fn Transform.axes<T: Real, N: UInt32>(to: Array<Vec<T, N>, N>, by: Vec<T, N> = all(..)) -> Transform<T, N>
```

Takes the point 1 along `x` to `to[0]`, the one 1 along `y` to `to[1]`, and so on, and then moves by `by`.

## Transform.point

```vyrn
fn Transform.point<T: Real, N: UInt32>(self: Transform<T, N>, p: Vec<T, N>) -> Vec<T, N>
```

Where the point `p` goes.

## Transform.direction

```vyrn
fn Transform.direction<T: Real, N: UInt32>(self: Transform<T, N>, v: Vec<T, N>) -> Vec<T, N>
```

The way from one point to another after the transform, if `v` was the way before. Moving both
changes nothing.

## Transform.then

```vyrn
fn Transform.then<T: Real, N: UInt32>(self: Transform<T, N>, next: Transform<T, N>) -> Transform<T, N>
```

This transform and then `next`.

## Transform.back

```vyrn
fn Transform.back<T: Real, N: UInt32>(self: Transform<T, N>) -> Option<Transform<T, N>>
```

The transform that undoes this one, or `None` if this one makes everything flat.

## Transform.times

```vyrn
fn Transform.times<T: Real, N: UInt32>(self: Transform<T, N>, k: T) -> Transform<T, N>
```

The transform `k` times as large, to add up to a mean with others.

## Transform.plus

```vyrn
fn Transform.plus<T: Real, N: UInt32>(self: Transform<T, N>, other: Transform<T, N>) -> Transform<T, N>
```

## Transform.normal

```vyrn
fn Transform.normal<T: Real>(self: Transform<T, 3>, n: Vec<T, 3>) -> Vec<T, 3>
```

The direction that stands on a surface after the transform, for one that stood on it before.
Its length changes.

## Transform.volume

```vyrn
fn Transform.volume<T: Real>(self: Transform<T, 3>) -> T
```

How many times as large the transform makes a volume. Less than 0 if it also mirrors, and 0 if
it makes everything flat.
