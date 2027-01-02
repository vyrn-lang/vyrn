# std/foreign/rust

Builds the Rust crates that `vyrn.json` names, and calls their functions.

It writes one Rust function per call and a package that holds them, and Cargo fetches the crate
and builds both. So rustc holds each declaration to the crate, at the declaration's line.

A name follows the style of each language: `isMatch` calls `is_match`, and the field `maxSpeed`
of a record is `max_speed`. A type keeps its name.

## library

```vyrn
fn library(lib: ForeignLibrary) -> Translation
```

Writes the Rust that calls `lib` and builds it with its crates.

The keys it reads, each a string or an array of strings:

- `crate`: the crates, each as `regex@1.13` or, for a folder, as `mine@./rust`
- `sources`: Rust files of the project, whose public items the program can call too
- `use`: more paths to use, such as `regex::bytes::Regex`; the public items at the top of each
  crate are there without one
- `features`: features of the first crate, or of another one as in `tokio/net`
- `link`: the system's libraries, as `-l` takes them
