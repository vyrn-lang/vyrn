---
title: "Rules the compiler proves"
description: "Conditions on parameters and results: what the compiler proves, what it checks at run time, and what it refuses."
group: "Proofs"
order: 1
---

## Clauses {#clauses}

A `where` states what the caller has to provide, or what the function promises:

[rules](../../guide/rules.vyrn)

1. `fn get` A condition for the caller. `value` stands for the parameter.
2. `return xs[i]` Reads without a bounds check, because the condition states that `i` is in range.
3. `fn clamp` The `where` after the result type is a promise. `value` stands for the result.
4. `return get(xs, clamp` Compiles without a check, because of the `if` above and the promise of `clamp`.

[Conditions with where](/guide/where.html) shows the other places for a `where`, such as types and fields.

## Proved, checked or refused {#verdicts}

The compiler gives each condition one of three answers:

[Only the middle case costs time in the running program](../../pictures.von#verdicts)

In a [proved module](/guide/proved.html), a condition without a proof is refused as well.

A program that compiles can contain run-time checks. `vyrn why --cost` lists them:

```console
$ vyrn why --cost site/guide/rules.vyrn
...
fn peek(xs: Array<Int64>, i: Int64) -> Int64
   10           index check: it needs `i >= 0`, and `i` is a parameter, so the function cannot know what its callers pass; add `where value >= 0` to `i`, and each call checks it where the caller cannot show it
...
summary: allocating rows 1 (0 in loops), growing rows 0 (0 in loops), copies 0 (0 in loops), checks kept 1 (0 in loops), checks proved 6 (0 in loops)
...
```

`peek` is exported and has no clause. Its `i` can be any number, and the check stays. The editor shows the same information at the end of the line.

## Promise a change {#old}

A function that changes a parameter can say how. `old(..)` is the value before the call:

[oldvalue](../../guide/oldvalue.vyrn)

1. `xs.length == old(xs.length) + 1` The array is one longer after the call.
2. `xs[n]` Needs no bounds check, because of this promise.

## A promise for each case {#cases}

`==>` reads as "if the left side is true, so is the right side". It can describe what a `Some` contains:

[casepromise](../../guide/casepromise.vyrn)

1. `value == Some(i) ==>` If there is a result, `i` is a valid index of `xs`.
2. `xs[i]` In this branch the compiler knows the range of `i`.

The function must be proved to keep such a promise, because no check at run time tests it.

## Name an index {#index}

The same range appears in many signatures. A generic type gives it a name:

[indextype](../../guide/indextype.vyrn)

1. `type Index<xs: Array<T>>` A number that is a valid index of the array `xs`.
2. `Option<Index<names>>` Each `Some` holds an index of `names`.
3. `i: Index<names>` Accepts only an index of the array before it.

[std/map/known-keys](/docs/std/map/known-keys.html) has the same for the keys of a map.

## A promise that depends on a type {#conditional}

A promise can be limited to types with a certain protocol:

```vyrn
fn add(modify self, k: K) -> Bool where K: LawfulHash => self.has(k)
```

A `Set` declares its `add` like this. For other key types the function still works, but the caller learns nothing from the promise.
