---
title: "Values and types"
description: "Variables, numbers, text, and types that only accept valid values."
group: "First steps"
order: 3
---

## Variables {#names}

[bindings](../../guide/bindings.vyrn)

`let` cannot be assigned again, and `let mut` can. The compiler works out the type from the value. Write it if you want a different one: `let small: Int8 = 100`.

## Numbers {#numbers}

`42` is an `Int64` and `2.5` is a `Float64`. Vyrn never converts one to the other for you:

[numbers](../../guide/numbers.vyrn)

To convert, call the type you want: `Float64(apples)`. The other types are `Int8`, `Int16`, `Int32`, the unsigned `UInt8` to `UInt64`, and `Float32`.

These results surprise people:

[integers](../../guide/integers.vyrn)

Dividing integers drops the fraction. A number that is too large for its type wraps around, with no error. `0.1 + 0.2` is the same in every language that uses 64-bit floats. Print it with `toFixed(x, 2)` from [std/num](/docs/std/num.html).

Dividing by zero stops the program.

## True and false {#bool}

A condition must be a `Bool`. `if n` does not compile for a number `n`, so write `if n != 0`. Combine conditions with `&&`, `||` and `!`.

## Text {#text}

A `String` is UTF-8, where a letter such as `ï` takes two bytes:

[text](../../guide/text.vyrn)

Positions in a string count bytes. A cut can therefore land inside a letter, and `slice` tells you:

[textparts](../../guide/textparts.vyrn)

[std/strings](/docs/std/strings.html) lists `split`, `trim`, `replace` and the rest.

## Types with a rule {#validated}

An `Age` is an `Int64` of at least 18:

[validated](../../guide/validated.vyrn)

`admit` does not check its argument, because no `Age` below 18 can exist. If the number is in the source, the compiler checks it:

```console
$ vyrn check site/refused/tooyoung.vyrn
site/refused/tooyoung.vyrn:4:13: 5 does not satisfy `Age` (predicate `where value >= 18` is false)
```

If it comes from outside, `Age?(n)` checks it while the program runs and gives an `Option<Age>`. [Errors](/guide/errors.html) explains `Option`, and [Rules the compiler proves](/guide/rules.html) shows what else `where` can do.
