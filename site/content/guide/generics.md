---
title: "Generics"
description: "One function or type for many types, limits on what it accepts, and sizes that are part of the type."
group: "Abstractions"
order: 3
---

## Type parameters {#generics}

`fn first<T>(xs: Array<T>)` works for every `T`. The call decides what `T` is, so you rarely write it. A body can do with a `T` only what its bound allows.

[numeric](../../guide/numeric.vyrn)

`Num` is all the arithmetic a number has, and `Ord` is comparison. `String` has `Ord`, so `largest` works on words too.

The compiler makes a separate function for each type, with no lookup at run time. The price is a larger program when you use many types.

## Generic types {#types}

A type takes parameters too: `type Pair<A, B> = { first: A, second: B }`. The [tree](/guide/unions.html#recursive) in Unions and match is one. `impl<T> Show for Box<T>` implements a protocol for all of them.

## Sizes in types {#constants}

A parameter bounded by an integer type is a number, fixed while the program compiles.

[sizes](../../guide/sizes.vyrn)

`Recent<Int64, 3>` and `Recent<Int64, 8>` are two types, and passing one for the other is an error. A size can be a sum, such as `SmallArray<T, N + 1>`, and a parameter can have a default: `type Pool<T, N: UInt32 = 64>`.

## Containers in general {#constructors}

`map` works on an array, an `Option`, a `Result` and a stream. The protocol behind it, `Mappable`, is about the container and not about what is inside. `fn double<F<_>: Mappable>(xs: consume F<Int64>)` accepts all of them. You need this only when you write a library.
