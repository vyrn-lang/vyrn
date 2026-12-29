---
title: "Helping the prover"
description: "Loop invariants, loops that end, tactics for a condition the compiler cannot prove by itself, and sorted arrays."
group: "Proofs"
order: 2
---

## Loop invariants {#invariants}

An invariant is a condition that holds at the start of each turn of a loop. The compiler finds simple ones, such as the range of a counter. Others are written in a `where` after the condition of the loop:

[invariants](../../guide/invariants.vyrn)

In `maxOf`, `all(k in 0..i, xs[k] <= m)` states that `m` is at least as large as all elements read so far, and `any(..)` states that it is one of them. When the loop ends, `i` is `xs.length`, and the two conditions are what the function promises.

The compiler proves an invariant for the first turn and for the step from one turn to the next. A failed proof is a compile error with the line. Invariants are not tested at run time.

## Loops that end {#measure}

`decreases(k)` in `halvings` proves that the loop ends. The number has to be at least 0 and has to get smaller in each turn.

## A proof block {#proof}

`sumOdd` promises `n * n`, and a product of variables is beyond what is proved without help. The `proof` block after the function names the open case and a tactic for it. `loop.keeps` is the step from one turn to the next, and `ring` proves equations of sums and products.

[docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) lists the tactics.

## Facts about order {#sorted}

`lowerBound` is a binary search and requires a sorted array. `sort` promises one:

[sortedfacts](../../guide/sortedfacts.vyrn)

`below` passes the condition on to its caller with `sorted<Asc<Int64>>(value)`. Calling it with an array that is not known to be sorted is a compile error. [std/order](/docs/std/order.html) has orders by a field, in reverse, and by several fields.

## Split a long proof {#helpers}

If a condition is not proved, move the middle step into a small function and state it in the `where` of its result. The caller can then use it as a fact.
