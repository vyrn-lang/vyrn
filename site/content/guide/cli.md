---
title: "Command-line programs"
description: "Options, help text, standard input and exit codes for a command line program."
group: "Programs"
order: 4
---

## A command from a record {#cli}

`@cli` on a record type generates a parser and a help text from its fields:

[greetcli](../../guide/greetcli.vyrn)

```console
$ vyrn run site/guide/greetcli.vyrn --name Ada -n 2 --loud
HELLO, ADA
HELLO, ADA
```

A `String` field is a required option. An `Option` field can be left out, and a `Bool` field is a switch. An `Array<String>` field collects the arguments that are not options.

`Times` has a rule, and its value is checked with the rest. All problems are reported together:

```console
$ vyrn run site/guide/greetcli.vyrn --times 9
name: required option `--name` is missing
times: option `--times` expects a whole number, 1 to 5
```

The help text uses the doc comments of the fields:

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

[std/cli](/docs/std/cli.html) has the other annotations.

## Read the arguments yourself {#args}

For one or two options, [std/args](/docs/std/args.html) is shorter:

[cliargs](../../guide/cliargs.vyrn)

`cli()` reads the arguments of the program. `cliOf` reads a list, for this example and for tests. The raw list is `args()`, without the name of the program.

## Standard input {#stdin}

`readLine()` returns the next line, and `None` at the end of the input:

[countlines](../../guide/countlines.vyrn)

## Output and exit code {#output}

`print` writes to standard output and `printError` to standard error. In `tool > result.txt`, messages written with `printError` appear on the terminal and stay out of the file.

The number `main` returns is the exit code. 0 means success, and shells and CI treat any other number as a failure.

## One file to give away {#build}

`vyrn build tool.vyrn -o tool` compiles a native executable. It runs on machines where Vyrn is not installed.
