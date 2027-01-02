---
title: "Values and types"
description: "Variables, numbers, text, and types that only accept valid values."
group: "First steps"
order: 3
---

## Variables {#names}

[bindings](../../guide/bindings.vyrn)

1. `let name` Cannot be assigned again. The type comes from the value.
2. `let mut visits` Can be assigned again.

To use another type than the one of the value, write it after the name:

```vyrn
let small: Int8 = 100
```

## Numbers {#numbers}

| Kind | Types |
| --- | --- |
| signed integers | `Int8`, `Int16`, `Int32`, `Int64` |
| unsigned integers | `UInt8`, `UInt16`, `UInt32`, `UInt64` |
| floats | `Float32`, `Float64` |

`42` is an `Int64`. Two types cannot be mixed in one calculation:

[numbers](../../guide/numbers.vyrn)

1. `Float64(apples)` The conversion is the name of the type.

This program prints five results that often cause bugs:

[integers](../../guide/integers.vyrn)

1. `7 / 2` Drops the fraction.
2. `most + 1` Too large for an `Int8`, and wraps around to the other end of the range.
3. `UInt8(300)` Wraps around too. The program continues.
4. `Int64(2.9)` Drops the fraction, without rounding.
5. `0.1 + 0.2` 64-bit float arithmetic, the same as in JavaScript or Python.

Division of an integer by zero stops the program. So does the lowest value of a type divided by -1, because the type does not hold the answer.

## Prices {#decimals}

`Decimal` stores decimal fractions exactly:

[decimals](../../guide/decimals.vyrn)

1. `price + price * rate` Addition, subtraction and multiplication do not round.
2. `divide` A quotient can have endless digits. The call names the number of decimals and the way to round.

| For | Use |
| --- | --- |
| a float with two decimals | `toFixed(x, 2)` from [std/numbers](/docs/std/numbers.html) |
| whole numbers of any size | [std/bigint](/docs/std/bigint.html) |
| `min`, `max`, `pow`, logarithms, trigonometry | [std/math](/docs/std/math.html) |

## True and false {#bool}

A condition has the type `Bool`, and a number is not a condition. Write `if n != 0`.

| Operator | True if |
| --- | --- |
| `a && b` | both are true |
| `a \|\| b` | at least one is true |
| `!a` | `a` is false |

## Text {#text}

A `String` is UTF-8, where a letter such as `ï` takes two bytes:

[text](../../guide/text.vyrn)

Positions in a string are counted in bytes, and a position can fall in the middle of a letter:

[textparts](../../guide/textparts.vyrn)

1. `s.slice(from, to)` The bytes from `from` up to `to`, without the last.
2. `Err(OutOfRange(at))` The string is shorter.
3. `Err(SplitsCharacter(at))` The position is inside a letter.

[std/strings](/docs/std/strings.html) lists the other functions, such as `split` and `trim`.

## Types with a rule {#validated}

An `Age` is an `Int64` of at least 18:

[validated](../../guide/validated.vyrn)

1. `fn admit` Needs no check of its own, because each `Age` has passed the rule.
2. `Age(30)` Checked at compile time.
3. `Age?(typed)` Checked at run time. The result is `None` if the rule fails.

A number in the source that breaks the rule does not compile:

```console
$ vyrn check site/refused/tooyoung.vyrn
site/refused/tooyoung.vyrn:4:13: 5 does not satisfy `Age` (predicate `where value >= 18` is false)
```

[Errors](/guide/errors.html) covers `Option`, and [Rules the compiler proves](/guide/rules.html) covers `where`.
