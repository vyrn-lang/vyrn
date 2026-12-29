---
title: "Laws"
description: "Protocols that require a proof from each implementation, and proofs that use it for any type."
group: "Proofs"
order: 5
---

## A protocol with a theorem {#protocol}

[laws](../../guide/laws.vyrn)

`Combine` requires a function and a proof that it is associative. `impl Combine for Nat` contains both. An impl without the proof is a compile error.

`regroup` is a theorem about any type with `Combine`. `T.assoc` in its proof is the theorem that the type's impl has proved.

## Equality you can trust {#lawful}

An `impl Eq` can contain any code, and two values it calls equal can still differ. `LawfulEq` from `std/lawful` adds the proof that `a == b` means that `a` and `b` are the same value. For a type like `Seat`, whose `==` is generated from the fields, the proof is generated as well.

Proofs about a map require `LawfulEq` for its key. `Float64` has no impl, because `NaN == NaN` is false.

## Share a theorem {#export}

A theorem is private to its file unless `export` stands before it. An importing module can then use its name in `simp` or `apply`. The [reference](/docs.html) and `vyrn doc` list exported theorems and the laws of each protocol.
