---
title: "Protocols"
description: "A protocol names what a type can do. Write a function for every type that has it, and let the compiler write the common ones."
group: "Abstractions"
order: 1
---

## Declare and implement {#protocols}

`protocol` lists methods. `impl P for T` gives them to a type, and that type may be a built-in one.

[protocols](../../guide/protocols.vyrn)

`<T: Pretty>` lets `label` take any type that has `Pretty`. Ask for two with `<T: Show + Eq>`. The compiler makes one `label` for each type you use, so the call costs nothing extra.

## Show, Eq and Hashable for free {#derive}

The language knows some protocols. `Show` puts a value into text, `Eq` gives it `==`, and `Hashable` makes it a map key. A type has each of them when all its fields do. Write an `impl` only to choose something else.

[derive](../../guide/derive.vyrn)

`Point` has no `impl Eq`, so `==` compares field by field. Its `impl Show` wins over the usual text, `Point { x: 3, y: 4 }`.

Two rules keep this safe. A type that writes its own `Eq` writes its own `Hashable` too, because equal keys need equal hashes. And a type with private fields is compared and printed only in its own module, until that module writes the `impl`.

## Your type in a for loop {#iterate}

[iterate](../../guide/iterate.vyrn)

`-> read Int64` returns a place inside `self` and copies nothing. `Index` gives your type `x[i]` in the same way, and `Length` gives it `x.length`.

## Types a protocol leaves open {#assoc}

A protocol can leave a type for each `impl` to fill in. `Fallible` leaves `Output`, the value that `?` gives you. [Errors](/guide/errors.html#fallible) has an example.

## Where an impl may stand {#where}

Write it in the package of the protocol or in the package of the type. Otherwise two libraries could disagree. To give a foreign type a foreign protocol, put the value into a record of your own.

A protocol can also state a law that each `impl` must prove. See [Laws](/guide/laws.html).
