---
title: "Coming from another language"
description: "What Rust, TypeScript and Go have, how Vyrn writes it, and what Vyrn leaves out on purpose."
group: "First steps"
order: 2
---

## Rules live in types {#rules}

This is the part most likely to be new. In most languages a rule is code that somebody has to call: a constructor, a schema, a validating function. In Vyrn the rule is part of the type, so an `Age` is a number that already passed it.

The compiler proves the rule where it can. `Age(30)` costs nothing at run time, and `Age(5)` does not compile. For input, `Age?(n)` gives an `Option<Age>`.

[Validation](../../compare/types.md)

## Ownership is a word {#intent}

Rust says who owns a value with borrows and lifetimes. Vyrn puts one word on the parameter: `read`, `modify` or `consume`. There is no lifetime to write, and the compiler frees the memory.

[Ownership](../../compare/memory.md)

## Failure is a value {#failure}

An absent value is an `Option` and a failure is a `Result`. `?` hands a failure to the caller. There is no null and no exception.

[Errors](../../compare/failure.md)

## From Rust {#rust}

- `struct` is `type User = { name: String }`. `enum` is a union of record types: `type Shape = Circle | Square`.
- `trait` is `protocol`, and `#[derive(PartialEq, Debug, Hash)]` is nothing: every type whose fields have them has them too.
- `&T` is the default way to pass a value, `&mut T` is `modify`, and passing by value is `consume`.
- `clone()` is `copy()`. A value that owns memory moves, as in Rust.
- `macro_rules!` and derive macros are generators: ordinary functions that run while you compile. See [Generators](/guide/generators.html).
- `Vec<T>` is `Array<T>`, and `HashMap` is `Map`, which keeps the order of insertion.
- There are no lifetimes, no `unsafe` and no `dyn`. A list of different shapes is an array of a union.

Read [Ownership](/guide/ownership.html) first. It is where the two languages differ most.

## From TypeScript {#typescript}

- Types are checked at run time too, where a value enters the program. `fromJson<User>(text)` checks the shape and every rule, so you need no schema library.
- `number` is a type with a width: `Int64`, `Float64`, `UInt8`. Nothing converts by itself.
- Record types compare by shape, as in TypeScript: a value with more fields fits where fewer are wanted.
- A union is told apart by the name of its record, so it needs no `kind` field. Add one when the JSON should have it.
- `undefined` and `null` are `Option<T>`, and `a ?? b` works on it.
- `await` marks a call that waits, but no function is declared `async`. Assigning an object moves it, so write `copy()` to keep both.

Read [Values](/guide/values.html), then [Ownership](/guide/ownership.html).

## From Go {#go}

- An `interface` with a type switch is a union with a `match`, and the compiler checks that every case is there.
- `if err != nil { return err }` is `?`.
- `defer f.Close()` is `impl Owned`: the compiler calls `release` on every way out.
- A goroutine is `fork f(x)`, which gives a handle you can wait for or cancel. For work on several cores, use `std/par`.
- Methods live in an `impl` block, and a value's type says whether it may be empty.

Read [Unions and match](/guide/unions.html), then [Errors](/guide/errors.html).

## What Vyrn does not have {#absent}

- **A garbage collector.** Memory goes back at a point the compiler chose, and the editor shows it.
- **Exceptions.** A `panic` ends the program, and nothing catches it.
- **Inheritance.** Use a union, a protocol, or a record inside a record.
- **Macros.** A generator writes ordinary code, and `vyrn emit-gen` prints it.
- **Null.** There is no value that a type did not promise.
