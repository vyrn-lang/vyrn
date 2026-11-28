# std/io

Standard output: `print` writes a value and a newline to it.

The compiler writes `print` itself, rendering by the argument's type; the
declaration here is what a module imports and what the docs show.

## print

```vyrn
fn print<T>(x: T) -> Unit
```

Writes `x` and a newline to standard output: a number, a `Bool`, a
`String`, or a value whose type has `impl Show`.
