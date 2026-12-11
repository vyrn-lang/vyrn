# std/inline

Fixed-length inline arrays built from shorter ones, apart from `std/arrays` so
its importers do not parse them.

## concat

```vyrn
fn concat<T, N: UInt32, M: UInt32>(a: consume Array<T, N>, b: consume Array<T, M>) -> Array<T, M + N>
```

Moves the elements of `a`, then those of `b`, into one inline array.
Neither is released: their elements live on in the result.

## append

```vyrn
fn append<T, N: UInt32>(a: consume Array<T, N>, x: consume T) -> Array<T, N + 1>
```

Moves the elements of `a`, then `x`, into one inline array.
