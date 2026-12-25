# Devices: a GPU, an NPU or CPU threads as a value

Decided by Max on 2026-12-25. Built so far: one Vulkan host, and `Kernels` with
`fill` on `Gpu`, `FloatGpu` and `Cpu.threads()` (`std/kernels`, `std/gpu`). `map`
and `reduce` wait for a measurement of `fill`. Everything under "Not built" waits
for a program that needs it and a measurement.

## A device is a value, and a protocol is what it can do

```vyrn
protocol Kernels { fill, map, reduce }      // Gpu, FloatGpu, Cpu.threads()
protocol Tensors { matmul, conv, .. }       // Npu, Gpu, Cpu
protocol Digest  { sha256, .. }             // a hashing ASIC, Cpu

let dev = Gpu.open() ?? Cpu.threads()
let weights = dev.fill(1000000, i -> weigh(xs, k, i))
```

- Code asks for the protocol it needs: `fn infer<D: Tensors>(dev: D, ..)`. A
  device that lacks it is refused at the call, and the message names the
  protocol. Nothing in the compiler names a device.
- `open` answers an `Option`, and the program writes its fallback with `??`.
  Nothing falls back by itself. A chain is one type with the protocols that all
  its members have.
- A device's impl lives in std or in a library, over its host API: Vulkan,
  Metal, WebGPU, WebNN, CUDA, DirectML. It is an external boundary.
- `VYRN_GPU_LOG=1` says which device ran each call.

## What a kernel may run

The effect judgment decides, with one rule for every device: no allocation, no
I/O, no unknown function value, bounded loops. A capture is read-only for the
whole kernel, and one the function writes is refused. An element is any plain
data, stated by a protocol. A refusal names the reason, the line and the call
chain: "`weigh` allocates at line 12 via `Array.push`". A device picked at run
time holds a function to the rules of every device it may be.

## Results

A type gives one result on every device. `Int64` and narrower integers do so on
Vulkan. `Float32` does where the driver promises to keep subnormals and signed
zeros and to round to nearest even, and only such a GPU runs a kernel of it.
`--native-float` gives that up for a build. A GPU may run integers exactly and
not `Float32`, so there are two to open: `FloatGpu.open()` is `None` where the
driver does not promise it, and a `Float32` kernel on a `Gpu` is refused by
`vyrn check` (proposed, open to Max). A reduction has a fixed order, or a
reduction of floats is refused until it has one. Precision is the element's
type, `Tensor<Float16>`, and nothing converts down unasked.

## What the language has, and lacks

Tried on 2026-12-25 with a `Kernels` protocol whose `fill` is generic and takes
a lambda:

- A device as a record with `impl Kernels for Gpu` and `for Cpu`, and
  `fn use<D: Kernels>(d: D)`: works.
- `Gpu.open() ?? Cpu.threads()`: with `type Device = Gpu | Cpu` declared, the two
  join to `Device`. With no such declaration they are refused as differing
  types.
- `Device` as a `Kernels`: `impl Kernels for Device {}` gives it each member's own
  `fill` (`examples/unionimpls.vyrn`). Written that day for this.
- A bound on a `fn` parameter: `effects trap` admits no allocation, no I/O, no
  module state and no unbounded loop, and its refusal names the chain of calls.
  By its rule a failed check, such as an index out of bounds, is no effect: a
  lane that fails one says so, and the CPU runs the lanes in order to report the
  first, as `std/par` does. A protocol's member may state a bound:
  `fill<T>(self, n: Int64, f: fn(Int64) -> T effects trap)`. An impl has it too, and may admit more for its own callers, so
  `Cpu.threads()` alone may take a function that allocates, and a `Device` takes
  what every device can run.

## Open

- A record as an element. A kernel holds integers, `Bool`, `Float32` and `read`
  arrays of them, and `vyrn check` refuses any other function by its calls and
  line.

## Not built

`Npu` and `Tensors`, `Digest` and other fixed-function protocols, and every host
API but Vulkan.
