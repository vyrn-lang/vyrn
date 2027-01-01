# std/geometry/nearby

Finds which of many shapes are near a place, within a box or first on a ray, without looking at each.

## Nearby

```vyrn
type Nearby<S, V> = { shapes: Array<S>, order: Array<Int32>, boxes: Array<Box<V>> }
```

Shapes in an order that a search is quick in. Each answer names a shape by its index in the array
given to `Nearby.of`. Places are shapes too, so `Nearby.of(places)` works for an `Array<Vec2>`.

Every node of the tree holds a run of `order`, whose first half is its first child's and whose
second half is its second's. The children of node `i` are `2 * i + 1` and `2 * i + 2`, and `boxes`
holds the box around each node's shapes.

## Near

```vyrn
type Near<V> = { index: Int64, distance: Float32, at: V }
```

A shape that a search found: its index, how far it is, and its nearest place.

## First

```vyrn
type First<V> = { index: Int64, hit: Hit<V> }
```

The first shape a ray meets, and where.

## Nearby.of

```vyrn
fn Nearby.of<S, V>(shapes: consume Array<S>) -> Nearby<S, V>
```

Puts `shapes` in order, in about `n log n` steps.

## Nearby.moved

```vyrn
fn Nearby.moved<S, V>(modify self: Nearby<S, V>, shapes: consume Array<S>) -> Unit
```

Takes `shapes` in place of the ones it has, in the same order, after they moved. It is several
times as quick as `Nearby.of`, and a search stays quick while neighbors stay near each other.

## Nearby.measure

```vyrn
fn Nearby.measure<S, V>(modify self: Nearby<S, V>) -> Unit
```

## Nearby.nearest

```vyrn
fn Nearby.nearest<S, V>(self: Nearby<S, V>, p: V) -> Option<Near<V>>
```

The shape nearest to `p`, or `None` if there are none.

## Nearby.nearestOf

```vyrn
fn Nearby.nearestOf<S, V>(self: Nearby<S, V>, p: V, count: Int64) -> Array<Near<V>>
```

The `count` shapes nearest to `p`, the nearest first, or all of them if there are fewer.

## Nearby.within

```vyrn
fn Nearby.within<S, V>(self: Nearby<S, V>, p: V, radius: Float32) -> Array<Near<V>>
```

Every shape at most `radius` from `p`, in no special order.

## Nearby.meeting

```vyrn
fn Nearby.meeting<S, V>(self: Nearby<S, V>, box: Box<V>) -> Array<Int64>
```

Every shape whose box has a place in common with `box`, in no special order.

## Nearby.first

```vyrn
fn Nearby.first<S, V>(self: Nearby<S, V>, ray: Ray<V>, far: Float32 = float32FromBits(..)) -> Option<First<V>>
```

The first shape `ray` meets that is at most `far` away.
