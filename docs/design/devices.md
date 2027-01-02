# Devices: a GPU, an NPU or CPU threads as a value

Decided by Max on 2026-12-25. Built so far: one Vulkan host, and `Kernels` with
`fill`, `map`, `reduce` and arrays that stay on the device, and `Tensors` with `matmul` of
`Int8`, on `Gpu` and `Cpu.threads()` (`std/gpu/kernels`, `std/gpu`). Everything under "Not built" waits
for a program that needs it and a measurement.

## A device is a value, and a protocol is what it can do

```vyrn
protocol Kernels { fill, map, reduce, .. }  // Gpu, Cpu.threads()
protocol Tensors { matmul, conv, .. }       // Npu, Gpu, Cpu
protocol Digest  { sha256, .. }             // a hashing ASIC, Cpu

let dev = Gpu.open() ?? Cpu.threads()
let weights = await dev.fill(1000000, i -> weigh(xs, k, i))
```

- Code asks for the protocol it needs: `fn infer<D: Tensors>(dev: D, ..)`. A
  device that lacks it is refused at the call, and the message names the
  protocol. Nothing in the compiler names a device.
- `open` answers an `Option`, and the program writes its fallback with `??`.
  Nothing falls back by itself. A chain is one type with the protocols that all
  its members have.
- A device's impl lives in std or in a library, over its host API: Vulkan,
  Metal, WebGPU, WebNN, CUDA, DirectML. It is an external boundary. The library's
  translator writes the kernel's code and its host function runs it
  (`docs/compiler.md`), as `std/gpu/spirv` and `std/c/gpu.c` do for Vulkan.
- `VYRN_GPU_LOG=1` says which device ran each call.

## Several GPUs

```vyrn
let gpus = Gpu.all()                       // the best first
print(gpus[0].info().name)
let a = gpus[0].start(n, i -> weigh(xs, i))   // returns at once
let b = gpus[1].start(n, i -> price(ys, i))
let (weights, prices) = (await a.finish(), await b.finish())

let both = DeviceGroup.of(gpus)            // a device of its own, for one long kernel
let all = await both.fill(n, i -> weigh(xs, i))
```

- `info()` is what the driver says of one GPU: its name, kind, maker, driver, memory and
  largest array. A field an API may lack is an `Option`. It is for choosing and for sizes; what
  a kernel may use is in the device's type.
- A group is a `DeviceGroup<Gpu>`. It takes any device type that implements `Shares`, three
  members that run one kernel on several devices, and has no `info()` of its own.
- A group gives the results of one GPU. It hands out parts of the lanes, and a faster GPU
  takes more of them.
- Each GPU of a group gets a copy of every array the kernel reads. A `parallel` loop also
  copies each array it writes to all of them and back.
- A `DeviceArray` is on the GPU that made it, and `keep` and `send` on a group put it on
  each. A kernel on another GPU gets it copied once, through the program's memory.

## A call waits, and the program goes on

Each call that waits for a kernel is marked `await`, on the CPU too, so one program has one
text for every device. Other tasks run while the kernel does:

```vyrn
let a = fork part(gpus[0], 0, half)        // `part` awaits a `fill` of its own
let b = fork part(gpus[1], half, half)
let first = await join(a)
let second = await join(b)
```

- A kernel sees each array as it was at the call, although another task may change module
  state while the kernel runs. An array of `let mut` state is therefore copied for the device.
- Any other array is lent: nothing writes or frees it until the kernel ends, so a device may
  read it where it is. A GPU with memory of its own gets a copy. One that uses the program's memory
  reads an array of 8 MiB or more in place, and writes its results there
  (`VK_EXT_external_memory_host`). `VYRN_GPU_SHARE=0` copies every array, and `1` shares
  each that the device can read, on any GPU.
- `start` does not wait, so all its arrays are copied.
- A cancelled task waits for its kernel before it frees what the kernel uses.
- `await parallel i in gpu.lanes(n)` waits as `fill` does. What its turns write goes into the
  program's arrays after the wait, and nothing else writes those meanwhile, because a call that
  waits takes no module state as `modify`.
- While a group shares the lanes of a kernel, the program stands still, in C.

128 MB read and 128 MB written by one kernel on Mesa's lavapipe with 4 cores, a GPU in
software, took 53 ms shared and 73 to 81 ms copied on 2027-01-01.

