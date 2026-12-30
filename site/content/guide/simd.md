---
title: "Many numbers at once"
description: "Compute on up to 64 numbers at once with vector types."
group: "Speed"
order: 4
---

## A vector value {#vectors}

This function multiplies two arrays element by element and adds up the products:

[simddot](../../guide/simddot.vyrn)

1. `fn dot<N: UInt32>` The caller chooses how many numbers to take at once.
2. `Simd<Float32, N>.splat(0.0)` `N` `Float32` values, all 0.
3. `let x = Simd<Float32, N>.load(a, i)` The next `N` elements.
4. `sum += x * y` Multiplies `N` pairs at once.
5. `sum.total()` Adds the `N` values.
6. `while i < a.length` The elements left over after the last full group.
7. `dot<4>(a, b)` Four numbers at once.

## Types {#types}

| Type | Contents |
| --- | --- |
| `Simd<Float32, 4>` | four `Float32` |
| `Simd<Float64, 2>` | two `Float64` |
| `Simd<Int32, 8>` | eight `Int32` |
| `Simd<UInt8, 64>` | sixty-four `UInt8` |

`Simd<T, N>` takes any number type, and its `N` numbers fill 16, 32 or 64 bytes. Integers have bit operators and no division.

If you use one type often, give it a short name: `type Vec4 = Simd<Float32, 4>`.

A comparison of two vectors returns a mask with one yes or no for each number. `anyTrue()` and `allTrue()` turn it into one answer.

`mask.select(a, b)` takes each number from the first vector if the mask says yes, otherwise from the second.

Vectors work on all targets, including the browser. [std/simd](/docs/std/simd.html) lists the methods.

## Is it worth it {#measure}

Write the plain loop first and find the slow part with the [profiler](/guide/profiling.html). Then compare both versions in a [benchmark](/tooling/testing.html#bench), with a few sizes.

On one server, 256 calls of `dot` with 4,096 numbers took:

| Version | Time |
| --- | --- |
| plain loop | 1.28 ms |
| `dot<4>` | 0.34 ms |
| `dot<16>` | 0.16 ms |

A vector version is longer, and errors in its last few elements are easy to miss in tests.
