---
title: "Command-line programs"
description: "Read arguments, options and standard input, print help, and end with the right exit code."
group: "Programs"
order: 4
---

## A command from a record {#cli}

Declare the options as a record and put `@cli` before it. [std/cli](/docs/std/cli.html) writes a function that reads the arguments and one that prints the help.

[greetcli](../../guide/greetcli.vyrn)

```console
$ vyrn run site/guide/greetcli.vyrn --name Ada -n 2 --loud
HELLO, ADA
HELLO, ADA
```

- A `String` field is a required option, and an `Option` field may be left out.
- A `Bool` is a switch.
- An `Array<String>` takes the arguments that belong to no option.
- A type with a rule checks its value.

Every problem is reported at once:

```console
$ vyrn run site/guide/greetcli.vyrn --times 9
name: required option `--name` is missing
times: option `--times` expects a whole number, 1 to 5
```

The help comes from the doc comments:

```console
$ vyrn run site/guide/greetcli.vyrn --help
Greets someone.

Usage: greet [options]

Options:
      --name <value>   Who to greet.
  -n, --times <value>  How often. (1 to 5)
  -l, --loud           Use capital letters.
  -h, --help           Show this help.
```

## Read the arguments yourself {#args}

`args()` is the plain list, without the program's name. [std/args](/docs/std/args.html) asks simple questions about it, which is enough for a small tool.

[cliargs](../../guide/cliargs.vyrn)

`cli()` reads the real arguments, and `cliOf(list)` reads a list you give it, so a test needs no process.

## Standard input {#stdin}

`readLine()` gives the next line, and `None` at the end:

[countlines](../../guide/countlines.vyrn)

## Output and exit code {#output}

`print` writes to standard output. Use `printError` for messages about the program, so that a pipe receives only the result. The number `main` returns is the exit code: 0 for success, and anything else for a failure.

## One file to give away {#build}

`vyrn build tool.vyrn -o tool` makes a native program that needs no Vyrn on the other machine.
