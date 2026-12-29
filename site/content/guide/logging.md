---
title: "Logging"
description: "Log messages with a level and a name, and remove the low levels at compile time."
group: "Programs"
order: 6
---

## A logger {#logger}

[logging](../../guide/logging.vyrn)

```console
$ vyrn run site/guide/logging.vyrn
[INFO] billing: charged 500
true
[WARN] billing: refused an amount of 0
false
```

The levels are `trace`, `debug`, `info`, `warn` and `error`. The threshold here is `info`. The `log.debug` call is below it and is removed at compile time.

The `logging` block belongs in the file that is run or built, and applies to all modules of the program. Without it, the threshold is `info` and the messages go to standard error. The sink can also be a file: `sink: file("app.log")`.

## Add fields {#fields}

`with` returns a logger that ends each line with a name and a value:

[logfields](../../guide/logfields.vyrn)

```console
$ vyrn run site/guide/logfields.vyrn
[INFO] api: signed in user=42
[WARN] api: upload refused user=42 file="my notes.txt"
```

A value with a space, a quote, `=` or a line break is written in quotes, so text from a user cannot add a field or a line to the log.
