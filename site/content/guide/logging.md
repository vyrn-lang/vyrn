---
title: "Logging"
description: "Five levels, a name on every line, and one setting for the whole program. A call below the threshold is removed while the program compiles."
group: "Programs"
order: 6
---

## A logger {#logger}

`logger(name)` returns a logger with five levels: `trace`, `debug`, `info`, `warn` and `error`. Every module may log.

The root module alone sets the threshold and the sink, because they hold for the whole program. Without a `logging` block, the threshold is `info` and the sink is standard error. A sink may also be a file: `sink: file("app.log")`.

[logging](../../guide/logging.vyrn)

```console
$ vyrn run site/guide/logging.vyrn
[INFO] billing: charged 500
true
[WARN] billing: refused an amount of 0
false
```

`log.debug` prints nothing here. The compiler removed the call, because `debug` is below `info`.
