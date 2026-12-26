---
title: "Streams"
description: "A stream makes its elements one at a time, when the loop asks. It may be endless, and it must be used or closed."
group: "The memory model"
order: 3
---

## Elements on demand {#streams}

An array holds all its elements. A `Stream<T>` makes the next one when somebody asks for it.

[streams](../../guide/streams.vyrn)

`unfold` takes a start value and a function that makes one element. The function reads and writes a cursor, and `None` ends the stream. `map`, `filter` and `take` add a step without running anything. The `for` loop does the work.

## Use it once {#once}

A stream runs once. A loop over it ends it, also with a `break`. If you do not want it, call `close(s)`.

A stream that nothing uses is refused while the program compiles, because it may hold a connection or a file.

## When to use one {#when}

- The data is too large to hold, or has no end.
- The reader may stop early.
- A server sends text piece by piece. See [Routes, RPC and the dev server](/web/server.html).

For a list that fits in memory, an array is simpler and faster.
