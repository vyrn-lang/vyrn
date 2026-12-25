# std/result

Failure as a value: `Result<T, E>` is `Ok(T)` or `Err(E)`, and nothing
throws.

Every program names `Result`, `Ok` and `Err` without an import. `Err` is
tag 0 and `Ok` tag 1, the order `?`, `??` and `if let` read.

## Err

```vyrn
type Err<E> = { value: E }
```

Why there is no value.

## Ok

```vyrn
type Ok<T> = { value: T }
```

The value of what succeeded.

## Result

```vyrn
type Result<T, E> = Err<E> | Ok<T>
```

A `T`, or an `E` that says why there is none.

## Mappable for Result<_, E>

```vyrn
impl<E> Mappable for Result<_, E>
```

### `fn map<E, A, B>(consume self: Result<A, E>, f: fn(A) -> B) -> Result<B, E>`

`Ok(f(x))` for `Ok(x)`; an `Err` passes through.

## Zip for Result<_, E>

```vyrn
impl<E> Zip for Result<_, E>
```

### `fn wrap<E, A>(x: consume A) -> Result<A, E>`

`Ok(x)`.

### `fn zipWith<E, A, B, C>(consume self: Result<A, E>, other: consume Result<B, E>, f: fn(A, B) -> C) -> Result<C, E>`

`Ok(f(a, b))` where both are `Ok`, and otherwise the first `Err`.

## Chain for Result<_, E>

```vyrn
impl<E> Chain for Result<_, E>
```

### `fn andThen<E, A, B>(consume self: Result<A, E>, f: fn(A) -> Result<B, E>) -> Result<B, E>`

`f(x)` for `Ok(x)`; an `Err` passes through.
