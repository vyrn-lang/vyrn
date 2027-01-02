# std/collections/set

`Set<K>`, a collection that holds each value once and keeps the order in
which they were added.

## Set

```vyrn
type Set<K: Hashable> = { items: Map<K, Bool> }
```

A set of values of any type a `Map` takes as a key. `Key<s>` of std/map/known-keys
is a value the set `s` is known to hold, as for a `Map`.

## Set.of

```vyrn
fn Set.of<K: Hashable>(xs: Array<K>) -> Set<K>
```

The values of `xs`, in the order each first occurs.

## Set.add

```vyrn
fn Set.add<K: Hashable>(modify self: Set<K>, k: K) -> Bool where @has(..)
```

Adds `k` and returns whether it was absent.

## Set.remove

```vyrn
fn Set.remove<K: Hashable>(modify self: Set<K>, k: K) -> Bool where !@has(..)
```

Removes `k`, keeping the order of the rest, and returns whether the
set held it.

## Set.toArray

```vyrn
fn Set.toArray<K: Hashable>(self: Set<K>) -> Array<K>
```

Copies the values into an array, in order.

## Set.union

```vyrn
fn Set.union<K: Hashable>(self: Set<K>, other: Set<K>) -> Set<K>
```

The values of either set: this one's, then the others of `other`.

## Set.intersection

```vyrn
fn Set.intersection<K: Hashable>(self: Set<K>, other: Set<K>) -> Set<K>
```

The values both sets hold, in this one's order.

## Set.difference

```vyrn
fn Set.difference<K: Hashable>(self: Set<K>, other: Set<K>) -> Set<K>
```

The values of this set that `other` does not hold.

## Set.isSubsetOf

```vyrn
fn Set.isSubsetOf<K: Hashable>(self: Set<K>, other: Set<K>) -> Bool
```

Whether `other` holds every value of this set.
