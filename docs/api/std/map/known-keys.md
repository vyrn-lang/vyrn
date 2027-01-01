# std/map/known-keys

Keys a container is known to hold, which the compiler proves present, so a
lookup by one needs no run-time check.

## Key

```vyrn
type Key<m: Contains> = m.Key where @has(..)
```

A key `m` holds, for any type that implements `Contains`, with no run-time
check: a branch on `m.has(k)`, an insert `m[k] = v`, a map literal that
writes `k` and a parameter of the type prove it, and `m.remove(k)` drops it.
`m.get(k)` of a `Map` takes one.
