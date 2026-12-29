---
title: "Modules and imports"
description: "Import from another file, export names and fields, and keep state in a module."
group: "Abstractions"
order: 5
---

## Import {#imports}

[imports](../../guide/imports.vyrn)

`* as math` puts all exported names behind a prefix. `hexEncode as hex` imports one name under another, for example when two modules export the same one.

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

Another file can call `freezing` and pass the `Temperature` on. It cannot build one or read `celsius`, because the field is not exported. `export celsius: Int64` opens the field.

`export to "./editor" fn f()` exports a name to one module.

## State of a module {#state}

A `let mut` outside a function exists for the whole run of the program. It cannot be exported. Other files read and change it through functions such as `freshId`:

[counter](../../guide/counter.vyrn)

A function that uses module state can return different results for the same arguments, and tests of it depend on their order. A server with module state is limited to one worker. For a constant, use `let` without `mut`.

## Tests beside the code {#tests}

`test` blocks go in the same file as the code. They are left out of programs that import the file. See [Testing](/tooling/testing.html).
