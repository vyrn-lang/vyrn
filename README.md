<div align="center">

<a href="https://vyrn-lang.github.io/">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/vyrn-logo-dark.svg">
    <img alt="Vyrn" src=".github/assets/vyrn-logo-light.svg" width="312">
  </picture>
</a>

### Vyrn, a systems language

[![CI](https://github.com/vyrn-lang/vyrn/actions/workflows/ci.yml/badge.svg)](https://github.com/vyrn-lang/vyrn/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vyrn-lang/vyrn?include_prereleases&label=release&color=1c7f9c)](https://github.com/vyrn-lang/vyrn/releases)
[![Docs](https://img.shields.io/badge/docs-vyrn--lang.github.io-22b8d4)](https://vyrn-lang.github.io/)
[![License](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-123258)](#license)

[Website](https://vyrn-lang.github.io/) &middot;
[Guide](https://vyrn-lang.github.io/guide.html) &middot;
[Playground](https://vyrn-lang.github.io/play.html) &middot;
[Install](#install) &middot;
[Examples](examples/) &middot;
[Standard library](docs/api/) &middot;
[Benchmarks](https://vyrn-lang.github.io/benchmarks.html)

</div>

- **Types with rules.** A `where` is part of a type. A value that breaks it does not compile, or is checked when the program runs.
- **Proofs at compile time.** A function can require a fact, such as a sorted array. The compiler proves it at each call or refuses the program.
- **No garbage collector.** Each value has one owner and is freed where its owner ends. There are no lifetimes to write.
- **One function for CPU and GPU.** `std/gpu` runs ordinary functions on the GPU if one exists, otherwise on all CPU threads.
- **Your own language in the code.** A grammar file describes it, and the compiler checks its text inside your program.

This program uses all five. It reads bills, adds tax and counts the large ones:

```vyrn
import { print } from "std/io"
import { Gpu } from "std/gpu"
import { Cpu, Kernels } from "std/gpu/kernels"
import { Asc, lowerBound, sort } from "std/sorting"
import { syntax } from "std/generator/syntax"
import { parsedLedger } from syntax("./bills.syntax")

type Percent = Int64 where 0 <= value <= 100

fn withTax(price: Int64) -> Int64 {
    let tax = Percent(20)
    return price + price * tax / 100
}

fn countLarge(prices: consume Array<Int64>) -> Int64 {
    let sorted = sort<Asc<Int64>>(prices)
    return sorted.length - lowerBound<Asc<Int64>>(sorted, 1000)
}

fn main() -> Int64 {
    let bills = parsedLedger("pay rent 1200 pay power 85 pay water 940")
    let prices = bills.payments.map(p -> Int64.parse(p.amount.text) ?? 0)
    let device = Gpu.open() ?? Cpu.threads()
    let sums = await device.map(prices, withTax)
    print("\{countLarge(sums)} bills are 1000 or more with tax")
    return 0
}
```

It prints `2 bills are 1000 or more with tax`. These changes do not compile:

| Change | The compiler says |
|--------|-------------------|
| `Percent(120)` | ``120 does not satisfy `Percent` `` |
| `let sorted = prices` | `` `lowerBound` needs `sorted<Asc<Int64>>` of `sorted`, and nothing shows it holds `` |
| `print(sums.length)` after the last `print` | `` `sums.length` is used here but was already consumed by `countLarge(..)` `` |
| `pay power lots` | `Expected(found=lots)`, at the place of `lots` in the text |

[`bills.syntax`](site/home/bills.syntax) is the language of the bills. Vyrn compiles to native code, [about as fast as C and Rust](https://vyrn-lang.github.io/benchmarks.html), and to WebAssembly.

## Getting started

Linux and macOS:

```bash
curl -fsSL https://raw.githubusercontent.com/vyrn-lang/vyrn/main/install.sh | sh
```

Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/vyrn-lang/vyrn/main/install.ps1 | iex
```

Then run a program:

```bash
vyrn run examples/fib.vyrn
```

To try it without installing, the [playground](https://vyrn-lang.github.io/play.html) compiles and runs a program in the browser. [Install](#install) lists the platforms, how to pick a version, and how to build from source.

## Features

- **Rules in detail.** The compiler rejects an invalid constant, removes the check where it proves the value valid, and keeps it where it cannot. A parameter can state a rule over the arguments before it (`i: Int64 where value < b.length`), checked at the call unless the caller's facts prove it. A string type whose pattern has finitely many matches is proven at compile time by automaton containment. ([validate](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/validate.vyrn), [autovalidate](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/autovalidate.vyrn))
- **Untrusted input meets the same rules.** `Port?(n)` answers `None` instead of trapping, `fromJson` runs every `where` clause and reports every problem with its path, and `import type` turns a JSON Schema document into refinement types. ([jsoncodec](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/jsoncodec.vyrn), [schemaimport](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/schemaimport.vyrn))
- **Ownership by declaration.** `read`, `modify` and `consume` on a parameter drive moves and aliasing. `vyrn why --cost <file>` says which lines allocate, copy and keep a check. ([consume](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/consume.vyrn), [ownership](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/ownership.vyrn))
- **One module, two ways to run it.** `vyrn build --target wasm` emits WebAssembly directly, with no LLVM and no clang. `vyrn build` turns the same module into a native executable through clang, and CI checks that both print the same output. `vyrn build --quick` writes the executable itself in a fraction of the time, without clang, and the program runs slower.
- **Proofs in detail.** A parameter or a result states its rule in its signature, a `-> Unit where ...` clause is a lemma, and a helper's result clause splits a chain the prover cannot take in one step. Facts about arrays, `sorted<O>(value)` and `strict<O>(value)`, follow the flow and cost nothing at run time. A proved check leaves the program. ([bsearch](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/bsearch.vyrn))
- **A grammar writes a parser.** `import { parseFile, File } from syntax("./x.syntax")` turns a `.syntax` grammar into ordinary Vyrn at compile time: a typed tree, a record or a union per rule, and a refusal with its line and column. `std/regex`, `std/web/graphql`, the `std/i18n` message format and `.vyx` components are written this way. ([syntaxcalc](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/syntaxcalc.vyrn), [syntaxjson](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/syntaxjson.vyrn))
- **Project languages.** A grammar and a module make a file type. One entry in `vyrn.json`, `{ "files": "*.calc", "module": "./calc" }`, and the editor and the playground colour `.calc` files from the grammar, refuse a broken line with its line and column, and complete from the module's editor companion. ([dsl](examples/dsl/))
- **Generators, not compiler features.** A `gen fn` is ordinary Vyrn that runs at compile time and returns source. RPC, UI, i18n, OpenAPI and GraphQL are libraries in [`std/`](std/), not keywords. ([gendemo](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/gendemo.vyrn))
- **Failure is a value.** No null: `Option<T>`, `Result<T, E>`, exhaustive `match` and `?`. ([option](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/option.vyrn), [fallible](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/fallible.vyrn))
- **Waiting is inferred.** A call of `sleep`, `fetch` or a function that reaches one waits, and `await` marks it; nothing declares a function async. `fork` starts a call in a task of its own, `both`, `race` and `joinAll` wait for tasks, and the host delivers each completion. ([waiting](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/waiting.vyrn), [concurrent](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/concurrent.vyrn), [eventloop](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/eventloop.vyrn))
- **Tools in the box.** A formatter, a test runner and a benchmark runner for blocks in the source file, a debugger, a profiler, a prompt (`vyrn repl`), a doc generator, a package manager with a lock file, a dev server that rebuilds on save and reloads the page, and a language server with a VS Code extension.

## Examples

Run a program, or check it without running it:

```bash
vyrn run examples/templates.vyrn
vyrn check examples/ownership.vyrn
```

Build a WebAssembly module or a native binary:

```bash
vyrn build examples/fib.vyrn --target wasm -o fib.wasm
vyrn build examples/fib.vyrn -o fib
```

Run the tests and benchmarks written next to the code:

```bash
vyrn test examples/testing.vyrn
vyrn bench examples/benching.vyrn
```

Serve an HTTP handler, or a full-stack app with a wasm client:

```bash
vyrn serve examples/server.vyrn
cd examples/fullstack && vyrn dev
```

`vyrn dev` watches every file its last build read. A save rebuilds the client and the server and reloads the page; a build that fails keeps the last good one serving and shows its errors in the page.

Read what a generator wrote, or what each line costs:

```bash
vyrn emit-gen examples/gendemo.vyrn
vyrn why --cost examples/ownership.vyrn
```

### A tour by topic

A link to a file opens it in the playground, where it can be edited and run.

| Area | Examples |
|------|----------|
| Records, width subtyping, `Omit` / `Pick` / `Merge` | [record](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/record.vyrn), [utility](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/utility.vyrn) |
| Unions, exhaustive `match`, control flow | [enum](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/enum.vyrn), [controlflow](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/controlflow.vyrn) |
| Generics, protocols and bounds | [generics](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/generics.vyrn), [protocol](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/protocol.vyrn) |
| Function values and closures | [lambdas](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lambdas.vyrn), [closures2](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/closures2.vyrn) |
| Arrays, maps, in-place element stores | [arrays](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/arrays.vyrn), [mapdemo](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/mapdemo.vyrn), [placeorder](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/placeorder.vyrn) |
| Strings, templates, regex, UTF-8 | [strings](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/strings.vyrn), [templates](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/templates.vyrn), [regex](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/regex.vyrn) |
| Linear pull streams | [stream](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/stream.vyrn), [streamops](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/streamops.vyrn) |
| Portable SIMD | [simd](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/simd.vyrn), [simdint](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/simdint.vyrn) |
| Modules, namespaces, remote imports | [modules](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/modules.vyrn), [namespace](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/namespace.vyrn) |
| Reflection, JSON Schema in and out | [reflection](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/reflection.vyrn), [jsonschema](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/jsonschema.vyrn), [schemaimport](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/schemaimport.vyrn) |
| I/O, arguments, files, time | [input](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/input.vyrn), [args](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/args.vyrn), [files](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/files.vyrn), [clock](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/clock.vyrn) |
| Compile-time i18n | [finitekeys](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/finitekeys.vyrn), [i18ndemo](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/i18ndemo.vyrn) |
| Web components and full-stack apps | [vyxcomp](examples/vyxcomp/), [fullstack](examples/fullstack/), [shelf](examples/shelf/), [bin](examples/bin/) |

## Install

The install scripts above pick the archive for your machine from the newest release, verify it against the release's `SHA256SUMS`, and unpack it under `~/.vyrn`. A checksum that does not match installs nothing.

- **Platforms:** Linux x86_64, Linux arm64, macOS arm64, Windows x86_64 and Windows arm64. On any other platform, build from source.
- **Versions:** set `VYRN_VERSION=v0.1.0-indev` for a specific tag, and `VYRN_INSTALL_DIR` for another location. The [releases page](https://github.com/vyrn-lang/vyrn/releases) has every archive and its checksums.
- **What needs what:** `run`, `check`, `test`, `fmt`, `doc` and `build --target wasm` need only the archive. `build --quick` needs nothing more either, unless the project has C libraries of its own. A native `vyrn build` without it needs `clang` on `PATH`, plus wabt's `wasm2c` and simde, which `vyrn update --locked` fetches in a clone of this repository.

### Build from source

You need a recent Rust toolchain. Building and testing the compiler needs no LLVM, no clang and no WASI sysroot.

```bash
git clone https://github.com/vyrn-lang/vyrn.git
cd vyrn/compiler
cargo build --release -p vyrn-cli
cargo run --release -p vyrn-cli -- run ../examples/fib.vyrn
```

The binary finds `std/` and `web/` by walking up from its own path, so it works in place inside a clone. [`compiler/README.md`](compiler/README.md) has the build notes for `vyrn-lsp`, `vyrn-genwasm` and `vyrn-play`, and [`docs/compiler.md`](docs/compiler.md) says what each crate owns. The pinned toolchain versions are in [`vyrn.json`](vyrn.json), with every artifact's sha256 in [`vyrn.lock`](vyrn.lock). [`docs/releasing.md`](docs/releasing.md) says how a release is cut.

## Status

**Vyrn is an alpha.** Every release is a pre-release, and the language changes without a deprecation period. Do not build anything on it that you are not willing to fix next month.

The verification is stable. Every example that is meant to run runs as wasm and as a native binary, and both must agree byte for byte, including trap messages and exit codes. The examples that exist to be refused are pinned with the error they must produce. CI runs the tests on Linux (x86-64 and ARM), macOS and Windows, the judgments over every program in the repository, and a check that each program compiles to the same wasm bytes on every platform. [`ci.yml`](.github/workflows/ci.yml) lists every job.

## Learn more

- [`CONTRIBUTING.md`](CONTRIBUTING.md) says how to report a bug, propose a change and send a pull request.
- [`docs/api/`](docs/api/) is the generated reference for the standard library, and CI fails if it drifts from [`std/`](std/).
- [`ROADMAP.md`](ROADMAP.md) lists the open work and what blocks each item.
- [`editor/vscode/`](editor/vscode/) is the VS Code extension. Every release publishes it as a `.vsix`.
- Not in v1: macros, class inheritance, and dependent types in run-time code. Theorems have them, in the logic ([language.md](docs/language.md#proofs)).

## License

Vyrn is licensed under either [MIT](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE), at your option. The licence covers the C runtime shim and the `std/` modules compiled into your programs, so shipping a Vyrn program costs attribution and nothing else.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you shall be dual licensed as above, without any additional terms or conditions.
