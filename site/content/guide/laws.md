---
title: "Laws"
description: "Protocols that require a proof from each implementation, and proofs that use it for any type."
group: "Proofs"
order: 5
---

## A protocol with a theorem {#protocol}

[laws](../../guide/laws.vyrn)

1. `theorem assoc(a: Self` Each type with `Combine` has to prove this.
2. `theorem assoc {` The proof for `Nat`. An `impl` without it is a compile error.
3. `theorem regroup` A theorem about any type with `Combine`.
4. `simp(T.assoc)` Uses the theorem that the type's `impl` has proved.
5. `impl LawfulEq for Seat` The proof is generated, because `==` is generated too.

## Equality you can trust {#lawful}

An `impl Eq` can contain any code, and two values it calls equal can still differ. `LawfulEq` adds the proof that equal values are the same value.

- For a type whose `==` is generated from the fields, the proof is generated as well.
- Proofs about a map require it for the type of the key.
- `Float64` has no such `impl`, because `NaN == NaN` is false.

## Share a theorem {#export}

A theorem is private to its file unless `export` stands before it. An importing module can then use its name in a proof.

The [reference](/docs.html) and `vyrn doc` list exported theorems and the laws of each protocol.
