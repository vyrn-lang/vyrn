# std/io

Standard output: `print` writes a value and a newline to it.

## print

```vyrn
fn print<T>(x: T) -> Unit
```

Writes `x` and a newline to standard output: a number, a `Bool`, a
`String`, or a value whose type has `impl Show`. The machine renders it by
the argument's type.
