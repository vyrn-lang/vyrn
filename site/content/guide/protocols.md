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

## Show, Eq and an impl with no body {#derive}

The language knows some protocols. `Show` puts a value into text, and `Eq` gives it `==`.

[derive](../../guide/derive.vyrn)

`impl Eq for Point {}` has no body. The compiler compares field by field, because `Eq` says how that is done. `Hashable`, which a map key needs, works the same way.

## Your type in a for loop {#iterate}

[iterate](../../guide/iterate.vyrn)

`-> read Int64` returns a place inside `self` and copies nothing. `Index` gives your type `x[i]` in the same way, and `Length` gives it `x.length`.

## Types a protocol leaves open {#assoc}

A protocol can leave a type for each `impl` to fill in. `Fallible` leaves `Output`, the value that `?` gives you. [Errors](/guide/errors.html#fallible) has an example.

## Where an impl may stand {#where}

Write it in the package of the protocol or in the package of the type. Otherwise two libraries could disagree. To give a foreign type a foreign protocol, put the value into a record of your own.

A protocol can also state a law that each `impl` must prove. See [Laws](/guide/laws.html).
