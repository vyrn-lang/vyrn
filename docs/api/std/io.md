# std/io

Standard output and standard error: `print` and `printError` write a value and a newline.

## print

```vyrn
fn print<T>(x: T) -> Unit effects writeOutput
```

Writes `x` and a newline to standard output. `x` is a number, a `Bool`, a
`String`, or a value of any type with `Show`, which a type has if each of
its fields has it.

## printError

```vyrn
fn printError(line: String) -> Unit effects writeOutput
```

Writes `line` and a newline to standard error. Use it for messages, so that standard
output holds only the result.
