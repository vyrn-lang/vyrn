---
title: "Facts and loops"
description: "Statements the Vyrn compiler proves: functions in conditions, implications, all and any, order and loop invariants."
group: "Conditions"
order: 2
---

## Facts are proved, not checked {#facts}

A comparison in a [`where`](/language/where.html) is checked at run time if it is not proved. The forms on this page have no such check. The program is refused if the compiler cannot prove them.

## A function in a condition {#calls}

```vyrn
fn small(x: Int64) -> Bool {
    return x < 100
}

fn need(x: Int64 where small(value)) -> Int64 {
    return x
}

fn use(n: Int64) -> Int64 {
    if small(n) {
        return need(n)
    }
    return 0
}
```

- The function takes `read` parameters, returns a `Bool` and does nothing but allocate or stop. `m.has(k)` works too.
- The compiler does not look inside. It knows the fact from a branch on the same call, from another condition, or from the promise of a function.
- `xs[0] == v` and `value == x` are such facts as well, for values that are no integers.
- A fact stands alone or after `!`, joined by `&&`. Under `||` it is refused.

| Statement | What is known afterwards |
| --- | --- |
| `if f(x) { .. }` | `f(x)` inside the braces |
| `if !f(x) { return }` | `f(x)` after the `if` |
| `let ok = n > 0 && f(x)` | the same, where `ok` is tested, until `x` changes |
| `xs[i] = v` | `xs[i] == v` |
| `m[k] = v` | `m.has(k)`, and each `m.has(..)` from before |
| any other change of a name in the fact | nothing |

## If one thing, then another {#implications}

`P ==> Q` in the promise of a result says: if the first holds, the second does too.

```vyrn
fn take(xs: modify Array<Int64>) -> Option<Int64> where value == None ==> xs.length == 0 {
    if xs.length == 0 {
        return None
    }
    return xs.pop()
} proof {
    case result => omega
}
```

| `P` | The caller knows `Q` |
| --- | --- |
| facts about the parameters | if it knows `P` at the call |
| a comparison of integers | if it knows `P`, or after a later test of it |
| `value == None`, `value == Some(x)` | in the matching arm of a `match`. `Q` can use `x`. |

