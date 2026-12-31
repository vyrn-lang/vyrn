# Tactics

A theorem's `{ .. }` and the cases of a function's `proof` block are lists of
tactics. Each one acts on the current goal: it closes the goal or leaves the
goals still to prove. The editor's hover on a tactic shows the same text and the
goal. [language.md](language.md) states the rules of a theorem.

`VYRN_PIN=write` writes this page from `compiler/vyrn-frontend/src/tactics.rs`
(the `tacticdoc` test), so change the table, not the page.

## intro

```
intro(a, b)
```

Takes the goal's premises and `forall` variables, in order, and names each. `p ==> q` becomes the goal `q` with `p` as a hypothesis.

Used in [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn), [lib/arraylaws.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lib/arraylaws.vyrn), [linear.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/linear.vyrn).

## exact

```
exact e
```

Closes the goal with `e`, a hypothesis or a theorem that states it, or one applied to its arguments: `exact comm(a, n + 1)`.

Used in [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn), [lib/arraylaws.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lib/arraylaws.vyrn).

## apply

```
apply e
```

Uses a hypothesis or a theorem whose conclusion matches the goal. Each premise the match does not settle becomes a goal.

Used in [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn), [lib/arraylaws.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lib/arraylaws.vyrn), [mappedloop.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/mappedloop.vyrn).

## rw

```
rw(p, q)
```

Rewrites the goal with each equation once, left to right.

Used in [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn).

## simp

```
simp(f, p)
```

Unfolds each function and rewrites with each equation it names until none applies, then closes the goal if its two sides are equal by definition. `simp` alone names none.

Used in [branch.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/branch.vyrn), [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn), [lib/arraylaws.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lib/arraylaws.vyrn).

## ring

```
ring
```

Closes an equation of sums and products, where both sides expand to the same polynomial. In a theorem it reads no hypothesis; in a `proof` block it reads the premises.

Used in [oddsum.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/oddsum.vyrn), [sumoddloop.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/sumoddloop.vyrn).

## rfl

```
rfl
```

Closes an equation whose two sides are equal by definition.

Used in [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn), [lib/arraylaws.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lib/arraylaws.vyrn).

## omega

```
omega
```

Closes an equation or an order of linear arithmetic that follows from the equations and orders among the hypotheses.

Used in [branch.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/branch.vyrn), [bytesfit.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/bytesfit.vyrn), [countbelow.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/countbelow.vyrn).

## bounds

```
bounds
```

Closes a goal of a function's `proof` block from its premises and their products. A theorem cannot use it.

Used in [search.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/search.vyrn), [squarefits.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/squarefits.vyrn).

## decide

```
decide
```

Closes a claim with no variable in it, by computing whether it holds.

Used in [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn), [linear.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/linear.vyrn).

## turns

```
turns
```

Proves a claim about a function's `for` loop. Opens the claim as it stands before the first element, then that a turn of the loop keeps it.

Used in [lib/arraylaws.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lib/arraylaws.vyrn), [mappedloop.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/mappedloop.vyrn).

## induction

```
induction n { Zero => .., Succ(k), ih => .. }
```

Proves the goal for each constructor of `n`. An arm names the constructor's fields, then the hypothesis that the goal holds for each field of `n`'s own type.

Used in [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn), [lib/arraylaws.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lib/arraylaws.vyrn), [mappedloop.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/mappedloop.vyrn).

## cases

```
cases p { true, h => .., false, h => .. }
```

Splits the proof by the constructors of a hypothesis or a parameter, or by whether a proposition holds. The arm `true` has the proposition as `h`, and `false` its negation.

Used in [branch.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/branch.vyrn), [isort.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/isort.vyrn), [lib/arraylaws.vyrn](https://vyrn-lang.github.io/play.html#open=github.com/vyrn-lang/vyrn/blob/main/examples/lib/arraylaws.vyrn).
