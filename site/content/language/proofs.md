---
title: "Theorems"
description: "Statements and proofs in Vyrn: theorems, tactics, logic functions, propositions with rules, and proved modules."
group: "Conditions"
order: 3
---

## State a theorem {#theorems}

```vyrn
import { Nat, Zero, Succ } from "std/logic"

theorem addZero(n: Nat) where n + Zero == n {
    induction n {
        Zero => simp(Nat.add),
        Succ(k), ih => simp(Nat.add, ih),
    }
}
```

- The parameters stand for every value of their type. The statement follows `where`, and the block is the proof.
- A theorem creates no code. Its logic is the type theory of Lean 4.
- A proof counts only if the small kernel of the compiler accepts it.
- If a proof is not complete, the program is refused. The message shows the first open goal with all that is known.

[A first theorem](/guide/theorems.html) goes through one step by step.

## Statements {#statements}

| Form | |
| --- | --- |
| `a == b`, `!=`, `<`, `<=`, `>`, `>=` | compares two values |
| `p && q`, `p \|\| q`, `!p` | and, or, not |
| `p ==> q` | if `p`, then `q` |
| `forall x: T, p` | `p` for each `x` |
| `a.m(b)` | a method that an `impl` gives to the type |

A premise that two different constructors are equal, such as `Zero == Succ(n)`, is false, and `simp` closes the goal.

## Tactics {#tactics}

| Tactic | Does |
| --- | --- |
| `intro(a, b)` | moves a `forall` or a premise into what is known, with these names |
| `exact e` | closes the goal with the proof `e` |
| `apply e` | uses `e` for the goal and leaves its premises |
| `rw(e)` | rewrites with equations |
| `simp`, `simp(f, e)` | simplifies with definitions, equations and what is known |
| `induction x { .. }`, `cases x { .. }` | one arm for each constructor, with or without a hypothesis |
| `ring` | equations with `+` and `*` |
| `omega` | linear equations and orders |
| `decide` | computes a statement without variables |
| `rfl` | both sides compute to the same value |
| `turns` | a claim about each turn of a `for` loop |

- An arm names the constructor, its fields, and then the hypotheses: `Succ(k), ih => ..`. A record's constructor is `mk`.
- `cases a <= b { true, h => .., false, h => .. }` splits on a statement.
- `e` is a name or a name with arguments: `exact comm(a, n + 1)`.
- `;` can separate two tactics. The words are ordinary names elsewhere.

[docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) has an example for each.

## Use another theorem {#cite}

- A tactic names an earlier theorem: `simp(reverse, appendNil)`.
- `export theorem` makes it visible to other modules, and `import` binds its name, also under another one with `as`.
- A theorem that an `impl` proves is cited as `Nat.sound` and needs no import.
- A name that a tactic introduces hides a theorem of the same name.

## Functions in statements {#functions}

A theorem can read a function whose body uses only these parts:

- `return`, `let`, `if`, and an assignment to a whole `let mut` name, `push` included
- parameters, literals, constructors, `+`, `*` and calls of such functions
- `match`, where the function calls itself only on a part of the matched value
- `for` over an array, with `break` and `continue`
- A `while` loop and a call with a `modify` argument are refused.
- A function can be a parameter, `f: fn(A) -> B`, and a lambda can be passed for it.
- Functions and theorems can have type parameters.

## Types in statements {#types}

| Type | In a proof |
| --- | --- |
| `Nat`, `Int`, `List` of `std/logic` | exist only in proofs. A function with one in its signature creates no code. |
| an integer such as `UInt8` | its value as an `Int`. `+`, `-` and `*` can wrap, so little is known about their results. |
| `Array<T>` | the list of its elements |
| your record or union, `Option` | the same type. A record with a `where` is not supported. |
| `String` | only for comparisons |

- Import `std/logic` to speak about integers.
- A premise cannot say `forall` about an integer type of the program or a `String`, because the model has more values than the type. Use `Int` or a type parameter there.
- `x.copy()` is `x`, unless the type has its own `impl Copy`.

## Type parameters with a limit {#bounds}

| Limit | The theorem knows |
| --- | --- |
| `T: Eq` | that `==` of `T` is equality |
| `T: Semiring` | the laws for `ring` |
| `T: Ordered` | the laws for `omega` |
| `T: Natural` | in addition, that nothing is below zero |
| your protocol | the theorems that it requires, as `T.name` |

- The theorem applies to each type whose `impl` proves the laws.
- `Nat` and `Int` have those of `std/logic/arithmetic`, and a type of your own gets `ring` and `omega` in the same way.
- [Laws](/guide/laws.html) shows a protocol with a theorem.

An `impl Eq` alone never counts as equality in a proof. It needs the proof of `LawfulEq`.

## A proposition with rules {#propositions}

A proposition can be defined by the rules that prove it:

```vyrn
import { Nat, Succ } from "std/logic"

type Reach(a: Nat, b: Nat) -> Prop = {
    Here(n: Nat) where Reach(n, n),
    Next(m: Nat, n: Nat) where Reach(m, n) ==> Reach(m, Succ(n)),
}

theorem reachNext(n: Nat) where Reach(n, Succ(n)) {
    apply Next
    apply Here
}
```

- It holds if a chain of its rules leads to it, and not otherwise.
- `apply Next` uses a rule. `cases h` and `induction h` split a proof by the rule that gave it.
- A rule can use the parameters of the proposition if it passes them on unchanged.
- `= {}` is a proposition without a proof, so `cases h {}` closes each goal.
- Two propositions cannot refer to each other. A rule cannot have itself as the premise of a premise.

## Faster code from a theorem {#rewrites}

If a theorem says that two expressions are equal, a build runs the cheaper one where the program has the other:

```vyrn
fn mapped<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B> {
    let mut out: Array<B> = []
    for x in xs {
        out.push(f(x))
    }
    return out
}

fn hasLong(words: Array<String>, extra: String) -> Bool {
    return mapped(words, w -> w + extra).length > 8
}
```

With a theorem that `mapped` keeps the length, `hasLong` builds no array.

- It needs no mark, and a theorem of a library applies to the whole program.
- Cheaper means fewer loops or fewer arrays, and not more of anything else.
- Code that prints, writes, can fail or might not end stays as it is.
- `vyrn why --cost` shows each place where a theorem was used, or why not.

## Proved modules {#proved}

`proved` in `vyrn.von` lists modules in which no check may stay:

```von
import type { Project } from "std/project"

Project {
    main: "main.vyrn",
    proved: ["core/**", "scan.vyrn"],
}
```

- A check without a proof is refused, with the reason and a fix if there is one.
- What a called function returns has to stand in its `where`. Conclusions of the compiler about other functions do not count.
- A call from another module still checks the conditions of parameters.
- `*` matches within one name, and `**` any number of folders.

[A proved module](/guide/proved.html) has an example.

## Calls that cost nothing {#lemmas}

- A call whose result is not used disappears from the program if the function changes nothing, cannot stop the program, calls only such functions and ends.
- A recursive function stays, because the compiler does not know that it ends.
- `vyrn why --cost` names the reason for each call that stays.
