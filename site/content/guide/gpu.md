---
title: "Run it on the GPU"
description: "Fill an array on the GPU if one exists, otherwise on the CPU."
group: "Speed"
order: 3
---

## Fill an array {#fill}

[gpufill](../../guide/gpufill.vyrn)

1. `Gpu.open()` The GPU, or `None` on a machine without one. `Cpu.threads()` is the replacement.
2. `await` Waits for the result. Other tasks of the program run meanwhile.
3. `device.fill` Calls the function with 0, 1, 2 and so on up to 999, and stores the results in order.

[The program is the same with and without a GPU](../../pictures.von#fill)

## Work on an array {#map}

`map` and `reduce` take an array that already exists:

[gpumap](../../guide/gpumap.vyrn#gpufill)

1. `device.map` Calls the function with each element. The result has one number for each square.
2. `device.reduce` Combines all elements into one value, here their sum. `0` is the sum of an empty array.

## Fill an array of records {#records}

The function can also return a record:

[gpurecord](../../guide/gpurecord.vyrn#gpufill)

1. `Colour` A record of numbers. Its fields can be integers, `Bool`, `Float32` and other records.
2. `device.fill` Returns an `Array<Colour>` with one record for each pixel.

## When the GPU is faster {#faster}

A GPU wins when each element takes a lot of work and there are many elements. Each call has a fixed cost of about half a millisecond, plus the time to copy the result back.

[Shorter is faster. Each group has its own scale. RTX 3060 and Ryzen 5 9600X](../../pictures.von#gpu-times)

The 1,000 squares above are faster on the CPU. To compare the two on your machine, run a program a second time with `VYRN_GPU=off`.

## Go on while the GPU works {#start}

`start` returns at once, and the program waits for the result later:

[gpustart](../../guide/gpustart.vyrn#gpufill)

1. `device.start` Hands the work to the GPU. On the CPU, the work is done when `start` returns.
2. `await running.finish()` Waits for the GPU and returns the array.

## Multiply matrices {#matmul}

`matmul` multiplies two matrices of `Int8`, the numbers of a quantized AI model:

[gpumatmul](../../guide/gpumatmul.vyrn#gpufill)

1. `device.send` Copies an array to the GPU, where it can be used many times.
2. `3` The size both matrices share: the columns of `weights` and the rows of `input`. Each array holds its rows one after another.
3. `await product.toArray()` Copies the product back, an array of `Int32`.

A GPU with a matrix unit uses it, with the same result.

## Use several GPUs {#several}

`Gpu.all()` returns every GPU of the machine, the fastest kind first. `DeviceGroup.of` combines them into one device:

[gpuall](../../guide/gpuall.vyrn#gpufill)

1. `<D: Kernels>` Accepts one GPU, a group and the CPU.
2. `Gpu.all()` Each GPU can also be used by itself, with a `start` of its own.
3. `DeviceGroup.of(gpus)` Splits each call between the GPUs. A faster GPU computes more of the elements.

Each GPU receives its own copy of the arrays that the function reads. Several GPUs therefore help when each element takes a lot of work.

## Read what a GPU is {#info}

`gpu.info()` returns what the driver reports about one GPU:

[gpuinfo](../../guide/gpuinfo.vyrn)

1. `info.kind` Is `"discrete"`, `"integrated"`, `"virtual"`, `"software"` or `"other"`.
2. `info.largestArray` The largest array, in bytes, that a function can read or return on this GPU.
3. `info.memory` Is `None` if the driver does not report it.

A call with a larger array stops the program, and the error names the size and the limit.

## What the function can contain {#kernel}

The compiler checks each function that is passed to a device:

| Allowed | A compile error |
| --- | --- |
| integers, `Bool`, `Float32` | `Float64` |
| records, unions and fixed arrays of these, such as `Option<Int64>` and `Array<Float32, 4>` | a record or a union with a `String` or an array in it, an `Option` of a record |
| reading an array of these | building a string or an array |
| `for turn in 0..200` | a `while` loop the compiler cannot prove to end |

This function builds a string:

```console
$ vyrn check site/refused/gputext.vyrn
site/refused/gputext.vyrn:10:0: `fill` takes a `f` whose effects are at most `trap`, `lane`, and the function given here also has `alloc`; the lambda calls `digits` at line 10, which allocates at line 5 via `toString`
  fix: do that work before or after the call, or give a parameter passed on here an `effects` clause of its own
```

An index out of bounds inside the function stops the program with the usual index error.

## Keep a function ready for the GPU {#promise}

A `where` clause after the result type states that a GPU can run the function:

[gpupromise](../../guide/gpupromise.vyrn#gpufill)

1. `where Gpu.runs(square)` Is checked at compile time, without a GPU. The function still runs on the CPU too.

A later change that a GPU cannot run is an error at the function:

```console
$ vyrn check site/refused/gpupromise.vyrn
site/refused/gpupromise.vyrn:3:0: `square` breaks its `where` clause: a device cannot run `square`: it has a `Float64`, which no kernel holds, at line 4
```

`Gpu<Float32>.runs` is the check for a function that computes with `Float32`.

## Float32 {#floats}

Some GPU drivers round `Float32` differently from the CPU. A function that computes with it therefore needs a GPU opened for it:

- `Gpu.open<Float32>()` returns `None` if the driver does not guarantee the CPU's rounding.
- `vyrn build --set std/gpu/spirv.nativeFloat=true` skips that check. Use it when a different last digit is acceptable.

## Pick a GPU {#device}

The GPU needs an installed driver for Vulkan 1.2 or later. Environment variables select it:

| Variable | Effect |
| --- | --- |
| `VYRN_GPU=off` | `Gpu.open()` returns `None` |
| `VYRN_GPU=Radeon` | uses only GPUs whose name contains `Radeon` |
| `VYRN_GPU_SHARE=0` | copies each array, even if the GPU can read the program's memory |
| `VYRN_GPU_LOG=1` | prints the device that ran each call |

## Use the GPU in a web page {#web}

The same program runs its integer kernels on the GPU in a web page, through WebGPU. Serve `vyrn-gpu.js` beside `wasi-min.js`.

If the browser has no WebGPU, `Gpu.open()` returns `None`.

WebGPU does not guarantee the CPU's rounding, so `Gpu.open<Float32>()` always returns `None` in a page.
