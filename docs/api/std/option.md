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

## suffix

```vyrn
fn suffix<T>(xs: Array<T>, n: Int64) -> Array<T>
```

`xs` without its first `n` elements, for a clause only:
`suffix(value, xs.length) == ys`. No run calls it.

## update

```vyrn
fn update<T>(xs: Array<T>, i: Int64, v: T) -> Array<T>
```

`xs` with element `i` replaced by `v`, for a clause only:
`xs == update(old(xs), i, v)`. An `i` out of range replaces nothing. No
run calls it.
