# std/spirv

A translator to SPIR-V, the form a Vulkan device takes a kernel in.

The module has one entry point, `main`. Lane `i` runs the function with the first lane plus
`i` as its last parameter. Descriptor set 0 holds the slots at binding 0, the results at
binding 1 if the function answers a value, and then each array. A slot is 8 bytes: one per
parameter, where an array's is its length and the last is the first lane, then the number of
lanes, then a word a lane makes 1 where it fails a check. `Gpu` of `std/gpu` runs it.

A kernel has two forms, each after its number of words. A device without integers of 64 bits,
or without arrays of 8 or 16, runs the second, which computes the same with integers of 32.

[`shaders`](#shaders) writes the two shaders of a pipeline of `std/scene` instead.

## spirv

```vyrn
fn spirv(code: CheckedCode) -> Translation
```

The module of a kernel of integers and `Bool`. One with a `Float32` is refused.

## floatSpirv

```vyrn
fn floatSpirv(code: CheckedCode) -> Translation
```

The module of a kernel that may compute `Float32`. A device runs it if it keeps subnormals
and signed zeros and rounds to nearest even. Under `--set std/spirv.nativeFloat=true` any device may.

## shaders

```vyrn
fn shaders(code: CheckedCode) -> Translation
```

The forms of a pipeline of `std/scene`, for `scene.c`, as [`spirv`](#spirv) has those of a kernel. A GPU
rounds a `Float32` in a shader in its own way, so two GPUs may draw a pixel a little differently.
