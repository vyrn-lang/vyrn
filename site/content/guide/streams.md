---
title: "Streams"
description: "Sequences whose elements are computed when a loop asks for them."
group: "The memory model"
order: 3
---

## Elements on demand {#streams}

An `Array<T>` holds all its elements in memory. A `Stream<T>` computes the next element when it is requested, and it can be endless:

[streams](../../guide/streams.vyrn)

`unfold` takes a start value and a function that produces one element. The function reads the current position with `cursorGet` and stores the next one with `cursorSet`. A result of `None` ends the stream.

`map` and `filter` return new streams, and no element is computed at that point. The `for` loop requests three elements from `take`, and `naturals` is called for the numbers 1 to 5.

## Use it once {#once}

A stream can be read one time. It is closed at the end of the loop that reads it, and also by a `break`. To drop a stream that no loop reads, call `close(s)`. A stream that is neither read nor closed is a compile error, because it can hold an open file or connection.

## When to use one {#when}

Use a stream for data that does not fit in memory, for a sequence where the reader may stop early, and for a server response sent in parts, as in [Routes, RPC and the dev server](/web/server.html). For a list that fits in memory, use an array.
