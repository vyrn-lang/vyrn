# std/map

The home of `Map<K, V>`, the hash map that keeps insertion order: its keys,
values and entries, and `tally`, which counts.

## MapEntry

```vyrn
type MapEntry<K, V> = { key: K, value: V }
```

One entry of a map, as `entries` hands it out.

## Map.remove

```vyrn
fn Map.remove<K, V>(modify self: Map<K, V>, k: K) -> Bool where !@has(..) && forall j: K, j != k ==> @has(..) == @has(..)
```

Removes the entry for `k`, keeping the order of the rest, and returns
whether it was present. Afterwards the map holds no `k`, and holds
every other key exactly if it held it before.

## Map.keys

```vyrn
fn Map.keys<K, V>(self: Map<K, V>) -> Array<K> where all(i in 0..value.length, @has(..)) && forall j: K, @has(..) ==> any(i in 0..value.length, value[i] == j)
```

Copies the keys, in insertion order. The map holds each of them, and
no other key.

## Map.get

```vyrn
fn Map.get<K, V>(self: Map<K, V>, k: Key<self>) -> V
```

A copy of the value at `k`, a key the map holds, so there is no `None` to handle;
`m[k]` reads it in place.

## Map.values

```vyrn
fn Map.values<K, V>(self: Map<K, V>) -> Array<V>
```

Copies the values, in insertion order.

## Map.entries

```vyrn
fn Map.entries<K, V>(self: Map<K, V>) -> Array<MapEntry<K, V>>
```

Copies the entries, in insertion order, so `for e in m.entries()`
reads `e.key` and `e.value`.

## Map.tally

```vyrn
fn Map.tally<K>(self: Map<K, Int64>, k: K, n: Int64) -> Map<K, Int64>
```

Adds `n` to the count at `k`, inserting `k` at `n` when absent, in one
probe; a statement writes the result back through the receiver.

## Map.tallyBytes

```vyrn
fn Map.tallyBytes(self: Map<String, Int64>, w: Array<UInt8>, n: Int64) -> Map<String, Int64>
```

Tallies as `tally` does, keyed by the bytes `w`: a hit compares them in
place, and a miss builds the `String` key once and traps on invalid UTF-8.

## Mappable for Map<K, _>

```vyrn
impl<K> Mappable for Map<K, _>
```

### `fn map<K, A, B>(self: Map<K, A>, f: fn(A) -> B) -> Map<K, B> where forall j: K, @has(..) ==> @has(..)`

Applies `f` to every value, keeping each key and the map's order.

## Filterable for Map<K, _>

```vyrn
impl<K> Filterable for Map<K, _>
```

### `fn filter<K, A>(self: Map<K, A>, keep: fn(A) -> Bool) -> Map<K, A>`

Keeps only the entries whose value `keep` admits, in the map's order.

## Foldable for Map<K, _>

```vyrn
impl<K> Foldable for Map<K, _>
```

### `fn fold<K, A, B>(self: Map<K, A>, init: B, f: fn(B, A) -> B) -> B`

Left fold over the values, in the map's order.
