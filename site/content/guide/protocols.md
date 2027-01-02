---
title: "Protocols"
description: "Declare the methods a type has to have, implement them, and write one function for all types that do."
group: "Abstractions"
order: 1
---

## Declare and implement {#protocols}

[protocols](../../guide/protocols.vyrn)

1. `protocol Pretty` The methods a type has to have.
2. `impl Pretty for Int64` Adds `pretty` to a built-in type.
3. `<T: Pretty>` Limits `label` to types with an `impl Pretty`. For two protocols, write `<T: Show + Eq>`.
4. `x.pretty()` Compiles because of that limit.

A separate `label` is compiled for each type, with a direct call to the right `pretty`.

## Show, Eq and Hashable {#derive}

Three protocols connect a type to the language. A type has each of them if all its fields do, and no `impl` is needed:

| Protocol | Used by | Without an `impl` |
| --- | --- | --- |
| `Show` | `print` and `\{..}` in a string | `Point { x: 3, y: 4 }` |
| `Eq` | `==` and `!=` | compares each field |
| `Hashable` | [map keys](/guide/collections.html#mapwork) | uses each field |

Write an `impl` to choose something else:

[derive](../../guide/derive.vyrn)

1. `impl Show for Point` Replaces the usual text.
2. `here == Point(3, 4)` No `impl Eq` is needed.

Two rules apply:

- If a type has its own `Eq`, it needs its own `Hashable` too. Equal keys have to have equal hashes.
- A type with private fields is compared and printed only in its own file. Write the `impl` there to allow it elsewhere.

## Your type in a for loop {#iterate}

A type with an `impl Iterate` can be used in `for`:

[iterate](../../guide/iterate.vyrn)

1. `fn size` The number of elements.
2. `fn nth` The element at a position. `read Int64` refers to the element inside `self` without a copy.

[Containers of your own](/guide/containers.html) adds indexing and a length.

## Require another protocol {#requires}

A protocol can build on a second one:

[requires](../../guide/requires.vyrn)

1. `protocol Taxed: Priced` A type needs an `impl Priced` before it can have an `impl Taxed`.
2. `<T: Taxed>` This limit allows the methods of both.

## Functions and constants of a type {#static}

A method without `self` belongs to the type. A protocol can also require a constant:

[makes](../../guide/makes.vyrn)

1. `let SIZE: Int64` Each implementation gives it a value.
2. `fn empty() -> Self` `Self` is the type that implements the protocol.
3. `T.empty()` Called on the type parameter.
4. `several<Packet>(3)` No argument shows the type, so the call names it.

## Two methods with the same name {#same}

If a type has two protocols with a `draw`, the call names the protocol:

[samename](../../guide/samename.vyrn)

1. `t::Screen.draw()` The `draw` of `Screen`.

## An impl without a body {#own-derive}

A protocol can describe how its method is built from the fields of a type:

[ownderive](../../guide/ownderive.vyrn)

1. `derive cost` The rule for all types with fields.
2. `start => 0` The value before the first field.
3. `field(sum, x)` Called for each field with the result so far.
4. `impl Cost for Trip {}` Uses the rule, because it has no `fn cost`.

## Types a protocol leaves open {#assoc}

A protocol can contain a `type` line without a type, which each implementation fills in. The protocol behind `?` uses it for the type of the result. [Errors](/guide/errors.html#fallible) has an example.

## Where an impl may stand {#where}

An `impl` stands in the package of the protocol or in the package of the type. Without this rule, two libraries could implement the same protocol for the same type in different ways.

If both come from other packages, wrap the value in a record of your own.

A protocol can also contain a theorem that each `impl` has to prove. See [Laws](/guide/laws.html).
