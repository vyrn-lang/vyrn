---
title: "Induction and cases"
description: "Prove claims about lists of any length, split a proof into cases, and choose a tactic."
group: "Proofs"
order: 4
---

## Induction on a list {#induction}

A `List` is empty, or it is a first element followed by a list. A proof by induction has one part for each:

[induction](../../guide/induction.vyrn)

1. `Nil => simp(append)` The claim for the empty list.
2. `Cons(h, t), ih` The claim for `h` followed by `t`. `ih` is the claim for `t`.
3. `theorem reverseReverse` The goal of the file: reversing a list twice returns the original.
4. `simp(reverse, reverseAppend` Uses a theorem from above.

Longer proofs are found from the end:

1. State the goal and write its proof until it stops.
2. State the open goal as a theorem of its own, above the first one, and prove it.
3. Add its name to `simp`.

## Split by cases {#cases}

`cases` splits a proof without induction, by the cases of a union or by whether a condition is true:

[cases](../../guide/cases.vyrn)

1. `cases l` One arm for each color.
2. `cases a <= b` One arm for true and one for false.
3. `true, h` `h` is the fact `a <= b`. With it, `simp` selects the branch of the `if`.
4. `false, h` `h` is the opposite.

## Which tactic {#which}

| Goal | Tactic |
| --- | --- |
| an equation that follows from definitions | `simp(f, g)` |
| an equation of sums and products | `ring` |
| `<`, `<=` or `==` between sums, without products of variables | `omega` |
| a claim without variables | `decide` |
| a claim that a theorem already states | `apply name` |

[docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) describes each one.
