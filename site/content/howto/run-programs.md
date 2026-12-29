---
title: "Run another program"
description: "Start a command, read its output and exit code, and handle a program that is not installed."
group: "Files and network"
order: 4
---

## Run a command {#run}

[runcommand](../../guide/runcommand.vyrn)

The first line of the output contains the exit code and the version of git on this machine. The second is `no such program`.

An exit code other than 0 is still an `Ok`. `Err` means that the program did not start.

The arguments go to the program as they are in the array. No shell reads them, and a file name with spaces or quotes needs no escaping. For a pipe or a wildcard, start a shell yourself: `Command.of("sh", ["-c", "ls *.txt | wc -l"])`.

A `Command` also has fields for the directory, the environment variables and the standard input. [std/process](/docs/std/process.html) describes them, and `stopSignal`, which waits for Ctrl+C.
