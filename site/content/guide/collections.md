---
title: "Arrays and maps"
description: "Arrays that grow, sorting and filtering, small arrays, maps with your own types as keys, and sets."
group: "The memory model"
order: 2
---

## Arrays {#arrays}

[arrays](../../guide/arrays.vyrn)

`xs[i]` stops the program if `i` is outside the array. `pop` returns an `Option`, which is `None` for an empty array.

The type `Array<Int64>` is written out because `[1, 2, 3]` without it is an array with a fixed length of three, and `push` does not compile on that.

## Work on a whole array {#work}

[arraywork](../../guide/arraywork.vyrn)

`sortBy`, `map` and `filter` return a new array, and `players` keeps its order. The key of `sortBy` can be a number, a string or another type with an order, and `-p.points` puts the largest first. To compare two elements yourself, pass a function to `sortWith`.

`a.append(b)` moves the elements of `b` to the end of `a`. `swapRemove(i)` puts the last element in the place of the removed one, which changes the order and does not shift the rest. [std/arrays](/docs/std/arrays.html) lists all functions.

## Small arrays {#small}

`SmallArray<T, 8>` stores its first eight elements inside the value. Heap memory is allocated when a ninth is added. It has the functions of `Array`, and suits lists that are short in most cases.

## Maps {#maps}

[maps](../../guide/maps.vyrn)

`m[k]` is an `Option`, because the key may be missing. The keys are kept in the order in which they were first added.

In JSON, a map with string keys is an object. See [JSON and validation](/guide/json.html).

## Count, test and remove {#mapwork}

[mapwork](../../guide/mapwork.vyrn)

`counts[word] ?? 0` is 0 the first time a word appears. `entries()` returns the keys with their values, and `for word in counts` visits the keys alone. `m.remove(k)` removes one.

A key is a `String`, an `Int64`, or a type with `Eq` and `Hashable`, whose `impl`s need no body. `Float64` has no `Hashable`: `NaN` is not equal to itself, and an entry stored under it could not be found again.

## Sets {#sets}

A `Set` holds each value once:

[sets](../../guide/sets.vyrn)

`add` returns `false` if the value was already in the set. `union` and `difference` combine two sets as `intersection` does, and the values keep the order in which they were added. A set takes the same types as the keys of a map.

## Queues {#queues}

A `Deque` takes values in and out at both ends. A `Heap` always gives back the smallest value that is left:

[queues](../../guide/queues.vyrn)

Use a `Deque` for a queue, because `removeAt(0)` on an array moves every other element. A heap takes any type with `Ord`. To take the largest value first, or to order records by one field, write that comparison in the `less` of the type's `impl Ord`.
