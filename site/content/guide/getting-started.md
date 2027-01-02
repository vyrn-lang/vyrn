---
title: "Getting started"
description: "Install Vyrn, run a program, and read a compile error."
group: "First steps"
order: 1
---

## Install {#install}

Run the command for your system from the [install page](/install.html), then check the version:

```console
$ vyrn --version
vyrn 0.1.0-indev
```

For VS Code, install the [Vyrn extension](/tooling/editors.html) as well. It marks compile errors in the open file as you type.

## Run a program {#first}

[first](../../guide/first.vyrn)

1. `fn main` Execution starts here.
2. `\{name}` Replaced by the value of `name`.
3. `return 0` The exit code of the process. 0 means success.

Save this as `first.vyrn` and run it:

```sh
vyrn run first.vyrn
```

## Write a function {#shape}

[firstfn](../../guide/firstfn.vyrn)

1. `fn area` Parameters and results have written types.
2. `let size` The type can be left out, because `area` returns an `Int64`.

Most programs in this guide can be edited on the page. Change `area(3, 4)` to `area(5, 6)` and press Run.

## Loop and decide {#more}

[temperature](../../guide/temperature.vyrn)

1. `0..4` The numbers 0, 1, 2 and 3, without the 4.
2. `let note` An `if` with an `else` has a value. Vyrn has no `? :` operator.

## Make a mistake {#wrong}

Here `area` is called with a string as its second argument:

```console
$ vyrn check site/refused/mismatch.vyrn
site/refused/mismatch.vyrn:8:19: `area` argument 2 expects Int64, found String
```

The message starts with the file, the line and the column of the mistake.

| Command | Errors | Program |
| --- | --- | --- |
| `vyrn check` | reported | not started |
| `vyrn run` | reported | started if there are none |

## Build a native program {#build}

`vyrn build` writes an executable that runs on machines without Vyrn:

```sh
vyrn build first.vyrn -o first
```

The build uses `clang` and two more tools. [Commands](/tooling/commands.html#output) explains how to install them.

## Where to go next {#next}

- [Values and types](/guide/values.html) is the next chapter.
- [Coming from another language](/guide/coming-from.html) compares Vyrn with Rust, TypeScript and Go.
- [A web server](/web/server.html) builds a small HTTP server.
