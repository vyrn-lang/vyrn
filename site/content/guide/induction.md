---
title: "Induction and cases"
description: "Prove claims about lists of any length, split a proof into cases, and choose a tactic."
group: "Proofs"
order: 4
---

## Induction on a list {#induction}

A `List` is `Nil`, the empty list, or `Cons(h, t)`, a first element `h` followed by the list `t`. A proof by induction has one part for each. In the `Cons` part, `ih` is the claim for `t`.

[induction](../../guide/induction.vyrn)

The goal of the file is the last theorem: reversing a list twice returns the original. Its proof reaches a goal with the reverse of an `append`, and `reverseAppend` is the theorem about that. `reverseAppend` in turn uses the first two.

Longer proofs are found in this order. When a proof stops, state its open goal as a theorem, prove that, and add its name to `simp`. A theorem can cite the ones above it in the file.

## Split by cases {#cases}

`cases` splits a proof without induction, by the cases of a union or by whether a condition is true:

[cases](../../guide/cases.vyrn)

In `smallerIsLow`, `h` is `a <= b` in the first arm and its negation in the second. The name is passed to `simp`, which then selects the branch of the `if`.

## Which tactic {#which}

| Goal | Tactic |
| --- | --- |
| an equation that follows from definitions | `simp(f, g)` |
| an equation of sums and products | `ring` |
| `<`, `<=` or `==` between sums, without products of variables | `omega` |
| a claim without variables | `decide` |
| a claim that a theorem already states | `apply name` |

[docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) describes each one.
