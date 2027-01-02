# std/arrays/fixed

Fixed-length inline arrays built from shorter ones, apart from `std/arrays` so
its importers do not parse them.

## concat

```vyrn
fn concat<T, N: UInt32, M: UInt32>(a: consume Array<T, N>, b: consume Array<T, M>) -> Array<T, M + N>
```

Moves the elements of `a`, then those of `b`, into one inline array.
Neither is released: their elements live on in the result.

## bounded

```vyrn
fn bounded<T, M: UInt32, N: UInt32>(items: consume Array<T, M>) -> BoundedArray<T, N>
```

Moves the elements of `items` into an array with room for `N`. More than `N` of them
stop the program, as a push into a full one does.

## heaped

```vyrn
fn heaped<T, N: UInt32>(items: consume BoundedArray<T, N>, more: UInt32) -> Array<T>
```

Moves the elements of `items` into an array on the heap, with room for `more` after them.

## filled

```vyrn
fn filled<T: Copy, N: UInt32>(x: T) -> Array<T, N>
```

An inline array with a copy of `x` as each element: `let seen: Array<Bool, 64> = filled(false)`.

## append

```vyrn
fn append<T, N: UInt32>(a: consume Array<T, N>, x: consume T) -> Array<T, N + 1>
```

Moves the elements of `a`, then `x`, into one inline array.
