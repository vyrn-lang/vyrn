# std/gpu/kernels

A device that runs one function over many indexes, and the CPU's threads as one.

## Kernels

```vyrn
protocol Kernels { fn fill<T>(self, n: Int64, f: fn(Int64) -> T effects trap + lane) -> Array<T>; fn map<T, R>(self, xs: Array<T>, f: fn(T) -> R effects trap + lane) -> Array<R>; fn reduce<T>(self, xs: Array<T>, zero: T, f: fn(T, T) -> T effects trap) -> T; fn keep<T>(self, n: Int64, f: fn(Int64) -> T effects trap + lane) -> DeviceArray<T>; fn start<T>(self, n: Int64, f: fn(Int64) -> T effects trap + lane) -> Started<T>; fn send<T>(self, xs: consume Array<T>) -> DeviceArray<T>; fn reduceKept<T>(self, xs: DeviceArray<T>, zero: T, f: fn(T, T) -> T effects trap) -> T; fn reduceLanes<T>(self, n: Int64, of: fn(Int64) -> T effects trap + lane, zero: T, f: fn(T, T) -> T effects trap) -> T; fn lanes(self, n: Int64) -> Turns }
```

A device that computes arrays by one function of an index or an element. Each
device gives the same results.

### `fn fill<T>(self, n: Int64, f: fn(Int64) -> T effects trap + lane) -> Array<T>`

`f` of each index from 0 up to `n`, in order.

### `fn map<T, R>(self, xs: Array<T>, f: fn(T) -> R effects trap + lane) -> Array<R>`

`f` of each element of `xs`, in order.

### `fn reduce<T>(self, xs: Array<T>, zero: T, f: fn(T, T) -> T effects trap) -> T`

`xs` folded by `f` from `zero`: each 8 elements from their first, each
32 of those answers, and then `zero` and the answers so far in order. So a rounding
`f` gives one answer on every device, and an associative `f` the fold of `xs`.

### `fn keep<T>(self, n: Int64, f: fn(Int64) -> T effects trap + lane) -> DeviceArray<T>`

`fill` whose elements stay on the device, for its next kernels to read.

### `fn start<T>(self, n: Int64, f: fn(Int64) -> T effects trap + lane) -> Started<T>`

`fill` that returns while the device runs: the program goes on, and `finish` gives the
elements. The CPU's threads, and a group of devices, are done when it returns.

### `fn send<T>(self, xs: consume Array<T>) -> DeviceArray<T>`

`xs` on the device, so each kernel that reads it finds it there.

### `fn reduceKept<T>(self, xs: DeviceArray<T>, zero: T, f: fn(T, T) -> T effects trap) -> T`

`reduce` of an array on the device, which stays there.

### `fn reduceLanes<T>(self, n: Int64, of: fn(Int64) -> T effects trap + lane, zero: T, f: fn(T, T) -> T effects trap) -> T`

`reduce` of the values `of(0)` to `of(n - 1)`, each computed where it is folded, so no
array of them is made: `dev.reduceLanes(n, i -> xs[i] * ys[i], 0, (a, b) -> a + b)`.

### `fn lanes(self, n: Int64) -> Turns`

The turns of a loop, from 0 up to `n`, for `parallel i in dev.lanes(n)`, or
`await parallel i in dev.lanes(n)` if `dev` may be a GPU. A turn writes only
its own elements of an array from outside the loop, so the turns may run at once, and
the loop gives what it gives in order.

## Tensors

```vyrn
protocol Tensors { fn matmul(self, a: DeviceArray<Int8>, b: DeviceArray<Int8>, inner: Int64) -> DeviceArray<Int32> }
```

A device that multiplies matrices. A matrix is an array of its rows, one after another.

### `fn matmul(self, a: DeviceArray<Int8>, b: DeviceArray<Int8>, inner: Int64) -> DeviceArray<Int32>`

The product of `a`, whose rows have `inner` elements, and `b`, which has `inner` rows. Each
element of it is a sum of `inner` products that wraps to an `Int32`: up to 131,071 products
it never does.

## DeviceKind

```vyrn
type DeviceKind = "discrete" | "integrated" | "virtual" | "software" | "other"
```

How a device is attached to the machine: `"other"` if its driver does not say.

## DeviceInfo

