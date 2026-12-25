# std/option

Absence as a value: `Option<T>` is `Some(T)` or `None`, and no type has
a null.

Every program names `Option`, `Some` and `None` without an import; the
functions below need one. `None` is tag 0 and `Some` tag 1, the
order `?`, `??` and `if let` read.

## None

```vyrn
type None = {  }
```

Nothing, where an `Option` holds no value.

## Some

```vyrn
type Some<T> = { value: T }
```

The value an `Option` holds.

## Option

```vyrn
type Option<T> = None | Some<T>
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
