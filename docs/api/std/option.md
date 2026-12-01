# std/option

Absence as a value: `Option<T>` is `Some(T)` or `None`, and no type has
a null.

Every program names `Option`, `Some` and `None` without an import;
`isSome` and `isNone` need one. `None` is tag 0 and `Some` tag 1, the
order `?`, `??` and `if let` read.

## Option

```vyrn
type Option = enum { None, Some(T) }
```

A `T`, or nothing.

## isSome

```vyrn
fn isSome<T>(o: Option<T>) -> Bool
```

Whether `o` is `Some`.

## isNone

```vyrn
fn isNone<T>(o: Option<T>) -> Bool
```

Whether `o` is `None`.
