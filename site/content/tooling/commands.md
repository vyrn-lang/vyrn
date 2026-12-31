---
title: "The vyrn command"
description: "The commands of `vyrn`: run, check, test, format, build, and the ones that explain a program."
group: "Commands"
order: 1
---

## Every day {#build}

| Command | Effect |
| --- | --- |
| `vyrn run app.vyrn` | compiles and runs a program. Arguments after the file go to the program |
| `vyrn check app.vyrn` | reports errors without running. `--json` prints them as JSON, for scripts |
| `vyrn test app.vyrn` | runs the [tests](/tooling/testing.html) |
| `vyrn fmt` | formats the files. `--check` reports unformatted ones and changes nothing, for CI |
| `vyrn dev` | serves a web project and reloads the page after each save |

In a [project](/tooling/projects.html), the file name can be left out. `vyrn help` lists all commands, and `vyrn help build` describes one.

## Try a line {#repl}

`vyrn repl` runs each line you enter and shows its value:

```console
$ vyrn repl
1> let prices = [250, 1200]
2> prices.map(p -> p * 2)
[500, 2400]
```

Variables and functions stay until you leave. These commands start with a colon:

| Command | Effect |
| --- | --- |
| `:type prices` | shows the type of an expression without running it |
| `:load shop.vyrn` | enters the declarations of a file |
| `:save shop.vyrn` | writes what you entered as a program |
| `:quit` | leaves |

`it` is the last value. `:help` lists the other commands.

## Build {#output}

```sh
vyrn build app.vyrn -o app
```

This creates a native executable and needs `clang` on your machine.

| Option | Effect |
| --- | --- |
| `--target wasm` | a WebAssembly module. No other tool is needed |
| `--set std/log.lowest=Warn` | a [build setting](/tooling/projects.html#settings) of a module |
| `--wasm-opt` | a smaller module, and a longer build |
| `--native-target v3` | instructions of newer x86-64 processors |
| `--native-target native` | all instructions of this machine's processor |

Without `--native-target`, the executable runs on x86-64 processors from about 2009 on. `vyrn update --locked` downloads the other tools that a project [pins](/tooling/projects.html#toolchain).

## Fix a move {#fix}

`vyrn fix app.vyrn` adds `.copy()` where a value is used after it was moved.

The error message can list other fixes, such as removing a `consume`. The command does not apply those, because they change the signature of a function.

## Ask why {#why}

| Command | Answer |
| --- | --- |
| `vyrn why file.vyrn` | which modules import the file, and whether it is server or browser code |
| `vyrn why --cost app.vyrn` | the lines that allocate, copy or contain a run-time check |
| `vyrn why --proofs app.vyrn` | why each removed check could be removed |
| `vyrn why --capability fs app.vyrn` | the import through which the program gets access to files |

`vyrn profile` shows where a program spends its work. See [Find what is slow](/guide/profiling.html).

## Documentation {#doc}

A comment with `///` above a declaration is its documentation.

| Command | Effect |
| --- | --- |
| `vyrn doc` | writes the comments of a module as Markdown pages |
| `vyrn doc --verify` | fails if existing pages are out of date, for CI |

## Look inside {#emit}

These commands print what the compiler makes of a program:

| Command | Output |
| --- | --- |
| `vyrn emit-gen app.vyrn` | the code that [generators](/guide/generators.html) produced |
| `vyrn emit-wat app.vyrn` | the compiled WebAssembly as text |
| `vyrn routes app.vyrn` | the addresses of a server |
