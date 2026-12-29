---
title: "Generics"
description: "Functions and types with type parameters, limits on those parameters, and sizes as part of a type."
group: "Abstractions"
order: 3
---

## Type parameters {#generics}

[numeric](../../guide/numeric.vyrn)

`T` is taken from the arguments of each call: `Int64`, then `Float64`, then `String`. The bound after the colon lists what the body can do with a `T`. `Num` covers arithmetic and `Ord` covers comparison. A `T` with no bound can be stored, moved and returned.

Each type gets its own compiled copy of the function. A program that uses a generic function with many types is larger for it.

## Generic types {#types}

A record can have type parameters as well:

```vyrn
type Pair<A, B> = { first: A, second: B }
```

`impl<A: Show, B: Show> Show for Pair<A, B>` implements a protocol for every pair whose parts have it.

## Sizes in types {#constants}

A parameter with an integer type as its bound is a number, fixed at compile time. `Recent` keeps the last `N` values it was given:

[sizes](../../guide/sizes.vyrn)

The type of `last` sets `N` to 3, and the first two values are overwritten. A `Recent<Int64, 8>` is a different type, and passing one where a `Recent<Int64, 3>` is expected is a compile error.

A size can be computed, as in `SmallArray<T, N + 1>`, and a parameter can have a default, as in `type Pool<T, N: UInt32 = 64>`.

## Containers in general {#constructors}

`map` works on arrays, `Option`, `Result` and streams, through the protocol `Mappable`. A function can take any of them:

```vyrn
fn double<F<_>: Mappable>(xs: consume F<Int64>) -> F<Int64> {
    return xs.map(x -> x * 2)
}
```

`F<_>` stands for a type that itself takes one parameter. Application code rarely needs this form. It is meant for libraries.
