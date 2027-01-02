---
title: "Threads"
description: "Rules of std/parallel and of parallel loops in Vyrn: whose elements a turn may write, totals, and loops on a GPU."
group: "At the same time"
order: 2
---

## Jobs {#jobs}

`std/parallel` runs functions on several threads:

| Call | Result |
| --- | --- |
| `parallelMap(xs, f)` | `f` of each element, in order |
| `parallelFilter(xs, keep)` | the elements for which `keep` is true, in order |
| `parallelRuns(xs, size, work)` | `work` of each `size` elements, in order |
| `parallelReduce(xs, size, zero, f)` | each `size` elements joined by `f`, then those results |
| `parallelBoth(a, b)` | a `Pair` of two results |

- A job may allocate, loop and fail a check. It may not print, wait or read state.
- Elements and captured values are copied to the thread, and the result is copied back.
- If several jobs fail, the program reports the failure of the first one in order.
- `workers()` is the number of threads. The variable `VYRN_WORKERS` sets it. In a page, a generator and a job it is 1.

## Parallel loops {#parallel}

```vyrn
import { Cpu, Kernels } from "std/gpu/kernels"

fn move(cpu: Cpu, x: modify Array<Int64>, v: Array<Int64>) {
    parallel i in cpu.lanes(x.length) {
        x[i] += v[i]
    }
}
```

The body runs for each `i` from 0, several turns at once. The result is the same as with `for`.

For this, a turn may write only its own elements of an array from outside. The first write decides which these are:

| First write | Elements of a turn |
| --- | --- |
| `x[i + c]` | that one |
| `x[4 * i]` | 4 elements from `4 * i` |
| `x[i * w + k]` | `w` elements from `i * w` |

A turn may read arrays that the loop does not write, and its own elements of the others. Refused are:

- an access that could reach an element of another turn
- a write to another variable from outside, except a total
- a read of a whole array that the loop writes, also through a name from before the loop
- `break`, `return` and `?` that leave the loop
- output, module state, waits and other effects

## Totals {#totals}

All turns may add to one integer, also in an array or a record:

```vyrn
import { Cpu, Kernels } from "std/gpu/kernels"

fn count(cpu: Cpu, bytes: Array<UInt8>, counts: modify Array<Int64>) {
    parallel i in cpu.lanes(bytes.length) {
        counts[Int64(bytes[i])] += 1
    }
}
```

- `-=` works as well. So does one of `&`, `|` and `^` in all turns, as in `bits[k] = bits[k] | x`.
- A turn cannot read the total.
- A float cannot be a total, because its sum depends on the order.

## Writes checked at run time {#claimed}

`Claimed` accepts writes that the compiler cannot prove to be separate:

```vyrn
import { Claimed, Cpu, Kernels } from "std/gpu/kernels"

fn placed(cpu: Cpu, xs: Array<Int64>, to: Array<Int64>) -> Array<Int64> {
    let mut out = Claimed.of(xs.length, 0)
    parallel i in cpu.lanes(xs.length) {
        out[to[i]] = xs[i]
    }
    return out.take()
}
```

- `Claimed.of(n, v)` has `n` elements with the value `v`. They cannot own memory, as a `String` does.
- A turn may write any element and read none.
- `take()` gives the array. If an element was written twice, it stops the program.

## Loops inside loops {#nested}

All turns of an inner loop end before the next statement starts. So a group of turns can write its results in one inner loop and read them in the next one. This works on a CPU only.

## On a GPU {#gpu}

```vyrn
import { Gpu } from "std/gpu"
import { Cpu, Kernels } from "std/gpu/kernels"

fn main() -> Int64 {
    let dev = Gpu.open() ?? Cpu.threads()
    let mut x = [1, 2, 3]
    await parallel i in dev.lanes(x.length) {
        x[i] = x[i] * 10
    }
    return x[2]
}
```

- A loop that may run on a GPU needs `await`. Other tasks may run during it.
- Its elements are integers or `Bool`, or `Float32` on a `Gpu<Float32>`. It allocates nothing and uses no `let mut` of a module.
- These limits apply also if the machine has no GPU.
- The arrays are copied to the GPU, and the written ones back. A `DeviceArray` is there already: outside of a loop, `await a.get(i)` and `await a.toArray()` read it.
- If a turn fails a check, the results are dropped and the program stops.

## What it costs {#cost}

- The first turns run on the calling thread. Other threads start only if enough work is left.
- If a turn allocates or calls a recursive function, the elements are copied to the threads and back.
- `x[i] += v[i]` over 4,000,000 numbers takes a third of the time on 4 threads.
