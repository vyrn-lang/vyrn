---
title: "Induction and cases"
description: "Prove a claim about a list of any length by induction, split a proof with cases, and build a longer proof from small theorems."
group: "Proofs"
order: 4
---

## Induction on a list {#induction}

A list is `Nil`, or `Cons(h, t)`: a first element and the rest. `induction xs` asks for a proof of each. In the `Cons` arm, `ih` says that the claim holds for `t`.

[induction](../../guide/induction.vyrn)

Read it from the last theorem up. The proof of `reverseReverse` stops at a goal that holds a reverse of an append, so `reverseAppend` states what that is. Its proof needs the two theorems above it. When a proof stops, look at the goal, state it as a theorem of its own, and cite it.

A theorem cites only theorems written before it.

## Split by cases {#cases}

`cases` splits a proof without a hypothesis. It splits a value by its constructors, or a claim by whether it holds. Then each arm knows which branch the function took.

[cases](../../guide/cases.vyrn)

In the `false` arm, `h` says that `a <= b` does not hold. `omega` closes goals about sums and order of whole numbers.

## Which tactic {#which}

- An equation that follows from definitions: `simp(f, g)`.
- An equation of sums and products: `ring`.
- An order, or an equation without products of variables: `omega`.
- A claim with no variable in it: `decide`.
- A claim that a theorem already states: `apply name`.

[docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) says what each one does.
