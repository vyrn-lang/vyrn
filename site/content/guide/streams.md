---
title: "Streams"
description: "Sequences whose elements are computed when a loop asks for them."
group: "The memory model"
order: 4
---

## Elements on demand {#streams}

An `Array` holds all its elements in memory. A `Stream` computes the next element when it is requested, and it can be endless:

[streams](../../guide/streams.vyrn)

1. `fn naturals` Produces one element. `None` would end the stream.
2. `cursorGet(c)` The position in the stream.
3. `cursorSet(c` The position for the next call.
4. `unfold(1, naturals)` A stream that starts at 1. No element is computed yet.
5. `take(odd, 3)` The loop requests three elements, and `naturals` runs for the numbers 1 to 5.

[Each request pulls one element through the chain](../../pictures.von#stream-pull)

## Use it once {#once}

A stream can be read one time:

- The loop that reads it closes it at the end, and also on a `break`.
- `close(s)` drops a stream that no loop reads.
- A stream that is neither read nor closed is a compile error, because it can hold an open file or connection.

## When to use one {#when}

| Data | Use |
| --- | --- |
| a list that fits in memory | an array |
| more than fits in memory | a stream |
| a sequence whose reader may stop early | a stream |
| a server response sent in parts | a stream, as in [Live updates](/web/live.html) |

If in doubt, start with an array.
