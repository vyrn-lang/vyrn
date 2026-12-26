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

Save this as `first.vyrn` and run it with `vyrn run first.vyrn`.

Execution starts at `main`, and the number that `main` returns becomes the exit code of the process, where 0 means success. Inside a string, `\{name}` is replaced by the value of `name`.

## Write a function {#shape}

[firstfn](../../guide/firstfn.vyrn)

The types of parameters and results are written out. The type of `size` can be left out because `area` returns an `Int64`.

Most programs in this guide can be edited on the page. Change `area(3, 4)` to `area(5, 6)` and press Run.

## Loop and decide {#more}

[temperature](../../guide/temperature.vyrn)

`0..4` contains 0, 1, 2 and 3, without the 4. An `if` with an `else` has a value, which is stored in `note` here. This form replaces the `? :` operator of other languages.

## Make a mistake {#wrong}

Here `area` is called with a string as its second argument:

```console
$ vyrn check site/refused/mismatch.vyrn
site/refused/mismatch.vyrn:8:11: `area` argument 2 expects Int64, found String
```

The message starts with the file, the line and the column of the mistake. `vyrn check` reports errors without running the program. `vyrn run` reports the same errors and starts the program if there are none.

## Build a native program {#build}

`vyrn build first.vyrn -o first` writes an executable that runs on machines without Vyrn. The build uses `clang` and two more tools, and [Commands](/tooling/commands.html#output) explains how to install them.

## Where to go next {#next}

- [Values and types](/guide/values.html) is the next chapter.
- [Coming from another language](/guide/coming-from.html) compares Vyrn with Rust, TypeScript and Go.
- [A web server](/web/server.html) builds a small HTTP server.
