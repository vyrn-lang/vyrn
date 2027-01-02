# std/stream

The linear `Stream<T>` combinators, written in Vyrn.

Every combinator takes a `Stream` parameter, so it inherits the linearity
rule: an abandoned `s.map(f)` result fails to compile for the same reason an
abandoned `fromArray(...)` does. `map`, `filter` and `take` are lazy wrappers:
a wrapper's cursor holds its source, its step pulls one element at a time, and
its close releases the source, one release per stream down the chain. A cursor
is a slot in this module's `Slots<CursorCell>`, so a cursor that outlives its
stream traps as a dead handle. There is no merge-by-arrival and no `channel`:
both need to know which source is ready, and streams have no concurrency.

## fromArray

```vyrn
fn fromArray<T>(xs: consume Array<T>) -> Stream<T>
```

Moves the elements of `xs` into a stream.

## Cursor

```vyrn
type Cursor = { slot: Int64, gen: Int64 }
```

A producer's cursor: a slot of this module's slab and the generation that was
live when the stream took it.

## cursorGet

```vyrn
fn cursorGet(c: Cursor) -> Int64
```

Traps if the stream that owns the cursor is closed.

## cursorSet

```vyrn
fn cursorSet(c: Cursor, v: Int64) -> Unit
```

## unfold

```vyrn
fn unfold<T>(seed: Int64, step: fn(Cursor) -> Option<T>) -> Stream<T>
```

A stream from a step function and a starting cursor.

`step` gets the stream's own cursor once per element: read it with
`cursorGet`, write the next one with `cursorSet`, and answer `Some(v)` to
yield or `None` to end. Nothing runs until a consumer asks, so a step that
never answers `None` is an endless feed. The cursor is an `Int64` because a
seed type in the step's signature would be a type parameter of `Stream<T>`;
other producer state goes in a second cursor the step closes over.

## Mappable for Stream<_>

```vyrn
impl Mappable for Stream<_>
```

### `fn map<A, B>(consume self: Stream<A>, f: fn(A) -> B) -> Stream<B>`

Applies `f` to every element the consumer asks for. `self` is
consumed; the result is a new obligation.

## Filterable for Stream<_>

```vyrn
impl Filterable for Stream<_>
```

### `fn filter<A>(consume self: Stream<A>, keep: fn(A) -> Bool) -> Stream<A>`

Keeps only the elements for which `keep` holds.

A predicate that admits one in k asks its source about kn times to
yield n; if the source is endless and nothing passes, it asks forever.

## take

```vyrn
fn take<T>(s: consume Stream<T>, n: Int64) -> Stream<T>
```

The first `n` elements (fewer if the stream is shorter, and an empty stream if `n <=
0`).
Asks its source exactly n times: the count is checked before each pull.

## merge

```vyrn
fn merge<T>(a: consume Stream<T>, b: consume Stream<T>) -> Stream<T>
```

Interleaves two streams one element at a time, draining whichever outlasts
the other. Both inputs are consumed.

Eager, so an endless side hangs: a wrapper owns one source because a cursor
holds one box. Wrap an endless side in `take` first.

## Kept

```vyrn
type Kept = { cursor: Cursor }
```

A stream of text that module state may hold, which no must-use value may be:
a cursor with the stream behind it. `keptEnd` owes it the close. Every copy is
dead after that, and a use of one stops the program.

## keep

```vyrn
fn keep(s: consume Stream<String>) -> Kept
```

Keeps `s` until `keptEnd`.

## keptNext

```vyrn
fn keptNext(k: Kept) -> Option<String>
```

The next element of the kept stream, or `None` at its end.

## keptEnd

```vyrn
fn keptEnd(k: consume Kept) -> Unit
```

Closes the kept stream. No copy of `k` may be read after it.

## Stream.close

```vyrn
fn Stream.close<T>(consume self: Stream<T>) -> Unit
```

Closes the stream without reading the rest of it.
