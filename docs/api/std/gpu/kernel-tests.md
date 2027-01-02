# std/gpu/kernel-tests

Shared kernels that test a device: each gives what the CPU gives, or its name is returned.

They use each step of a `CheckedCode`, so a library that translates one for another
target runs them on it:

```vyrn
for line in await integerKernels(dev) { print(line) }
```

## integerKernels

```vyrn
fn integerKernels<D: Kernels>(dev: D) -> Array<String>
```

The kernels with no `Float32` whose results on `dev` are not the CPU's, each with its first
wrong lane. Empty if `dev` is right.

## floatKernels

```vyrn
fn floatKernels<D: Kernels>(dev: D) -> Array<String>
```

The kernels of `Float32` whose results on `dev` are not the CPU's, each with its first wrong
lane. Subnormals are apart, in [`subnormalKernels`](#subnormalkernels).

## subnormalKernels

```vyrn
fn subnormalKernels<D: Kernels>(dev: D) -> Array<String>
```

The kernels of `Float32` that read or make a subnormal and whose results on `dev` are not
the CPU's. A device that takes a subnormal as zero has some.
