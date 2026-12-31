---
title: "Logging"
description: "Log messages with a level, a name and fields, to the terminal, a file or a sink of your own."
group: "Programs"
order: 6
---

## A logger {#logger}

[logging](../../guide/logging.vyrn)

1. `import { logger }` The function that names a source of log lines.
2. `logger("billing")` The name appears in each line.
3. `log.debug` Below `Info`, so nothing is written.
4. `setLogging(Info, Stdout)` Sets the lowest level that is written, and where. It applies to all modules.

```console
$ vyrn run site/guide/logging.vyrn
[INFO] billing: charged 500
true
[WARN] billing: refused an amount of 0
false
```

The levels, from the lowest to the highest, are:

```text
Trace  Debug  Info  Warn  Error
```

Without `setLogging`, messages from `Info` up go to standard error.

The setting can change while the program runs, and the last call wins. A library should leave the call to the program that uses it.

## Leave levels out of a build {#lowest}

`setLogging` filters lines while the program runs, so the program still contains all of them. The [build setting](/tooling/projects.html#settings) `lowest` removes the calls below a level when the program is built:

```sh
vyrn build app.vyrn --set std/log.lowest=Warn
```

The text of a removed call is not built either. A function called inside the text still runs if it does more than return a value, for example if it prints.

## Add fields {#fields}

`with` returns a logger that ends each line with a name and a value:

[logfields](../../guide/logfields.vyrn)

1. `.with("user", 42)` Each line of this logger ends with the user.
2. `log.with(` Adds a field for one message.

```console
$ vyrn run site/guide/logfields.vyrn
[INFO] api: signed in user=42
[WARN] api: upload refused user=42 file="my notes.txt"
```

A value with a space, a quote, `=` or a line break is written in quotes, so text from a user cannot add a field or a line to the log.

A type of yours can be a field if it has `impl LogValue`.

## Choose where lines go {#sinks}

| Sink | Lines go to |
| --- | --- |
| `Stderr` | standard error |
| `Stdout` | standard output |
| `LogFile { path: "app.log" }` | the end of a file |

Any type with `impl LogSink` is a sink too. This one writes JSON:

[logsink](../../guide/logsink.vyrn)

1. `impl LogSink` Gets each line that is not below the lowest level.
2. `line.fields` The fields as values, in the order they were added.
3. `LogNumber { digits }` A number stays a number in the JSON.

```console
$ vyrn run site/guide/logsink.vyrn
{"message":"uploaded","user":42,"file":"my notes.txt"}
```

A sink must not log a line itself, because that line would come back to it.

## Log from a server {#server}

A program with only a `handle` function has no `main` to call `setLogging` in. Call it in a `let` at the top of the file:

```vyrn
let logging = setLogging(Info, Stdout)
```
