---
title: "Conditions and loops"
description: "`if` as a statement and as a value, and loops over elements, over a range of numbers, or while a condition holds."
group: "First steps"
order: 4
---

## if {#if}

The condition needs no brackets, and the braces are required. In the place of a value, `if` is an expression, and then it needs an `else`.

[branches](../../guide/branches.vyrn)

There is no `? :` operator, because `if` does its work. `&&` and `||` stop as soon as the answer is known.

## Loops {#loops}

- `for x in xs` visits each element.
- `for i in 0..n` counts from 0 to the value before `n`.
- `while condition` runs as long as the condition holds.

`break` leaves the innermost loop, and `continue` goes to its next turn.

[loops](../../guide/loops.vyrn)

There is no `i++` and no `+=`. Write `i = i + 1`, or use a range.

## Why a range is better than a counter {#ranges}

In `for i in 0..xs.length`, the compiler knows that `i` is inside the array, so `xs[i]` needs no check at run time. The two ends are read once, before the first turn. A loop whose body adds to `xs` therefore still ends.

A range with an end at or below its start runs no turn at all.

## while let {#while-let}

`while let` runs as long as a pattern matches. It fits anything that gives values until it has none:

```vyrn
while let Some(job) = queue.pop() {
    run(job)
}
```

[Unions and match](/guide/unions.html) explains the pattern.
