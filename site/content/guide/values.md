---
title: "Values and types"
description: "Variables, numbers, text, and types that only accept valid values."
group: "First steps"
order: 3
---

## Variables {#names}

[bindings](../../guide/bindings.vyrn)

A variable declared with `let mut` can be assigned again, and one declared with `let` cannot. The type comes from the value. To use a different one, write it after the name, as in `let small: Int8 = 100`.

## Numbers {#numbers}

`42` is an `Int64` and `2.5` is a `Float64`. The two cannot be mixed in one calculation, and the conversion is written with the name of the type:

[numbers](../../guide/numbers.vyrn)

The smaller signed integers are `Int8`, `Int16` and `Int32`, the unsigned ones are `UInt8` to `UInt64`, and `Float32` is the smaller float.

This program prints five results that often cause bugs:

[integers](../../guide/integers.vyrn)

Integer division and `Int64(2.9)` both drop the fraction. A result that is too large for its type wraps around to the other end of the range, which is how 127 + 1 becomes -128, and the program continues. Division of an integer by zero stops the program.

The last line is ordinary 64-bit float arithmetic, the same as in JavaScript or Python. `toFixed(x, 2)` from [std/num](/docs/std/num.html) formats a float with two decimals.

For prices, use `Decimal`, which stores decimal fractions exactly:

[decimals](../../guide/decimals.vyrn)

`+`, `-` and `*` do not round. A quotient can have endless digits, so `divide` takes the number of decimals and the way to round. [std/bigint](/docs/std/bigint.html) has whole numbers of any size, and [std/math](/docs/std/math.html) has `min`, `max`, `pow`, logarithms and trigonometry.

## True and false {#bool}

The condition of an `if` has the type `Bool`. For a number `n`, write `if n != 0`, because `if n` is a compile error. `&&`, `||` and `!` combine conditions.

## Text {#text}

A `String` is UTF-8, where a letter such as `ï` takes two bytes:

[text](../../guide/text.vyrn)

Positions in a string are counted in bytes, and a position can fall in the middle of a letter. `slice` returns an error in that case:

[textparts](../../guide/textparts.vyrn)

`split`, `trim`, `replace` and the other string functions are listed in [std/strings](/docs/std/strings.html).

## Types with a rule {#validated}

An `Age` is an `Int64` of at least 18:

[validated](../../guide/validated.vyrn)

`admit` needs no check of its own. An `Age` is only created by `Age(..)` or `Age?(..)`, and both apply the rule. For a number written in the source, the rule is checked at compile time:

```console
$ vyrn check site/refused/tooyoung.vyrn
site/refused/tooyoung.vyrn:4:13: 5 does not satisfy `Age` (predicate `where value >= 18` is false)
```

`Age?(n)` is for numbers that arrive while the program runs, such as input from a form. It returns `Some(age)` if `n` is at least 18, otherwise `None`. [Errors](/guide/errors.html) covers `Option`, and [Rules the compiler proves](/guide/rules.html) covers `where` in more detail.
