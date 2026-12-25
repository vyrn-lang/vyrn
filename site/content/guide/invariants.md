---
title: "Helping the prover"
description: "State what a loop keeps true, prove that it ends, and carry the fact that an array is sorted from the sort to the search."
group: "Proofs"
order: 2
---

## Loop invariants {#invariants}

The compiler finds simple facts about a loop, such as the range of its counter. State the others in a `where` after the loop's condition: what holds at the start of every turn. The compiler proves it twice: where the loop starts, and where a turn ends.

`all(k in a..b, P)` says that `P` holds for every `k` in the range. `any` says that it holds for one.

[invariants](../../guide/invariants.vyrn)

An invariant never runs, so one that the compiler cannot prove is an error. The message names the line where it may fail.

## Loops that end {#measure}

`decreases(m)` names a number that is never negative and falls on every turn. A loop with one ends.

## A proof block {#proof}

`sumOdd` states a product, and products are beyond the default proof. The `proof` block names the case that is left and the tactic for it: `loop.keeps` is the end of a turn, and `ring` does algebra. [docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) lists every tactic.

## Facts about order {#sorted}

`sorted` is a fact about a whole array. `sort` proves it of its result, and `lowerBound` asks for it. A search of an array that nobody sorted is a compile error.

[sortedfacts](../../guide/sortedfacts.vyrn)

[std/order](/docs/std/order.html) has the orders: by a field, in reverse, and one after another.

## Split a long proof {#helpers}

If the compiler cannot show a rule, put the middle step in the result clause of a small function and call it. The caller then has a fact to start from.
