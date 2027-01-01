# std/gpu

The machine's GPU as a device, with the results the CPU gives.

## NoFloats

```vyrn
type NoFloats = {  }
```

What a GPU is opened for that computes no float.

## Gpu

```vyrn
type Gpu<F = NoFloats> = { id: Int64 }
```

A GPU for kernels of integers, `Bool` and the float types `F`, one type or a tuple of them. It
computes them as the CPU does: its driver promises to keep subnormals and signed zeros and to
round to nearest even. `Gpu` alone computes no float.

## Device

```vyrn
type Device<F = NoFloats> = Gpu<F> | Cpu
```

A GPU if the machine has one, otherwise the CPU's threads.

## Gpu.runs

```vyrn
fn Gpu.runs<F, A>(f: A effects trap) -> Bool
```

Whether such a GPU can run `f`, alone or called by a kernel: `where Gpu.runs(f)` after the
result type of `f` says so to its readers, and the compiler refuses a change that breaks it.

## Gpu.open

```vyrn
fn Gpu.open<F>() -> Option<Gpu<F>>
```

The machine's best GPU that computes `F` exactly, or its best GPU if the program was built
with `--set std/gpu/spirv.nativeFloat=true`; `None` if there is no such GPU.

## Gpu.all

```vyrn
fn Gpu.all<F>() -> Array<Gpu<F>>
```

Each GPU that `open` could give, the best first.

## Gpu.info

```vyrn
fn Gpu.info<F>(self: Gpu<F>) -> DeviceInfo
```

What its driver says of it.