The integrated GPU of a Ryzen 5 9600X (Windows 11, AMD driver 25.10.30.02) was measured the
same day. One kernel read an array of each size and wrote another, 9 times a run, in five runs
with each setting. These are medians in ms:

| Array | First call, shared | First call, copied | Later calls, shared | Later calls, copied |
| --- | --- | --- | --- | --- |
| 160 KB | 2.9 | 2.3 | 0.95 | 0.24 |
| 1.6 MB | 3.2 | 2.6 | 1.06 | 0.54 |
| 16 MB | 6.9 | 9.6 | 3.1 | 4.3 |
| 128 MB | 35.6 | 54.8 | 26.8 | 27.3 |

At 160 KB a call with lent arrays took 0.7 ms longer, and with each MB a call with copies lost
0.12 ms more. So both take as long near 6 MB, and `gpu.c` copies an array of less than 8 MiB. No size
between 1.6 and 16 MB was measured.

## What a kernel may run

The effect judgment decides, with one rule for every device: no allocation, no
I/O, no unknown function value, bounded loops. A capture is read-only for the
whole kernel, and one the function writes is refused. An element is any plain
data, stated by a protocol. A refusal names the reason, the line and the call
chain: "`weigh` allocates at line 12 via `Array.push`". A device picked at run
time holds a function to the rules of every device it may be.

## Turns that share memory

A `parallel` loop inside another is a group of lanes, and a fixed array the outer turn makes is
their memory. There is no word for a group, its memory or a barrier: an inner loop ends before the
next statement starts, so the translator knows where the lanes must wait. One program means the
same on CPU threads, where the inner loops run in order.

`std/gpu/spirv` gives each outer turn one workgroup of 64 lanes, which take the numbers of an inner
loop 64 at a time. A GPU promises 16,384 bytes of such memory. A kernel that shares more gives each
outer turn one lane, which runs its inner loops in order. So does `std/gpu/wgsl` always: WGSL
refuses a barrier inside a branch or a loop if it cannot prove that all lanes reach it, and the
failed checks of a kernel are such branches.

Groups pay where the outer turns are too few to fill the GPU. Best of 7 on a Tesla T4, in ms: a
table of 256 counts per group over 16,777,216 numbers, and the pull of 256 bodies on each other in
each group. "`for`" is the same program with `for` as its inner loops, so one lane does a group.

| Groups | Counts, `parallel` | Counts, `for` | Pull, `parallel` | Pull, `for` |
|---|---|---|---|---|
| 16 | 11.2 | 154 | 0.12 | 1.35 |
| 256 | 1.9 | 11.7 | 0.49 | 1.41 |
| 1,024 | 2.4 | 3.6 | 1.53 | 1.44 |
| 4,096 | 4.0 | 1.9 | 5.5 | 2.4 |
| 16,384 | 26.0 | 3.1 | 21.5 | 22.5 |

So write `for` inside if the groups are thousands. A form with one lane per outer turn, which the
host took for many turns, was tried and dropped: it took 17.9 ms for the pull of 4,096 groups.

## Results

A type gives one result on every device. `Int64` and narrower integers do so on
Vulkan. `Float32` does where the driver promises to keep subnormals and signed
zeros and to round to nearest even, and only such a GPU runs a kernel of it.
`--set std/gpu/spirv.nativeFloat=true` gives that up for a build. A GPU may run integers exactly and
not `Float32`, so a program names the float types it needs: `Gpu.open<Float32>()` is `None` where the
driver does not promise it, and a `Float32` kernel on a `Gpu` is refused by
`vyrn check`. `Float16` is a promise of its own: a Tesla T4 makes it and not the one of
`Float32`, so `Gpu.open<Float16>()` finds it. There the operators of `Float16` are
instructions of the GPU. On that T4 they made a kernel of 1,000 operations on each of
4,000,000 numbers take 7 ms, against 112 ms as `std/narrow-numbers` computes them, and a sum of
256 products 17 ms against 93. A division has no exact instruction and is refused. `reduce` has one fixed order on every device: each 8
elements from their first, each 32 of those answers, then `zero` and the answers so far in order. So a sum of
`Float32` is one value, though not the one of a fold from left to right. Precision is the element's type, `Tensor<Float16>`, and
nothing converts down unasked.

