---
title: "Host and C"
description: "Call JavaScript and C libraries from Vyrn: extern declarations, allowed types, ownership and what stays unchecked."
group: "Programs"
order: 4
---

## The WebAssembly host {#host}

```vyrn
extern fn show(text: String)

export extern fn clicked(x: Int64) {
    show("clicked at \{x}")
}
```

| Declaration | Meaning |
| --- | --- |
| `extern fn` | a function that the host supplies, in the import namespace `vyrn` |
| `export extern fn` | a function that the host can call |

- Allowed types are the integers, `Float64`, `Float32`, `Bool`, `String` and `Array<UInt8>`, a `Uint8Array` in JavaScript.
- In a native program, a call of an `extern fn` stops the program.
- The host can call back during such a call. So a call may change all state that exported functions write, up to their first wait. Copy what you need afterwards.
- An exported function that waits starts a task. The host gets its result when the task ends.

## Functions of the compiler {#intrinsic}

- `intrinsic fn` and `intrinsic type` declare what the compiler supplies, such as `Array.push` and `Int64`.
- Only the standard library can use them.
- Words after `effects` say what a call does, and a `where` on the result is taken as true without a proof.

## C libraries {#c}

`extern "name"` declares a function or a type of a C library:

```vyrn
extern "sqlite3" type sqlite3
extern "sqlite3" fn sqlite3_open(path: String, db: modify Option<sqlite3>) -> Int32
extern "sqlite3" fn sqlite3_close(db: sqlite3) -> Int32
```

```json
{ "main": "main.vyrn", "c": { "sqlite3": { "headers": ["sqlite3.h"], "link": ["sqlite3"] } } }
```

- The key `c` of `vyrn.json` gives its headers, its own C files and what to link. Only the main project's file counts.
- Such a declaration cannot be exported. Its module exports functions that call it.
- `vyrn run`, `test`, `bench` and `build` need clang for it. Targets that are WebAssembly refuse it.

| In Vyrn | In C |
| --- | --- |
| integers, floats, `Bool` | the type with that size |
| `String` | `const char*`, a copy with a NUL at the end |
| `Option<String>` | the same. `None` is `NULL`. |
| `Array<T>` of numbers | `const T*` and the number of elements |
| `modify Array<T>` | `T*` and the number of elements |
| `modify` of a number | `T*` |
| a C type `T` | `T*`, never `NULL` |
| `Option<T>` | `T*`. `None` is `NULL`. |
| `modify T`, `modify Option<T>` | `T**` |
| a result `String` or `Array<UInt8>` | `const char*`, copied up to the NUL |

- A text with a NUL inside stops the program, and so does a result that is not UTF-8.
- A result that can be `NULL` needs an `Option`.
- There are no functions and no structs as arguments. A few lines of C in `sources` can wrap them.
- A value of a C type cannot be created, compared, printed or read.

## What is checked {#trust}

clang compares each declaration with the header. It refuses a wrong number of arguments, another pointer type, an integer that does not fit, and a result that does not exist.

It cannot check these:

- whether `Int64` or `UInt64` is right behind a pointer
- whether C stays inside the memory that it gets, and forgets it after the call
- whether a pointer is still valid

A C call blocks its thread, so other tasks wait. It is refused in `std/parallel` and in a generator.
