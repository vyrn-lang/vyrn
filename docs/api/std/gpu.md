# std/gpu

The machine's GPU as a device, with the results the CPU gives.

## Gpu

```vyrn
type Gpu = { id: Int64 }
```

A GPU for kernels of integers and `Bool`, or a group of them that runs each kernel together.

## FloatGpu

```vyrn
type FloatGpu = { id: Int64 }
```

A GPU, or a group of them, that also computes `Float32` as the CPU does: its driver promises to
keep subnormals and signed zeros and to round to nearest even.

## Device

```vyrn
type Device = Gpu | Cpu
```

A GPU if the machine has one, otherwise the CPU's threads.

## FloatDevice

```vyrn
type FloatDevice = FloatGpu | Cpu
```

A GPU that computes `Float32` exactly, or the CPU's threads.

## Gpu.open

```vyrn
fn Gpu.open() -> Option<Gpu>
```

The machine's best GPU; `None` if there is no GPU.

## Gpu.all

```vyrn
fn Gpu.all() -> Array<Gpu>
```

Each GPU of the machine, the best first.

## Gpu.of

```vyrn
fn Gpu.of(each: Array<Gpu> where value.length > 0) -> Gpu
```

The GPUs of `each` as one device. They share the lanes of each kernel, and a faster GPU
takes more of them. The results are those of one GPU.

## Gpu.name

```vyrn
fn Gpu.name(self: Gpu) -> String
```

The name its driver gives it.

## FloatGpu.open

```vyrn
fn FloatGpu.open() -> Option<FloatGpu>
```

The machine's best GPU whose driver promises exact `Float32`, or its best GPU if
the program was built with `--set std/spirv.nativeFloat=true`.

## FloatGpu.all

```vyrn
fn FloatGpu.all() -> Array<FloatGpu>
```

Each GPU that `open` could give, the best first.

## FloatGpu.of

```vyrn
fn FloatGpu.of(each: Array<FloatGpu> where value.length > 0) -> FloatGpu
```

The GPUs of `each` as one device, as `Gpu.of` gives it.

## FloatGpu.name

```vyrn
fn FloatGpu.name(self: FloatGpu) -> String
```

The name its driver gives it.
