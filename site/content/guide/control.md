---
title: "Conditions and loops"
description: "`if`, `for`, `while` and `while let`, with the ranges and loops that need no bounds check."
group: "First steps"
order: 4
---

## if {#if}

[branches](../../guide/branches.vyrn)

The braces are required and the condition takes no brackets. An `if` that produces a value needs an `else`. There is no `? :` operator.

`a && b` does not evaluate `b` if `a` is false, and `a || b` does not evaluate it if `a` is true.

## Loops {#loops}

[loops](../../guide/loops.vyrn)

`for name in names` visits the elements. `for i in 0..n` counts from 0 to `n - 1`, and its body is skipped when `n` is 0 or less. `break` leaves the innermost loop, and `continue` starts its next turn.

`n /= 10` is short for `n = n / 10`. The same form exists for `+`, `-`, `*`, `%` and the bit operators. There is no `i++`; write `i += 1`.

## Why a range is better than a counter {#ranges}

In `for i in 0..xs.length`, the compiler proves that `i` is a valid index of `xs`, and the bounds check of `xs[i]` is removed. With a `while` loop and a counter of your own, the proof depends on how the counter changes.

Both ends of a range are read once, before the first turn. A loop over `0..xs.length` whose body pushes to `xs` visits the elements that were there at the start.

## while let {#while-let}

`while let` repeats while a pattern matches. This loop takes jobs from the end of `queue` until `pop` returns `None`:

```vyrn
while let Some(job) = queue.pop() {
    run(job)
}
```

[Unions and match](/guide/unions.html) covers patterns.
