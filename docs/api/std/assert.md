# std/assert

`panic`, which ends the program, and the checks a `test` block runs.

Only a test may call `assert` or `assertEq`. Each fails the test with the
line of its call, which the compiler passes as `callerLine`; a `panic` here
prints no site of its own.

## panic

```vyrn
fn panic(msg: String) -> Never effects trap
```

Ends the program with `error: msg (file:line)` on standard error and exit
code 1, the site of the call.

## assert

```vyrn
fn assert(c: Bool, callerLine: Int64) -> Unit
```

Fails with `assertion failed at line N` unless `c` holds.

## assertEq

```vyrn
fn assertEq<T: Eq + Show>(a: T, b: T, callerLine: Int64) -> Unit
```

Fails with `assertion failed at line N: a != b` unless `a == b`, each side
rendered as `toString` renders it.
