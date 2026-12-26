---
title: "Getting started"
description: "Install the compiler, write one file and run it. A single program needs no project file and no build step."
group: "First steps"
order: 1
---

## Install {#install}

Run the script for your system from the [install page](/install.html). It checks the download against the release's checksums before it unpacks anything. Then ask for the version:

```
vyrn --version
```

For colours, errors as you type and completion, add the [VS Code extension](/tooling/editors.html).

## Your first program {#first}

A program is a file with a `main`. `print` writes one line, and the number `main` returns is the exit code.

[first](../../guide/first.vyrn)

Save it as `first.vyrn` and run it:

```
$ vyrn run site/guide/first.vyrn
hello, Ada
```

`let` gives a value a name. `\{name}` inside a string puts a value into the text.

`vyrn run` compiles the program to WebAssembly and runs it, and it needs nothing else on your machine. Two more commands matter on the first day:

- `vyrn check first.vyrn` looks for mistakes and runs nothing.
- `vyrn build first.vyrn` writes a native program. It needs `clang` and two tools that `vyrn update` fetches for a project.

## Functions {#shape}

A function states the type of each parameter, and the type of its result after `->`. Inside a function the compiler works types out, so `let w = 3` needs none.

[firstfn](../../guide/firstfn.vyrn)

Most programs in this guide have this shape: a `demo` function that returns text. The output under the block is what it returned. The run link opens the program in the playground.

## A little more {#more}

This one has a loop, a condition and an array of lines. `0..4` counts 0, 1, 2, 3.

[temperature](../../guide/temperature.vyrn)

## When it is wrong {#wrong}

The compiler gives the file, the line, the column and what it expected:

```
$ vyrn check site/refused/mismatch.vyrn
site/refused/mismatch.vyrn:8:11: `area` argument 2 expects Int64, found String
```

Nothing runs until every mistake is gone. [Every refusal](https://github.com/vyrn-lang/vyrn/blob/main/docs/refusals.md) has a page that explains it.

## Where to go next {#next}

- You know Rust, TypeScript or Go: read [Coming from another language](/guide/coming-from.html).
- You want the language in order: go on to [Values and types](/guide/values.html).
- You want a web page or a server: read [Web](/web.html).
