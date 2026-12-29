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

## Show, Eq and an impl with no body {#derive}

Three protocols connect a type to the language:

| Protocol | Used by | Without a body |
| --- | --- | --- |
| `Show` | `print` and `\{..}` in a string | no |
| `Eq` | `==` and `!=` | yes |
| `Hashable` | [map keys](/guide/collections.html#mapwork) | yes |

[derive](../../guide/derive.vyrn)

1. `fn toString` The text of a point.
2. `impl Eq for Point {}` Has no body. The comparison is generated from the fields.

## Your type in a for loop {#iterate}

A type with an `impl Iterate` can be used in `for`:

[iterate](../../guide/iterate.vyrn)

1. `fn size` The number of elements.
2. `fn nth` The element at a position. `read Int64` refers to the element inside `self` without a copy.

| To write | Implement |
| --- | --- |
| `for n in x` | `Iterate` |
| `x[i]` | `Index` |
| `x.length` | `Length` |

## Types a protocol leaves open {#assoc}

A protocol can contain a `type` line without a type, which each implementation fills in. The protocol behind `?` uses it for the type of the result. [Errors](/guide/errors.html#fallible) has an example.

## Where an impl may stand {#where}

An `impl` stands in the package of the protocol or in the package of the type. Without this rule, two libraries could implement the same protocol for the same type in different ways.

If both come from other packages, wrap the value in a record of your own.

A protocol can also contain a theorem that each `impl` has to prove. See [Laws](/guide/laws.html).
