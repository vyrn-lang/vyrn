---
title: "Run another program"
description: "Start a command, read its output and exit code, and handle a program that is not installed."
group: "Files and network"
order: 4
---

## Run a command {#run}

[runcommand](../../guide/runcommand.vyrn)

1. `Command.of("git", ["--version"])` The arguments go to the program as they are. No shell reads them, and a file name with spaces needs no escaping.
2. `Ok(done)` The program ran. An exit code other than 0 is an `Ok` too.
3. `Err(e)` The program did not start.

The output contains the version of git on this machine, for example:

```text
exit code 0: git version 2.43.0

no such program
```

For a pipe or a wildcard, start a shell yourself:

```vyrn
Command.of("sh", ["-c", "ls *.txt | wc -l"])
```

A command can also set the directory, the environment variables and the standard input. [std/process](/docs/std/process.html) describes them, and `stopSignal`, which waits for Ctrl+C.
