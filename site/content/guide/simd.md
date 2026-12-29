---
title: "Four numbers at once"
description: "Compute on two or four numbers at once with vector types."
group: "Speed"
order: 4
---

## A vector value {#vectors}

This function multiplies two arrays element by element and adds up the products:

[simddot](../../guide/simddot.vyrn)

1. `F32x4.splat(0.0)` Four `Float32` values, all 0.
2. `let x = F32x4` The next four elements.
3. `sum += x * y` Multiplies four pairs in one instruction.
4. `sum.lane(0)` Reads a single value.
5. `while i < a.length` The elements left over after the last group of four.

## Types {#types}

| Type | Contents |
| --- | --- |
| `F32x4` | four `Float32` |
| `F64x2` | two `Float64` |
| `I32x4` | four `Int32`, with bit operators and without division |

A comparison of two vectors returns a mask with one yes or no for each lane. `anyTrue()` and `allTrue()` turn it into one answer.

The types work on all targets, including the browser. [std/simd](/docs/std/simd.html) lists the methods.

## Is it worth it {#measure}

Write the plain loop first and find the slow part with the [profiler](/guide/profiling.html). Then compare both versions in a [benchmark](/tooling/testing.html#bench). A vector version is longer, and errors in its last few elements are easy to miss in tests.
