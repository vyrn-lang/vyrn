---
title: "A first theorem"
description: "State a claim about all values, prove it with tactics, and read the goals that are left."
group: "Proofs"
order: 3
---

## State and prove {#state}

This theorem says that the sum of the first `n` odd numbers is `n` squared:

[firsttheorem](../../guide/firsttheorem.vyrn)

1. `theorem oddSumSquare` The `where` is the claim, for every `n`. The braces contain the proof, a list of tactics.
2. `induction n` Splits the proof into two parts.
3. `Zero => simp` The claim for zero.
4. `Succ(k), ih` The claim for the number after `k`. `ih` is the claim for `k`, which may be used here.

[Two parts prove the claim for all numbers](../../pictures.von#induction)

## Read the goals {#goals}

A goal is a claim that is still to be proved. `vyrn why --goals` prints the goal before each tactic, with the known facts to the left of `|-`:

```console
$ vyrn why --goals site/guide/firsttheorem.vyrn
site/guide/firsttheorem.vyrn
theorem `oddSumSquare` is proved
   11:5  oddSumSquare: split by `induction` into 2 cases: `n: Nat |- oddSum(n) == n * n`
  12:17  oddSumSquare.Zero: closed by `simp`: `|- oddSum(Zero) == Zero * Zero`
  13:24  oddSumSquare.Succ: reduced by `simp` to 1 goal: `k: Nat, ih: oddSum(k) == k * k |- oddSum(Succ(k)) == Succ(k) * Succ(k)`
  13:41  oddSumSquare.Succ: closed by `ring`: `k: Nat, ih: oddSum(k) == k * k |- k * k + 2 * k + 1 == Succ(k) * Succ(k)`
summary: 2 closed, 0 kept as checks, 0 refused, 0 open
```

The second part takes two tactics:

1. `simp(oddSum, ih)` replaces `oddSum(Succ(k))` with its definition, and `oddSum(k)` with `k * k`.
2. `ring` proves the equation that remains. It contains only sums and products.

In VS Code, the command "Vyrn: Show Goals" shows the goal at the cursor.

## When a proof is not finished {#unfinished}

Without `ring`, the second part is open, and the error contains the goal:

```console
$ vyrn check site/refused/unproved.vyrn
site/refused/unproved.vyrn:10:9: theorem `oddSumSquare` is not proved: no tactic closes the goal, at the goal `k: Nat, ih: oddSum(k) == k * k |- k * k + 2 * k + 1 == Succ(k) * Succ(k)`
```

There is no counterpart to Lean's `sorry`, which accepts a theorem without a proof.

## Two kinds of number {#nat}

Proofs use a number without an upper limit:

| Property | `Nat` from `std/logic` | `Int64` |
| --- | --- | --- |
| Largest value | none | 9,223,372,036,854,775,807 |
| `n < n + 1` | true for every `n` | false for the largest value, because the sum wraps around |
| Exists | in proofs | in the running program |

A function that takes a `Nat`, such as `oddSum`, produces no code and cannot be called at run time.
