---
title: "Modules and imports"
description: "Import from another file, export names and fields, and keep state in a module."
group: "Abstractions"
order: 5
---

## Import {#imports}

[imports](../../guide/imports.vyrn)

1. `* as math` All exported names, behind a prefix.
2. `hexEncode as hex` One name under another, for example when two modules export the same one.

The text after `from` has one of four forms:

| Form | Where the module is |
| --- | --- |
| `"./lib/text"` | the file `lib/text.vyrn` beside this one |
| `"std/math"` | the standard library |
| `"github:owner/repo@v1/file"` | a file in a GitHub repository, see [Projects](/tooling/projects.html#deps) |
| `"money"` | the address that `vyrn.json` lists under this name |

Two modules that import each other are a compile error.

## Export {#export}

Functions, types and the fields of a type are private to their file unless `export` stands before them:

```vyrn
export type Temperature = { celsius: Int64 }

export fn freezing() -> Temperature {
    return Temperature { celsius: 0 }
}
```

Another file can call `freezing` and pass the result on. It cannot read the field or build the record itself.

| Form | Visible to |
| --- | --- |
| `export fn f()` | all modules |
| `export celsius: Int64` | all modules, for a field |
| `export to "./editor" fn f()` | one module |
| `export module to "./editor"`, at the top of a file | one module, for the whole file |

## State of a module {#state}

A `let mut` outside a function exists for the whole run of the program:

[counter](../../guide/counter.vyrn)

1. `let mut next` Cannot be exported.
2. `export fn freshId` Other files change the variable through this function.

Module state has a price:

- A function that uses it can return different results for the same arguments.
- Tests of such a function depend on their order.
- A server whose `handle` changes module state is limited to one worker.

## Constants {#constants}

A `let` without `mut` outside a function is a constant if its value is only computed. Functions of the same file can make the value:

[constants](../../guide/constants.vyrn)

1. `let table = squares(100)` Made once, before `main` starts.
2. `table[n]` [Jobs](/guide/threads.html) and [generators](/guide/generators.html) can read it.

- The values are made from the top of the file down. If `squares` needs another `let`, that one has to stand above `table`.
- A `let` that reads the clock or a file is module state, and jobs cannot read it.

## Tests beside the code {#tests}

`test` blocks go in the same file as the code. They are left out of programs that import the file. See [Testing](/tooling/testing.html).
