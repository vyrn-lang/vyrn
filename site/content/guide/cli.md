---
title: "Command-line programs"
description: "Options, help text, standard input and exit codes for a command line program."
group: "Programs"
order: 4
---

## A command from a record {#cli}

`@cli` on a record type generates a parser and a help text from its fields:

[greetcli](../../guide/greetcli.vyrn)

1. `type Times` A rule for the value of an option.
2. `name: String` A required option.
3. `@Opt { short: "n" }` A short form, `-n`.
4. `times: Option<Times>` An option that can be left out.
5. `loud: Bool` A switch.
6. `parseGreet(argv)` The generated parser.

An `Array` field collects the arguments that are not options.

```console
$ vyrn run site/guide/greetcli.vyrn --name Ada -n 2 --loud
HELLO, ADA
HELLO, ADA
```

All problems are reported together:

```console
$ vyrn run site/guide/greetcli.vyrn --times 9
name: required option `--name` is missing
times: option `--times` expects a number, 1 to 5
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

## Options of your own type {#types}

An option can be any number type, a `String`, or your own type if it implements [Parse](/docs/std/parse.html):

```vyrn
type Level = { rank: Int64 }

impl Parse for Level {
    fn parse(s: String) -> Option<Level> {
        return if s == "low" { Some(Level { rank: 1 }) } else if s == "high" { Some(Level { rank: 2 }) } else { None }
    }

    fn expects() -> String {
        return "`low` or `high`"
    }
}
```

With a field `level: Level`, the value `mid` is refused, and the message names the two it can be: low or high.

`args()`, from `std/env`, returns the arguments as they were typed, without the name of the program.

## Standard input {#stdin}

`readLine()` returns the next line, and `None` at the end of the input:

[countlines](../../guide/countlines.vyrn)

A line that is not UTF-8 stops the program. For input in another encoding, call `openInput(encoding: "windows-1251")` of `std/io/input` and read the lines from its result.

## Output and exit code {#output}

Results and messages go to different places:

| Function | Goes to | With `tool > result.txt` |
| --- | --- | --- |
| `print` | standard output | written to the file |
| `printError` | standard error | shown on the terminal |

The number `main` returns is the exit code. 0 means success, and shells and CI treat any other number as a failure.

## One file to give away {#build}

`vyrn build` compiles a native executable. It runs on machines where Vyrn is not installed:

```sh
vyrn build tool.vyrn -o tool
```
