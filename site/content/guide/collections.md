---
title: "Arrays and maps"
description: "Arrays that grow, sorting and filtering, small arrays, maps with your own types as keys, and sets."
group: "The memory model"
order: 2
---

## Arrays {#arrays}

[arrays](../../guide/arrays.vyrn)

1. `Array<Int64>` Written out, because `[1, 2, 3]` alone is an array with a fixed length of three.
2. `xs[0] = 10` An index outside the array stops the program.
3. `xs.pop()` An `Option`, which is `None` for an empty array.

## Work on a whole array {#work}

[arraywork](../../guide/arraywork.vyrn)

1. `players.sortBy` Returns a new array, and `players` keeps its order. The minus puts the largest first.
2. `players.filter` Keeps the elements for which the function returns `true`.
3. `players.fold` Combines all elements into one value, starting with 0.

Two functions change an array in place:

| Call | Effect |
| --- | --- |
| `a.append(b)` | moves the elements of `b` to the end of `a` |
| `a.swapRemove(i)` | removes one element and puts the last one in its place |

To sort by comparing two elements, pass a function to `sortWith`. [std/arrays](/docs/std/arrays.html) lists all functions.

## Small arrays {#small}

A `SmallArray` stores its first elements inside the value. It suits lists that are short in most cases:

```vyrn
let mut tags: SmallArray<String, 8> = []
tags.push("new")
```

Heap memory is allocated when a ninth element is added. The functions are those of `Array`.

## Maps {#maps}

[maps](../../guide/maps.vyrn)

1. `[:]` An empty map.
2. `scores["ada"] = 6` Replaces the value and keeps the key's place.
3. `if let Some(score)` Reading a key returns an `Option`, because the key may be missing.
4. `?? 0` The value for a missing key.
5. `scores.keys()` The order in which the keys were first added.

In JSON, a map with string keys is an object. See [JSON and validation](/guide/json.html).

## Count, test and remove {#mapwork}

[mapwork](../../guide/mapwork.vyrn)

1. `impl Eq for Seat` A record can be a key after these two lines. Neither needs a body.
2. `?? 0` The count of a word that appears for the first time.
3. `counts.entries()` The keys with their values. `for word in counts` visits the keys alone.
4. `taken.has(` Tests for a key. `taken.remove(k)` removes one.

`Float64` cannot be a key. `NaN` is not equal to itself, and an entry stored under it could not be found again.

## Sets {#sets}

A `Set` holds each value once:

[sets](../../guide/sets.vyrn)

1. `seen.add("fig")` `false`, because the value is already in the set.
2. `seen.intersection(green)` The values of both sets. `union` and `difference` work the same way.

The values keep the order in which they were added. A set takes the same types as the keys of a map.
