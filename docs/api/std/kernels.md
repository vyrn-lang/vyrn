# std/kernels

A device that runs one function over many indexes, and the CPU's threads as one.

## Kernels

```vyrn
protocol Kernels { fn fill(self, Int64, fn(Int64) -> T effects trap) -> Array<T> }
```

A device that computes an array by one function of the index. Each device
gives the same array.

### `fn fill(self, Int64, fn(Int64) -> T effects trap) -> Array<T>`

`f` of each index from 0 up to `n`, in order.

## Cpu

```vyrn
type Cpu = { count: Int64 }
```

The CPU as a device.

## Cpu.threads

```vyrn
fn Cpu.threads() -> Cpu
```

The CPU's threads: as many as the host runs jobs on, and one where it runs none.
