---
title: "Arrays and maps"
description: "Arrays that grow, sorting and filtering, small arrays, maps with your own types as keys, sets, queues and ring buffers."
group: "The memory model"
order: 3
---

## Arrays {#arrays}

[arrays](../../guide/arrays.vyrn)

1. `Array<Int64>` Written out, because `[1, 2, 3]` alone is an array with a fixed length of three.
2. `xs[0] = 10` An index outside the array stops the program.
3. `xs.pop()` An `Option`, which is `None` for an empty array.

## Work on a whole array {#work}

[arraywork](../../guide/arraywork.vyrn)

1. `players.sortBy` Returns a new array, and `players` keeps its order. `reversed` puts the largest first.
2. `players.filter` Keeps the elements for which the function returns `true`.
3. `players.fold` Combines all elements into one value, starting with 0.

Two functions change an array in place:

| Call | Effect |
| --- | --- |
| `a.append(b)` | moves the elements of `b` to the end of `a` |
| `a.swapRemove(i)` | removes one element and puts the last one in its place |

To sort by comparing two elements, pass a function to `sortWith`. It answers -1, 0 or 1 from comparisons: a difference such as `a - b` has the wrong sign for numbers that are far apart. [std/arrays](/docs/std/arrays.html) lists all functions.

## Small arrays {#small}

A `SmallArray` stores its first elements inside the value. It suits lists that are short in most cases:

```vyrn
import { SmallArray } from "std/collections/small-array"

let mut tags: SmallArray<String, 8> = []
tags.push("new")
```

Heap memory is allocated when a ninth element is added. [std/collections/small-array](/docs/std/collections/small-array.html) lists its functions. If there are never more than eight, use `BoundedArray<String, 8>`, which needs no import and never allocates.

## Maps {#maps}

[maps](../../guide/maps.vyrn)

1. `[:]` An empty map.
2. `scores["ada"] = 6` Replaces the value and keeps the key's place.
3. `if let Some(score)` Reading a key returns an `Option`, because the key may be missing.
4. `?? 0` The value for a missing key.
5. `scores.keys()` The order in which the keys were first added.

In JSON, a map is an object. Its keys can be strings, integers or `Bool`. See [JSON and validation](/guide/json.html).

## Count, test and remove {#mapwork}

[mapwork](../../guide/mapwork.vyrn)

1. `Map<Seat, String>` A record is a key if all its fields can be.
2. `counts.getOrInsert(word, 0) += 1` Changes the value in the map. A missing key is added with 0 first.
3. `counts.entries()` The keys with their values. `for word in counts` visits the keys alone.
4. `taken.has(` Tests for a key. `taken.remove(k)` removes one.

The same call works for a map of arrays:

[mapgroup](../../guide/mapgroup.vyrn)

1. `[]).push(` Adds to the array in the map. Nothing is copied or stored back.

`Float64` cannot be a key. `NaN` is not equal to itself, and an entry stored under it could not be found again.

## Your type as a key {#keys}

A record can be a key without further code. Write both `impl`s if two different values count as the same key:

[citykey](../../guide/citykey.vyrn)

1. `impl Eq for City` Ignores upper and lower case.
2. `impl Hashable for City` Equal keys need the same hash, so it ignores case too.
3. `City("OSLO")` Finds the entry of `Oslo`.

## Sets {#sets}

A `Set` holds each value once:

[sets](../../guide/sets.vyrn)

1. `seen.add("fig")` `false`, because the value is already in the set.
2. `seen.intersection(green)` The values of both sets. `union` and `difference` work the same way.

The values keep the order in which they were added. A set takes the same types as the keys of a map.

A `BitSet` holds whole numbers from 0 up, and takes one bit for each:

[bitsets](../../guide/bitsets.vyrn)

1. `BitSet = [3, 64, 7]` The set keeps its numbers in order of size.
2. `taken.next(8)` The smallest number that is 8 or more.

It is faster than a `Set<Int64>`. Its memory grows with the largest number: a set that holds 8,000,000 takes a megabyte.

Check a number from a request or a file before you add it. One number of 8,000,000,000 takes a gigabyte.

## Queues {#queues}

A `Deque` adds and removes values at both ends:

[queues](../../guide/queues.vyrn)

1. `line.pushFront("Dan")` Adds a value before the first one.
2. `line.popFront() ?? "nobody"` An `Option`, which is `None` for an empty deque.
3. `line[0]` An index counts from the front.

An array can be a queue too, but `removeAt(0)` moves every other element. A deque removes its first value in a constant number of steps on average.

## The last values {#rings}

A `Ring` keeps a fixed number of values. Each new value replaces the oldest:

[rings](../../guide/rings.vyrn)

1. `Ring.of(3)` The number of values to keep.
2. `recent.push(degrees)` Returns the value it replaced, or `None` while there is room.
3. `recent[recent.length - 1]` Index 0 is the oldest value.

## Priority queues {#heaps}

A `Heap` returns its smallest value first, in whatever order the values were added:

[heaps](../../guide/heaps.vyrn)

1. `impl Ord for Job` The order of the heap. Here the job with the earliest day is the smallest.
2. `jobs.pop()` Removes the smallest value. `jobs.peek()` returns a copy of it.

Numbers and strings need no `impl Ord`. To take the largest value first, swap the two sides of the comparison in `less`.
