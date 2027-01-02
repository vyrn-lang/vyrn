---
title: "Rust crates"
description: "Call a Rust crate from Vyrn: name it in vyrn.von, declare its functions, and rustc checks them."
group: "Other systems"
order: 8
---

## Name the crate {#name}

`vyrn.von` gives the library a name and says which crate it is:

```von
import type { Project } from "std/project"
import type { RustLibrary } from "std/foreign/rust"

Project {
    libraries: [
        "regex": RustLibrary { crates: ["regex@1.13"] },
    ],
}
```

The first build downloads the crate with Cargo and writes `regex.cargo.lock`, which pins its version. Commit that file.

## Declare what you use {#declare}

```vyrn
export extern "regex" type Regex

extern "regex" impl Regex {
    fn new(pattern: String) -> Result<Regex, String>
    fn isMatch(self, text: String) -> Bool
    fn replaceAll(self, text: String, with: String) -> String
}
```

Names follow the style of each language: `isMatch` calls Rust's `is_match`.

rustc compiles each declaration against the crate. If one does not fit, the program does not build, and the error names the line of the declaration.

## Call it {#call}

```vyrn
import { print } from "std/io"
import { Regex } from "./regex"

fn main() -> Int64 {
    match Regex.new("[0-9]+") {
        Ok(digits) => print(digits.replaceAll("room 12, floor 3", "#")),
        Err(why) => print(why),
    }
    return 0
}
```

This prints `room #, floor #`.

A `Regex` is a value like any other. When it goes out of scope, Rust frees it. The [ownership rules](/guide/ownership.html) apply to it.

## Types on both sides {#types}

| In the declaration | In Rust |
| --- | --- |
| `String` | `&str` |
| `Array<Float64>` | `&[f64]`, read in place |
| `modify Array<Float64>` | `&mut [f64]`, changed in place |
| `self`, `modify self`, `consume self` | `&self`, `&mut self`, `self` |
| `Option<Int64>` | `Option<i64>` |
| a result `String` | `String`, `&str` and other texts |
| a result `Array<Int64>` | `Vec<i64>`, a slice or an iterator |
| a result `Result<Regex, String>` | `Result<Regex, E>`, with any error that can be printed |

A large text or array stays where Rust put it, so it costs no copy in a program from `vyrn build`. A small one is copied.

## Give Rust a function {#callbacks}

```vyrn
extern "text" fn rewrite(text: String, by: fn(String) -> String) -> String

fn hide(text: String) -> String {
    return rewrite(text, word -> "*".repeat(word.byteLength))
}
```

In Rust, the parameter is a closure:

```rust
pub fn rewrite(text: &str, by: impl Fn(&str) -> String) -> String {
    text.split(' ').map(|word| by(word)).collect::<Vec<_>>().join(" ")
}
```

Rust can call the function until `rewrite` returns. A crate that keeps it, or calls it on another thread, does not compile.

## Let other tasks run {#waits}

A call blocks all tasks until it returns. For a function that takes long, write `effects waits`. The call then runs on another thread, and you `await` it:

```vyrn
extern "images" fn shrink(picture: Array<UInt8>, width: Int64) -> Array<UInt8> effects waits

fn thumbnails(a: Array<UInt8>, b: Array<UInt8>) -> Int64 {
    let small = await both(fork shrink(a, 200), fork shrink(b, 200))
    return small.first.length + small.second.length
}
```

Both pictures shrink at the same time. rustc refuses a type that may not be used from another thread, such as one that holds an `Rc`.

Another thread costs about 25 microseconds, so leave short calls as they are.

## Write some Rust yourself {#sources}

Some functions have no form in Vyrn, such as one that returns an iterator of structs. Write a small Rust function around it, and name the file in `sources`:

```rust
use crate::Span;
use regex::Regex;

pub fn spans(re: &Regex, text: &str) -> Vec<Span> {
    re.find_iter(text)
        .map(|m| Span { start: m.start() as i64, end: m.end() as i64 })
        .collect()
}
```

```vyrn
export extern "regex" type Span = { export start: Int64, export end: Int64 }

extern "regex" fn spans(re: Regex, text: String) -> Array<Span>
```

The record `Span` is declared in Vyrn alone, and the Rust file uses it as `crate::Span`.

## Use a crate in a web page {#page}

Say that a page may have the crate, and install Rust's target for WebAssembly once:

```von
import type { Project } from "std/project"
import type { RustLibrary } from "std/foreign/rust"

Project {
    libraries: [
        "regex": RustLibrary { crates: ["regex@1.13"], page: true },
    ],
}
```

```text
rustup target add wasm32-wasip1
```

`vyrn build --target wasm` and `vyrn dev` then put the crate into the page's own WebAssembly module. The declarations and the calls stay the same, and the page loads no other file.

Both languages share the memory, so an array crosses without a copy. A call costs about 2 nanoseconds, as in Rust itself.

A small crate adds about 45 KB to the page, or 20 KB compressed. `regex` adds 1.1 MB, because it knows all of Unicode.

A page has no files, threads or sockets for the crate: reading a file gives an `Err`, and starting a thread is a panic. A crate that compiles C code needs a C compiler for WebAssembly.

## Good to know {#limits}

- Some crates bring their own allocator, for example mimalloc. Then write `allocator: "crate"` beside `crates` in `vyrn.von`. Every result is copied in such a program.
- If a Rust function panics, the program ends and prints the message.
- A call to Rust blocks all tasks until it returns, unless its declaration says `effects waits`.
- A call that runs on another thread cannot be stopped. A cancelled task ends when the call returns.
- A program with a crate needs Cargo to build, and to run with `vyrn run`. On Windows it needs `clang` too.

See [Projects and dependencies](/tooling/projects.html#c) for the keys of `vyrn.von`. To use Vyrn code in a Rust program, see [Vyrn in a Rust program](/guide/vyrn-in-rust.html).