## Arrays that stay on the device

`fill` copies each array its kernel reads to the GPU and the result back. In a
chain of kernels nothing in between is read by the program, so `keep` leaves the
result there:

```vyrn
let a = await dev.keep(n, i -> i * i)
let b = await dev.keep(n, i -> a[i] + a[(i + 1) % n])  // reads `a` where it is
let sum = await dev.reduceKept(b, 0, (x, y) -> x + y)
let first = await b.get(0)                       // one element comes back
let all = await b.toArray()                      // every element comes back
```

Write steps that only feed the next one as one function, and no array between them is made:

```vyrn
let sum = await dev.reduceLanes(n, i -> xs[i] * ys[i], 0, (a, b) -> a + b)
```

From 1,048,576 elements on, a fold is two kernels: one folds each 8 elements, and the next each 32 of
its answers. Lanes that run at once are side by side, and with 8 elements each they read memory that
is side by side too. One kernel whose lanes read 256 elements each is the other form, with the same
order and so the same answer. Best of 11 on a Tesla T4 on 2027-01-02, in microseconds, in a trial that
folds `Int32`. "Kept first" is `keep` of the products and then `reduceKept` in one kernel:

| Elements | Sum, 256 a lane | Sum, 8 and 32 | Products, 256 a lane | Products, 8 and 32 | Products, kept first |
|---|---|---|---|---|---|
| 100,000 | 54 | 55 | 85 | 56 | 81 |
| 1,000,000 | 88 | 92 | 165 | 157 | 161 |
| 10,000,000 | 1,453 | 557 | 7,709 | 907 | 2,124 |

`reduceKept` folds in the same two kernels, so `reduceLanes` saves the array between the steps and little
time. What one function saves is clearer in a chain of maps. The finished version on the same GPU, best
of three runs, each the best of 9, in microseconds:

| Elements | Products, `keep` then `reduceKept` | Products, `reduceLanes` | Three maps, each a `keep` | Three maps as one |
|---|---|---|---|---|
| 100,000 | 100 | 125 | 86 | 28 |
| 1,000,000 | 202 | 221 | 229 | 81 |
| 10,000,000 | 1,189 | 999 | 1,553 | 605 |

`a[i]` is for kernels. Elsewhere the element may be on the device alone, so the program would
stand still until it is back, and a web page cannot do that. The compiler refuses it there:
reading has the effect `lane`, which only what a device runs may have. `get` copies the one
element, after the kernels the device was given before.

`dev.send(xs)` puts an array of the program's there, for more than one kernel to
read. Only a `parallel` loop changes a `DeviceArray`, and every device then lets go of what it was. So where it is shows in the time alone, and
on `Cpu.threads()` it is an array. `vyrn why --cost` names each array a run
copies.

### Arrays shared with another API

`xs.share()` opens the memory of a `DeviceArray` to another user of the same GPU:

```vyrn
match await xs.share() {
    Ok(memory) => show(memory.handle, memory.bytes, memory.device),
    Err(why) => print(why),
}
```

`handle` is a descriptor of a file, or a `HANDLE` on Windows. OpenGL opens it with
`GL_EXT_memory_object`, CUDA with `cuImportExternalMemory`, and Vulkan with
`VK_KHR_external_memory_fd` or `VK_KHR_external_memory_win32`. `device` is the id by which that API
finds the same GPU. Both then read and write one memory, and nothing is copied.

- The first call copies the array once, on the GPU, to memory that was made to be shared. Memory is
  not made so from the start, because most arrays are never shared.
- A `parallel` loop changes a copy of its array, so that a failed check changes nothing. The elements
  of a shared array are then copied back into the shared memory, on the GPU.
- Nothing orders the two APIs. `await` of a kernel ends Vyrn's work, and the other API must end its
  own before the next kernel. No semaphore is shared.
- The buffers are not handed from one queue family to another, as Vulkan asks for an array that two
  users write. Drivers have no work to do there for a buffer, and a Tesla T4 and Mesa gave the right
  elements without it.
- A handle on Windows has been compiled and not run.

On a Tesla T4 a second device of Vulkan and CUDA each read what the other user wrote, and wrote what
it read (2027-01-02).

