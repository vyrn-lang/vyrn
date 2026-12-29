---
title: "Unions and match"
description: "A type with several cases, `match` to handle them, and a compile error for a case without an arm."
group: "First steps"
order: 6
---

## Unions {#unions}

[unions](../../guide/unions.vyrn)

`Circle`, `Rect` and `Point` are ordinary record types, and `Shape` is a value of any one of them. The case is stored with the value. A field such as `kind` is not needed.

`Circle(r)` in a `match` arm names the case and binds its fields in order. `_` stands for a field you do not use.

## A missing case does not compile {#missing}

When a case is added to a union, each `match` without an arm for it is a compile error:

```console
$ vyrn check site/refused/missingarm.vyrn
site/refused/missingarm.vyrn:10:12: `match` is missing variant `Voucher`
```

An arm `_` for "all other cases" of a union is refused, because it would hide this error.

## match gives a value {#match}

`match` is an expression, and each arm produces a value of the same type. `if let` handles one case and skips the others.

[matching](../../guide/matching.vyrn)

## Patterns {#patterns}

[patternforms](../../guide/patternforms.vyrn)

A pattern can contain a literal (`true`), another pattern (`Some(Found(_))`), or alternatives joined with `|`.

`Method` is a union of strings. A `match` on it needs an arm for each string and no `_`. A `match` on a plain `Int64` or `String` has to end with `_`.

## Leave early with let else {#let-else}

`let Some(x) = value else { .. }` binds `x` for the rest of the function. The `else` block runs when the pattern does not match, and it has to leave the function or the loop with `return`, `break`, `continue` or `panic`.

[letelse](../../guide/letelse.vyrn)

## Unions that hold themselves {#recursive}

This binary tree is a union whose `Node` case holds two more trees:

[tree](../../guide/tree.vyrn)

`match consume t` moves the subtrees out of `t`. `insert` puts them into the new node, and no part of the tree is copied.

`Option` and `Result` are unions declared in the standard library. [Errors](/guide/errors.html) covers them.

## Types you do not know yet {#any}

A union lists its types in one place. A library whose users add their own types can take `any Widget` instead, which is a value of any type with an `impl Widget`:

[anyprotocol](../../guide/anyprotocol.vyrn)

An `any Widget` has the methods of the protocol. It has these limits:

- `==` is refused, because the two values can have different types. Compare what a method returns, or write `impl Eq for any Widget`.
- `match` cannot find out which type is inside.
- `toJson` and `fromJson` refuse it.
- An `Array<Button>` is not an `Array<any Widget>`. The values have to be put into the new array one at a time.
- Each member of the protocol has to take `self`, and it can mention `Self` only as its result.

If all the types are known, a union has none of these limits. The [reference](https://github.com/vyrn-lang/vyrn/blob/main/docs/language.md#values-of-any-type-behind-a-protocol) has the full list.
