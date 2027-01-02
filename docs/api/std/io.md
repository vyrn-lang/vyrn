# std/io

Standard input, output and error: `print` and `printError` write a value and a newline,
and `readLine` reads a line.

## print

```vyrn
fn print<T>(x: T) -> Unit effects writeOutput
```

Writes `x` and a newline to standard output. If it cannot be written, as on a full
disk, the program stops with a message. `x` is a number, a `Bool`, a
`String`, or a value of any type with `Show`, which a type has if each of
its fields has it.

## printError

```vyrn
fn printError(line: String) -> Unit effects writeOutput
```

Writes `line` and a newline to standard error. Use it for messages, so that standard
output holds only the result.

## writeStdout

```vyrn
fn writeStdout(b: Array<UInt8>) -> Unit effects writeOutput
```

Writes the bytes of `b` to standard output as they are, with no newline.

## readLine

```vyrn
fn readLine() -> Option<String> effects readInput
```

The next line of standard input without its line break, or `None` at the end. What was
printed is shown before it waits. A line that is not UTF-8 stops the program, as does an
input that cannot be read.
