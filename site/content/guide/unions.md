---
title: "Unions and match"
description: "A union is a choice between records. `match` handles each case, and the compiler tells you when you forget one."
group: "First steps"
order: 6
---

## Unions {#unions}

`type Shape = Circle | Rect | Point` says that a `Shape` is one of three records. Each is a type you declared. The record's name says which one a value is, so you add no field for it.

[unions](../../guide/unions.vyrn)

A pattern names the case and then its fields in order. Use `_` for a field you do not need.

## A missing case does not compile {#missing}

Add a case to a union, and the compiler lists every `match` that does not handle it:

```console
$ vyrn check site/refused/missingarm.vyrn
site/refused/missingarm.vyrn:10:12: `match` is missing variant `Voucher`
```

This is why `_` cannot stand for a case of a union. It would hide the next one you add.

## match gives a value {#match}

`match` is an expression, so its result can go straight into a `let`. `if let` handles one case when the others need nothing.

[matching](../../guide/matching.vyrn)

## Patterns {#patterns}

A pattern can hold a literal, another case, or several choices with `|`. A type can also be a list of literals, such as `"GET" | "POST"`, and then `match` needs each of them and no `_`.

[patternforms](../../guide/patternforms.vyrn)

A `match` on a plain number or `String` ends in `_`, because nobody can list every number.

## Leave early with let else {#let-else}

`let Some(x) = value else { .. }` takes the value out and goes on. The `else` runs in every other case, and it must leave: with `return`, `break`, `continue` or a `panic`.

[letelse](../../guide/letelse.vyrn)

## Unions that hold themselves {#recursive}

[tree](../../guide/tree.vyrn)

`match consume t` moves the parts out of `t`, so `insert` builds the new tree from the old one and copies nothing.

`Option` and `Result` are unions too, declared in the standard library in the same way. [Errors](/guide/errors.html) uses them.

## Types you do not know yet {#any}

A union lists its types. When you cannot, because users of your library will add their own, write `any` before a protocol. An `Array<any Widget>` holds values of every type with an `impl Widget`.

[anyprotocol](../../guide/anyprotocol.vyrn)

You can call what the protocol declares, and nothing else:

- `==` is refused, because the two values may have different types. Compare what the protocol answers, or write `impl Eq for any Widget`.
- `match` cannot ask which type is inside.
- `toJson` and `fromJson` refuse it.
- An `Array<Button>` is not an `Array<any Widget>`. Put the values in one at a time.
- A protocol works only when each member takes `self` and names no other `Self` but its result.

When you need one of these and know all the types, use a union. The [reference](https://github.com/vyrn-lang/vyrn/blob/main/docs/language.md#values-of-any-type-behind-a-protocol) lists every limit.
