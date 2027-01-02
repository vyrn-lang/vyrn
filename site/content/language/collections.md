---
title: "Array and map types"
description: "Array types, literals, changes in place, maps and the types a map key can have, with every rule of Vyrn."
group: "Data"
order: 1
---

## Array types {#arrays}

| Type | Storage |
| --- | --- |
| `Array<T>` | grows, on the heap |
| `Array<T, N>` | always `N` elements, inside the value |
| `BoundedArray<T, N>` | up to `N` elements, inside the value. A `push` beyond `N` stops the program. |
| `SmallArray<T, N>` | like `BoundedArray`, and moves to the heap beyond `N`. From [std/collections/small-array](/docs/std/collections/small-array.html). |

A local value too large for the stack frame is refused.

## Array literals {#literals}

A literal becomes the array its place expects. In `let xs = [1, 2]`, the later uses decide:

| Use | Type of `xs` |
| --- | --- |
| `xs.push(3)`, `xs.map(f)`, `return xs`, a parameter `Array<Int64>` | `Array<Int64>` |
| no such use | `Array<Int64, 2>`, without an allocation |

- `let mut out = []` takes its element type from the first use, such as `out.push(1)`. Without such a use it is refused.
- The elements keep their type. If a use needs an `Array<UInt8>`, write the type at the `let`.
- Rows of different lengths, `[[1, 2], [3]]`, can grow.
- Where a type with [`FromItems`](/guide/literals.html#list) is expected, the literal builds that type.

## Array operations {#operations}

| Operation | Effect |
| --- | --- |
| `xs[i]` | reads an element. A wrong index stops the program. |
| `xs[i] = v` | replaces an element of a `let mut` array |
| `xs.length` | number of elements |
| `xs.push(v)` | adds at the end |
| `xs.pop()` | removes the last element and returns an `Option` |
| `xs.swapRemove(i)` | removes element `i` and moves the last one into its place |
| `xs.replace(i, v)` | stores `v` and returns the old element |
| `xs.append(ys)` | moves all elements of `ys` to the end of `xs`. `ys` is gone afterwards. |
| `xs.copyFrom(ys)` | replaces the elements with copies, in the same buffer |
| `xs.reserve(n)` | makes room for `n` more elements |
| `xs.clear()` | removes all elements and keeps the buffer |

- `push` on an `Array<T, N>` is refused, because the length is part of the type. `concat` and `append` of [std/arrays/fixed](/docs/std/arrays/fixed.html) return a longer one.
- `xs.append(xs)` is refused. Write `xs.append(xs.copy())`.

[std/arrays](/docs/std/arrays.html) lists the other methods, such as `filter` and `sort`.

## Walk over an array {#walk}

- `for x in xs` reads each element in place.
- `for x in consume xs` takes each element over. `xs` is gone after the loop, and a loop that ends early frees the rest.

## Change a nested place {#nested}

An assignment or a changing method can go through any number of fields and elements:

```vyrn
import { print } from "std/io"

type Team = { name: String, scores: Array<Int64> }

fn main() -> Int64 {
    let mut teams = [Team { name: "red", scores: [1] }]
    teams[0].scores[0] = 5
    teams[0].scores.push(7)
    print(teams[0].scores)
    return 0
}
```

Each index runs once. It runs first, then the argument, then the change.

## Maps {#maps}

A `Map<K, V>` keeps its keys in the order in which they were added:

```vyrn
import { print } from "std/io"

fn main() -> Int64 {
    let mut scores: Map<String, Int64> = [:]
    scores["ada"] = 5
    scores["ada"] = 6
    print(scores["ada"] ?? 0)
    return 0
}
```

| Operation | Effect |
| --- | --- |
| `m[k]` | an `Option<V>` that reads the value in place |
| `m[k] = v` | adds the key or replaces its value. The key keeps its position. |
| `m.has(k)` | whether the key exists |
| `m.remove(k)` | removes the key and returns whether it existed |
| `m.keys()` | the keys as an array, in order |
| `m.length` | number of keys |
| `m.tally(k, n)` | adds `n` to the number at `k`, with one search |
| `m.tallyBytes(bytes, n)` | the same for a `String` key given as bytes |

- `m[k] ?? d` reads without a copy. `m[k].copy() ?? d` is a value of its own.
- A removed key that is added again goes to the end.
- `for k in m` walks over the keys from before the loop, so the body may change `m`.

## Change a value in a map {#entries}

`m[k].push(v)` is refused, because the key may be missing. `m.getOrInsert(k, d)` gives the value to change, and adds a missing key first:

```vyrn
import { print } from "std/io"

fn main() -> Int64 {
    let mut groups: Map<String, Array<Int64>> = [:]
    let mut counts: Map<String, Int64> = [:]
    groups.getOrInsert("a", []).push(1)
    counts.getOrInsert("a", 0) += 1
    print(counts["a"] ?? 0)
    return 0
}
```

- `d` is computed on each call, also if the key is there.
- The map copies a key that it adds, so you keep `k`.
- `m[k] ?? d` is a value, so a change of it is refused.

## Keys {#keys}

| Key type | Allowed |
| --- | --- |
| `String`, `Bool`, any integer | yes |
| your own type with `Hashable` | yes, also without an `impl` if all fields have it |
| `Float32`, `Float64` | no, because `NaN` is not equal to itself |

For a record of numbers, the map compares and hashes the bytes. For a key that owns memory it calls `hash` once for each search, and `eq` for entries with the same hash.

## Keys that exist for certain {#known}

`Key<m>` of [std/map/known-keys](/docs/std/map/known-keys.html) is a key that the map has. `m.get(k)` takes one and returns the value, copied, with no option around it:

```vyrn
import { print } from "std/io"

fn main() -> Int64 {
    let ages: Map<String, Int64> = ["ada": 36, "bob": 20]
    for name in ages {
        print(ages.get(name))
    }
    return 0
}
```

- A branch on `m.has(k)`, an insert `m[k] = v`, a literal with the key, a loop over `m` and a parameter of the type prove it.
- `m.remove(k)` ends it for `k`. Other keys keep it only if they are known to differ.

## JSON {#json}

A map becomes a JSON object. A key that is a number or a `Bool` is written as its printed text, and only that text is read back: `"07"` is a problem. A map whose keys are records has no JSON form.
