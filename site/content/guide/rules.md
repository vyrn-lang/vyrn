---
title: "Rules the compiler proves"
description: "Conditions on parameters and results: what the compiler proves, what it checks at run time, and what it refuses."
group: "Proofs"
order: 1
---

## Clauses {#clauses}

[rules](../../guide/rules.vyrn)

The `where` of a parameter is a condition for the caller. The `where` after a result type is a promise of the function. `value` stands for the parameter or the result.

`get` reads `xs[i]` without a bounds check, because its clause already states that `i` is in range. In `nearest`, the compiler proves the condition for the call to `get` from the `if` and from the promise of `clamp`.

## Proved, checked or refused {#verdicts}

- **Proved.** The condition follows from the code. It costs nothing at run time.
- **Checked.** The compiler has no proof. The condition is tested at run time, and the program stops if it is false.
- **Refused.** A constant breaks the condition, or the condition cannot be tested at run time. In a [proved module](/guide/proved.html), a condition without a proof is refused as well.

A program that compiles can contain checks of the second kind. `vyrn why --cost` lists them:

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
