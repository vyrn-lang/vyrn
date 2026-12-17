# std/mapmodel

The logic's model of a `Map<K, V>`: its entries in insertion order, each
key once, and the theorems that prove a map's update clauses.

A key's equality is decided (`K: Eq`). The clauses std/builtins and
std/map state of `m[k] = v` and `m.remove(k)` are theorems here.

_No exported declarations._
