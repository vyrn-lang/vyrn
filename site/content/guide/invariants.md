---
title: "Helping the prover"
description: "Loop invariants, loops that end, tactics for a condition the compiler cannot prove by itself, and sorted arrays."
group: "Proofs"
order: 2
---

## Loop invariants {#invariants}

An invariant is a condition that holds at the start of each turn of a loop. The compiler finds simple ones, such as the range of a counter. Others are written in a `where` after the condition of the loop:

[invariants](../../guide/invariants.vyrn)

1. `where all(k in 0..xs.length` The promise: the result is at least as large as every element, and is one of them.
2. `where 1 <= i` The invariant says the same about the elements read so far. At the end of the loop, these are all elements.
3. `decreases k` Proves that the loop ends. The number is at least 0 and gets smaller in each turn.
4. `-> Int64 where value == n * n` A product of variables needs help to be proved.
5. `case loop.keeps` Names the step from one turn to the next, and a tactic for it.

The compiler proves an invariant twice: for the first turn, and for the step from one turn to the next. A failed proof is a compile error with the line. Invariants are not tested at run time.

[docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) lists the tactics.

## Facts about order {#sorted}

A binary search requires a sorted array, and `sort` promises one:

[sortedfacts](../../guide/sortedfacts.vyrn)

1. `where sorted<Asc<Int64>>(value)` Passes the condition on to the caller. Calling `below` with an array that is not known to be sorted is a compile error.
2. `lowerBound<` The binary search.
3. `let times = sort` Sorted from here on.

[std/sorting](/docs/std/sorting.html) has orders by a field, in reverse, and by several fields.

## Split a long proof {#helpers}

If a condition is not proved, move the middle step into a small function and state it in the `where` of its result. The caller can then use it as a fact.
