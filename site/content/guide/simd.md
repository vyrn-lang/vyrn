---
title: "Four numbers at once"
description: "Vector types that compute on several numbers in one instruction, on every target."
group: "Speed"
order: 4
---

## A vector value {#vectors}

`F32x4` holds four `Float32`. Adding two of them adds all four pairs at once. `splat` repeats one number, and `lane(i)` reads one.

[simddot](../../guide/simddot.vyrn)

The second loop takes the numbers left over when the length is not a multiple of four.

## Types {#types}

- `F32x4`: four `Float32`.
- `F64x2`: two `Float64`.
- `I32x4`: four `Int32`. It has the bit operators and no division.

A comparison gives a mask, with a yes or no for each lane. `anyTrue()` and `allTrue()` read it.

They are plain values with no heap, and work in a browser and in a native program alike. The methods are in [std/simd](/docs/std/simd.html).

## Is it worth it {#measure}

Write the plain loop first and [measure it](/guide/profiling.html). A vector loop is longer and easier to get wrong, so keep it for the few lines where the time goes. A `bench` block compares the two.
