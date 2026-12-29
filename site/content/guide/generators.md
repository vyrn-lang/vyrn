---
title: "Generators and annotations"
description: "Functions that run at compile time and return Vyrn code, from a table, a file or a type."
group: "Programs"
order: 9
---

## A function that writes code {#genfn}

[gentiny](../../guide/gentiny.vyrn)

A `gen fn` runs while the program compiles. This one returns a module with a single function, `squareOf`, which has one `if` for each number from 1 to 9.

The text in `vyrn"..."` is Vyrn code, and `\{ }` inserts a value. The compiler parses this text when it checks `gentiny.vyrn`. A syntax error is reported there, at its line in the generator.

## Import what it wrote {#genimport}

A call to a generator can stand after `from`:

[genuse](../../guide/genuse.vyrn)

`squareOf` is then an ordinary function. `vyrn emit-gen file.vyrn` prints the generated code. The result is stored, and the generator runs again when its input has changed.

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

[csvuse](../../guide/csvuse.vyrn)

`@csv` generates `csvOfSale` from the name and the fields of `Sale`. `@cli` in [Command line programs](/guide/cli.html) works the same way.

An annotation can also be a record, such as `@Opt { short: "n" }` in front of a field. It is data for a generator, and an annotation that no generator reads is a compile error.

## Read a file or a module {#inputs}

A generator can read files under the paths passed to it, and `moduleInterface(path)` returns the functions and types of a module. It has no access to the network or the clock and cannot write files. The same input produces the same code on every machine.

The pages of this website are read by a generator, and the [reference](/docs.html) is generated from the comments of the standard library.

## Read a type {#reflection}

`schemaOf<T>()` returns the name, the doc comment and the limits of a type. [JSON and validation](/guide/json.html#schema) has an example.
