---
title: "Protocols"
description: "Declare the methods a type has to have, implement them, and write one function for all types that do."
group: "Abstractions"
order: 1
---

## Declare and implement {#protocols}

[protocols](../../guide/protocols.vyrn)

`impl Pretty for Int64` adds `pretty` to a built-in type. `<T: Pretty>` limits `label` to types with an `impl Pretty`, and `x.pretty()` compiles because of that limit. `<T: Show + Eq>` asks for two protocols.

A separate `label` is compiled for `Int64` and for `Bool`, with a direct call to the right `pretty` in each.

## Show, Eq and an impl with no body {#derive}

`Show` turns a value into text, for `print` and for `\{..}` in a string. `Eq` is the protocol behind `==`.

[derive](../../guide/derive.vyrn)

`impl Eq for Point {}` has no body, and the comparison is generated from the fields. The same works for `Hashable`, which a [map key](/guide/collections.html#mapwork) needs. `Show` has no generated form.

## Your type in a for loop {#iterate}

A type with an `impl Iterate` can be used in `for`. `size` is the number of elements, and `nth` returns the element at a position:

[iterate](../../guide/iterate.vyrn)

The result type `read Int64` refers to an element inside `self`, and the element is not copied. An `impl Index` adds `x[i]` in the same way, and an `impl Length` adds `x.length`.

## Types a protocol leaves open {#assoc}

A protocol can contain a `type` line without a type, which each `impl` fills in. In `Fallible`, `Output` is the type that `?` produces. [Errors](/guide/errors.html#fallible) has an example.

## Where an impl may stand {#where}

An `impl` has to be in the package of the protocol or in the package of the type. Without this rule, two libraries could implement the same protocol for the same type in different ways. If both the protocol and the type come from other packages, wrap the value in a record of your own.

A protocol can also contain a theorem that each `impl` has to prove. See [Laws](/guide/laws.html).
