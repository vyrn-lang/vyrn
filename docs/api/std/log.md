# std/log

The home of `Logger`, the handle `logger(name)` gives: its levels, which the
machine supplies. A level writes the line, or nothing below the build's
threshold; both operands are evaluated either way.

## Logger.trace

```vyrn
fn Logger.trace(self: Logger, m: String) -> Unit
```

Writes `m` at the trace level.

## Logger.debug

```vyrn
fn Logger.debug(self: Logger, m: String) -> Unit
```

Writes `m` at the debug level.

## Logger.info

```vyrn
fn Logger.info(self: Logger, m: String) -> Unit
```

Writes `m` at the info level.

## Logger.warn

```vyrn
fn Logger.warn(self: Logger, m: String) -> Unit
```

Writes `m` at the warn level.

## Logger.error

```vyrn
fn Logger.error(self: Logger, m: String) -> Unit
```

Writes `m` at the error level.
