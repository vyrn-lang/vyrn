---
title: "Generators and annotations"
description: "Write a function that writes code. It runs while the program compiles, and its result is an ordinary module."
group: "Programs"
order: 8
---

## A function that writes code {#genfn}

A `gen fn` runs while the program compiles and returns `Code`. Use one for code that follows from something else: a table, a file, a type.

[gentiny](../../guide/gentiny.vyrn)

`vyrn"..."` is code in quotes, and `\{ }` puts a value into it. The compiler parses the quotes when it checks the generator, so a typo is found here and not in the program that uses it.

## Import what it wrote {#genimport}

An import can take its names from a call:

[genuse](../../guide/genuse.vyrn)

`vyrn emit-gen file.vyrn` prints everything the generators wrote. The compiler keeps the result and runs a generator again only when its input changed.

## What a hole means {#holes}

- A `String` in a hole is always a string literal, so no text can turn into code.
- A number or a `Bool` is a literal.
- `name(s)` makes a name, after it checks that `s` is one.
- A `Code` value goes in as it is. Join a list with `join(parts, vyrn", ")`.

## Annotations {#annotations}

A generator can also stand on a type, with an `@`. It receives the declaration and writes code beside it. `@cli` works this way.

[csvgen](../../guide/csvgen.vyrn)

[csvuse](../../guide/csvuse.vyrn)

An annotation can also be plain data, such as `@Opt { short: "n" }`: a record in front of a field, a function or a parameter. It does nothing by itself. A generator reads it, and the compiler refuses one that nothing reads.

## Read a file or a module {#inputs}

A generator may read files under the paths its caller gave it. `moduleInterface(path)` lists the functions and types of a module. It cannot write a file, use the network or ask for the time, so the same input gives the same code on every machine.

This website is built like that: one generator reads the pages, and another the standard library's comments.

## Read a type {#reflection}

`schemaOf<T>()` gives the name, the doc comment and the limits of a type with a rule, and `jsonSchema<T>()` the JSON Schema. Both are worked out while compiling. [JSON and validation](/guide/json.html#schema) shows them.
