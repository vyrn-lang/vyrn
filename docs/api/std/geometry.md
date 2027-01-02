# std/geometry

Shapes in a plane and in space: the nearest place of one to a point, where a ray meets it, and the box around it.

Each shape is generic over its number `T` and its size `N`, and has an everyday name for a plane and
for space: `Circle` and `Sphere` are both a `Ball`. `std/geometry/nearby` searches many shapes at once.

## Shape

```vyrn
protocol Shape { fn nearest(self, p: Vec<Number, Size>) -> Vec<Number, Size>; fn hit(self, ray: Ray<Number, Size>) -> Option<Hit<Number, Size>>; fn bounds(self) -> Box<Number, Size> }
```

A shape that ends on every side. `Number` is the type of its numbers and `Size` how many a place has.
A program's own type may be a shape: its functions say what both are.

### `fn nearest(self, p: Vec<Number, Size>) -> Vec<Number, Size>`

The place of the shape nearest to `p`: `p` itself if it lies inside.

### `fn hit(self, ray: Ray<Number, Size>) -> Option<Hit<Number, Size>>`

Where `ray` first meets the surface, or `None` if it never does. A ray that starts inside
meets the surface where it leaves.

### `fn bounds(self) -> Box<Number, Size>`

The smallest box that holds the shape.

## Ray

```vyrn
type Ray<T, N: UInt32> = { from: Vec<T, N>, way: Vec<T, N> }
```

A line from one place on and on. Made by `ray(..)` or `Ray.between(..)`.

## Hit

```vyrn
type Hit<T, N: UInt32> = { distance: T, at: Vec<T, N>, normal: Vec<T, N> }
```

Where a ray meets a surface. `normal` has length 1 and points out of the shape.

## Ball

```vyrn
type Ball<T, N: UInt32> = { at: Vec<T, N>, radius: T }
```

Every place at most `radius` from `at`: a `Circle` in a plane and a `Sphere` in space.

## Circle

```vyrn
type Circle<T> = Ball<T, 2>
```

A `Ball` in a plane.

## Sphere

```vyrn
type Sphere<T> = Ball<T, 3>
```

A `Ball` in space.

## Box

```vyrn
type Box<T, N: UInt32> = { low: Vec<T, N>, high: Vec<T, N> }
```

A box whose sides follow the axes, from its lowest corner to its highest. In a plane it is a `Rectangle`.

## Rectangle

```vyrn
type Rectangle<T> = Box<T, 2>
```

A `Box` in a plane.

## Capsule

```vyrn
type Capsule<T, N: UInt32> = { a: Vec<T, N>, b: Vec<T, N>, radius: T }
```

Every place within `radius` of the line from `a` to `b`: the line itself if `radius` is 0.

## Triangle

```vyrn
type Triangle<T> = { a: Vec<T, 3>, b: Vec<T, 3>, c: Vec<T, 3> }
```

A flat triangle in space. Its normal points to the viewer if `a`, `b` and `c` go against the clock.

## Plane

```vyrn
type Plane<T, N: UInt32> = { normal: Vec<T, N>, height: T }
```

The side of a straight edge: half of a plane if `N` is 2, and half of space if it is 3. Made by `plane(..)`.

## ray

```vyrn
fn ray<T: Real, N: UInt32>(from: Vec<T, N>, along: Vec<T, N>) -> Ray<T, N>
```

The ray from `from` in the direction `along`, which may have any length. One of length 0 has no
direction, and its ray meets nothing.

## Ray.between

```vyrn
fn Ray.between<T: Real, N: UInt32>(from: Vec<T, N>, to: Vec<T, N>) -> Ray<T, N>
```

The ray from `from` through `to`.

## Ray.at

```vyrn
fn Ray.at<T: Real, N: UInt32>(self: Ray<T, N>, distance: T) -> Vec<T, N>
```

The place `distance` along the ray. That at 0 is its start.

## Ray.direction

```vyrn
fn Ray.direction<T: Real, N: UInt32>(self: Ray<T, N>) -> Vec<T, N>
```

Its direction, of length 1.

## plane

```vyrn
fn plane<T: Real, N: UInt32>(at: Vec<T, N>, normal: Vec<T, N>) -> Plane<T, N>
```

The half of space below the surface through `at` whose upper side `normal` points to.

## Plane.above

```vyrn
fn Plane.above<T: Real, N: UInt32>(self: Plane<T, N>, p: Vec<T, N>) -> T
```

How far `p` is above the surface, or below it if less than 0.

## Plane.nearest

```vyrn
fn Plane.nearest<T: Real, N: UInt32>(self: Plane<T, N>, p: Vec<T, N>) -> Vec<T, N>
```

`p` itself if it is at or below the surface, otherwise the place of the surface nearest to it.

## Plane.hit

```vyrn
fn Plane.hit<T: Real, N: UInt32>(self: Plane<T, N>, ray: Ray<T, N>) -> Option<Hit<T, N>>
```

Where `ray` meets the surface, from either side.

## distance

```vyrn
fn distance<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(shape: S, p: Vec<T, N>) -> T
```

How far `p` is from `shape`: 0 inside it.

## touches

```vyrn
fn touches<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(shape: S, ball: Ball<T, N>) -> Bool
```

Whether `ball` and `shape` have a place in common.

## Box.around

```vyrn
fn Box.around<T: Real, N: UInt32>(p: Vec<T, N>) -> Box<T, N>
```

The box of one place.

## Box.with

```vyrn
fn Box.with<T: Real, N: UInt32>(self: Box<T, N>, other: Box<T, N>) -> Box<T, N>
```

The smallest box that holds both.

## Box.grown

```vyrn
fn Box.grown<T: Real, N: UInt32>(self: Box<T, N>, by: T) -> Box<T, N>
```

The box with each side moved out by `by`.

## Box.middle

```vyrn
fn Box.middle<T: Real, N: UInt32>(self: Box<T, N>) -> Vec<T, N>
```

## Box.holds

```vyrn
fn Box.holds<T: Real, N: UInt32>(self: Box<T, N>, p: Vec<T, N>) -> Bool
```

Whether `p` is inside or on the edge.

## Box.meets

```vyrn
fn Box.meets<T: Real, N: UInt32>(self: Box<T, N>, other: Box<T, N>) -> Bool
```

Whether both have a place in common. An edge counts.
