---
title: "Run it on the GPU"
description: "Fill an array on the GPU if one exists, otherwise on the CPU."
group: "Speed"
order: 3
---

## Fill an array {#fill}

[gpufill](../../guide/gpufill.vyrn)

`device.fill(1000, f)` returns the array `[f(0), f(1), ..., f(999)]`. `Gpu.open()` is `None` on a machine without a GPU, and the `??` then falls back to `Cpu.threads()`, which divides the 1,000 calls between the processor's cores.

The other two operations on a device take an array. `device.map(xs, f)` returns `f(x)` for each element `x` of `xs`, and `device.reduce(xs, 0, (a, b) -> a + b)` returns the sum of `xs`.

## When the GPU is faster {#faster}

The 1,000 squares above run faster on the CPU. Each call on the GPU has a fixed cost of about half a millisecond, plus the time to copy the result back, and a function has to do more work than that to come out ahead. The table shows times in milliseconds on an RTX 3060 and a Ryzen 5 9600X:

| Work | Elements | GPU | 12 threads | 1 thread |
|---|---|---|---|---|
| 200 loop turns for each element | 16,000 | 0.6 | 0.4 | 1.2 |
| the same | 4,000,000 | 4 | 49 | 371 |
| one multiplication and one addition | 4,000,000 | 4.3 | 10.7 | 5.1 |
| `reduce` that adds | 4,000,000 | 22 | 13 | 0.5 |

The GPU built into the same Ryzen was slower than its 12 threads on the second row. To compare the two on your machine, run the program a second time with `VYRN_GPU=off`.

## What the function can contain {#kernel}

A function passed to `fill`, `map` or `reduce` can compute with integers, `Bool` and `Float32`, and read arrays of these types. `Float64` is not supported. Code that allocates memory, such as building a string or an array, is a compile error:

```console
$ vyrn check site/refused/gputext.vyrn
site/refused/gputext.vyrn:10:0: `fill` takes a `f` whose effects are at most `trap`, and the function given here also has `alloc`; the lambda calls `digits` at line 10, which allocates at line 5 via `toString`
  fix: do that work before or after the call, or give a parameter passed on here an `effects` clause of its own
```

A `while` loop is also an error unless the compiler can prove that it ends. A `for` loop over a range, such as `for turn in 0..200`, always passes this check.

An index out of bounds inside the function stops the program with the usual index error.

## Float32 {#floats}

Some GPU drivers round `Float32` differently from the CPU. For this reason a function that computes `Float32` needs a `FloatGpu`, and passing one to a `Gpu` is a compile error. `FloatGpu.open()` returns `None` if the driver does not guarantee the CPU's rounding.

Use `--native-float` when a different last digit is acceptable. In a program built with it, `FloatGpu.open()` skips the check of the driver.

## Pick a GPU {#device}

The GPU is reached through its Vulkan driver, which has to be installed. These environment variables change which GPU is used:

- `VYRN_GPU=off` makes `Gpu.open()` return `None`.
- `VYRN_GPU=Radeon` selects the GPU whose name contains `Radeon`.
- `VYRN_GPU_LOG=1` prints the device that ran each call.
