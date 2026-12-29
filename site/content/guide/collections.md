---
title: "Arrays and maps"
description: "Arrays that grow, sorting and filtering, small arrays, and maps with your own types as keys."
group: "The memory model"
order: 2
---

## Arrays {#arrays}

[arrays](../../guide/arrays.vyrn)

`xs[i]` stops the program if `i` is outside the array. `pop` returns an `Option`, which is `None` for an empty array.

The type `Array<Int64>` is written out because `[1, 2, 3]` without it is an array with a fixed length of three, and `push` does not compile on that.

## Work on a whole array {#work}

[arraywork](../../guide/arraywork.vyrn)

`sortBy`, `map` and `filter` return a new array, and `players` keeps its order. The key of `sortBy` is a number, and `0 - p.points` puts the largest first. To sort by something else, pass `sortWith` a function that compares two elements.

`a.append(b)` moves the elements of `b` to the end of `a`. `swapRemove(i)` puts the last element in the place of the removed one, which changes the order and does not shift the rest. [std/arrays](/docs/std/arrays.html) lists all functions.

## Small arrays {#small}

`SmallArray<T, 8>` stores its first eight elements inside the value. Heap memory is allocated when a ninth is added. It has the functions of `Array`, and suits lists that are short in most cases.

## Maps {#maps}

[maps](../../guide/maps.vyrn)

`m[k]` is an `Option`, because the key may be missing. The keys are kept in the order in which they were first added.

In JSON, a map with string keys is an object. See [JSON and validation](/guide/json.html).

## Count, test and remove {#mapwork}

[mapwork](../../guide/mapwork.vyrn)

`counts[word] ?? 0` is 0 the first time a word appears. `for word in counts` visits the keys. `m.remove(k)` removes one.

A key is a `String`, an integer, or a type with `Eq` and `Hashable`, whose `impl`s need no body. `Float64` has no `Hashable`: `NaN` is not equal to itself, and an entry stored under it could not be found again.
