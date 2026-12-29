---
title: "Generators and annotations"
description: "Functions that run at compile time and return Vyrn code, from a table, a file or a type."
group: "Programs"
order: 9
---

## A function that writes code {#genfn}

A `gen fn` runs while the program compiles and returns code:

[gentiny](../../guide/gentiny.vyrn)

1. `export gen fn` Called by the compiler, not by the running program.
2. `arms.push(` Vyrn code in quotes. `\{ }` inserts a value.
3. `return vyrn"""` A module with one function, which has an `if` for each number from 1 to 9.

The compiler parses the quoted code when it checks this file. A syntax error is reported here, at its line in the generator.

## Import what it wrote {#genimport}

A call to a generator can stand after `from`:

[genuse](../../guide/genuse.vyrn)

1. `from squares()` Runs the generator and imports from the module it returns.
2. `squareOf(3)` An ordinary function.

The result is stored, and the generator runs again when its input has changed. To print the generated code, run `vyrn emit-gen file.vyrn`.

## What a hole means {#holes}

| Type of the value | What is inserted |
| --- | --- |
| `String` | a string literal, with quotes and escapes |
| a number or `Bool` | a literal |
| `name(s)` | an identifier. It fails if `s` is not a valid one |
| `Code` | the code itself |

Text from a file can therefore not become code by accident. `join(parts, vyrn", ")` turns an array of `Code` into one, with a separator.

## Annotations {#annotations}

A generator can be applied to a declaration with `@`. It receives the type and generates code next to it. This one writes a function that turns records into lines of CSV:

[csvgen](../../guide/csvgen.vyrn)

1. `t: TypeCode` The type that the annotation stands before.
2. `for field in` Its fields.
3. `let made` The name of the new function, such as `csvOfSale`.

[csvuse](../../guide/csvuse.vyrn)

1. `@csv` Runs the generator for `Sale`.
2. `csvOfSale(` Calls the generated function.

An annotation can also be a record in front of a field, such as `@Opt { short: "n" }`. It is data for a generator. An annotation that no generator reads is a compile error.

## Read a file or a module {#inputs}

A generator has its own limits:

| A generator can | It cannot |
| --- | --- |
| read files under the paths passed to it | write files |
| read the functions and types of a module with `moduleInterface(path)` | use the network or the clock |

The same input therefore produces the same code on every machine.

The pages of this website are read by a generator, and the [reference](/docs.html) is generated from the comments of the standard library.

## Read a type {#reflection}

`schemaOf<T>()` returns the name, the doc comment and the limits of a type. [JSON and validation](/guide/json.html#schema) has an example.
