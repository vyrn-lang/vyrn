---
title: "Host and libraries"
description: "Call JavaScript, C libraries and Rust crates from Vyrn: extern declarations, allowed types and what stays unchecked."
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

## Libraries {#c}

`extern "name"` declares a function or a type of a library in another language:

```vyrn
extern "sqlite3" type sqlite3
extern "sqlite3" fn sqlite3_open(path: String, db: modify Option<sqlite3>) -> Int32
extern "sqlite3" fn sqlite3_close(db: sqlite3) -> Int32
```

```von
import type { Project } from "std/project"
import type { CLibrary } from "std/foreign/c"

Project {
    main: "main.vyrn",
    libraries: ["sqlite3": CLibrary { headers: ["sqlite3.h"], link: ["sqlite3"] }],
}
```

- The key `libraries` of `vyrn.von` describes each library. Only the main project's file counts.
- The type of the record says who builds the library: `CLibrary`, `RustLibrary` of `std/foreign/rust` or a type of your own.
- A function or a type such as `sqlite3` cannot be exported. Its module exports functions that call it.
- A web page can call the libraries that have `page: true`. Of those, a Rust crate becomes part of the page's module, and JavaScript gives the functions of a C library. A `wasi` artifact can call none.

## Types {#types}

| In Vyrn | In C | In Rust |
| --- | --- | --- |
| integers, floats, `Bool` | the type with that size | the same |
| `String` | `const char*`, a copy with a NUL at the end | `&str` |
| `Array<T>` | `const T*` and the number of elements | `&[T]` |
| `modify Array<T>` | `T*` and the number of elements | `&mut [T]` |
| `modify` of a number or a record | `T*` | `&mut T` |
| a type `T` of the library | `T*`, never `NULL` | `&T` |
| `Option<T>` | `T*`. `None` is `NULL`. | `Option<&T>` |
| a record of the library | the struct, by value | the struct, by value |
| `fn(A) -> B` | `B (*)(A)` | a closure |

- The elements of an array are numbers or records of the library. Both languages read them in place.
- A value of a type such as `sqlite3` cannot be created, compared, printed or read.
- A text with a NUL inside stops a program that gives it to C.
- From C, a `String` or `Array<UInt8>` is copied up to the NUL. A result that can be `NULL` needs an `Option`.
- From Rust, a result can also be an `Array`, an `Option` or a `Result`.

## Records {#records}

```vyrn
extern "shapes" type color = { r: UInt8, g: UInt8, b: UInt8, a: UInt8 }
extern "shapes" fn inverted(c: color) -> color
```

- The fields have the order of the struct. They are integers, floats, `Bool`, fixed arrays of these and other such records.
- It fits no other record, even one with the same fields.
- `export extern "shapes" type` gives it to other modules.

## Types that the library releases {#impl}

`extern "name" impl T` declares functions of a type, without bodies. It also says that the library releases the values of `T`, so a module may export the type:

```vyrn
export extern "regex" type Regex

extern "regex" impl Regex {
    fn new(pattern: String) -> Result<Regex, String>
    fn isMatch(self, text: String) -> Bool
}
```

C has no such form. There, a type with an [`impl Owned`](/language/builtin-protocols.html) wraps the pointer.

## Functions as arguments {#callbacks}

- The library can call the function until its own call returns. Later, or from another thread, such a call stops the program.
- The function takes numbers, texts, arrays, records and types of the library. It returns a number, a `Bool`, a `String` or nothing. For C, it takes no array and returns no `String`.
- It cannot wait.

## Calls on another thread {#waits}

A call blocks its thread, so other tasks wait. With `effects waits`, each call runs on another thread and takes `await`:

```vyrn
extern "shapes" fn area(widths: Array<Float64>) -> Float64 effects waits

fn measured(widths: Array<Float64>) -> Float64 {
    return await area(widths)
}
```

- It is the only `effects` clause that such a declaration can have.
- The function takes no function as an argument.
- Calls of one library can then run at the same time.
- A task that is cancelled during such a call ends when the call ends.

## What is checked {#trust}

clang or rustc compares each declaration with the library. It refuses a wrong number of arguments, another type, and a result that does not exist.

clang cannot check these:

- whether `Int64` or `UInt64` is right behind a pointer
- whether C stays inside the memory that it gets, and forgets it after the call
- whether a pointer is still valid
- whether two calls can run at the same time

For Rust, rustc checks all four. Only the crate's own `unsafe` code stays trusted.

A call of a library is refused in `std/parallel` and in a generator.

## Vyrn as a library {#exports}

An artifact of `vyrn.von` with the target `library` is a package of another language.

The artifact's field `by` names the module that writes the package, such as `std/foreign/rust`.

- The package has each function that the entry exports, without its `export to` ones.
- A parameter is a number, a `Bool`, a `String`, an `Option` of these, a record of numbers, or an array of numbers or of such a record.
- A result can also be an `Option` or a `Result` of these.
- Every rule of a parameter is checked at the call. A failed check ends the call, not the program, and the caller gets its message.
- A failure inside a function loses the module state that may change. Each later call on that value fails, and the caller makes a new one.
- The entry reaches no files, network or environment, and no exported function waits.
