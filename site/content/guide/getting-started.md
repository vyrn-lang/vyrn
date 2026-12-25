---
title: "Getting started"
description: "Install the compiler, write one file, run it. Vyrn needs no project file and no build step for a single program."
group: "First steps"
order: 1
---

## Install and check {#install}

Install the compiler with the script for your platform. The [install page](/install.html) has both, and both verify the archive against the release checksums before they unpack anything.

Then run a file. `vyrn run` compiles the program to WebAssembly and runs it, and needs nothing else on your machine. `vyrn build --target wasm` writes that module. `vyrn build` puts the same bytes through `wasm2c` and `clang` into a native binary.

Both are the same program. The route harness runs every example both ways and compares the bytes, so a program that runs as wasm runs the same way as a binary.

## Your first program {#first}

A program is a file. `main` returns the exit code, and `print` writes one line to standard output.

Every program in this book has the same shape: a `demo` function that answers with the text, and the `main` that prints it. That is not a language rule. Follow the run link to open the same source in the playground.

[hello](../../guide/hello.vyrn)

## Functions, parameters, results {#shape}

A function states the type of each parameter and the type it returns. No type is inferred across a function boundary; the compiler infers only what the function touches, such as output, module state and waiting.

`\{ }` inside a string puts a value into it. The value is converted where it is written, not by a format string somewhere else.

[firstfn](../../guide/firstfn.vyrn)
