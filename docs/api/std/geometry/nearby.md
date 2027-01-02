# std/geometry/nearby

Finds which of many shapes are near a place, within a box or first on a ray, without looking at each.

## Nearby

```vyrn
type Nearby<S, T, N: UInt32> = { shapes: Array<S>, order: Array<Int32>, boxes: Array<Box<T, N>> }
```

Shapes in an order that a search is quick in. Each answer names a shape by its index in the array
given to `Nearby.of`. Places are shapes too, so `Nearby.of(places)` works too. No search finds a
shape with a number that is a NaN, and it hides no other.

Every node of the tree holds a run of `order`, whose first half is its first child's and whose
second half is its second's. The children of node `i` are `2 * i + 1` and `2 * i + 2`, and `boxes`
holds the box around each node's shapes.

## Near

```vyrn
type Near<T, N: UInt32> = { index: Int64, distance: T, at: Vec<T, N> }
```

A shape that a search found: its index, how far it is, and its nearest place.

## Met

```vyrn
type Met<T, N: UInt32> = { index: Int64, hit: Hit<T, N> }
```

The first shape a ray meets, and where.

## Nearby.of

```vyrn
fn Nearby.of<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(shapes: consume Array<S>) -> Nearby<S, T, N>
```

Puts `shapes` in order, in about `n log n` steps.

## Nearby.moved

```vyrn
fn Nearby.moved<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(modify self: Nearby<S, T, N>, shapes: consume Array<S>) -> Unit
```

Takes `shapes` in place of the ones it has, in the same order, after they moved. It is several
times as quick as `Nearby.of`, and a search stays quick while neighbors stay near each other.

## Nearby.measure

```vyrn
fn Nearby.measure<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(modify self: Nearby<S, T, N>) -> Unit
```

## Nearby.nearest

```vyrn
fn Nearby.nearest<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(self: Nearby<S, T, N>, p: Vec<T, N>) -> Option<Near<T, N>>
```

The shape nearest to `p`, or `None` if there are none.

## Nearby.nearestOf

```vyrn
fn Nearby.nearestOf<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(self: Nearby<S, T, N>, p: Vec<T, N>, count: Int64) -> Array<Near<T, N>>
```

The `count` shapes nearest to `p`, the nearest first, or all of them if there are fewer.

## Nearby.within

```vyrn
fn Nearby.within<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(self: Nearby<S, T, N>, p: Vec<T, N>, radius: T) -> Array<Near<T, N>>
```

Every shape at most `radius` from `p`, in no special order.

## Nearby.meeting

```vyrn
fn Nearby.meeting<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(self: Nearby<S, T, N>, box: Box<T, N>) -> Array<Int64>
```

Every shape whose box has a place in common with `box`, in no special order.

## Nearby.first

```vyrn
fn Nearby.first<S: Shape<Number = T, Size = N>, T: Real, N: UInt32>(self: Nearby<S, T, N>, ray: Ray<T, N>, far: T = of(..) / of(..)) -> Option<Met<T, N>>
```

The first shape `ray` meets that is at most `far` away.
