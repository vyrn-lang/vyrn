# std/option

Absence as a value: `Option<T>` is `Some(T)` or `None`, and no type has
a null.

Every program names `Option`, `Some` and `None` without an import. `None`
is tag 0 and `Some` tag 1, the order `?`, `??` and `if let` read.

## Option

```vyrn
type Option = enum { None, Some(T) }
```

A `T`, or nothing.
