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
it. The logic defines it as `Vyrn.Seq.payload`.

## prefix

```vyrn
fn prefix<T>(xs: Array<T>, n: Int64) -> Array<T>
```

The first `n` elements of `xs` (`Vyrn.Seq.pre`), for a clause only:
`prefix(value, xs.length) == xs`. No run calls it.

## suffix

```vyrn
fn suffix<T>(xs: Array<T>, n: Int64) -> Array<T>
```

`xs` without its first `n` elements (`Vyrn.Seq.suf`), for a clause only:
`suffix(value, xs.length) == ys`. No run calls it.

## update

```vyrn
fn update<T>(xs: Array<T>, i: Int64, v: T) -> Array<T>
```

`xs` with element `i` replaced by `v`, for a clause only:
`xs == update(old(xs), i, v)`. An `i` out of range replaces nothing. No
run calls it. The logic defines it as `Vyrn.Seq.upd`.

## Mappable for Option<_>

```vyrn
impl Mappable for Option<_>
```

### `fn map<A, B>(consume self: Option<A>, f: fn(A) -> B) -> Option<B>`

`Some(f(x))` for `Some(x)`, and `None` for `None`.

## Filterable for Option<_>

```vyrn
impl Filterable for Option<_>
```

### `fn filter<A>(consume self: Option<A>, keep: fn(A) -> Bool) -> Option<A>`

`self` where its value passes `keep`, and `None` otherwise.

## Foldable for Option<_>

```vyrn
impl Foldable for Option<_>
```

### `fn fold<A, B>(consume self: Option<A>, init: consume B, f: fn(B, A) -> B) -> B`

`f(init, x)` for `Some(x)`, and `init` for `None`.

## Zip for Option<_>

```vyrn
impl Zip for Option<_>
```

### `fn wrap<A>(x: consume A) -> Option<A>`

`Some(x)`.

### `fn zipWith<A, B, C>(consume self: Option<A>, other: consume Option<B>, f: fn(A, B) -> C) -> Option<C>`

`Some(f(a, b))` where both are `Some`, and `None` otherwise.

## Chain for Option<_>

```vyrn
impl Chain for Option<_>
```

### `fn andThen<A, B>(consume self: Option<A>, f: fn(A) -> Option<B>) -> Option<B>`

`f(x)` for `Some(x)`, and `None` for `None`.
