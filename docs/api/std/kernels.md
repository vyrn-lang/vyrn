# std/kernels

A device that runs one function over many indexes, and the CPU's threads as one.

## Kernels

```vyrn
protocol Kernels { fn fill(self, n: Int64, f: fn(Int64) -> T effects trap) -> Array<T>; fn map(self, xs: Array<T>, f: fn(T) -> R effects trap) -> Array<R>; fn reduce(self, xs: Array<T>, zero: T, f: fn(T, T) -> T effects trap) -> T; fn keep(self, n: Int64, f: fn(Int64) -> T effects trap) -> DeviceArray<T>; fn start(self, n: Int64, f: fn(Int64) -> T effects trap) -> Started<T>; fn send(self, xs: consume Array<T>) -> DeviceArray<T>; fn reduceKept(self, xs: DeviceArray<T>, zero: T, f: fn(T, T) -> T effects trap) -> T; fn lanes(self, n: Int64) -> Turns }
```

A device that computes arrays by one function of an index or an element. Each
device gives the same results.

### `fn fill(self, n: Int64, f: fn(Int64) -> T effects trap) -> Array<T>`

`f` of each index from 0 up to `n`, in order.

### `fn map(self, xs: Array<T>, f: fn(T) -> R effects trap) -> Array<R>`

`f` of each element of `xs`, in order.

### `fn reduce(self, xs: Array<T>, zero: T, f: fn(T, T) -> T effects trap) -> T`

`xs` folded by `f` from `zero`: each run of 256 elements from its first,
then `zero` and those answers in order. So a rounding `f` gives one answer
on every device, and an associative `f` the fold of `xs`.

### `fn keep(self, n: Int64, f: fn(Int64) -> T effects trap) -> DeviceArray<T>`

`fill` whose elements stay on the device, for its next kernels to read.

### `fn start(self, n: Int64, f: fn(Int64) -> T effects trap) -> Started<T>`

`fill` that returns while the device runs: the program goes on, and `finish` gives the
elements. The CPU's threads, and a group of devices, are done when it returns.

### `fn send(self, xs: consume Array<T>) -> DeviceArray<T>`

`xs` on the device, so each kernel that reads it finds it there.

### `fn reduceKept(self, xs: DeviceArray<T>, zero: T, f: fn(T, T) -> T effects trap) -> T`

`reduce` of an array on the device, which stays there.

### `fn lanes(self, n: Int64) -> Turns`

The turns of a loop, from 0 up to `n`, for `parallel i in dev.lanes(n)`. A turn writes only
its own elements of an array from outside the loop, so the turns may run at once, and
the loop gives what it gives in order.

## Turns

```vyrn
type Turns = { count: Int64 where value <= 2147483648, jobs: Int64 }
```

The turns of a loop that may run at once: at most 2^31, so that an index computed from a
turn's number does not wrap.

## DeviceArray

```vyrn
type DeviceArray<T> = { xs: Array<T> }
```

An array a device holds. A kernel of that device reads it with no copy, and `a[i]`
or `toArray` elsewhere first copies it back, once. It never changes, so where its
elements are shows in the time alone.

## DeviceArray.toArray

```vyrn
fn DeviceArray.toArray<T>(consume self: DeviceArray<T>) -> Array<T>
```

The elements as an array of the program's, and the end of the device's hold.

## Started

```vyrn
type Started<T> = { xs: DeviceArray<T> }
```

The elements a kernel computes since its `start`.

## Started.finish

```vyrn
fn Started.finish<T>(consume self: Started<T>) -> Array<T>
```

The elements, once the kernel is done. If a lane failed a check, the program stops
here.

## Claimed

```vyrn
type Claimed<T> = { xs: Array<T>, marks: Array<UInt8>, writes: Int64 }
```

An array for a `parallel` loop whose turns write elements the compiler cannot prove to
be different ones: `out[to[i]] = x`. `take` then checks that no element was written
twice. A turn may not read it.

## Claimed.of

```vyrn
fn Claimed.of<T>(n: Int64, v: T) -> Claimed<T>
```

`n` elements, each `v` until one is written.

## Claimed.take

```vyrn
fn Claimed.take<T>(consume self: Claimed<T>) -> Array<T>
```

The elements, if none was written twice. Otherwise the program stops.

## reduceSize

```vyrn
fn reduceSize() -> Int64
```

How many elements a device folds in one run of `reduce`. The answer depends on
it if `f` rounds.

## reduceRuns

```vyrn
fn reduceRuns<T>(xs: Array<T>, from: Int64, out: consume Array<T>, f: fn(T, T) -> T effects alloc + trap + unbounded) -> Array<T>
```

Each run of `xs` from element `from` on folded by `f` from its first, after `out`.

## reduceEnd

```vyrn
fn reduceEnd<T>(runs: Array<T>, zero: T, f: fn(T, T) -> T effects alloc + trap + unbounded) -> T
```

The answers of the runs folded by `f` from `zero`: what `reduce` answers.

## Cpu

```vyrn
type Cpu = { count: Int64 }
```

The CPU as a device.

## Cpu.threads

```vyrn
fn Cpu.threads() -> Cpu
```

The CPU's threads: as many as the host runs jobs on, or one if the host runs no
jobs.