In a web page a kernel of integers runs on the GPU through WebGPU, and the program is the same
text. The differences are:

- A kernel with `Float32` or `Float16` runs on the CPU, since WebGPU promises no exact float. So
  does one of more than 8 arrays.
- A page is given one GPU.
- A page cannot stand still, so `kept.copy()`, and a CPU kernel that reads an array the GPU alone
  holds, stop the program. Take the array with `await kept.toArray()` first.

Twelve kernels in a row, the last a sum, native on Mesa's lavapipe with 4 cores,
where a copy is one of memory to memory, best of 9, in microseconds on
2026-12-29:

| Elements | `fill` and `reduce` | `keep` and `reduceKept` |
|---|---|---|
| 4,096 | 2,084 | 1,652 |
| 65,536 | 6,492 | 3,890 |
| 1,048,576 | 88,360 | 45,503 |

Twelve kernels in a row, the last a sum, on a Tesla T4 (driver 580, Vulkan), best
of 11 interleaved runs, in microseconds on 2026-12-29 at 012bd7eb8:

| Elements | `fill` and `reduce` | `keep` and `reduceKept` |
|---|---|---|
| 1,000 | 15,712 | 9,562 |
| 64,000 | 19,634 | 8,927 |
| 256,000 | 30,405 | 11,226 |
| 1,000,000 | 128,252 | 40,912 |
| 4,000,000 | 287,303 | 26,641 |

Each kernel is a call of its own and waits for its end, so twelve cost about 9 ms
however short they are. The 1,000,000 row was slower than the 4,000,000 row with
`keep`, and the cause was not looked for.

A loop in a kernel of the CPU that adds up 1,048,576 elements takes 512 microseconds over
a `DeviceArray` and 422 over an array, because each index also asks whether the
elements are here.

It holds memory twice: the program keeps a block of the array's size for it to
come back to. A kernel on `Cpu.threads()` that reads an array a GPU alone holds first
brings all of it back, and the program stands still meanwhile. Call `toArray` first.

## What it costs

`fill` on 2026-12-26 at e5895108, on a Tesla T4 (driver 580, Vulkan) against 4
threads of a 2.0 GHz Xeon, best of 11 interleaved runs, in microseconds:

| Kernel | Elements | GPU | 4 threads | 1 thread |
|---|---|---|---|---|
| collatz | 4,000 | 1,035 | 545 | 681 |
| collatz | 16,000 | 1,163 | 1,683 | 2,940 |
| collatz | 4,000,000 | 44,367 | 407,634 | 902,386 |
| mandelbrot, `--set std/gpu/spirv.nativeFloat=true` | 16,000 | 1,995 | 1,357 | 1,861 |
| mandelbrot, `--set std/gpu/spirv.nativeFloat=true` | 64,000 | 2,424 | 5,014 | 7,385 |
| mandelbrot, `--set std/gpu/spirv.nativeFloat=true` | 4,000,000 | 17,168 | 363,089 | 1,000,376 |
| `i * k + 1` | 256,000 | 1,918 | 2,615 | 1,176 |
| `i * k + 1` | 4,000,000 | 29,587 | 42,756 | 20,062 |

The same day at d32e2a1b, with `reduce`, on an RTX 3060 (driver 610.88) and the
Radeon GPU inside a Ryzen 5 9600X against 12 threads of that CPU, the fastest
of three runs of 11 turns, in microseconds. The threads and the one thread are
those of the RTX runs:

| Kernel | Elements | RTX 3060 | Radeon | 12 threads | 1 thread |
|---|---|---|---|---|---|
| collatz | 16,000 | 553 | 1,677 | 392 | 1,221 |
| collatz | 64,000 | 566 | 4,989 | 828 | 5,136 |
| collatz | 4,000,000 | 4,028 | 293,844 | 49,435 | 371,431 |
| mandelbrot, `--set std/gpu/spirv.nativeFloat=true` | 256,000 | 2,193 | 2,661 | 1,963 | 8,066 |
| mandelbrot, `--set std/gpu/spirv.nativeFloat=true` | 1,000,000 | 4,874 | 8,450 | 9,350 | 51,938 |
| mandelbrot, `--set std/gpu/spirv.nativeFloat=true` | 4,000,000 | 16,117 | 31,926 | 48,615 | 361,199 |
| `i * k + 1` | 1,000,000 | 1,495 | 1,904 | 2,359 | 1,245 |
| `i * k + 1` | 4,000,000 | 4,302 | 5,109 | 10,706 | 5,085 |
| `reduce` of `a + b` | 64,000 | 1,099 | 1,042 | 374 | 5 |
| `reduce` of `a + b` | 4,000,000 | 21,726 | 23,098 | 12,686 | 476 |

