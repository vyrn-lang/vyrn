---
title: "Unions and match"
description: "A type with several cases, `match` to handle them, and a compile error for a case without an arm."
group: "First steps"
order: 6
---

## Unions {#unions}

A union is a value of one of several types:

[unions](../../guide/unions.vyrn)

1. `type Circle` An ordinary record type.
2. `type Shape` A value of any one of the three. The case is stored with it, and a field such as `kind` is not needed.
3. `Circle(r)` Names the case and binds its fields in order. `_` stands for a field you do not use.

## A missing case does not compile {#missing}

When a case is added to a union, each `match` without an arm for it is a compile error:

```console
$ vyrn check site/refused/missingarm.vyrn
site/refused/missingarm.vyrn:10:12: `match` is missing variant `Voucher`
```

An arm `_` for "all other cases" of a union is refused, because it would hide this error.

## match gives a value {#match}

`match` is an expression, and its value can be stored:

[matching](../../guide/matching.vyrn)

1. `let line = match` Each arm produces a value of the same type.
2. `if let Some(at)` Handles one case and skips the others.

## Patterns {#patterns}

A pattern can contain values, other patterns and alternatives:

[patternforms](../../guide/patternforms.vyrn)

1. `type Method` A union of strings. A `match` on it needs an arm for each string.
2. `"POST" | "DELETE"` Either of the two.
3. `Some(Found(_))` A pattern inside a pattern.
4. `Some(Moved(_, true))` A literal in place of a name.
5. `_ => "\{n} files"` A `match` on a plain number or string has to end with `_`.

A pattern on an integer can be a range:

[rangepatterns](../../guide/rangepatterns.vyrn)

1. `'0'..='9'` The bytes from `'0'` to `'9'`. `..=` includes the last one.
2. `0..400` `..` leaves the end out, so 400 is not in this range.
3. `500..=65535` The three ranges cover every `UInt16`, so this `match` has no `_`.

## Leave early with let else {#let-else}

`let else` binds a value for the rest of the function, or leaves it:

[letelse](../../guide/letelse.vyrn)

1. `let Some(colon)` `colon` can be used in all lines below.
2. `let Some(port)` The `else` block has to leave the function or the loop, for example with `return` or `continue`.

## Unions that hold themselves {#recursive}

This binary tree is a union whose `Node` case holds two more trees:

[tree](../../guide/tree.vyrn)

1. `type Tree<T>` A leaf, or a node with two trees.
2. `match consume t` Moves the subtrees out of `t`.
3. `Node(l, v, r) => if` Puts them into the new node. No part of the tree is copied.

`Option` and `Result` are unions of the standard library. [Errors](/guide/errors.html) covers them.

## Types you do not know yet {#any}

A union lists its types in one place. A library whose users add their own types can take `any Widget` instead:

[anyprotocol](../../guide/anyprotocol.vyrn)

1. `protocol Widget` The methods that each type has to have.
2. `Array<any Widget>` Holds values of all types with an `impl Widget`.
3. `w.draw()` Calls the method of the value's own type.

If all the types are known, use a union. `any Widget` has limits that a union does not have:

| Use | Result |
| --- | --- |
| `a == b` | refused, because the types can differ; compare what a method returns, or write `impl Eq for any Widget` |
| `match` | cannot find out which type is inside |
| `toJson`, `fromJson` | refused |
| an `Array<Button>` as an `Array<any Widget>` | refused; put the values into a new array one at a time |

Each member of the protocol has to take `self`. The [reference](https://github.com/vyrn-lang/vyrn/blob/main/docs/language.md#values-of-any-type-behind-a-protocol) has the full list.

## The cost of any Widget {#any-storage}

This is the array of the previous example, beside an array of the union `type Item = Button | Bar`:

[A record behind `any` has a heap block of its own](../../pictures.von#any-storage)

Both arrays own their widgets. A value moves in when it is stored, and is freed with the array. Filling an array of 1,000 buttons and bars allocated this many blocks:

| Array | Heap blocks |
| --- | --- |
| `Array<Item>` | 1 |
| `Array<any Widget>` | 1,001 |

A number, a `String` and a record of two `Int64` fields are stored in the element itself, without a block of their own.
