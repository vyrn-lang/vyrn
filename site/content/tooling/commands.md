---
title: "The vyrn command"
description: "Every command, what it is for, and the ones you use each day."
group: "Commands"
order: 1
---

## Every day {#build}

- `vyrn run app.vyrn` compiles and runs. Words after the file go to the program.
- `vyrn check app.vyrn` looks for mistakes and runs nothing.
- `vyrn test app.vyrn` runs its [tests](/tooling/testing.html).
- `vyrn fmt` writes the one standard layout. It has no options. `--check` changes nothing and fails if a file would change, for CI.
- `vyrn dev` serves a web project and reloads it when you save.

Inside a [project](/tooling/projects.html) you can leave the file name out.

`vyrn help` lists everything, and `vyrn help build` explains one command.

## Try a line {#repl}

`vyrn repl` runs each line you enter and shows its value:

```console
$ vyrn repl
1> let prices = [250, 1200]
2> prices.map(p -> p * 2)
[500, 2400]
```

Variables and functions stay until you leave with `:quit`. `:help` lists the other commands.

## Build {#output}

`vyrn build app.vyrn -o app` writes a native program. It needs `clang`, and `vyrn update --locked` fetches the other tools a project pins.

- `--target wasm` writes a WebAssembly module, with no other tool.
- `--target spirv` writes the [GPU kernels](/guide/gpu.html).
- `--wasm-opt` makes the module smaller and slower to build.
- `--native-target v3` uses newer processor instructions, and `native` those of this machine. The default runs on any x86-64 processor since about 2009.

A second build compiles only what changed.

## Fix a move {#fix}

When a value is used after it was given away, the error offers fixes. `vyrn fix app.vyrn` applies the one that is always safe, which adds `.copy()`. The others change what a function promises, so they are left to you.

## Ask why {#why}

`vyrn why` explains a decision of the compiler:

- `vyrn why file.vyrn`: who imports this file, and whether it is server or browser code.
- `--cost`: which lines allocate, copy or keep a run-time check.
- `--proofs`: why a check could be removed.
- `--capability fs`: which import brings file access into a program.

## Documentation {#doc}

A `///` comment above a declaration documents it. `vyrn doc` writes Markdown pages from them, and `--verify` fails when the pages are out of date.

## Look inside {#emit}

`vyrn emit-gen app.vyrn` prints the code that [generators](/guide/generators.html) wrote. `vyrn emit-wat` prints the compiled module as text. `vyrn routes` lists the addresses of a server.

[Find what is slow](/guide/profiling.html) covers `vyrn profile`.