A kernel takes over a buffer that an earlier one released, and makes one only if
none fits. The host keeps at most 32 released buffers and 256 MB. The same
program with and without this on a Tesla T4 (driver 580, Vulkan) on 2026-12-30,
best of 31 in the first of three alternating runs, in microseconds:

| Kernels | Elements | New buffers | Reused buffers |
|---|---|---|---|
| `fill` of `i * 3 + k` | 1,000 | 896 | 54 |
| `fill` of `i * 3 + k` | 65,536 | 1,071 | 124 |
| `fill` of `i * 3 + k` | 1,000,000 | 3,839 | 1,308 |
| `fill` of `i * 3 + k` | 4,000,000 | 16,560 | 8,280 |
| four `keep` and a `reduceKept` | 1,000 | 4,100 | 468 |
| four `keep` and a `reduceKept` | 4,000,000 | 7,657 | 1,721 |

The other tables on this page were measured with new buffers for each kernel.
There, a small `fill` takes the T4 1 to 2 ms and the RTX 0.5 to 0.8 ms, so either wins
where the threads need more than about 2 ms. The Radeon loses `collatz` to the
threads at every size. A `fill` of a few operations is fastest on one thread,
because the array has to cross to the GPU or to a thread; of the three GPUs only
the RTX passed it, at 4,000,000 elements. A `reduce` with one addition belongs
on one thread, which took a twenty-sixth of the threads' time and a forty-fifth
of the RTX's. A program chooses its device by that: no `open` measures it.

`parallel` loops on 2026-12-30 at ba13d1c4, on a Tesla T4 (Vulkan) against 4
threads of a 2.0 GHz Xeon, best of 11 interleaved runs, in microseconds. The one
thread runs the same turns by `for`:

| Loop | Turns | GPU | 4 threads | 1 thread |
|---|---|---|---|---|
| `xs[i] += vs[i]` | 4,000 | 1,324 | 13 | 6 |
| `xs[i] += vs[i]` | 256,000 | 5,404 | 246 | 410 |
| `xs[i] += vs[i]` | 4,000,000 | 37,863 | 2,991 | 7,532 |
| 256 counters and a sum | 256,000 | 7,497 | 371 | 402 |
| 256 counters and a sum | 4,000,000 | 45,435 | 4,690 | 7,062 |
| up to 200 steps of collatz | 16,000 | 1,557 | 1,005 | 2,391 |
| up to 200 steps of collatz | 64,000 | 2,343 | 3,824 | 9,363 |
| up to 200 steps of collatz | 4,000,000 | 60,434 | 242,987 | 597,359 |

A turn of a few operations belongs on the threads at every size, because they
work in the program's memory and the arrays have to cross to the GPU and back.
A long turn wins on the T4 from about 64,000 turns.

Up to 200 steps of collatz per lane on one Tesla T4 and on a group of two (driver 580,
Vulkan) on 2026-12-31 at 7c6c8674, the fastest of three runs of 11 turns, in
microseconds:

| Lanes | `fill`, one | `fill`, two | `map`, one | `map`, two | 256 counters, one | 256 counters, two |
|---|---|---|---|---|---|---|
| 1,000 | 305 | 622 | 366 | 726 | 334 | 610 |
| 64,000 | 731 | 1,142 | 952 | 1,359 | 750 | 1,127 |
| 1,000,000 | 3,749 | 3,395 | 4,707 | 4,875 | 3,672 | 3,286 |
| 4,000,000 | 15,540 | 11,655 | 18,978 | 17,926 | 14,433 | 11,445 |
| 16,000,000 | 75,727 | 42,254 | 95,292 | 82,483 | 64,884 | 32,035 |

Two GPUs take longer below about 1,000,000 of these lanes. `map` gains less, because
each GPU gets the whole array.

