# std/parallel

Runs pure functions on several CPU threads, with the results a sequential run gives.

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
