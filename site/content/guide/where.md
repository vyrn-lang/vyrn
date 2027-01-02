---
title: "Conditions with where"
description: "Every place a `where` can stand: types, fields, parameters, results, local values, loops and generic types."
group: "Abstractions"
order: 3
---

## All places {#places}

A `where` adds a condition to a type, a function, a local value or a loop. It stands after the thing it describes, and `value` is the value being checked:

| Where it stands | Example |
| --- | --- |
| [a type](#type) | `type Volume = Int64 where 0 <= value <= 100` |
| [a field](#fields) | `guests: Int64 where value >= 1` |
| [all fields together](#fields) | `} where arrives < leaves` |
| [a parameter or a result](#functions) | `i: Int64 where 0 <= value < xs.length` |
| [a `let`](#let) | `let last: Int64 where value < queue.length = ..` |
| [a loop](#loops) | `while low < high where 0 <= low` |
| [a generic type](#generic) | `type Sized<T, n: Int64> = Array<T> where value.length == n` |

## On a type {#type}

Each value of the type keeps the rule:

[wheretype](../../guide/wheretype.vyrn)

1. `play(80)` The compiler checks the number, so the program runs no check here.
2. `Volume?(typed)` An `Option<Volume>`: `None` if the rule fails. Use it for input.

`Volume(typed)` returns a `Volume` directly and ends the program if the rule fails.

## On fields {#fields}

A field can have a rule of its own. A `where` after the closing brace compares several fields:

[wherefields](../../guide/wherefields.vyrn)

1. `where value >= 1` Only about `guests`.
2. `where arrives < leaves` Names the fields directly, without `value`.

A record with fixed numbers is checked by the compiler:

```console
$ vyrn check site/refused/wherestay.vyrn
site/refused/wherestay.vyrn:4:16: `Stay { .. }` violates `where inOrder: arrives < leaves`
```

## Several rules with names {#names}

`where` can be repeated, and each rule can have a name:

[wherenames](../../guide/wherenames.vyrn)

1. `long:` The name appears in error messages.
2. `=~` Tests the text against a pattern.
3. `checkRules<Password>` Tests every rule, as a list next to a password field needs.

To check a whole form and collect all problems, use [`validate`](/guide/errors.html#validation). Names are also the keys for [translated messages](/web/translations.html).

## With your own function {#calls}

A rule can call a function from the same file that returns a `Bool`:

[wherecalls](../../guide/wherecalls.vyrn)

1. `fn evenDigits` An ordinary function. It must not print, read files or change anything outside.
2. `where evenDigits(value)` Runs each time a `Voucher` is made.

## If a rule fails {#fail}

The result depends on when the value is known and on how it is made:

| The value | What happens |
| --- | --- |
| is written in the program and breaks the rule | the program does not compile |
| is proved by an `if` or another rule | no check runs |
| is known only at run time | a check runs, and the program ends if it fails |
| is made with `Volume?(n)` | the result is `None` |
| is checked with `validate` | the result lists each broken rule |

## On parameters and results {#functions}

A condition on a parameter is the duty of the caller. A condition after the result type is a promise of the function. [Rules the compiler proves](/guide/rules.html) explains both, with promises about a changed parameter and about each case of an `Option`.

## On a let {#let}

A `let` with a condition keeps it until its last use, even if other values change:

[wherelet](../../guide/wherelet.vyrn)

1. `let last: Int64 where` `last` must stay a valid index.
2. `queue.push(16)` A longer array keeps the condition.
3. `queue[last]` Reads without a bounds check.

The compiler refuses a change that could break the condition, such as `queue.pop()`:

```console
$ vyrn check site/refused/brokenpromise.vyrn
site/refused/brokenpromise.vyrn:4:0: `queue` may break the promise of `last` on line 3, which is read later; prove it or end `last` first: it needs `queue.length >= 3`, and the compiler cannot show that here
```

## On a loop {#loops}

The condition of a loop holds at the start of every turn. The compiler has to prove it, and no check runs:

[whereloop](../../guide/whereloop.vyrn)

1. `where 0 <= low && high < text.byteLength` True before the first turn and after each turn.
2. `text[low] != text[high]` Both reads are in range, because `low < high` is true as well.

[Loop invariants](/guide/invariants.html) shows conditions about all elements of an array, with `all` and `any`.

## On a generic type {#generic}

A type can take a value as a parameter and compare with it:

[wheresized](../../guide/wheresized.vyrn)

1. `n: Int64` A parameter in small letters is a value.
2. `Sized<Int64, a.length>` An array as long as `a`.
3. `b[i]` Needs no bounds check.

A `where` can also limit a type parameter, such as the [size of a packet](/guide/generics.html).
