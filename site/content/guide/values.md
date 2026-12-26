---
title: "Values and types"
description: "Names, numbers, text and conversions, and types that carry the rule a value must pass."
group: "First steps"
order: 3
---

## Names {#names}

`let` names a value once. `let mut` names a place you may assign again. Assigning to a plain `let` is an error, so a reader knows at the declaration whether a value can change.

[bindings](../../guide/bindings.vyrn)

A type comes from the value. Write one where you want another: `let small: Int8 = 100`.

## Numbers {#numbers}

A number type states its width: `Int8` to `Int64`, `UInt8` to `UInt64`, `Float32` and `Float64`. A plain `42` is an `Int64`, and a plain `2.5` is a `Float64`.

Two numbers in one sum have the same type. A conversion is a call named after the target, so you can see each place where a value may change.

[numbers](../../guide/numbers.vyrn)

Some results may surprise you:

- Integers wrap at their width. There is no overflow error.
- `/` on integers drops the fraction, and dividing by zero stops the program.
- A conversion to a smaller type cuts the value.
- `0.1 + 0.2` prints `0.30000000000000004`. That is what a `Float64` holds, in the fewest digits that read back the same. To print two decimals, call `toFixed(x, 2)` from [std/num](/docs/std/num.html).

[integers](../../guide/integers.vyrn)

When a value must not wrap or be cut, give it a type with a rule, as below, or see [Rules the compiler proves](/guide/rules.html).

## True and false {#bool}

A `Bool` is `true` or `false`. Combine them with `&&`, `||` and `!`. A number or a text is never a condition: write `n != 0`.

## Text {#text}

A `String` is UTF-8. `byteLength` counts bytes, and `charCount()` counts characters. They agree on plain English text and differ on the rest.

[text](../../guide/text.vyrn)

Every position in a string is a count of bytes. `slice` tells you when a cut would fall inside a character, and `substring` is for positions you got from a search.

[textparts](../../guide/textparts.vyrn)

[std/strings](/docs/std/strings.html) lists the rest.

## Types with a rule {#validated}

`where` gives a type a rule. `value` is the value being checked.

[validated](../../guide/validated.vyrn)

`Age(30)` is checked while the program compiles. `Age(5)` is refused then too:

```
$ vyrn check site/refused/tooyoung.vyrn
site/refused/tooyoung.vyrn:4:13: 5 does not satisfy `Age` (predicate `where value >= 18` is false)
```

A value the program reads is not known yet, so ask with `Age?(n)`, which gives an `Option<Age>`. After that, no function that takes an `Age` checks it again.
