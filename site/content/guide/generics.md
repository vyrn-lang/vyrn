---
title: "Generics"
description: "Functions and types with type parameters, limits on those parameters, and sizes as part of a type."
group: "Abstractions"
order: 3
---

## Type parameters {#generics}

[numeric](../../guide/numeric.vyrn)

1. `<T: Num>` `T` stands for a type, and the bound lists what the body can do with it. `Num` covers arithmetic.
2. `<T: Ord>` Covers comparison.
3. `average(3, 8, 2)` `T` is `Int64`, taken from the arguments.
4. `average(3.0` `T` is `Float64`.

A `T` with no bound can be stored, moved and returned.

Each type gets its own compiled copy of the function. A program that uses a generic function with many types is larger for it.

## Generic types {#types}

A record can have type parameters as well:

```vyrn
type Pair<A, B> = { first: A, second: B }

impl<A: Show, B: Show> Show for Pair<A, B> {
    fn toString(self) -> String {
        return "\{self.first} and \{self.second}"
    }
}
```

The `impl` covers each pair whose two parts have a `Show` of their own.

## Sizes in types {#constants}

A parameter with an integer type as its bound is a number, fixed at compile time. `Recent` keeps the last `N` values it was given:

[sizes](../../guide/sizes.vyrn)

1. `N: UInt32` A number, not a type.
2. `r.next % N` Overwrites the oldest value.
3. `let mut last` Sets `N` to 3.

A `Recent<Int64, 8>` is a different type. Passing one in place of a `Recent<Int64, 3>` is a compile error.

| Form | Meaning |
| --- | --- |
| `SmallArray<T, N + 1>` | a computed size |
| `type Pool<T, N: UInt32 = 64>` | a default size |

## Containers in general {#constructors}

`map` works on arrays, options, results and streams, through the protocol `Mappable`. A function can take any of them:

```vyrn
fn double<F<_>: Mappable>(xs: consume F<Int64>) -> F<Int64> {
    return xs.map(x -> x * 2)
}
```

`F<_>` stands for a type that itself takes one parameter. This form is meant for libraries, and application code rarely needs it.
