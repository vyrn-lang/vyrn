---
title: "Coming from another language"
description: "What Rust, TypeScript and Go call the things you know in Vyrn, and what Vyrn does not have."
group: "First steps"
order: 2
---

## Rules live in types {#rules}

In most languages, a check such as "at least 18" is code that has to be called. In Vyrn it can be part of the type, and a function that takes such a value contains no check of its own.

| Expression | Result |
| --- | --- |
| `Age(30)` | an `Age`, checked at compile time |
| `Age(5)` | a compile error |
| `Age?(n)` | an `Option<Age>`, checked at run time |

[Validation](../../compare/types.md)

## Ownership is a word {#intent}

Rust expresses ownership with references and lifetimes. In Vyrn, a parameter is read-only unless `modify` or `consume` stands before its type. There is no lifetime syntax.

[Ownership](../../compare/memory.md)

## Failure is a value {#failure}

Failures and missing values are ordinary results of a function:

- `Result` is the result of a function that can fail.
- `Option` is the result of one that may have nothing to return.
- `?` returns a failure to the caller.

[Errors](../../compare/failure.md)

## From Rust {#rust}

| Rust | Vyrn |
| --- | --- |
| `struct User { name: String }` | `type User = { name: String }` |
| `enum Shape { .. }` | `type Shape = Circle \| Square`, a union of record types |
| `trait` | `protocol` |
| `#[derive(PartialEq, Debug, Hash)]` | nothing: a type has these when its fields do |
| `&T`, `&mut T`, `T` as a parameter | no word, `modify`, `consume` |
| `x.clone()` | `x.copy()` |
| `Vec<T>`, `HashMap<K, V>` | `Array<T>`, `Map<K, V>`, which keeps insertion order |
| `dyn Trait` | `any Protocol` |
| macros | [generators](/guide/generators.html), functions that run at compile time |

There are no lifetimes and no `unsafe`. The largest difference is how values are passed, and [Ownership](/guide/ownership.html) is the page to read first.

## From TypeScript {#typescript}

| TypeScript | Vyrn |
| --- | --- |
| `number` | `Int64`, `Float64`, `UInt8` and others, with no implicit conversion |
| `null`, `undefined` | `Option<T>`, with `a ?? b` |
| `{ kind: "circle" } \| { kind: "square" }` | `Circle \| Square`, with a `kind` field if the JSON needs one |
| a schema library such as Zod | `fromJson<User>(text)`, which checks the rules of the type |
| `async function` | an ordinary function, called with `await` |

Record types are compared by shape, and a value with extra fields is accepted, as in TypeScript.

The habit to change is assignment. `let b = a` does not make a second name for the same array. It moves the array, and `a` cannot be used afterwards.

A record moves too if it contains a string or an array. Otherwise it is copied.

To have both, write `let b = a.copy()`.

Read [Values](/guide/values.html), then [Ownership](/guide/ownership.html) and [Copies, moves and storage](/guide/copies.html).

## From Go {#go}

| Go | Vyrn |
| --- | --- |
| an interface with a type switch | a union with `match`, where a missing case is a compile error |
| `if err != nil { return err }` | `?` |
| `defer f.Close()` | `impl Owned`, whose `release` is called at the end of the block |
| `go f(x)` | `fork f(x)`, which returns a task you can join or cancel |
| goroutines on several cores | [std/parallel](/guide/threads.html) |
| `nil` | `Option<T>` |

Read [Unions and match](/guide/unions.html), then [Errors](/guide/errors.html).

## What Vyrn does not have {#absent}

- **Garbage collection.** Memory is freed at the end of the owner's block. The editor shows the place.
- **Exceptions.** A `panic` ends the program and cannot be caught.
- **Inheritance.** Use a union, a protocol, or a record inside a record.
- **Macros.** [Generators](/guide/generators.html) return ordinary code, and `vyrn emit-gen` prints it.
- **Null.** A value that can be absent has the type `Option<T>`.
