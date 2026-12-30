---
title: "Conditions and loops"
description: "`if`, `for`, `while` and `while let`, with the ranges and loops that need no bounds check."
group: "First steps"
order: 4
---

## if {#if}

[branches](../../guide/branches.vyrn)

1. `if n < 0` The braces are required, and the condition takes no brackets.
2. `let label` An `if` that produces a value needs an `else`. There is no `? :` operator.

The second half of a condition is not always evaluated:

| Condition | `b` is evaluated |
| --- | --- |
| `a && b` | if `a` is true |
| `a \|\| b` | if `a` is false |

## Loops {#loops}

[loops](../../guide/loops.vyrn)

1. `for name in names` Visits the elements.
2. `for i in 0..names.length` Counts from 0 to the last index. The body is skipped if the range is empty.
3. `break` Leaves the innermost loop. `continue` starts its next turn.
4. `while n >= 10` Repeats as long as the condition is true.
5. `n /= 10` Short for `n = n / 10`. The other arithmetic and bit operators have this form too.

There is no `i++`. Write `i += 1`.

## Why a range is better than a counter {#ranges}

A loop over a range has no bounds checks to pay for:

| Loop | The check of `xs[i]` |
| --- | --- |
| `for i in 0..xs.length` | removed, because `i` is proved to be a valid index |
| `while` with a counter | removed only if the compiler can prove how the counter changes |

Both ends of a range are read once, before the first turn. A loop whose body pushes to `xs` visits the elements that were there at the start.

## while let {#while-let}

`while let` repeats while a pattern matches. This loop takes jobs from the end of `queue` until it is empty:

```vyrn
while let Some(job) = queue.pop() {
    run(job)
}
```

[Unions and match](/guide/unions.html) covers patterns.
