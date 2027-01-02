---
title: "Vyrn in a Rust program"
description: "Build a Vyrn module as a Rust crate, call its functions from Rust, and get a failed check as an Err."
group: "Other systems"
order: 9
---

## Write the module {#write}

Rust can call each function that the module exports:

```vyrn
export type Line = { export cents: Int64, export count: Int64 where value > 0 }

/// What an order costs, less `percent`.
export fn total(lines: Array<Line>, percent: Int64 where 0 <= value <= 100) -> Int64 {
    let mut sum = 0
    for line in lines { sum += line.cents * line.count }
    return sum * (100 - percent) / 100
}
```

## Build the crate {#build}

`vyrn.von` names the module as a library for Rust:

```von
import type { Project } from "std/project"
import type { RustCrate } from "std/foreign/rust"

Project {
    artifacts: [
        "pricing": RustCrate { entry: "pricing.vyrn" },
    ],
}
```

```sh
vyrn build pricing.vyrn
```

This writes the crate to the folder `pricing`. It holds machine code for Linux, macOS and Windows, each for x86-64 and ARM, so whoever builds the Rust program needs Cargo but not Vyrn.

## Call it from Rust {#call}

Name the folder in the `Cargo.toml` of the Rust program:

```toml
[dependencies]
pricing = { path = "../pricing" }
```

```rust
use pricing::{Failed, Line, Pricing};

fn main() -> Result<(), Failed> {
    let mut pricing = Pricing::new()?;
    let lines = [Line { cents: 1250, count: 2 }];
    println!("{}", pricing.total(&lines, 15)?);
    Ok(())
}
```

This prints `2125`.

`Line` is a plain Rust struct, and the comment above `total` appears in Rust's documentation.

## When a check fails {#failed}

Vyrn checks its rules at each call. If one does not hold, the call returns an `Err` and the program goes on:

```rust
let why = pricing.total(&lines, 101).unwrap_err();
println!("{why}");
```

```text
validation failed for parameter `percent` of `total`
```

An index out of bounds, a division by zero and a `panic` are an `Err` too.

You can use `pricing` again afterwards, as if the failed call had not been made.

One case is different: the module has a `let mut` at the top, and the function had already started. Its state may be half changed then, so each later call is an `Err` that says so.

`Pricing::new()` makes a fresh value.

## State and threads {#state}

`Pricing::new()` makes a value with its own memory. If the module has a `let mut` at the top, each value has its own copy of it.

One thread at a time can use a value, and Rust checks that. You can move a value to another thread, or make one for each thread. Making one costs about 8 microseconds.

## Types on both sides {#types}

| In Vyrn | In Rust |
| --- | --- |
| `Int64`, `UInt8`, `Float32`, `Bool` | `i64`, `u8`, `f32`, `bool` |
| a parameter `String` | `&str` |
| a parameter `Array<Float64>` | `&[f64]` |
| a result `String`, `Array<Line>` | `String`, `Vec<Line>` |
| `Option<Int64>` | `Option<i64>` |
| a result `Result<Int64, String>` | `Result<i64, String>` inside the other `Result` |
| a record of numbers | a struct with the same fields |

If a function has a type with no form in Rust, such as `Array<String>`, the build names the function and its line.

## What it costs {#speed}

A call with numbers costs about 3 nanoseconds. Texts and arrays are copied on the way in and on the way out: 8 MB take half a millisecond each way. So give Vyrn a whole array instead of calling it once for each element.

## Good to know {#limits}

- The functions can compute, print, read the clock and take random numbers. Files, the network, `await` and `std/parallel` are refused at build time.
- The crate is written again by each `vyrn build`, so don't edit it. The build never writes over a file of your own.
- Recursion without an end stops the whole Rust program, as it does in Rust.
- The crate needs Rust 1.88 or later and a 64-bit processor.

To call Rust from Vyrn instead, see [Rust crates](/guide/rust-crates.html).
