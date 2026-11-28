# std/assert

The checks a `test` block runs, and only a test may call one.

Each fails the test with the line of its call, which the compiler passes as
`callerLine`; a `panic` here prints no site of its own.

## assert

```vyrn
fn assert(c: Bool, callerLine: Int64) -> Unit
```

Fails with `assertion failed at line N` unless `c` holds.

## assertEq

```vyrn
fn assertEq<T>(a: T, b: T, callerLine: Int64) -> Unit
```

Fails with `assertion failed at line N: a != b` unless `a == b`, each side
rendered as `toString` renders it.
