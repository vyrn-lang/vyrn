---
title: "Arrays and maps"
description: "Grow an array, sort and filter it, count with a map, and use your own type as a key."
group: "The memory model"
order: 2
---

## Arrays {#arrays}

[arrays](../../guide/arrays.vyrn)

`xs[i]` is checked, and an index outside the array stops the program. `pop()` gives an `Option`, because an empty array has nothing to give.

`[1, 2, 3]` on its own has a fixed length of three. Write the type, `let xs: Array<Int64> = [1, 2, 3]`, when the array should grow.

## Work on a whole array {#work}

[arraywork](../../guide/arraywork.vyrn)

`map`, `filter` and `sortBy` return a new array. `sortWith` takes a function that compares two elements. `append` takes the array you give it, because it moves the elements.

`swapRemove(i)` is fast because it fills the hole with the last element, so the order changes. [std/arrays](/docs/std/arrays.html) has the full list.

## Small arrays {#small}

`SmallArray<T, 8>` holds the first eight elements in place and asks for memory only when there are more. It has the same functions. Use it for lists that are nearly always short.

## Maps {#maps}

A `Map<K, V>` keeps its keys in the order they came. `m[k]` gives an `Option<V>`, and `m[k] = v` adds or replaces.

[maps](../../guide/maps.vyrn)

## Count, test and remove {#mapwork}

`for k in m` visits the keys. `??` gives the value to use when a key is absent, which makes counting one line.

[mapwork](../../guide/mapwork.vyrn)

A key can be a `String`, an `Int64`, or a type of yours that has `Hashable`. The two `impl`s without a body are enough. A float cannot be a key, because `NaN` is not equal to itself.

In JSON a map is an object. See [JSON and validation](/guide/json.html).
