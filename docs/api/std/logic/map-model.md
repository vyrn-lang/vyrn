# std/logic/map-model

The logic's model of a `Map<K, V>`: its entries in insertion order, each
key once, and the theorems that prove a map's update clauses.

A key's equality is decided (`K: Eq`). The clauses std/types/builtins and
std/map state of `m[k] = v`, `m.remove(k)`, `m[k]` and `m.keys()` are
theorems here.

## Entry

```vyrn
type Entry<K, V> = { key: K, value: V }
```

An entry of a map: its key and its value.

## get

```vyrn
fn get<K: Eq, V>(m: List<Entry<K, V>>, k: K) -> Option<V>
```

`m[k]`: the value of `k`'s entry, or `None`.

## has

```vyrn
fn has<K: Eq, V>(m: List<Entry<K, V>>, k: K) -> Bool
```

`m.has(k)`.

## set

```vyrn
fn set<K: Eq, V>(m: List<Entry<K, V>>, k: K, v: V) -> List<Entry<K, V>>
```

`m[k] = v`: updates `k`'s entry in place, or appends one.

## remove

```vyrn
fn remove<K: Eq, V>(m: List<Entry<K, V>>, k: K) -> List<Entry<K, V>>
```

`m.remove(k)`: the entries without `k`'s.

## keyList

```vyrn
fn keyList<K: Eq, V>(m: List<Entry<K, V>>) -> List<K>
```

`m.keys()`: each entry's key, in insertion order.

## inList

```vyrn
fn inList<K: Eq>(ks: List<K>, k: K) -> Bool
```

Whether an element of `ks` is `k`.
