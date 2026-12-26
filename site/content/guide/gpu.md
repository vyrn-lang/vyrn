---
title: "Run it on the GPU"
description: "Fill an array on the GPU if one exists, otherwise on the CPU."
group: "Speed"
order: 3
---

## Fill an array {#fill}

[gpufill](../../guide/gpufill.vyrn)

`device.fill(1000, f)` returns the array `[f(0), f(1), ..., f(999)]`. If the machine has no GPU, `Gpu.open()` is `None` and `??` picks the CPU's threads. The result is the same.

A device has two more functions. `map(xs, f)` calls `f` on each element of an array, and `reduce(xs, 0, (a, b) -> a + b)` adds one up.

## When the GPU is faster {#faster}

The squares above are not worth a GPU. Starting it and copying the result back takes about a millisecond, so it needs many elements with a lot of work in each. These are times in milliseconds, on an RTX 3060 and a Ryzen 5 9600X:

| Work | Elements | GPU | 12 threads | 1 thread |
|---|---|---|---|---|
| 200 loop turns for each element | 16,000 | 0.6 | 0.4 | 1.2 |
| the same | 4,000,000 | 4 | 49 | 371 |
| one multiplication and one addition | 4,000,000 | 4.3 | 10.7 | 5.1 |
| `reduce` that adds | 4,000,000 | 22 | 13 | 0.5 |

A GPU inside the processor gains less: the one in this Ryzen was slower than the 12 threads in the second row. To compare on your machine, run the program once as it is and once with `VYRN_GPU=off`.

## What the function may do {#kernel}

It can compute with integers, `Bool` and `Float32`, and read arrays of them. It cannot allocate memory, so it cannot build a string or an array. `Float64` is not supported. The compiler checks this:

```console
$ vyrn check site/refused/gputext.vyrn
site/refused/gputext.vyrn:10:0: `fill` takes a `f` whose effects are at most `trap`, and the function given here also has `alloc`; the lambda calls `digits` at line 10, which allocates at line 5 via `toString`
  fix: do that work before or after the call, or give a parameter passed on here an `effects` clause of its own
```

A `while` loop is refused too, unless the compiler can see that it ends. Use `for turn in 0..200` and an `if` inside it.

An index out of bounds stops the program with the same message as on the CPU.

## Float32 {#floats}

GPUs can round `Float32` differently from the CPU. `FloatGpu.open()` gives you the GPU only if its driver promises the same results as the CPU. If a different last digit does not matter, build with `--native-float`, and `FloatGpu` opens on every GPU.

A `Gpu` refuses a function that computes `Float32`.

## Pick a GPU {#device}

The GPU needs a Vulkan driver. Three environment variables help:

- `VYRN_GPU=off` uses the CPU.
- `VYRN_GPU=Radeon` uses the GPU with that text in its name.
- `VYRN_GPU_LOG=1` prints which device ran each call.