```vyrn
type DeviceInfo = { name: String, kind: DeviceKind, largestArray: Int64, maker: Option<String>, driver: Option<String>, id: Option<String>, memory: Option<Int64>, freeMemory: Option<Int64> }
```

What a device says of itself. It says nothing about what a kernel may use: the device's type
does.

### `name: String`

The name its driver gives it.

### `largestArray: Int64`

The bytes of the largest array a kernel can read or return.

### `maker: Option<String>`

The company that made it; `None` if std does not know its number.

### `driver: Option<String>`

The driver and its version, as the driver writes them.

### `id: Option<String>`

A name that is the same after a restart, unless the card moved to another slot.

### `memory: Option<Int64>`

The bytes of its largest memory. An integrated device shares it with the CPU.

### `freeMemory: Option<Int64>`

The bytes of it the program may still take. Other programs change it.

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

An array a device holds. A kernel of that device reads `a[i]` with no copy. Elsewhere
`await a.get(i)` brings one element back and `await a.toArray()` all of them. The
turns of a `parallel` loop may write their own elements of it, and on its device these
stay there too. Where its elements are shows in the time alone.

## DeviceArray.get

```vyrn
fn DeviceArray.get<T>(self: DeviceArray<T>, i: Int64) -> T
```

Element `i`, which comes back by itself if the device alone has the array.

## DeviceArray.share

```vyrn
fn DeviceArray.share<T>(self: DeviceArray<T>) -> Result<SharedMemory, String>
```

Opens the array's memory to another graphics or compute API on the same GPU, such as
OpenGL, CUDA or a second user of Vulkan, which then reads and writes the elements with no
copy. The first call moves the array once to memory that can be shared. Later loops change
the elements in that memory. Nothing orders the two APIs: wait for the other one before a
kernel reads the array.

## DeviceArray.toArray

```vyrn
fn DeviceArray.toArray<T>(consume self: DeviceArray<T>) -> Array<T>
```

The elements as an array of the program's, and the end of the device's hold.

## SharedMemory

```vyrn
type SharedMemory = { handle: Int64, bytes: Int64, device: String }
```

Memory of a GPU that another API can open. Its elements lie as in an array of the program's.

### `handle: Int64`

A descriptor of a file, or on Windows a `HANDLE`. The API that opens it takes it over: call
`share` again for a second one.

### `bytes: Int64`

The bytes to open, which may be more than the elements take.

### `device: String`

The `id` of the GPU's `DeviceInfo`, by which the other API finds the same GPU.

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

How many elements a device folds in one run of `reduce`: it folds each 8 of them from their
first, and then the answers in order. The answer depends on it if `f` rounds.

## reduceRuns

```vyrn
fn reduceRuns<T>(xs: Array<T>, from: Int64, out: consume Array<T>, f: fn(T, T) -> T effects alloc + trap + unbounded) -> Array<T>
```

Each run of `xs` from element `from` on folded by `f`, as `reduceSize` says, after `out`.

## reduceEnd

```vyrn
fn reduceEnd<T>(runs: Array<T>, zero: T, f: fn(T, T) -> T effects alloc + trap + unbounded) -> T
```

The answers of the runs folded by `f` from `zero`: what `reduce` answers.

## Shares

```vyrn
protocol Shares { fn startTogether<T>(each: Array<Self>, n: Int64, f: fn(Int64) -> T effects trap + lane) -> Started<T>; fn sendTogether<T>(each: Array<Self>, xs: consume Array<T>) -> DeviceArray<T>; fn lanesTogether(each: Array<Self>, n: Int64) -> Turns }
```

A device that can share one kernel with others of its type. Each member is one of `Kernels`
for all of `each` together, and gives what one of them would.

## DeviceGroup

```vyrn
type DeviceGroup<D: Shares> = { each: Array<D> }
```

Devices of one type that run each kernel together. A faster one takes more of the lanes, and
the results are those of one device.

## DeviceGroup.of

```vyrn
fn DeviceGroup.of<D: Shares>(each: Array<D> where value.length > 0) -> DeviceGroup<D>
```

## DeviceGroup.devices

```vyrn
fn DeviceGroup.devices<D: Shares>(self: DeviceGroup<D>) -> Array<D>
```

The devices in it.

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
