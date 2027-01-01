# std/gpu/spirv

A translator to SPIR-V, the form a Vulkan device takes a kernel in.

The module has one entry point, `main`. Lane `i` runs the function with the first lane plus
`i` as its last parameter. Descriptor set 0 holds the slots at binding 0, the results at
binding 1 if the function answers a value, and then each array. A slot is 8 bytes: one per
parameter, where an array's is its length and the last is the first lane, then the number of
lanes, then a word a lane makes 1 where it fails a check. `Gpu` of `std/gpu` runs it.

A kernel has two forms, each after its number of words. A device without integers of 64 bits,
or without arrays of 8 or 16, runs the second, which computes the same with integers of 32.
A kernel for a GPU that computes `Float16` has two more forms before them, which use the
device's own instructions for it. The others compute a `Float16` as `std/narrow-numbers` does.
A matrix product has one form before them, for a device with a matrix unit.

[`shaders`](#shaders) writes the two shaders of a pipeline of `std/graphics/scene` instead.

## matrixProduct

```vyrn
fn matrixProduct(code: CheckedCode) -> Translation
```

The forms of `code`, element `at` of a matrix product of `std/gpu`, with one before them that a
device with a matrix unit runs. `code` takes both matrices, `inner`, the columns and `at`.

## spirv

```vyrn
fn spirv(code: CheckedCode) -> Translation
```

The forms of the kernel `code`, the fastest first. A device runs the first whose capabilities
it has, and every device has those of the last. A `Float32` and the arithmetic of a `Float16`
are refused, unless `translated<T>` names it: `T` is the type or a tuple with it. A device runs such a kernel if
it keeps subnormals and signed zeros and rounds to nearest even. Under
`--set std/gpu/spirv.nativeFloat=true` any device may.

## shader

```vyrn
fn shader(code: CheckedCode) -> Translation
```

Whether a shader may be or call the function `code`, which `std/graphics/scene` asks. Its arguments are what
a corner or a pixel gets, so any number of them fits. The bytes are empty.

## shaders

```vyrn
fn shaders(code: CheckedCode) -> Translation
```

The forms of a pipeline of `std/graphics/scene`, for `scene.c`, as [`spirv`](#spirv) has those of a kernel. A GPU
rounds a `Float32` in a shader in its own way, so two GPUs may draw a pixel a little differently.
