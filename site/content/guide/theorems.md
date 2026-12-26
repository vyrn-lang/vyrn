---
title: "A first theorem"
description: "A theorem holds for every value at once, and a test tries a few. State one, prove it with tactics, and read the goal after each step."
group: "Proofs"
order: 3
---

## State and prove {#state}

A test tries some values. A theorem speaks of all of them. The `where` is the claim, and the braces hold the proof, which is a list of tactics.

[firsttheorem](../../guide/firsttheorem.vyrn)

The proof is by induction. The claim holds for zero, and if it holds for `k`, it holds for `k + 1`. `ih` is the name of that "if": the induction hypothesis.

## Read the goals {#goals}

A goal is what is left to prove. The known facts stand before `|-`, and the claim stands after it. `vyrn why --goals` prints the goal at each tactic:

```console
$ vyrn why --goals site/guide/firsttheorem.vyrn
site/guide/firsttheorem.vyrn
theorem `oddSumSquare` is proved
   13:5  oddSumSquare: split by `induction` into 2 cases: `n: Nat |- oddSum(n) == n * n`
  14:17  oddSumSquare.Zero: closed by `simp`: `|- oddSum(Zero) == Zero * Zero`
  15:24  oddSumSquare.Succ: reduced by `simp` to 1 goal: `k: Nat, ih: oddSum(k) == k * k |- oddSum(Succ(k)) == Succ(k) * Succ(k)`
  15:41  oddSumSquare.Succ: closed by `ring`: `k: Nat, ih: oddSum(k) == k * k |- k * k + 2 * k + 1 == Succ(k) * Succ(k)`
summary: 2 closed, 0 kept as checks, 0 refused, 0 open
```

`simp(oddSum, ih)` unfolds `oddSum` and rewrites with `ih`. What is left is algebra, and `ring` closes it. In VS Code, the command "Vyrn: Show Goals" opens a panel that follows the cursor.

## When a proof is not finished {#unfinished}

Here is the same theorem without `ring`. The error is the goal that is still open:

```console
$ vyrn check site/refused/unproved.vyrn
site/refused/unproved.vyrn:10:9: theorem `oddSumSquare` is not proved: no tactic closes the goal, at the goal `k: Nat, ih: oddSum(k) == k * k |- k * k + 2 * k + 1 == Succ(k) * Succ(k)`
```

Lean has `sorry`, which accepts a theorem without its proof. Vyrn has no such word. A theorem without a full proof is an error.

## Two kinds of number {#nat}

`Nat` comes from `std/logic`. It has no largest value, and it exists only in proofs: a function that takes one emits no code, and running code cannot hold one.

An `Int64` has a largest value, and its sum wraps. A theorem about `Int64` therefore knows less about `+` than a theorem about `Nat`.
