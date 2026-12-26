---
title: "Modules and imports"
description: "Each file is a module. `export` shows a name to other files, and an import takes it by name."
group: "Abstractions"
order: 5
---

## Import {#imports}

[imports](../../guide/imports.vyrn)

There are four kinds of address:

- `"./lib/text"` is a file beside this one, without its `.vyrn`.
- `"std/math"` is the standard library.
- `"github:owner/repo@v1/file"` is a file on the network. See [Projects](/tooling/projects.html#deps).
- `"money"` is a name your `vyrn.json` gives to one of these.

Two modules may both export `parse`. If you need both, import one with `* as` or rename it with `as`. An import that goes in a circle is refused.

## Export {#export}

A name is private to its file unless `export` stands before it. The fields of a type are private as well:

```vyrn
export type Temperature = { celsius: Int64 }

export fn freezing() -> Temperature {
    return Temperature { celsius: 0 }
}
```

Other files can hold a `Temperature`, but only this file can build one or read `celsius`. Write `export celsius: Int64` to open the field.

`export to "./editor" fn f()` shows a name to one module only.

## State of a module {#state}

A `let mut` outside every function lives as long as the program. It belongs to its file and cannot be exported.

[counter](../../guide/counter.vyrn)

Prefer to pass values. State makes a function harder to test, and a server that uses it cannot run several workers. `let` without `mut` has neither problem and is right for constants.

## Tests beside the code {#tests}

A file can hold `test` blocks, and an importer never pays for them. See [Testing](/tooling/testing.html).
