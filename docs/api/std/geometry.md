# std/geometry

Shapes in a plane and in space: the nearest place of one to a point, where a ray meets it, and the box around it.

Most shapes take the type of their places: a `Ball<Vec2>` is a circle and a `Ball<Vec3>` a ball.
`std/geometry/nearby` searches many shapes at once.

## Shape

```vyrn
protocol Shape { fn nearest(self, p: Place) -> Place; fn hit(self, ray: Ray<Place>) -> Option<Hit<Place>>; fn bounds(self) -> Box<Place> }
```

A shape that ends on every side, whose places are of the type `Place`. A program's own type may be one.

### `fn nearest(self, p: Place) -> Place`

The place of the shape nearest to `p`: `p` itself if it lies inside.

### `fn hit(self, ray: Ray<Place>) -> Option<Hit<Place>>`

Where `ray` first meets the surface, or `None` if it never does. A ray that starts inside
meets the surface where it leaves.

### `fn bounds(self) -> Box<Place>`

The smallest box that holds the shape.

## Ray

```vyrn
type Ray<V> = { from: V, way: V }
```

A line from one place on and on. Made by `ray(..)` or `Ray.between(..)`.

## Hit

```vyrn
type Hit<V> = { distance: Float32, at: V, normal: V }
```

Where a ray meets a surface. `normal` has length 1 and points out of the shape.

## Ball

```vyrn
type Ball<V> = { at: V, radius: Float32 }
```

A circle or a ball.

## Box

```vyrn
type Box<V> = { low: V, high: V }
```

A rectangle or a box whose sides follow the axes, from its lowest corner to its highest.

## Capsule

```vyrn
type Capsule<V> = { a: V, b: V, radius: Float32 }
```

Every place within `radius` of the line from `a` to `b`: the line itself if `radius` is 0.

## Triangle

```vyrn
type Triangle = { a: Vec3, b: Vec3, c: Vec3 }
```

A flat triangle in space. Its normal points to the viewer if `a`, `b` and `c` go against the clock.

## Plane

```vyrn
type Plane = { normal: Vec3, height: Float32 }
```

The half of space at and below a flat surface. Made by `plane(..)`.

## ray

```vyrn
fn ray<V>(from: V, along: V) -> Ray<V>
```

The ray from `from` in the direction `along`, which may have any length but 0.

## Ray.between

```vyrn
fn Ray.between<V>(from: V, to: V) -> Ray<V>
```

The ray from `from` through `to`.

## Ray.at

```vyrn
fn Ray.at<V>(self: Ray<V>, distance: Float32) -> V
```

The place `distance` along the ray. That at 0 is its start.

## Ray.direction

```vyrn
fn Ray.direction<V>(self: Ray<V>) -> V
```

Its direction, of length 1.

## plane

```vyrn
fn plane(at: Vec3, normal: Vec3) -> Plane
```

The half of space below the surface through `at` whose upper side `normal` points to.

## Plane.above

```vyrn
fn Plane.above(self: Plane, p: Vec3) -> Float32
```

How far `p` is above the surface, or below it if less than 0.

## Plane.nearest

```vyrn
fn Plane.nearest(self: Plane, p: Vec3) -> Vec3
```

`p` itself if it is at or below the surface, otherwise the place of the surface nearest to it.

## Plane.hit

```vyrn
fn Plane.hit(self: Plane, ray: Ray<Vec3>) -> Option<Hit<Vec3>>
```

Where `ray` meets the surface, from either side.

## distance

```vyrn
fn distance<S, V>(shape: S, p: V) -> Float32
```

How far `p` is from `shape`: 0 inside it.

## touches

```vyrn
fn touches<S, V>(shape: S, ball: Ball<V>) -> Bool
```

Whether `ball` and `shape` have a place in common.

## Box.around

```vyrn
fn Box.around<V>(p: V) -> Box<V>
```

The box of one place.

## Box.with

```vyrn
fn Box.with<V>(self: Box<V>, other: Box<V>) -> Box<V>
```

The smallest box that holds both.

## Box.grown

```vyrn
fn Box.grown<V>(self: Box<V>, by: Float32) -> Box<V>
```

The box with each side moved out by `by`.

## Box.middle

```vyrn
fn Box.middle<V>(self: Box<V>) -> V
```

## Box.holds

```vyrn
fn Box.holds<V>(self: Box<V>, p: V) -> Bool
```

Whether `p` is inside or on the edge.

## Box.meets

```vyrn
fn Box.meets<V>(self: Box<V>, other: Box<V>) -> Bool
```

Whether both have a place in common. An edge counts.
