---
title: "Four numbers at once"
description: "Compute on two or four numbers at once with vector types."
group: "Speed"
order: 4
---

## A vector value {#vectors}

This function multiplies two arrays element by element and adds up the products:

[simddot](../../guide/simddot.vyrn)

An `F32x4` holds four `Float32` values, and `x * y` multiplies the four pairs in one instruction. `lane(0)` to `lane(3)` read the single values. The arrays have five elements, and the second loop handles the one left over after a group of four.

## Types {#types}

| Type | Contents |
| --- | --- |
| `F32x4` | four `Float32` |
| `F64x2` | two `Float64` |
| `I32x4` | four `Int32`, with bit operators and without division |

A comparison of two vectors returns a mask with one yes or no for each lane, which `anyTrue()` and `allTrue()` turn into a `Bool`. The types work on all targets, including the browser. [std/simd](/docs/std/simd.html) lists the methods.

## Is it worth it {#measure}

Write the plain loop first and find the slow part with the [profiler](/guide/profiling.html). Then compare both versions in a [benchmark](/tooling/testing.html#bench). A vector version is longer, and errors in its last few elements are easy to miss in tests.
