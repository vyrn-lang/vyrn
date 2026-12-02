# std/option

Absence as a value: `Option<T>` is `Some(T)` or `None`, and no type has
a null.

Every program names `Option`, `Some` and `None` without an import; the
functions below need one. `None` is tag 0 and `Some` tag 1, the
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

## payload

```vyrn
fn payload<T>(o: Option<T>) -> T
```

The value `o` holds where it is `Some`, for a clause only:
`isSome(value) ==> payload(value) == old(xs)[xs.length]`. No run calls
it.

## prefix

```vyrn
fn prefix<T>(xs: Array<T>, n: Int64) -> Array<T>
```

The first `n` elements of `xs`, for a clause only:
`prefix(value, xs.length) == xs`. No run calls it.
