---
title: "Helping the prover"
description: "State what a loop keeps true, prove that it ends, and carry the fact that an array is sorted from the sort to the search."
group: "Proofs"
order: 2
---

## Loop invariants {#invariants}

The compiler finds simple facts about a loop, such as the range of its counter. State the others in a `where` after the loop's condition: what holds at the start of every turn. The compiler proves it for the start of the loop and for the end of each turn.

`all(k in a..b, P)` says that `P` holds for every `k` in the range. `any` says that it holds for one.

[invariants](../../guide/invariants.vyrn)

If the compiler cannot prove an invariant, that is an error, and the message names the line. Invariants are not checked at run time.

## Loops that end {#measure}

`decreases(m)` names a number that is never negative and gets smaller on every turn. This proves that the loop ends.

## A proof block {#proof}

`sumOdd` states a product, and products are beyond the default proof. The `proof` block names the case that is left and the tactic for it: `loop.keeps` is the end of a turn, and `ring` does algebra. [docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) lists every tactic.

## Facts about order {#sorted}

`sorted` is a fact about a whole array. `sort` proves it of its result, and `lowerBound` asks for it. Searching an array that is not known to be sorted is a compile error.

[sortedfacts](../../guide/sortedfacts.vyrn)

[std/order](/docs/std/order.html) has the orders: by a field, in reverse, and one after another.

## Split a long proof {#helpers}

If the compiler cannot show a rule, put the middle step in the result clause of a small function and call it. The caller then has a fact to start from.
