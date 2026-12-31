# std/log

The home of `Logger`, the handle `logger(name)` gives: its levels, which the
machine supplies, and `with`, which adds fields to each line. A level writes
the line, or nothing below the build's threshold; both operands are
evaluated either way.

## Logger.trace

```vyrn
fn Logger.trace(self: Logger, m: String) -> Unit
```

Writes `m` to the log at the level `trace`.

## Logger.debug

```vyrn
fn Logger.debug(self: Logger, m: String) -> Unit
```

Writes `m` to the log at the level `debug`.

## Logger.info

```vyrn
fn Logger.info(self: Logger, m: String) -> Unit
```

Writes `m` to the log at the level `info`.

## Logger.warn

```vyrn
fn Logger.warn(self: Logger, m: String) -> Unit
```

Writes `m` to the log at the level `warn`.

## Logger.error

```vyrn
fn Logger.error(self: Logger, m: String) -> Unit
```

Writes `m` to the log at the level `error`.

## Logger.with

```vyrn
fn Logger.with<V>(self: Logger, key: String, value: V) -> FieldLogger
```

A logger that ends each line with ` key=value`:
`log.with("user", 42).info("signed in")` writes
`[INFO] api: signed in user=42`.

## FieldLogger

```vyrn
type FieldLogger = { to: Logger, fields: String }
```

A logger and the fields its lines end with, as logfmt writes them: a value
stands in quotes if it is empty or holds a space, a quote, `=` or a
control character, so no value adds a line or a field of its own.

## FieldLogger.with

```vyrn
fn FieldLogger.with<V>(self: FieldLogger, key: String, value: V) -> FieldLogger
```

This logger with one more field after those it has.

## FieldLogger.trace

```vyrn
fn FieldLogger.trace(self: FieldLogger, m: String) -> Unit
```

## FieldLogger.debug

```vyrn
fn FieldLogger.debug(self: FieldLogger, m: String) -> Unit
```

## FieldLogger.info

```vyrn
fn FieldLogger.info(self: FieldLogger, m: String) -> Unit
```

## FieldLogger.warn

```vyrn
fn FieldLogger.warn(self: FieldLogger, m: String) -> Unit
```

## FieldLogger.error

```vyrn
fn FieldLogger.error(self: FieldLogger, m: String) -> Unit
```
