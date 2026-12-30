---
title: "Logging"
description: "Log messages with a level and a name, and remove the low levels at compile time."
group: "Programs"
order: 6
---

## A logger {#logger}

[logging](../../guide/logging.vyrn)

1. `import { logger }` The function that names a source of log lines.
2. `logging {` Sets the lowest level that is written, and where. It belongs in the file that is run or built, and applies to all modules.
3. `logger("billing")` The name appears in each line.
4. `log.debug` Below `info`, so nothing is written.

```console
$ vyrn run site/guide/logging.vyrn
[INFO] billing: charged 500
true
[WARN] billing: refused an amount of 0
false
```

The levels, from the lowest to the highest, are:

```text
trace  debug  info  warn  error
```

Without this block, messages from `info` up go to standard error. To write to a file, use the sink `file("app.log")`.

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