- It is joined with `&&` only, and stands only in a promise about a result.
- If `Q` compares anything but the numbers inside the result, the function needs a [`proof` block](#body-proofs), as above.

## All and any {#quantifiers}

| Form | Meaning |
| --- | --- |
| `all(k in a..b, P)` | `P` holds for each `k` from `a` to the one before `b` |
| `any(k in a..b, P)` | `P` holds for at least one |

```vyrn
fn largest(xs: Array<Int64> where value.length > 0) -> Int64 where all(k in 0..xs.length, xs[k] <= value) {
    let mut best = xs[0]
    let mut i = 1
    while i < xs.length where 1 <= i <= xs.length && all(k in 0..i, xs[k] <= best) {
        if xs[i] > best {
            best = xs[i]
        }
        i += 1
    }
    return best
}
```

They stand in a promise about a result and in the condition of a loop. `P` joins these with `&&`:

- comparisons of integer sums with names, `k` and elements such as `xs[k]`
- calls that return a `Bool`, on names and elements such as `xs[k - 1]`

A guard may stand before them:

| Guard | Example |
| --- | --- |
| a result of the type `Bool` | `value ==> all(..)`, `!value ==> any(..)` |
| a case of the result | `value == None ==> all(k in 0..xs.length, xs[k] != key)` |
| a case with its value | `value == Some(i) ==> all(k in 0..i, xs[k] < key)` |
| a comparison, for a loop | `n >= 1 ==> all(..)` |

To compare two arrays element by element, write `all(k in 0..n, xs[from + k] == ys[k])`. One side may have an offset, one element can be left out with `k != i ==>`, and the arrays can have any element type.

## Every key of a map {#keys}

| Promise | Meaning |
| --- | --- |
| `forall j: K, self.has(j) ==> value.has(j)` | the result has each key of `self` |
| `forall j: K, m.has(j) == old(m).has(j)` | no key was added or removed |

The body shows the first with a call that promises it, or with a loop over every key that adds the key on each turn. For a private function, the compiler finds such a promise by itself.

## Order {#order}

[std/sorting](/docs/std/sorting.html) has facts about the order of an array:

| Name | Meaning |
| --- | --- |
| `sorted<O>(xs)` | no element stands after one that should follow it |
| `strict<O>(xs)` | each element comes before the next |
| `Asc<Person, age>` | the order of people by age |
| `Desc<O>` | the reverse |
| `Then<A, B>` | `A`, and `B` for equal elements |

```vyrn
import { Asc, lowerBound, sort } from "std/sorting"

fn place(times: consume Array<Int64>, t: Int64) -> Int64 {
    let inOrder = sort<Asc<Int64>>(times)
    return lowerBound<Asc<Int64>>(inOrder, t)
}
```

- A `push` keeps the order if the new value is known not to come before the last one. `pop` keeps it.
- An order by `Then<A, B>` is also an order by `A`.

A function of your own, here `p`, gets the same treatment from proved promises in these forms:

| Promise | Tells |
| --- | --- |
| `xs.length <= 1 ==> p<O>(xs)` | that a short array has the fact |
| `p<O>(old(xs)) && !before<O>(v, old(xs)[old(xs.length) - 1]) ==> p<O>(xs)` | that a `push` keeps it |
| `p<O>(old(xs)) ==> p<O>(xs)` | that a `pop` keeps it |
| `p<O>(xs) && 1 <= k && k < xs.length ==> !before<O>(xs[k], xs[k - 1])` | what it says about neighbours |
| `p<X>(xs) ==> q<Y>(xs)` | that another fact follows |

## Loops {#loops}

The condition after `where` holds at the start of each turn:

```vyrn
fn halvings(n: Int64 where value >= 0) -> Int64 {
    let mut k = n
    let mut count = 0
    while k > 0 where k >= 0 decreases k {
        k = k / 2
        count += 1
    }
    return count
}
```

- It is proved before the loop, and again at the end of each turn and at each `continue`.
- It can use the names from outside the loop only.
- `decreases m` proves that the loop ends: `m` is at least 0 in each turn and smaller after it.
- `while let` takes no condition.
- In `old(xs)`, the value is the one from the start of the function.

`old` and `decreases` are ordinary names outside a condition.

## A proof for a function {#body-proofs}

If a promise is not proved automatically, a `proof` block after the body chooses a tactic for each goal:

```vyrn
fn square(n: Int64 where 0 <= value <= 1000) -> Int64 where value == n * n {
    let mut s = 0
    let mut i = 0
    while i < n where 0 <= i <= n && s == i * n {
        s += n
        i += 1
    }
    return s
} proof {
    case loop.keeps => ring; bounds
}
```

| Goal | What has to be shown |
| --- | --- |
| `loop.entry` | the condition before the first turn |
| `loop.keeps` | the condition after a turn |
| `loop.ends` | that `decreases` falls |
| `result` | the promise of the function |
| `fits` | that a number stays in the range of its type |
| `index` | that an index is in range |
| `promise` | the condition of a `let` |

- The goals of the second loop begin with `loop2`.
- The tactics of a case are tried in order. Goals without a case use `omega; bounds`.
- `omega` proves linear statements, `ring` equations with products, and `bounds` limits of products.
- With such a block, a promise and a loop condition may multiply two values.
- The body may use integers, `Bool`, records and unions of them, arrays, loops and `return`. It may divide by a positive literal.
- If an array is known to rise or fall at each step, the proof compares any two of its elements.

[Helping the prover](/guide/invariants.html) has examples, and [docs/tactics.md](https://github.com/vyrn-lang/vyrn/blob/main/docs/tactics.md) describes each tactic.

## Keep the same elements {#permutations}

- `perm(xs, old(xs))` of `std/logic/permutations` says that an array has the same elements as before, each as many times.
- Swapping two elements with two stores keeps it, and any other store ends it.
- The elements are numbers or `Bool`s.

## A promise about the function {#about}

- A promise can pass the function itself:
- `where Gpu<Float32>.runs(weigh)` says that a GPU can run `weigh`.
- It is decided while compiling, and a caller learns nothing from it.
- The function has no type parameters, and a method is written with its type:
- `Vec.twice`.

## How far the compiler looks {#limits}

The automatic proof of a comparison adds at most two known facts, or three for a check. For a longer chain, put the middle step into a small function with a promise:

```vyrn
fn half(d: Int64 where value >= 1) -> Int64 where 0 <= value < d {
    return d / 2
}
```

A sum is known exactly only if it cannot wrap. `vyrn why --cost` shows each check that stays, and the reason.
