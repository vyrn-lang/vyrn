---
title: "Annotations"
description: "Annotations in Vyrn: data on a declaration that a generator reads, generators as annotations, and marks on tests."
group: "Programs"
order: 2
---

## Data on a declaration {#data}

An annotation is a record before a declaration. A [generator](/language/generators.html) reads it:

```vyrn
// routes.vyrn
export type Route = { export path: String, export method: String }

export type Query = { export name: String }

export gen fn routes(path: String) -> Code {
    let m = moduleInterface(path)
    return vyrn"export fn count() -> Int64 { return \{m.functions.length} }"
}
```

```vyrn
import { Query, Route } from "./routes"

@Route { path: "/users", method: "GET" }
export fn findUsers(@Query { name: "q" } text: String) -> Array<String> {
    return []
}
```

- It stands before a `type`, a field of its record, a function or a parameter, after the doc comment and before `export`. Other places are refused.
- Its name is an imported record. `@Name` alone is `@Name {}`.
- Its values are constants: literals, and options, unions, arrays, maps and records of them. They have to keep the rules of their types.
- It changes nothing by itself.
- The module that declares the record needs something that reads it: a `gen fn` that looks at other modules, or a generator annotation on the same type. Otherwise the annotation is refused.
- A generator finds it in `TypeInfo.annotations` and `FnInfo.annotations`, with the name, the place and the value as JSON.
- `fromJson<Route>(a.value)` gives the record back.

## A generator as an annotation {#generator}

A generator whose first parameters are a `TypeCode` and a `ModuleInterface` can stand before a type. It runs once, when the module is loaded:

```vyrn
// describe.vyrn
export gen fn describe(t: TypeCode, all: ModuleInterface, short: String) -> Code {
    return vyrn"fn nameOfType() -> String { return \{t.info.name + " as " + short} }"
}
```

```vyrn
import { describe } from "./describe"
import { print } from "std/io"

@describe("pt")
type Point = { x: Int64, y: Int64 }

fn main() -> Int64 {
    print(nameOfType())
    return 0
}
```

- The first parameter is the type with its annotations. The second has every type that it mentions. Further ones are constants in the parentheses.
- What it writes becomes part of this module and can use its names and imports.
- The new names are exported if the type is.
- It cannot write `export`, annotations, or a name that exists already.

The guide has a [complete program](/guide/generators.html#annotations).

## Marks on a test {#marks}

Before a `test` block, an annotation can skip, repeat or prepare it. The [Test blocks](/language/tests.html#marks) page lists these marks. Their values can be computed.

## Coming from Rust {#rust}

| Rust | Vyrn |
| --- | --- |
| `#[derive(PartialEq, Hash)]` | [nothing](/language/protocols.html#implied) |
| `#[derive(Serialize, Deserialize)]` | nothing: `toJson` and `fromJson` read the type |
| `#[derive(Parser)]` and other macros | a generator annotation, such as `@cli` |
| `#[get("/users")]` | a data annotation, such as `@Route { .. }` |
| `#[test]`, `#[bench]` | `test "name" { .. }`, `bench "name" { .. }` |
| `#[must_use]` | `impl MustUse for T {}` |
| `#[no_mangle] pub extern "C" fn` | `export extern fn` |
| `#[inline]`, `#[allow(..)]`, `#[cfg(..)]`, `#[deprecated]` | none |
