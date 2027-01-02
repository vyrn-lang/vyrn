---
title: "Places"
description: "Methods in Vyrn that return a place inside a value with read or modify, for containers without copies."
group: "Abstraction"
order: 4
---

## Return a place {#places}

A result with `read` or `modify` is a place inside the value, not a copy:

```vyrn
import { print } from "std/io"

type Window = { data: Array<Int64>, start: Int64 }

impl Index for Window {
    fn at(read self, i: Int64) -> read Int64 {
        return self.data[self.start + i]
    }
}

fn main() -> Int64 {
    let w = Window { data: [1, 2, 3, 4], start: 2 }
    print(w[1])
    return 0
}
```

The compiler puts the body at each place of use, so the place cannot outlive the access. A method of a protocol can have such a result, and so can one of the type's own `impl` if it only reads: `fn parts(self) -> read Parts`.

## The body {#body}

- It may compute before its `return`. The index expression runs once.
- It may use private fields and functions of its module.
- It may use the type parameters of its `impl`.
- It may choose with an `if`: `return if i < self.near.length { self.near[i] } else { self.far[i - self.near.length] }`.
- It may return `x.nth(i)`, the element of an array or the key of a map inside it.

With a choice by `if`, an argument before the element must not contain a call. Bind it to a name first.

## Read and store {#protocols}

| Use | Method |
| --- | --- |
| `x[i]` | `at` of `Index` |
| `x[i] = v`, `x[i].push(v)` | `atSet` of `IndexStore` |
| `for v in x` | `nth` of `Iterate` |
| `ledger.tag(i)` | `tag` of a protocol of your own |

`atSet` may change `self` first, for example to add a missing key.

## An element that may be missing {#optional}

A container around a map returns the entry of the map:

```vyrn
import { print } from "std/io"

type Counts = { m: Map<String, Int64> }

impl Index for Counts {
    fn at(read self, k: String) -> read Option<Int64> {
        return self.m[k]
    }
}

impl IndexStore for Counts {
    fn atSet(modify self, k: String) -> modify Int64 {
        return self.m[k]
    }
}

fn main() -> Int64 {
    let mut c = Counts { m: [:] }
    c["a"] = 2
    print(c["a"] ?? 0)
    return 0
}
```

`c[k] ?? d` and `(c[k] ?? d) += 1` then work as on the map itself.

A method with a name of its own and the result `-> read Option<T>` can test for a missing element. It is used only in `if let Some(v) = x.tryAt(h) { .. }`, which reads the element in place.
