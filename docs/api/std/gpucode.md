# std/gpucode

The translators of `std/gpu`: what its devices run is SPIR-V.

## kernel

```vyrn
fn kernel(code: CheckedCode) -> Translation
```

The kernel `code`, as `spirv` writes it.

## matrixKernel

```vyrn
fn matrixKernel(code: CheckedCode) -> Translation
```

An element of a matrix product, as `matrixProduct` writes it.
