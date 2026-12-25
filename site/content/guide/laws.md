---
title: "Laws"
description: "A protocol can demand proofs as well as functions. Each impl proves the law for its type, and generic proofs may rest on it."
group: "Proofs"
order: 5
---

## A protocol with a theorem {#protocol}

A comment can say that `combine` is associative. A `theorem` in the protocol makes each impl prove it, and an impl that does not is refused.

[laws](../../guide/laws.vyrn)

`regroup` speaks of any type with `Combine`. It cites the law as `T.assoc`.

## Equality you can trust {#lawful}

You write `==` for your own type, so nothing says yet that two equal values are the same value. `LawfulEq` from `std/lawful` states it. If `==` is derived, as for `Seat`, the proof is given and the impl is empty.

Proofs about a map rest on this law of its key. `Float64` has no proof, because `NaN == NaN` is false.

## Share a theorem {#export}

A theorem is private to its module, as a function is. `export` lets another module import it and cite it by name. `vyrn doc` lists the exported theorems and the laws of each protocol, and so does [the reference](/docs.html).
