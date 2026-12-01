# std/result

Failure as a value: `Result<T, E>` is `Ok(T)` or `Err(E)`, and nothing
throws.

Every program names `Result`, `Ok` and `Err` without an import. `Err` is
tag 0 and `Ok` tag 1, the order `?`, `??` and `if let` read.

## Result

```vyrn
type Result = enum { Err(E), Ok(T) }
```

A `T`, or an `E` that says why there is none.