A `parallel` loop's totals are in the GPU's own memory while it runs. Before, each update
crossed to the program's memory. On the same T4, 4,000,000 updates of 256 counters and
a sum took 39,183 microseconds before and 7,031 after, and 16,000,000 lanes of
collatz with counters took 138 ms before, on one GPU or on two. The counters in the
table of `parallel` loops above were measured before.

A GPU without integers of 64 bits runs the second form of a kernel, where each is two
words. Both forms on one Tesla T4 (driver 580, Vulkan) on 2026-12-31 at b743a84c, the best
of three runs of 7 turns, in milliseconds:

| Kernel | Lanes | 64-bit integers | Two words |
|---|---|---|---|
| one multiplication of `Int32` | 4,000,000 | 2.9 | 2.9 |
| 256 reads of an `Int32` array | 4,000,000 | 10.5 | 11.4 |
| 1,000 steps in `Int32` | 4,000,000 | 4.6 | 10.0 |
| 1,000 multiplications of `Int64` | 4,000,000 | 11.6 | 22.3 |
| 3,000 shifts of `Int64` | 4,000,000 | 16.1 | 22.5 |
| 400 divisions of small `Int64` | 4,000,000 | 17.8 | 19.4 |
| 200 divisions of large `Int64` | 400,000 | 2.2 | 19.8 |

The `Int32` kernel counts its steps in an `Int64`, which is what takes the time there.

`matmul` runs on the matrix unit of that T4. The same product as a kernel of the program,
kept on the device too, on 2026-12-31 at 1dd77154, the best of 5 turns in the second of two
runs, in milliseconds, with the same results:

| Rows, inner, columns | `matmul` | Kernel |
|---|---|---|
| 256, 256, 256 | 0.06 | 0.17 |
| 512, 512, 512 | 0.18 | 0.94 |
| 1,024, 1,024, 1,024 | 0.92 | 6.80 |
| 2,048, 2,048, 2,048 | 7.0 | 65.0 |
| 1,000, 1,000, 1,000 | 1.24 | 7.10 |
| 64, 4,096, 512 | 0.22 | 1.22 |

Sizes the tiles of the unit do not divide, as 1,000, are filled up with zeros first, by
kernels whose time is in the table.

`robustBufferAccess` is on: a module that reads past an array gets a value of the
program or 0. Over 63 rows the median time with it was 0.99 of the time without it.

`scan`, `filter` and `sort` (`std/gpu/rearrange`) on the same T4 on 2027-01-01, over
`Int32` elements that are on the device already, the best of 6 in milliseconds. `filter` keeps
half of them. The CPU is one thread of that machine, with the same member of `Cpu`:

| | T4, 1,000,000 | CPU | T4, 10,000,000 | CPU |
|---|---|---|---|---|
| `scan` | 1.2 | 4.6 | 15.4 | 46.8 |
| `filter` | 1.1 | 1.7 | 7.4 | 20.0 |
| `sort` | 8.3 | 84.1 | 62.0 | 1,029.0 |

A `Cpu` also keeps the runs of `scan`; a plain loop over 10,000,000 elements takes 24 ms. So one
`scan` or `filter` alone is not worth sending an array for. The first call on a device takes up
to 110 ms, in which the driver compiles the kernels.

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
  first, as `std/parallel` does. A protocol's member may state a bound:
  `fill<T>(self, n: Int64, f: fn(Int64) -> T effects trap)`. An impl has it too, and may admit more for its own callers, so
  `Cpu.threads()` alone may take a function that allocates, and a `Device` takes
  what every device can run.

## Open

- A union in a kernel whose payload has a box of its own, such as an `Option` of a record that
  is not two `Int64`. A kernel holds integers, `Bool`, `Float32`, records, unions and fixed
  arrays of them and `read` arrays of these, and `vyrn check` refuses any other function by its
  calls and line. In memory a union is the number of its case and then its
  words, as on the CPU. In a kernel it is that number and the payloads of each case, so a
  `match` reads its own and converts nothing. A fixed array of records is one array for each
  number in the record, and one of fixed arrays is flat. An index the program computes into a
  fixed array that stands in an element of a device's array compares itself with each place, so
  copy such an array first if it is long.

## Not built

`Npu`, the other members of `Tensors`, `Digest` and other fixed-function protocols, and every host
API but Vulkan.
