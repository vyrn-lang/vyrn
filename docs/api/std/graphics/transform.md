# std/graphics/transform

How a thing is moved, turned and stretched: one value that takes each of its points to where it is drawn.

A program that only moves and turns things needs a `Pose`. A `Transform` can also stretch and lean, a
shader reads it, and it takes 48 bytes.

## Transform

```vyrn
type Transform = { x: Vec4, y: Vec4, z: Vec4 }
```

Three rows of a matrix. Row `x` gives the `x` of a point's new place, and its `w` is added.

## Transform.none

```vyrn
fn Transform.none() -> Transform
```

The transform that changes nothing.

## Transform.axes

```vyrn
fn Transform.axes(x: Vec3, y: Vec3, z: Vec3, by: Vec3 = vec3(..)) -> Transform
```

Takes the points 1 along `x`, `y` and `z` to the vectors `x`, `y` and `z`, and then moves by `by`.

## Transform.move

```vyrn
fn Transform.move(by: Vec3) -> Transform
```

Moves by `by`.

## Transform.stretch

```vyrn
fn Transform.stretch(by: Vec3) -> Transform
```

Makes things `by.x` times as large along `x`, and so on.

## Transform.point

```vyrn
fn Transform.point(self: Transform, p: Vec3) -> Vec3
```

Where the point `p` goes.

## Transform.direction

```vyrn
fn Transform.direction(self: Transform, v: Vec3) -> Vec3
```

The way from one point to another after the transform, if `v` was the way before. Moving both
changes nothing.

## Transform.normal

```vyrn
fn Transform.normal(self: Transform, n: Vec3) -> Vec3
```

The direction that stands on a surface after the transform, for one that stood on it before.
Its length changes.

## Transform.then

```vyrn
fn Transform.then(self: Transform, next: Transform) -> Transform
```

This transform and then `next`.

## Transform.volume

```vyrn
fn Transform.volume(self: Transform) -> Float32
```

How many times as large the transform makes a volume. Less than 0 if it also mirrors, and 0 if
it makes everything flat.

## Transform.back

```vyrn
fn Transform.back(self: Transform) -> Option<Transform>
```

The transform that undoes this one, or `None` if this one makes everything flat.

## Transform.times

```vyrn
fn Transform.times(self: Transform, k: Float32) -> Transform
```

The transform `k` times as large, to add up to a mean with others.

## Transform.plus

```vyrn
fn Transform.plus(self: Transform, other: Transform) -> Transform
```
