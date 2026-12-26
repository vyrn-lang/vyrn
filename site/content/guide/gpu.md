---
title: "Run it on the GPU"
description: "Fill an array with one function of the index, on the GPU where there is one and on the CPU where there is not."
group: "Speed"
order: 3
---

## Fill an array {#fill}

`device.fill(n, f)` computes `f(0)` to `f(n - 1)` and returns them as an array. `f` is ordinary Vyrn, with no second language and no copy commands.

[gpufill](../../guide/gpufill.vyrn)

```
$ vyrn run site/guide/gpufill.vyrn
6171 takes 261 steps
```

`Gpu.open()` is `None` on a machine with no GPU, and then the CPU's threads do the work. The answer is the same.

## What a kernel may hold {#kernel}

The function on the GPU, the kernel, works with integers, `Bool`, `Float32` and arrays of them that it only reads. It has no strings, no allocation and no `Float64`, and every loop must have an end the compiler can see. A function that breaks a rule is refused with the reason. `vyrn why --cost file.vyrn` says for each function whether it can be a kernel.

A failed check, such as an index out of bounds, stops the program with the same message as on the CPU.

## Float32 {#floats}

Use `FloatGpu` when the kernel computes `Float32`. It opens only where the driver promises the CPU's results, bit for bit. If small differences are fine for your program, build with `--native-float` and it opens on every GPU.

## Choose a device {#device}

The GPU is reached through Vulkan. `VYRN_GPU=off` uses none, `VYRN_GPU=<part of its name>` picks one, and `VYRN_GPU_LOG=1` prints what ran where.

`vyrn build --target spirv` writes the kernels as a file for a host program of your own.
