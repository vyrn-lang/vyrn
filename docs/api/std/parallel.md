# std/parallel

Runs pure functions on several CPU threads, with the results a sequential run gives, and
starts a thread that stays and exchanges values with the program.

## parRoom

```vyrn
export extern fn parRoom(n: Addr) -> Addr
```

A worker's first call for a job: an empty heap, and the address where the
host puts the job's image of `n` bytes.

## parRun

```vyrn
export extern fn parRun(at: Addr, by: Addr) -> Addr
```

A worker's second call: runs the job whose image lies at `image`, `by` bytes
past where it was made. Returns where the image of its result starts; `parEnd` says where
it ends.

## parEnd

```vyrn
export extern fn parEnd() -> Addr
```

A worker's last call: the end of the image `parRun` made.

## workers

```vyrn
fn workers() -> Int64
```

How many jobs run at once: 1 if the host has no workers.

## parallelRuns

```vyrn
fn parallelRuns<T, B>(xs: Array<T>, size: Int64, work: fn(Array<T>) -> B effects alloc + trap + unbounded) -> Array<B>
```

`work` of each run of `size` elements of `xs`, in order; the last run may be
shorter. Each run and each result is copied once to a worker and once back.

## parallelMap

```vyrn
fn parallelMap<T, R>(xs: Array<T>, f: fn(T) -> R effects alloc + trap + unbounded) -> Array<R>
```

`f` of each element of `xs`, in order.

## parallelFilter

```vyrn
fn parallelFilter<T>(xs: Array<T>, keep: fn(T) -> Bool effects alloc + trap + unbounded) -> Array<T>
```

The elements of `xs` that `keep` holds of, in order. Only its answers come
back from a worker; the elements are copied from `xs`.

## parallelReduce

```vyrn
fn parallelReduce<T>(xs: Array<T>, size: Int64, zero: T, f: fn(T, T) -> T effects alloc + trap + unbounded) -> T
```

Each run of `size` elements folded from `zero` by `f`, and those answers
folded from `zero` by `f` in turn. So the order of the calls depends on
`size` and the length alone, and a rounding `f` gives one answer on every
host. For an associative `f` with `f(zero, x) == x` it is the fold of `xs`.

## Pair

```vyrn
type Pair<A, B> = { first: A, second: B }
```

The two answers of `par`.

## parallelBoth

```vyrn
fn parallelBoth<A, B>(a: fn() -> A effects alloc + trap + unbounded, b: fn() -> B effects alloc + trap + unbounded) -> Pair<A, B>
```

`a()` and `b()`, at the same time if the host has workers.

## Channel

```vyrn
type Channel<Out, In> = { end: Int32 }
```

One end of a channel to another thread. It sends values of `Out` and receives values of `In`, each
a copy, in the order they were sent. Its release tells the other end that this one is gone.

## Channel.send

```vyrn
fn Channel.send<Out, In>(self: Channel<Out, In>, x: Out) -> Bool
```

Sends a copy of `x`, and does not wait until it is received. Answers `false` if the other
end is gone.

## Channel.next

```vyrn
fn Channel.next<Out, In>(self: Channel<Out, In>) -> Option<In>
```

The next value the other end sent, or `None` if none has arrived.

## Channel.wait

```vyrn
fn Channel.wait<Out, In>(self: Channel<Out, In>) -> Option<In>
```

Waits for the next value the other end sent. `None` says that the other end is gone. No
other task of the program runs meanwhile.

## beside

```vyrn
fn beside<Out, In>(body: consume fn(Channel<In, Out>) effects alloc + trap + unbounded + foreign) -> Option<Channel<Out, In>>
```

Runs `body` on a thread of its own, at the other end of the channel this returns. `None` if the
host starts no thread, as a web page or a run that is measured.

The thread has a memory of its own, so what `body` captures is copied. It ends when `body`
returns, or with the program. If it traps, the next call on the program's end of the channel
ends the program with the same words.

```vyrn
fn double(channel: Channel<Int64, Int64>) {
    while let Some(n) = channel.wait() {
        channel.send(n * 2)
    }
}
```
