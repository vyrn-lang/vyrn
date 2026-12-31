# std/gpu

The machine's GPU as a device, with the results the CPU gives.

## FloatGpu

```vyrn
type FloatGpu<F> = { id: Int64 }
```

A GPU for kernels of integers, `Bool` and the float types `F`, one type or a tuple of them. It
computes them as the CPU does: its driver promises to keep subnormals and signed zeros and to
round to nearest even.

## NoFloats

```vyrn
type NoFloats = {  }
```

What a GPU is opened for that computes no float.

## Gpu

```vyrn
type Gpu = FloatGpu<NoFloats>
```

A GPU for kernels of integers and `Bool`.

## FloatDevice

```vyrn
type FloatDevice<F> = FloatGpu<F> | Cpu
```

A GPU that computes `F` exactly, or the CPU's threads.

## Device

```vyrn
type Device = FloatDevice<NoFloats>
```

A GPU if the machine has one, otherwise the CPU's threads.

## FloatGpu.open

```vyrn
fn FloatGpu.open<F>() -> Option<FloatGpu<F>>
```

The machine's best GPU that computes `F` exactly, or its best GPU if the program was built
with `--set std/spirv.nativeFloat=true`; `None` if there is no such GPU.

## FloatGpu.all

```vyrn
fn FloatGpu.all<F>() -> Array<FloatGpu<F>>
```

Each GPU that `open` could give, the best first.

## FloatGpu.info

```vyrn
fn FloatGpu.info<F>(self: FloatGpu<F>) -> DeviceInfo
```

What its driver says of it.
