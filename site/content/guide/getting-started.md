---
title: "Getting started"
description: "Install Vyrn, run a program, and see what happens when it is wrong."
group: "First steps"
order: 1
---

## Install {#install}

The [install page](/install.html) has one command for each system. When it is done, this prints the version:

```console
$ vyrn --version
vyrn 0.1.0-indev
```

In VS Code, add the [Vyrn extension](/tooling/editors.html). It shows errors while you type.

## Run a program {#first}

[first](../../guide/first.vyrn)

Save it as `first.vyrn` and type `vyrn run first.vyrn`. You need no project and no build step.

A program starts at `main`. The number it returns is the exit code, and 0 means success. `\{name}` puts a value into a string.

## Write a function {#shape}

[firstfn](../../guide/firstfn.vyrn)

Parameters and results need a type. `let size` does not, because the compiler sees that `area` returns an `Int64`.

You can change this program here on the page. Press Run to see what it prints. Most examples in the guide work this way.

## Loop and decide {#more}

[temperature](../../guide/temperature.vyrn)

`0..4` counts 0, 1, 2, 3. `if` gives a value here, so it can stand after `=`. Vyrn has no `? :` operator.

## Make a mistake {#wrong}

Pass a string where `area` wants a number, and the program does not run:

```console
$ vyrn check site/refused/mismatch.vyrn
site/refused/mismatch.vyrn:8:11: `area` argument 2 expects Int64, found String
```

`vyrn check` only looks for errors. `vyrn run` does the same check first.

## Build a native program {#build}

`vyrn build first.vyrn -o first` makes a file you can run without Vyrn. It needs `clang` and two more tools. [Commands](/tooling/commands.html#output) explains how to get them.

## Where to go next {#next}

- [Values and types](/guide/values.html) is the next chapter.
- [Coming from another language](/guide/coming-from.html) compares Vyrn with Rust, TypeScript and Go.
- [A web server](/web/server.html) shows a first server, for readers who came for the web.
