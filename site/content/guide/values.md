---
title: "Values and types"
description: "Numbers state their width. Text is UTF-8 bytes. A type can carry the rule that makes a value valid, and the compiler checks the rule where it can."
group: "First steps"
order: 3
---

## Numbers {#numbers}

Every number type states its width: `Int8`, `Int16`, `Int32`, `Int64`, the unsigned pairs, `Float32` and `Float64`. There is no unsized `Int`, because its width would then depend on the machine.

A conversion is written. `Int64(x)` widens, and nothing widens on its own.

[numbers](../../guide/numbers.vyrn)

## Text {#text}

A `String` is UTF-8 bytes. `byteLength` is a field and counts bytes; `charCount()` walks the string and counts characters. The two agree on ASCII and disagree everywhere else, and the names say which one you asked for.

[std/strings](/docs/std/strings.html) has the rest: split, join, trim, case, search, pad.

[text](../../guide/text.vyrn)

## Refinement types {#validated}

A `where` clause is part of the type. `Age(30)` is proven while the file compiles, so no check is emitted. `Age(5)` is refused by the compiler, in the same way a type error is refused.

Input from outside the program is not a constant, so it gets the total form. `Age?(n)` answers `Option<Age>`: `Some` when the rule holds, `None` when it does not. Nothing traps, and you cannot forget a check you never wrote.

The rule is readable by the compiler as well as by you. [Chapter 10](/guide/generators.html#reflection) turns the same declaration into a JSON Schema document.

[validated](../../guide/validated.vyrn)
