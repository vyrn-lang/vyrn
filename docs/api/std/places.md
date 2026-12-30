# std/places

Memory allocators written in Vyrn, and the regions that use them.

## units

```vyrn
fn units(bytes: Int64) -> Int64
```

How many units `bytes` bytes make. A unit is 16 bytes, and a block takes its
size and one unit more, rounded up.

## Places

```vyrn
protocol Places { fn room(self) -> Int64; fn place(modify self, units: Int64) -> Option<Int64>; fn free(modify self, at: Int64, units: Int64) -> Unit; fn reset(modify self) -> Unit }
```

An allocator. It chooses where each block lies in a buffer of `room()`
units and never sees the memory itself.

The runtime checks each choice before it uses it, so a wrong allocator ends
the program with a message and never breaks another value.

### `fn room(self) -> Int64`

The size of the buffer, in units. A region reads it once, as it opens.

### `fn place(modify self, units: Int64) -> Option<Int64>`

The first unit of `units` units in a row that no block holds, or `None`
where there is no room.

### `fn free(modify self, at: Int64, units: Int64) -> Unit`

The block of `units` units at `at` is no longer in use.

### `fn reset(modify self) -> Unit`

Every unit is free. A region calls it as it opens.

## Bump

```vyrn
type Bump = { size: Int64, used: Int64 }
```

Places each block after the one before it, and reuses none until the region
ends. For work whose memory can all go at once.

## Bump.of

```vyrn
fn Bump.of(size: Int64) -> Bump
```

A bump allocator over `size` units.

## FreeLists

```vyrn
type FreeLists = { size: Int64, used: Int64, lists: Array<Array<Int64>> }
```

Uses each block's memory again after it is freed, for a block of about its
size. For work that frees as it goes, such as a request that builds a page.

A block takes a power of two units, so up to half of it may be unused.

## FreeLists.of

```vyrn
fn FreeLists.of(size: Int64) -> FreeLists
```

An allocator with free lists over `size` units.

## open

```vyrn
fn open<A>(a: modify A) -> Unit
```

Opens a region over `a`, which stays where it is until [`close`](#close).

## close

```vyrn
fn close(word: Int32) -> Unit
```

Ends the region that `word` names, and nothing where it has ended: a `return`
ends it before it frees the allocator.

## allocate

```vyrn
fn allocate(n: Int64) -> Int32
```

`malloc` in a program that uses a region with an allocator.

## release

```vyrn
fn release(p: Int32) -> Unit
```

`free` in a program that uses a region with an allocator.
