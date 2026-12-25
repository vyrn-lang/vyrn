# std/gpu

The machine's GPU as a device, with the results the CPU gives.

## Gpu

```vyrn
type Gpu = { id: Int64 }
```

A GPU for kernels of integers and `Bool`.

## FloatGpu

```vyrn
type FloatGpu = { id: Int64 }
```

A GPU that also computes `Float32` as the CPU does: its driver promises to
keep subnormals and signed zeros and to round to nearest even.

## Device

```vyrn
type Device = Gpu | Cpu
```

A GPU where the machine has one, or the CPU's threads.

## FloatDevice

```vyrn
type FloatDevice = FloatGpu | Cpu
```

A GPU that computes `Float32` exactly, or the CPU's threads.

## Gpu.open

```vyrn
fn Gpu.open() -> Option<Gpu>
```

The machine's GPU; `None` where it has none.

## FloatGpu.open

```vyrn
fn FloatGpu.open() -> Option<FloatGpu>
```

The machine's GPU where its driver promises exact `Float32`, or where the
program was built with `--native-float`.
