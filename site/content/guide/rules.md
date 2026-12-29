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
