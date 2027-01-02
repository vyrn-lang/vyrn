# std/log

Log lines with a name and a level: `logger("api").info("ready")` writes
`[INFO] api: ready` to standard error. `setLogging` chooses the lowest
level that is written and the sink it goes to. The build setting `lowest`
leaves the calls below a level out of the program.

## Trace

```vyrn
type Trace = {  }
```

The level of a detail only a debugging session needs.

## Debug

```vyrn
type Debug = {  }
```

The level of what the program is doing.

## Info

```vyrn
type Info = {  }
```

The level of an ordinary event.

## Warn

```vyrn
type Warn = {  }
```

The level of something that may go wrong.

## Error

```vyrn
type Error = {  }
```

The level of something that went wrong.

## Level

```vyrn
type Level = Trace | Debug | Info | Warn | Error
```

How much a line matters, from `Trace` up to `Error`.

## LogText

```vyrn
type LogText = { value: String }
```

A text as it is, without quotes or escapes.

## LogNumber

```vyrn
type LogNumber = { digits: String }
```

A finite number, in decimal. `with` makes a `LogText` of one whose digits are no
JSON number, so a sink can write them as they are.

## LogFlag

```vyrn
type LogFlag = { value: Bool }
```

A `Bool`.

## LogNone

```vyrn
type LogNone = {  }
```

A `None`.

## LogData

```vyrn
type LogData = LogText | LogNumber | LogFlag | LogNone
```

The value of a field, as a sink reads it.

## LogValue

```vyrn
protocol LogValue { fn logValue(self) -> LogData }
```

A type whose values `with` takes: a number, a `Bool`, a `String`, an
`Option` of one, and each type of yours that says what it is in a log.

## LogField

```vyrn
type LogField = { key: String, value: LogData, text: String }
```

A name and a value that `with` adds to each line.

### `text: String`

` key=value`, made once for all the lines that have it.

## LogLine

```vyrn
type LogLine = { level: Level, logger: String, message: String, fields: Array<LogField> }
```

One line of the log.

### `logger: String`

The name its logger was made with.

### `fields: Array<LogField>`

What `with` added, in order.

## LogLine.text

```vyrn
fn LogLine.text(self: LogLine) -> String
```

The line as `Stderr` writes it: `[INFO] api: signed in user=42`. A field's
name or text that is empty or holds a space, a quote, `=` or a control
character stands in quotes, and a line break in the message is written
`\n`, so no text adds a line of its own.

## LogSink

```vyrn
protocol LogSink { fn write(self, line: LogLine) -> Unit }
```

Where log lines go. `write` gets each line that is not below the lowest
level. It must not log a line itself, because that line comes back to it, and
it cannot call `setLogging`, which replaces the sink that is writing: a program
with such a `write` is refused.

## Stderr

```vyrn
type Stderr = {  }
```

Standard error, the default.

## Stdout

```vyrn
type Stdout = {  }
```

Standard output.

## LogFile

```vyrn
type LogFile = { path: String }
```

The end of a file, which the first line creates. A line that cannot be
written there goes to standard error with the reason.

## Logging

```vyrn
type Logging = { lowest: Level, sink: any LogSink }
```

What `setLogging` sets.

## setLogging

```vyrn
fn setLogging(level: Level, to: consume any LogSink) -> Logging
```

Writes the lines of `level` and above to `to`, for every module of the
program, and returns what was set before. The last call wins, so the
program makes it and a library does not.

## Logger

```vyrn
type Logger = { name: String, fields: Array<LogField> }
```

A named source of log lines, and the fields each of them has.

## logger

```vyrn
fn logger(name: consume String) -> Logger
```

The source of log lines `name` names.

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

## Logger.with

```vyrn
fn Logger.with<V: LogValue>(self: Logger, key: consume String, value: V) -> Logger
```

This logger with one more field on each line:
`log.with("user", 42).info("signed in")` writes
`[INFO] api: signed in user=42`.
